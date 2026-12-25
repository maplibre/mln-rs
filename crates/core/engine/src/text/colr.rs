//! Software rasterizer for OpenType `COLRv0` and `COLRv1` color glyphs
//! (with `CPAL` palettes), built on `skrifa`'s paint graph traversal and
//! `ab_glyph_rasterizer`.
//!
//! Color glyphs are rasterized at 2x resolution (`COLOR_FONT_SIZE`, 48 px/em)
//! without an SDF border into premultiplied sRGBA bitmaps, aligned to the same
//! baseline and horizontal advance as monochrome 24 px SDF glyphs.

use std::cell::Cell;

use ab_glyph_rasterizer::{Point, Rasterizer, point};
use mln_style::bitmap::PremultipliedImage;
use mln_style::size::Size;
use skrifa::font::glyph::color::{Brush, Color, ColorGlyph, ColorStop, CompositeMode, Extend, PaintSink};
use skrifa::font::glyph::outline::{DrawOptions, OutlineGlyphs, TransformSink};
use skrifa::raw::types::{BoundingBox, Matrix};
use skrifa::{DrawMemory, GlyphId};

use crate::text::face::{Face, SDF_FONT_SIZE};
use crate::text::glyph::{Glyph, GlyphBitmap, GlyphID, GlyphMetrics};
use crate::text::rasterize::{Outline, Segment, flatten_cubic, flatten_quad};

/// Rasterization scale relative to `SDF_FONT_SIZE` (24 px/em -> 48 px/em).
const COLOR_SCALE: u32 = 2;
const COLOR_FONT_SIZE: i32 = SDF_FONT_SIZE * COLOR_SCALE as i32;

/// OpenType `CPAL` sentinel index meaning the application foreground color.
const FOREGROUND_PALETTE_INDEX: u16 = 0xFFFF;

/// Maximum pixel count of a single color glyph bitmap (bounded by
/// `Glyph::MAX_COLOR_DIMENSION` on each axis).
const MAX_DIMENSION: u32 = Glyph::MAX_COLOR_DIMENSION;

/// Premultiplied linear-light RGBA pixel in `[0.0, 1.0]`.
type Rgba = [f32; 4];

/// Reusable scratch buffers for rasterizing color glyph masks.
struct ColrScratch {
    outline: Outline,
    rasterizer: Rasterizer,
    coverage: Vec<f32>,
}

impl Default for ColrScratch {
    fn default() -> Self {
        ColrScratch { outline: Outline::default(), rasterizer: Rasterizer::new(0, 0), coverage: Vec::new() }
    }
}

thread_local! {
    static COLR_SCRATCH: Cell<ColrScratch> = Cell::new(ColrScratch::default());
}

/// Rasterizes `glyph` as a `COLRv0`/`COLRv1` premultiplied RGBA glyph.
///
/// Returns `None` if the font has no `COLR`/`CPAL` definition for `glyph` or
/// if painting the glyph fails (for example, on a malformed paint cycle), so
/// the caller can fall back to the monochrome outline path.
pub(crate) fn rasterize_color_glyph(face: &Face, glyph: GlyphID) -> Option<Glyph> {
    let font = face.font()?;
    let id = GlyphId::new(u32::from(glyph.code));
    let color_glyph = font.color_glyphs().get(id)?;
    let palette = font.palettes().get(0)?;
    let upem = font.units_per_em();
    if upem == 0 {
        return None;
    }

    let advance_1x = face.scaler().map_or(0.0, |scaler| scaler.linear_glyph_metrics().h_advance(id));
    let advance = advance_1x.round().max(0.0) as u32;

    let extents = color_glyph.extents().ok()?;
    let scale_f64 = f64::from(COLOR_FONT_SIZE) / f64::from(upem);
    let scale = scale_f64 as f32;
    let x_min = f64::from(extents.x_bearing) * scale_f64;
    let x_max = f64::from(extents.x_bearing + extents.width) * scale_f64;
    let y_max = f64::from(extents.y_bearing) * scale_f64;
    let y_min = f64::from(extents.y_bearing - extents.height) * scale_f64;

    if ![x_min, x_max, y_min, y_max].iter().all(|v| v.is_finite()) {
        return None;
    }

    let (left_px, bottom_px, right_px, top_px) = (x_min.floor(), y_min.floor(), x_max.ceil(), y_max.ceil());
    let (width_f, height_f) = (right_px - left_px, top_px - bottom_px);

    if width_f <= 0.0 || height_f <= 0.0 {
        return Some(Glyph {
            id: glyph,
            bitmap: GlyphBitmap::default(),
            metrics: GlyphMetrics { advance, ..Default::default() },
        });
    }
    if width_f > f64::from(MAX_DIMENSION)
        || height_f > f64::from(MAX_DIMENSION)
        || ![left_px, bottom_px, right_px, top_px].iter().all(|v| (-32768.0..=32767.0).contains(v))
    {
        return Some(Glyph {
            id: glyph,
            bitmap: GlyphBitmap::default(),
            metrics: GlyphMetrics { advance, ..Default::default() },
        });
    }

    let width = width_f as usize;
    let height = height_f as usize;
    let painted = COLR_SCRATCH.with(|cell| {
        let mut scratch = cell.take();
        let result = paint_to_rgba(
            &color_glyph,
            font.outline_glyphs(),
            palette.colors(),
            scale,
            left_px as f32,
            top_px as f32,
            width,
            height,
            &mut scratch,
        );
        cell.set(scratch);
        result
    })?;

    let scale_1x = COLOR_SCALE as f32;
    let metrics = GlyphMetrics {
        width: (width as u32).div_ceil(COLOR_SCALE),
        height: (height as u32).div_ceil(COLOR_SCALE),
        left: left_px as f32 / scale_1x,
        top: top_px as f32 / scale_1x - (SDF_FONT_SIZE as f32 + f32::from(Glyph::BORDER_SIZE)),
        advance,
        is_double_resolution: true,
        is_color: true,
    };

    Some(Glyph { id: glyph, bitmap: GlyphBitmap::Color(painted), metrics })
}

#[expect(clippy::too_many_arguments, reason = "internal helper passing raster dimensions and scratch buffers")]
fn paint_to_rgba(
    color_glyph: &ColorGlyph<'_>,
    outlines: OutlineGlyphs<'_>,
    palette: &[Color],
    scale: f32,
    left_px: f32,
    top_px: f32,
    width: usize,
    height: usize,
    scratch: &mut ColrScratch,
) -> Option<PremultipliedImage> {
    let mut painter = SoftwarePainter::new(outlines, palette, scale, left_px, top_px, width, height, scratch);
    color_glyph.paint(&mut painter).ok()?;
    Some(painter.finish())
}

/// Active clip region in bitmap pixel coordinates.
#[derive(Clone)]
enum Clip {
    /// Whole bitmap is unclipped (coverage 1.0 everywhere).
    Full,
    /// Clipped to `x0..x1`, `y0..y1` with per-pixel alpha coverage in `[0, 1]`.
    Mask { x0: usize, y0: usize, x1: usize, y1: usize, alpha: Vec<f32> },
}

impl Clip {
    fn empty() -> Self {
        Clip::Mask { x0: 0, y0: 0, x1: 0, y1: 0, alpha: Vec::new() }
    }

    fn bounds(&self, width: usize, height: usize) -> (usize, usize, usize, usize) {
        match *self {
            Clip::Full => (0, 0, width, height),
            Clip::Mask { x0, y0, x1, y1, .. } => (x0, y0, x1, y1),
        }
    }

    fn alpha_at(&self, x: usize, y: usize) -> f32 {
        match self {
            Clip::Full => 1.0,
            Clip::Mask { x0, y0, x1, y1, alpha } => {
                if x < *x0 || x >= *x1 || y < *y0 || y >= *y1 {
                    0.0
                } else {
                    let w = x1 - x0;
                    alpha.get((y - y0) * w + (x - x0)).copied().unwrap_or(0.0)
                }
            }
        }
    }

    /// Intersects `self` with `other`, returning the combined clip mask.
    fn intersect(&self, other: Clip) -> Clip {
        match (self, other) {
            (Clip::Full, other) => other,
            (current, Clip::Full) => current.clone(),
            (
                Clip::Mask { x0: ax0, y0: ay0, x1: ax1, y1: ay1, alpha: aa },
                Clip::Mask { x0: bx0, y0: by0, x1: bx1, y1: by1, alpha: ba },
            ) => {
                let x0 = (*ax0).max(bx0);
                let y0 = (*ay0).max(by0);
                let x1 = (*ax1).min(bx1);
                let y1 = (*ay1).min(by1);
                if x0 >= x1 || y0 >= y1 {
                    return Clip::empty();
                }
                let aw = ax1 - ax0;
                let bw = bx1 - bx0;
                let w = x1 - x0;
                let h = y1 - y0;
                let mut alpha = vec![0.0f32; w * h];
                for y in y0..y1 {
                    let a_row = (y - ay0) * aw + (x0 - ax0);
                    let b_row = (y - by0) * bw + (x0 - bx0);
                    let out_row = (y - y0) * w;
                    for dx in 0..w {
                        let a = aa.get(a_row + dx).copied().unwrap_or(0.0);
                        let b = ba.get(b_row + dx).copied().unwrap_or(0.0);
                        if let Some(dst) = alpha.get_mut(out_row + dx) {
                            *dst = a * b;
                        }
                    }
                }
                Clip::Mask { x0, y0, x1, y1, alpha }
            }
        }
    }
}

/// Premultiplied color stop ready for gradient interpolation.
#[derive(Clone, Copy)]
struct PremulStop {
    offset: f32,
    color: Rgba,
}

struct SoftwarePainter<'a> {
    outlines: OutlineGlyphs<'a>,
    palette: &'a [Color],
    scale: f32,
    left_px: f32,
    top_px: f32,
    width: usize,
    height: usize,
    transforms: Vec<Matrix<f32>>,
    /// Per-layer clip stacks. A pushed compositing layer starts with an
    /// unclipped stack so outer clips apply once when the layer merges back
    /// into its parent instead of compounding on every inner fill.
    clip_stacks: Vec<Vec<Clip>>,
    layers: Vec<Vec<Rgba>>,
    scratch: &'a mut ColrScratch,
}

impl<'a> SoftwarePainter<'a> {
    #[expect(clippy::too_many_arguments, reason = "internal painter state constructor")]
    fn new(
        outlines: OutlineGlyphs<'a>,
        palette: &'a [Color],
        scale: f32,
        left_px: f32,
        top_px: f32,
        width: usize,
        height: usize,
        scratch: &'a mut ColrScratch,
    ) -> Self {
        SoftwarePainter {
            outlines,
            palette,
            scale,
            left_px,
            top_px,
            width,
            height,
            transforms: vec![Matrix::IDENTITY],
            clip_stacks: vec![vec![Clip::Full]],
            layers: vec![vec![[0.0; 4]; width * height]],
            scratch,
        }
    }

    fn current_transform(&self) -> Matrix<f32> {
        self.transforms.last().copied().unwrap_or(Matrix::IDENTITY)
    }

    fn push_clip(&mut self, mask: Clip) {
        if let Some(stack) = self.clip_stacks.last_mut() {
            let combined = match stack.last() {
                Some(current) => current.intersect(mask),
                None => mask,
            };
            stack.push(combined);
        }
    }

    /// Resolves a CPAL color entry into premultiplied linear-light RGBA, as
    /// required by OpenType CPAL/COLR for gradient interpolation and blending.
    fn resolve_color(&self, palette_index: u16, alpha_multiplier: f32) -> Rgba {
        let a_mul = alpha_multiplier.clamp(0.0, 1.0);
        let (r, g, b, a) = if palette_index == FOREGROUND_PALETTE_INDEX {
            (0.0, 0.0, 0.0, a_mul)
        } else if let Some(record) = self.palette.get(usize::from(palette_index)) {
            (
                srgb_to_linear(f32::from(record.red) / 255.0),
                srgb_to_linear(f32::from(record.green) / 255.0),
                srgb_to_linear(f32::from(record.blue) / 255.0),
                (f32::from(record.alpha) / 255.0) * a_mul,
            )
        } else {
            return [0.0; 4];
        };
        [r * a, g * a, b * a, a]
    }

    fn resolve_stops(&self, stops: &[ColorStop]) -> Vec<PremulStop> {
        stops
            .iter()
            .map(|stop| PremulStop { offset: stop.offset, color: self.resolve_color(stop.palette_index, stop.alpha) })
            .collect()
    }

    /// Rasterizes `segments` (in root font units, y-up) into a tight bitmap
    /// coverage mask clipped to `(0..width, 0..height)`.
    fn rasterize_segments(&mut self, segments: &[Segment], bounds: Option<[f32; 4]>, oversample: bool) -> Clip {
        let Some([fx_min, fy_min, fx_max, fy_max]) = bounds else {
            return Clip::empty();
        };
        if segments.is_empty() {
            return Clip::empty();
        }
        // Convert font-unit bounds (y-up) to bitmap pixel bounds (y-down).
        let bx_min = fx_min * self.scale - self.left_px;
        let bx_max = fx_max * self.scale - self.left_px;
        let by_min = self.top_px - fy_max * self.scale;
        let by_max = self.top_px - fy_min * self.scale;

        let x0 = (bx_min.floor().max(0.0) as usize).min(self.width);
        let y0 = (by_min.floor().max(0.0) as usize).min(self.height);
        let x1 = (bx_max.ceil().max(0.0) as usize).min(self.width);
        let y1 = (by_max.ceil().max(0.0) as usize).min(self.height);
        if x0 >= x1 || y0 >= y1 {
            return Clip::empty();
        }

        let w = x1 - x0;
        let h = y1 - y0;
        let pixel_left = self.left_px + x0 as f32;
        let pixel_top = self.top_px - y0 as f32;
        let font_scale = self.scale;

        let mut alpha = vec![0.0f32; w * h];
        if oversample {
            let stride = w * 4 + 1;
            draw_clipped_outline(&mut self.scratch.rasterizer, segments, font_scale, pixel_left, pixel_top, w, h, 4);
            self.scratch.coverage.clear();
            self.scratch.coverage.resize(w * h, 0.0);
            self.scratch.rasterizer.for_each_pixel(|idx, cov| {
                let x = idx % stride;
                if x < w * 4 {
                    let y = idx / stride;
                    let dst_idx = (y / 4) * w + (x / 4);
                    if let Some(dst) = self.scratch.coverage.get_mut(dst_idx) {
                        *dst += cov.clamp(0.0, 1.0);
                    }
                }
            });
            for (dst, &cov) in alpha.iter_mut().zip(&self.scratch.coverage) {
                *dst = (cov / 16.0).clamp(0.0, 1.0);
            }
        } else {
            let stride = w + 1;
            draw_clipped_outline(&mut self.scratch.rasterizer, segments, font_scale, pixel_left, pixel_top, w, h, 1);
            self.scratch.rasterizer.for_each_pixel(|idx, cov| {
                let x = idx % stride;
                if x < w {
                    let y = idx / stride;
                    if let Some(dst) = alpha.get_mut(y * w + x) {
                        *dst = cov.clamp(0.0, 1.0);
                    }
                }
            });
        }
        Clip::Mask { x0, y0, x1, y1, alpha }
    }

    /// Evaluates `sample(bx, by)` in inverse-transformed brush space for each
    /// pixel inside the active clip and composites via `SrcOver`.
    fn fill_clipped(&mut self, inv: Matrix<f32>, mut sample: impl FnMut(f32, f32) -> Option<Rgba>) {
        let Some(clip) = self.clip_stacks.last().and_then(|stack| stack.last()) else {
            return;
        };
        let (x0, y0, x1, y1) = clip.bounds(self.width, self.height);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let Some(layer) = self.layers.last_mut() else {
            return;
        };
        let (scale, left_px, top_px, width) = (self.scale, self.left_px, self.top_px, self.width);
        for y in y0..y1 {
            let row = y * width;
            let root_y = (top_px - (y as f32 + 0.5)) / scale;
            for x in x0..x1 {
                let cov = clip.alpha_at(x, y);
                if cov <= 0.0 {
                    continue;
                }
                let root_x = (x as f32 + 0.5 + left_px) / scale;
                let (bx, by) = inv.transform(root_x, root_y);
                let Some(color) = sample(bx, by) else {
                    continue;
                };
                if let Some(dst) = layer.get_mut(row + x) {
                    *dst = src_over(scale_rgba(color, cov), *dst);
                }
            }
        }
    }

    fn finish(self) -> PremultipliedImage {
        let mut data = vec![0u8; self.width * self.height * 4];
        if let Some(bottom) = self.layers.first() {
            for (dst, &src) in data.as_chunks_mut::<4>().0.iter_mut().zip(bottom) {
                let a_f = src[3].clamp(0.0, 1.0);
                let a = to_u8(a_f);
                if a == 0 {
                    continue;
                }
                let lin = unpremul(src);
                // Encode linear-light channels to premultiplied sRGB while
                // preserving the premultiplied invariant r, g, b <= a.
                dst[0] = to_u8(linear_to_srgb(lin[0]) * a_f).min(a);
                dst[1] = to_u8(linear_to_srgb(lin[1]) * a_f).min(a);
                dst[2] = to_u8(linear_to_srgb(lin[2]) * a_f).min(a);
                dst[3] = a;
            }
        }
        PremultipliedImage::from_vec(Size::new(self.width as u32, self.height as u32), data)
    }
}

impl PaintSink for SoftwarePainter<'_> {
    fn push_transform(&mut self, transform: Matrix<f32>) {
        let combined = self.current_transform() * transform;
        self.transforms.push(combined);
    }

    fn pop_transform(&mut self) {
        if self.transforms.len() > 1 {
            self.transforms.pop();
        }
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let transform = self.current_transform();
        self.scratch.outline.clear();
        if let Some(outline_glyph) = self.outlines.get(glyph) {
            let mut sink = TransformSink::new(&mut self.scratch.outline, transform);
            if outline_glyph.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut sink).is_ok() {
                self.scratch.outline.close_contour();
            } else {
                self.scratch.outline.clear();
            }
        }
        let segments = std::mem::take(&mut self.scratch.outline.segments);
        let bounds = self.scratch.outline.bounds;
        // Always 4x4 oversample color clip outlines: composite sub-glyphs built
        // from flipped components can abut with opposite winding without setting
        // `has_overlaps`, which cancels coverage across a shared 1x pixel row.
        let mask = self.rasterize_segments(&segments, bounds, true);
        self.scratch.outline.segments = segments;
        self.push_clip(mask);
    }

    fn push_clip_box(&mut self, clip_box: BoundingBox<f32>) {
        let transform = self.current_transform();
        let corners = [
            transform.transform(clip_box.x_min, clip_box.y_min),
            transform.transform(clip_box.x_max, clip_box.y_min),
            transform.transform(clip_box.x_max, clip_box.y_max),
            transform.transform(clip_box.x_min, clip_box.y_max),
        ];
        let pts = corners.map(|(x, y)| point(x, y));
        let segments = [
            Segment::Line(pts[0], pts[1]),
            Segment::Line(pts[1], pts[2]),
            Segment::Line(pts[2], pts[3]),
            Segment::Line(pts[3], pts[0]),
        ];
        let x_min = pts.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
        let y_min = pts.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        let x_max = pts.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
        let y_max = pts.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
        let mask = self.rasterize_segments(&segments, Some([x_min, y_min, x_max, y_max]), false);
        self.push_clip(mask);
    }

    fn pop_clip(&mut self) {
        if let Some(stack) = self.clip_stacks.last_mut()
            && stack.len() > 1
        {
            stack.pop();
        }
    }

    fn fill(&mut self, brush: Brush<'_>) {
        match brush {
            Brush::Solid { palette_index, alpha } => {
                let color = self.resolve_color(palette_index, alpha);
                if color[3] > 0.0 {
                    self.fill_clipped(Matrix::IDENTITY, |_, _| Some(color));
                }
            }
            Brush::LinearGradient { p0, p1, color_stops, extend } => {
                let stops = self.resolve_stops(color_stops);
                let (Some(inv), false) = (invert_matrix(self.current_transform()), stops.is_empty()) else {
                    return;
                };
                let (dx, dy) = (p1.x - p0.x, p1.y - p0.y);
                let len_sq = dx * dx + dy * dy;
                self.fill_clipped(inv, |bx, by| {
                    if stops.len() == 1 {
                        Some(stops[0].color)
                    } else if len_sq <= 1e-12 {
                        None
                    } else {
                        let t = ((bx - p0.x) * dx + (by - p0.y) * dy) / len_sq;
                        Some(sample_stops(&stops, t, extend))
                    }
                });
            }
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                let stops = self.resolve_stops(color_stops);
                let (Some(inv), false) = (invert_matrix(self.current_transform()), stops.is_empty()) else {
                    return;
                };
                let (cdx, cdy, rd) = (c1.x - c0.x, c1.y - c0.y, r1 - r0);
                let a = cdx * cdx + cdy * cdy - rd * rd;
                self.fill_clipped(inv, |bx, by| {
                    let t = solve_radial(bx - c0.x, by - c0.y, cdx, cdy, r0, rd, a)?;
                    Some(sample_stops(&stops, t, extend))
                });
            }
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                let stops = self.resolve_stops(color_stops);
                let (Some(inv), false) = (invert_matrix(self.current_transform()), stops.is_empty()) else {
                    return;
                };
                let span = end_angle - start_angle;
                self.fill_clipped(inv, |bx, by| {
                    // `skrifa` converts COLRv1 sweep angles to clockwise degrees
                    // in y-up font coordinates.
                    let angle = (-(by - c0.y)).atan2(bx - c0.x).to_degrees().rem_euclid(360.0);
                    let t = if span.abs() <= 1e-6 {
                        if extend == Extend::Pad {
                            if angle < start_angle { 0.0 } else { 1.0 }
                        } else {
                            return None;
                        }
                    } else {
                        (angle - start_angle) / span
                    };
                    Some(sample_stops(&stops, t, extend))
                });
            }
        }
    }

    fn push_layer(&mut self, _composite_mode: CompositeMode) {
        self.layers.push(vec![[0.0; 4]; self.width * self.height]);
        self.clip_stacks.push(vec![Clip::Full]);
    }

    fn pop_layer_with_mode(&mut self, composite_mode: CompositeMode) {
        if self.layers.len() <= 1 {
            return;
        }
        let Some(src_layer) = self.layers.pop() else {
            return;
        };
        if self.clip_stacks.len() > 1 {
            self.clip_stacks.pop();
        }
        let clip = self.clip_stacks.last().and_then(|stack| stack.last());
        let Some(dst_layer) = self.layers.last_mut() else {
            return;
        };
        match clip {
            None | Some(Clip::Full) => {
                for (dst, src) in dst_layer.iter_mut().zip(src_layer) {
                    *dst = composite(src, *dst, composite_mode);
                }
            }
            Some(clip) => {
                let (x0, y0, x1, y1) = clip.bounds(self.width, self.height);
                for y in y0..y1 {
                    let row = y * self.width;
                    for x in x0..x1 {
                        let m = clip.alpha_at(x, y);
                        if m <= 0.0 {
                            continue;
                        }
                        if let (Some(&src), Some(dst)) = (src_layer.get(row + x), dst_layer.get_mut(row + x)) {
                            let blended = composite(src, *dst, composite_mode);
                            *dst = if m >= 1.0 {
                                blended
                            } else {
                                let inv = 1.0 - m;
                                [
                                    dst[0] * inv + blended[0] * m,
                                    dst[1] * inv + blended[1] * m,
                                    dst[2] * inv + blended[2] * m,
                                    dst[3] * inv + blended[3] * m,
                                ]
                            };
                        }
                    }
                }
            }
        }
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Feeds font-unit `segments` into `rasterizer` sized to `(width * scale + 1)`
/// x `(rows * scale)`, clipping every line to `[0, width * scale]` x
/// `[0, rows * scale]` so sub-glyphs extending outside a `ClipBox` preserve
/// exact scanline winding without bleeding across rows.
#[expect(clippy::too_many_arguments, reason = "internal clipped outline helper")]
fn draw_clipped_outline(
    rasterizer: &mut Rasterizer,
    segments: &[Segment],
    font_scale: f32,
    left: f32,
    top: f32,
    width: usize,
    rows: usize,
    scale: usize,
) {
    let rw = (width * scale) as f32;
    let rh = (rows * scale) as f32;
    let sub = scale as f32;
    let to_bitmap = |p: Point| point((p.x * font_scale - left) * sub, (top - p.y * font_scale) * sub);
    rasterizer.reset(width * scale + 1, rows * scale);
    let mut emit = |a, b| draw_clipped_line(rasterizer, a, b, rw, rh);
    for segment in segments {
        match *segment {
            Segment::Line(a, b) => emit(to_bitmap(a), to_bitmap(b)),
            Segment::Quad(a, b, c) => flatten_quad(to_bitmap(a), to_bitmap(b), to_bitmap(c), &mut emit),
            Segment::Cubic(a, b, c, d) => {
                flatten_cubic(to_bitmap(a), to_bitmap(b), to_bitmap(c), to_bitmap(d), 0, &mut emit);
            }
        }
    }
}

/// Clips `(p0, p1)` vertically to `[0, rh]` and horizontally to `[0, rw]`,
/// projecting out-of-range x spans onto `x = 0` or `x = rw` (the sentinel
/// column) so scanline winding stays exact.
fn draw_clipped_line(rasterizer: &mut Rasterizer, mut p0: Point, mut p1: Point, rw: f32, rh: f32) {
    if (p0.y - p1.y).abs() <= f32::EPSILON {
        return;
    }
    // Clip y to [0, rh].
    if (p0.y <= 0.0 && p1.y <= 0.0) || (p0.y >= rh && p1.y >= rh) {
        return;
    }
    let clip_y = |a: Point, b: Point, y: f32| -> Point {
        let t = (y - a.y) / (b.y - a.y);
        point(a.x + (b.x - a.x) * t, y)
    };
    if p0.y < 0.0 {
        p0 = clip_y(p0, p1, 0.0);
    } else if p0.y > rh {
        p0 = clip_y(p0, p1, rh);
    }
    if p1.y < 0.0 {
        p1 = clip_y(p0, p1, 0.0);
    } else if p1.y > rh {
        p1 = clip_y(p0, p1, rh);
    }

    // Split at x = 0 and x = rw, projecting spans outside [0, rw] onto the
    // vertical boundaries so winding is preserved without out-of-bounds writes.
    let mut pts = [p0, p1, p1, p1];
    let mut count = 2usize;
    let dx = p1.x - p0.x;
    if dx.abs() > f32::EPSILON {
        let mut ts = [0.0f32; 2];
        let mut tc = 0usize;
        for bound in [0.0f32, rw] {
            let t = (bound - p0.x) / dx;
            if t > 0.0 && t < 1.0 {
                ts[tc] = t;
                tc += 1;
            }
        }
        if tc == 2 && ts[0] > ts[1] {
            ts.swap(0, 1);
        }
        count = 1;
        for &t in &ts[..tc] {
            pts[count] = point(p0.x + dx * t, p0.y + (p1.y - p0.y) * t);
            count += 1;
        }
        pts[count] = p1;
        count += 1;
    }
    for pair in pts[..count].windows(2) {
        let a = point(pair[0].x.clamp(0.0, rw), pair[0].y);
        let b = point(pair[1].x.clamp(0.0, rw), pair[1].y);
        if (a.y - b.y).abs() > f32::EPSILON {
            rasterizer.draw_line(a, b);
        }
    }
}

fn scale_rgba(c: Rgba, s: f32) -> Rgba {
    [c[0] * s, c[1] * s, c[2] * s, c[3] * s]
}

fn src_over(src: Rgba, dst: Rgba) -> Rgba {
    let inv = 1.0 - src[3];
    [src[0] + dst[0] * inv, src[1] + dst[1] * inv, src[2] + dst[2] * inv, src[3] + dst[3] * inv]
}

fn invert_matrix(m: Matrix<f32>) -> Option<Matrix<f32>> {
    let det = m.xx * m.yy - m.xy * m.yx;
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let inv = 1.0 / det;
    let xx = m.yy * inv;
    let xy = -m.xy * inv;
    let yx = -m.yx * inv;
    let yy = m.xx * inv;
    let dx = -(xx * m.dx + xy * m.dy);
    let dy = -(yx * m.dx + yy * m.dy);
    Some(Matrix { xx, yx, xy, yy, dx, dy })
}

/// Solves the two-point conical gradient equation `|pd - t*cd|^2 = (r0 + t*rd)^2`
/// returning the largest valid `t` with non-negative radius `r0 + t*rd >= 0`.
fn solve_radial(pdx: f32, pdy: f32, cdx: f32, cdy: f32, r0: f32, rd: f32, a: f32) -> Option<f32> {
    let hb = -(pdx * cdx + pdy * cdy + r0 * rd);
    let c = pdx * pdx + pdy * pdy - r0 * r0;
    if a.abs() < 1e-6 {
        if hb.abs() < 1e-6 {
            return None;
        }
        let t = -c / (2.0 * hb);
        return (r0 + t * rd >= 0.0).then_some(t);
    }
    let disc = hb * hb - a * c;
    if disc < 0.0 {
        return None;
    }
    let sqrt_d = disc.sqrt();
    let t1 = (-hb + sqrt_d) / a;
    let t2 = (-hb - sqrt_d) / a;
    let (hi, lo) = if t1 >= t2 { (t1, t2) } else { (t2, t1) };
    if r0 + hi * rd >= 0.0 {
        Some(hi)
    } else if r0 + lo * rd >= 0.0 {
        Some(lo)
    } else {
        None
    }
}

fn sample_stops(stops: &[PremulStop], t: f32, extend: Extend) -> Rgba {
    let Some(first) = stops.first() else {
        return [0.0; 4];
    };
    let Some(last) = stops.last() else {
        return [0.0; 4];
    };
    if stops.len() == 1 || !t.is_finite() {
        return first.color;
    }
    let u = match extend {
        Extend::Repeat => t.rem_euclid(1.0),
        Extend::Reflect => {
            let m = t.rem_euclid(2.0);
            if m > 1.0 { 2.0 - m } else { m }
        }
        _ => t.clamp(0.0, 1.0),
    };
    if u <= first.offset {
        return first.color;
    }
    if u >= last.offset {
        return last.color;
    }
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if u <= b.offset {
            let span = b.offset - a.offset;
            if span <= 1e-6 {
                return a.color;
            }
            let f = ((u - a.offset) / span).clamp(0.0, 1.0);
            let inv = 1.0 - f;
            return [
                a.color[0] * inv + b.color[0] * f,
                a.color[1] * inv + b.color[1] * f,
                a.color[2] * inv + b.color[2] * f,
                a.color[3] * inv + b.color[3] * f,
            ];
        }
    }
    last.color
}

/// Composites premultiplied `src` over premultiplied `dst` per W3C Compositing
/// and Blending Level 1 / OpenType `COLRv1` `CompositeMode`.
fn composite(src: Rgba, dst: Rgba, mode: CompositeMode) -> Rgba {
    let sa = src[3];
    let da = dst[3];
    match mode {
        CompositeMode::Clear => [0.0; 4],
        CompositeMode::Src => src,
        CompositeMode::Dest => dst,
        CompositeMode::SrcOver | CompositeMode::Unknown => src_over(src, dst),
        CompositeMode::DestOver => src_over(dst, src),
        CompositeMode::SrcIn => scale_rgba(src, da),
        CompositeMode::DestIn => scale_rgba(dst, sa),
        CompositeMode::SrcOut => scale_rgba(src, 1.0 - da),
        CompositeMode::DestOut => scale_rgba(dst, 1.0 - sa),
        CompositeMode::SrcAtop => [
            src[0] * da + dst[0] * (1.0 - sa),
            src[1] * da + dst[1] * (1.0 - sa),
            src[2] * da + dst[2] * (1.0 - sa),
            da,
        ],
        CompositeMode::DestAtop => [
            dst[0] * sa + src[0] * (1.0 - da),
            dst[1] * sa + src[1] * (1.0 - da),
            dst[2] * sa + src[2] * (1.0 - da),
            sa,
        ],
        CompositeMode::Xor => [
            src[0] * (1.0 - da) + dst[0] * (1.0 - sa),
            src[1] * (1.0 - da) + dst[1] * (1.0 - sa),
            src[2] * (1.0 - da) + dst[2] * (1.0 - sa),
            sa * (1.0 - da) + da * (1.0 - sa),
        ],
        CompositeMode::Plus => {
            [(src[0] + dst[0]).min(1.0), (src[1] + dst[1]).min(1.0), (src[2] + dst[2]).min(1.0), (sa + da).min(1.0)]
        }
        // Separable & non-separable blend modes use W3C formula:
        //   co = (1 - da) * cs_pre + (1 - sa) * cb_pre + sa * da * B(cb, cs)
        //   ao = sa + da - sa * da
        blend => {
            let cs = unpremul(src);
            let cb = unpremul(dst);
            let blended = match blend {
                CompositeMode::Multiply => [cb[0] * cs[0], cb[1] * cs[1], cb[2] * cs[2]],
                CompositeMode::Screen => {
                    [cb[0] + cs[0] - cb[0] * cs[0], cb[1] + cs[1] - cb[1] * cs[1], cb[2] + cs[2] - cb[2] * cs[2]]
                }
                CompositeMode::Overlay => {
                    [hard_light(cs[0], cb[0]), hard_light(cs[1], cb[1]), hard_light(cs[2], cb[2])]
                }
                CompositeMode::Darken => [cb[0].min(cs[0]), cb[1].min(cs[1]), cb[2].min(cs[2])],
                CompositeMode::Lighten => [cb[0].max(cs[0]), cb[1].max(cs[1]), cb[2].max(cs[2])],
                CompositeMode::ColorDodge => {
                    [color_dodge(cb[0], cs[0]), color_dodge(cb[1], cs[1]), color_dodge(cb[2], cs[2])]
                }
                CompositeMode::ColorBurn => {
                    [color_burn(cb[0], cs[0]), color_burn(cb[1], cs[1]), color_burn(cb[2], cs[2])]
                }
                CompositeMode::HardLight => {
                    [hard_light(cb[0], cs[0]), hard_light(cb[1], cs[1]), hard_light(cb[2], cs[2])]
                }
                CompositeMode::SoftLight => {
                    [soft_light(cb[0], cs[0]), soft_light(cb[1], cs[1]), soft_light(cb[2], cs[2])]
                }
                CompositeMode::Difference => [(cb[0] - cs[0]).abs(), (cb[1] - cs[1]).abs(), (cb[2] - cs[2]).abs()],
                CompositeMode::Exclusion => [
                    cb[0] + cs[0] - 2.0 * cb[0] * cs[0],
                    cb[1] + cs[1] - 2.0 * cb[1] * cs[1],
                    cb[2] + cs[2] - 2.0 * cb[2] * cs[2],
                ],
                CompositeMode::HslHue => set_lum(set_sat(cs, sat(cb)), lum(cb)),
                CompositeMode::HslSaturation => set_lum(set_sat(cb, sat(cs)), lum(cb)),
                CompositeMode::HslColor => set_lum(cs, lum(cb)),
                CompositeMode::HslLuminosity => set_lum(cb, lum(cs)),
                _ => cs,
            };
            let ao = sa + da - sa * da;
            let both = sa * da;
            let inv_da = 1.0 - da;
            let inv_sa = 1.0 - sa;
            [
                (inv_da * src[0] + inv_sa * dst[0] + both * blended[0]).clamp(0.0, ao),
                (inv_da * src[1] + inv_sa * dst[1] + both * blended[1]).clamp(0.0, ao),
                (inv_da * src[2] + inv_sa * dst[2] + both * blended[2]).clamp(0.0, ao),
                ao.clamp(0.0, 1.0),
            ]
        }
    }
}

fn unpremul(c: Rgba) -> [f32; 3] {
    if c[3] <= 1e-6 {
        [0.0; 3]
    } else {
        [(c[0] / c[3]).clamp(0.0, 1.0), (c[1] / c[3]).clamp(0.0, 1.0), (c[2] / c[3]).clamp(0.0, 1.0)]
    }
}

fn hard_light(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        cb * (2.0 * cs)
    } else {
        let s = 2.0 * cs - 1.0;
        cb + s - cb * s
    }
}

fn color_dodge(cb: f32, cs: f32) -> f32 {
    if cb <= 0.0 {
        0.0
    } else if cs >= 1.0 {
        1.0
    } else {
        (cb / (1.0 - cs)).min(1.0)
    }
}

fn color_burn(cb: f32, cs: f32) -> f32 {
    if cb >= 1.0 {
        1.0
    } else if cs <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - cb) / cs).min(1.0)
    }
}

fn soft_light(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
    } else {
        let d = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { cb.sqrt() };
        cb + (2.0 * cs - 1.0) * (d - cb)
    }
}

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn clip_color(mut c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 && (l - n).abs() > 1e-6 {
        let f = l / (l - n);
        for v in &mut c {
            *v = l + (*v - l) * f;
        }
    }
    if x > 1.0 && (x - l).abs() > 1e-6 {
        let f = (1.0 - l) / (x - l);
        for v in &mut c {
            *v = l + (*v - l) * f;
        }
    }
    c
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mut order = [0usize, 1, 2];
    order.sort_by(|&a, &b| c[a].total_cmp(&c[b]));
    let [min_i, mid_i, max_i] = order;
    let mut out = [0.0f32; 3];
    let span = c[max_i] - c[min_i];
    if span > 1e-6 {
        out[mid_i] = ((c[mid_i] - c[min_i]) * s) / span;
        out[max_i] = s;
    }
    out
}
