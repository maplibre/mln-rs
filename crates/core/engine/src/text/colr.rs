//! Software rasterizer for OpenType color glyphs:
//! - `COLRv0` and `COLRv1` (with `CPAL` palettes, overrides, and `0xFFFF`
//!   foreground tinting) via `skrifa`'s paint graph traversal and
//!   `ab_glyph_rasterizer`, rasterized at the requested demand-scaled ppem
//!   bucket (`24, 48, 96, 192 px/em`) in premultiplied linear-light RGB;
//! - `sbix` and `CBDT`/`CBLC` embedded color bitmap strikes, decoded natively
//!   and downsampled only when significantly larger than the target ppem.

use std::cell::Cell;

use ab_glyph_rasterizer::{Point, Rasterizer, point};
use mln_style::bitmap::PremultipliedImage;
use mln_style::size::Size;
use skrifa::font::glyph::bitmap::{BitmapGlyph, BitmapSource, Pixels};
use skrifa::font::glyph::color::{Brush, ColorGlyph, ColorStop, CompositeMode, Extend, PaintSink};
use skrifa::font::glyph::outline::{DrawOptions, OutlineGlyphs, TransformSink};
use skrifa::raw::types::{BoundingBox, Matrix};
use skrifa::{DrawMemory, GlyphId};

use crate::text::face::{Face, SDF_FONT_SIZE};
use crate::text::glyph::{Glyph, GlyphBitmap, GlyphID, GlyphMetrics, GlyphPaint};
use crate::text::rasterize::{Outline, Segment, flatten_cubic, flatten_quad};

/// OpenType `CPAL` sentinel index meaning the application foreground color.
const FOREGROUND_PALETTE_INDEX: u16 = 0xFFFF;

/// Maximum pixel dimension of a single color glyph bitmap on each axis.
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

// A strip of equal-sized planes shares one atlas bin and one symbol quad.
// An uninterrupted run of fixed paint flattens on the CPU. Each foreground
// fill stays separate because overlapping translucent fills compound.
const FIXED: u32 = GlyphPaint::FIXED.planes();
const MASK: u32 = 2;
const GRADIENT: u32 = 3;

fn ink(brush: &Brush<'_>) -> u32 {
    match brush {
        Brush::Solid { palette_index, .. } => {
            if *palette_index == FOREGROUND_PALETTE_INDEX {
                MASK
            } else {
                FIXED
            }
        }
        Brush::LinearGradient { color_stops, .. }
        | Brush::RadialGradient { color_stops, .. }
        | Brush::SweepGradient { color_stops, .. } => color_stops
            .iter()
            .fold(0, |bits, stop| bits | if stop.palette_index == FOREGROUND_PALETTE_INDEX { MASK } else { FIXED })
            .max(FIXED),
    }
}

#[derive(Default)]
struct PaintPlan {
    planes: u32,
    count: u32,
    last_fixed: bool,
    clip_depth: usize,
    group_depth: usize,
    needs_isolation: bool,
    grouped_foreground: bool,
}

impl PaintPlan {
    fn push(&mut self, kind: u32) {
        // Two nonnegative shorts carry the plane types in a text vertex.
        if self.count < 15 {
            self.planes |= kind << (self.count * 2);
        }
        self.count = self.count.saturating_add(1);
    }

    fn for_glyph(glyph: &ColorGlyph<'_>) -> Option<Self> {
        let mut plan = Self::default();
        glyph.paint(&mut plan).ok()?;
        // A clipped group applies its outer clip once to the composite.
        // A stack of individual source-over planes cannot represent that
        // or an arbitrary blend mode that uses the foreground.
        if plan.count > 15 || (plan.needs_isolation && plan.grouped_foreground) || plan.planes <= FIXED {
            return Some(Self { planes: FIXED, count: 1, ..Self::default() });
        }
        Some(plan)
    }
}

impl PaintSink for PaintPlan {
    fn push_transform(&mut self, _transform: Matrix<f32>) {}
    fn pop_transform(&mut self) {}
    fn push_clip_glyph(&mut self, _glyph: GlyphId) {
        self.clip_depth += 1;
    }
    fn push_clip_box(&mut self, _clip_box: BoundingBox<f32>) {
        self.clip_depth += 1;
    }
    fn pop_clip(&mut self) {
        self.clip_depth = self.clip_depth.saturating_sub(1);
    }
    fn push_layer(&mut self, mode: CompositeMode) {
        self.group_depth += 1;
        self.needs_isolation |= self.clip_depth != 0 || mode != CompositeMode::SrcOver;
    }
    fn pop_layer_with_mode(&mut self, _mode: CompositeMode) {
        self.group_depth = self.group_depth.saturating_sub(1);
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let kind = ink(&brush);
        self.grouped_foreground |= kind != FIXED && self.group_depth != 0;
        if kind != FIXED || !self.last_fixed {
            self.push(kind);
            if kind == GRADIENT {
                self.push(MASK);
            }
        }
        self.last_fixed = kind == FIXED;
    }
}

/// Returns whether this target can decode the pixel format of a bitmap strike.
pub(crate) fn supports_bitmap_pixels(pixels: Pixels<'_>) -> bool {
    matches!(pixels, Pixels::Bgra(_) | Pixels::Png(_))
}

/// Selects the best supported color bitmap strike (`BGRA` or `PNG`) for
/// `glyph` in `font` at `ppem` (`None` picks the largest strike), filtering
/// out monochrome/grayscale mask strikes before ranking by size.
pub(crate) fn select_color_bitmap<'a>(
    font: &'a skrifa::Font,
    glyph: GlyphId,
    ppem: Option<f32>,
) -> Option<BitmapGlyph<'a>> {
    let strikes = font.bitmap_strikes();
    if !matches!(strikes.source(), Some(BitmapSource::Sbix | BitmapSource::Cbdt)) {
        return None;
    }
    let requested = ppem.filter(|p| *p > 0.0).unwrap_or(f32::INFINITY);
    let mut best: Option<BitmapGlyph<'a>> = None;
    for strike in strikes.iter() {
        let candidate = f32::from(strike.ppem());
        let is_better = best.as_ref().is_none_or(|b| {
            let best_ppem = f32::from(b.ppem());
            (requested <= candidate && candidate < best_ppem) || (requested > best_ppem && candidate > best_ppem)
        });
        if is_better
            && let Some(bitmap) = strike.get(glyph)
            && supports_bitmap_pixels(bitmap.pixels())
        {
            best = Some(bitmap);
        }
    }
    best
}

/// Rasterizes `glyph` as a `COLRv0`/`COLRv1` premultiplied RGBA glyph at
/// `scale * 24 px/em`, reading colors from `face`'s resolved `CPAL` palette.
///
/// Returns `None` if the font has no `COLR`/`CPAL` definition for `glyph` or
/// if painting fails (for example, on a malformed paint cycle), so the caller
/// can fall back to bitmap strikes or monochrome outlines.
pub(crate) fn rasterize_color_glyph(face: &Face, glyph: GlyphID, scale: u8) -> Option<Glyph> {
    let font = face.font()?;
    let palette = face.resolved_palette();
    if palette.is_empty() {
        return None;
    }
    let id = GlyphId::new(u32::from(glyph.code));
    let color_glyph = font.color_glyphs().get(id)?;
    let upem = font.units_per_em();
    if upem == 0 {
        return None;
    }

    let advance_1x = face.scaler().map_or(0.0, |scaler| scaler.linear_glyph_metrics().h_advance(id));
    let advance = advance_1x.round().max(0.0) as u32;

    let plan = PaintPlan::for_glyph(&color_glyph)?;
    let extents = color_glyph.extents().ok()?;
    let mut texture_scale = f64::from(scale.max(1));
    let mut scale_f64 = f64::from(SDF_FONT_SIZE) * texture_scale / f64::from(upem);

    let bounds = |s: f64| {
        let x_min = f64::from(extents.x_bearing) * s;
        let x_max = f64::from(extents.x_bearing + extents.width) * s;
        let y_max = f64::from(extents.y_bearing) * s;
        let y_min = f64::from(extents.y_bearing - extents.height) * s;
        (x_min, y_min, x_max, y_max)
    };
    let (mut x_min, mut y_min, mut x_max, mut y_max) = bounds(scale_f64);
    if ![x_min, x_max, y_min, y_max].iter().all(|v| v.is_finite()) {
        return None;
    }

    let (mut left_px, mut bottom_px, mut right_px, mut top_px) =
        (x_min.floor(), y_min.floor(), x_max.ceil(), y_max.ceil());
    let (mut width_f, mut height_f) = (right_px - left_px, top_px - bottom_px);

    if width_f <= 0.0 || height_f <= 0.0 {
        return Some(Glyph {
            id: glyph,
            bitmap: GlyphBitmap::default(),
            metrics: GlyphMetrics { advance, ..Default::default() },
        });
    }

    // Clamp oversized glyphs smoothly to MAX_DIMENSION by reducing texture_scale
    // rather than dropping the glyph when a wide shield is requested at 4x/8x.
    let max_dim = f64::from(MAX_DIMENSION);
    // Fit the strip, including its guards, on a 2048-texel atlas page.
    let max_height = f64::from(MAX_DIMENSION.min(2046 / plan.count - 2));
    if width_f > max_dim || height_f > max_height {
        let shrink = ((max_dim - 2.0) / width_f).min((max_height - 2.0) / height_f);
        texture_scale *= shrink;
        scale_f64 = f64::from(SDF_FONT_SIZE) * texture_scale / f64::from(upem);
        (x_min, y_min, x_max, y_max) = bounds(scale_f64);
        (left_px, bottom_px, right_px, top_px) = (x_min.floor(), y_min.floor(), x_max.ceil(), y_max.ceil());
        (width_f, height_f) = (right_px - left_px, top_px - bottom_px);
    }

    if width_f <= 0.0
        || height_f <= 0.0
        || width_f > max_dim
        || height_f > max_height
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
            palette,
            &plan,
            scale_f64 as f32,
            left_px as f32,
            top_px as f32,
            width,
            height,
            &mut scratch,
        );
        cell.set(scratch);
        result
    })?;

    let scale_1x = texture_scale as f32;
    let metrics = GlyphMetrics {
        width: (width as f32 / scale_1x).ceil() as u32,
        height: (height as f32 / scale_1x).ceil() as u32,
        left: left_px as f32 / scale_1x,
        top: top_px as f32 / scale_1x - (SDF_FONT_SIZE as f32 + f32::from(Glyph::BORDER_SIZE)),
        advance,
        texture_scale: [scale_1x, scale_1x],
        paint: GlyphPaint::from_planes(plan.planes),
    };

    Some(Glyph { id: glyph, bitmap: GlyphBitmap::Color(painted), metrics })
}

/// Decodes an embedded `sbix` or `CBDT`/`CBLC` color bitmap strike closest to
/// `scale * 24 px/em`, preserving native resolution unless downsampling is
/// needed to avoid severe minification aliasing or exceeding `MAX_DIMENSION`.
pub(crate) fn rasterize_bitmap_glyph(face: &Face, glyph: GlyphID, scale: u8) -> Option<Glyph> {
    let font = face.font()?;
    let upem = font.units_per_em();
    if upem == 0 {
        return None;
    }
    let id = GlyphId::new(u32::from(glyph.code));
    let target_ppem = (SDF_FONT_SIZE as f32) * f32::from(scale.max(1));
    let bitmap = select_color_bitmap(font, id, Some(target_ppem))?;
    let ppem_x = f32::from(bitmap.ppem_x());
    let ppem_y = f32::from(bitmap.ppem_y());
    if ppem_x <= 0.0 || ppem_y <= 0.0 {
        return None;
    }

    let mut img = match bitmap.pixels() {
        Pixels::Bgra(bgra) => {
            let (w, h) = (bgra.width(), bgra.height());
            if w == 0 || h == 0 {
                return None;
            }
            let mut rgba = Vec::with_capacity((w as usize).saturating_mul(h as usize).saturating_mul(4));
            for chunk in bgra.data().as_chunks::<4>().0 {
                let [b, g, r, a] = *chunk;
                // Keep premultiplied invariant r, g, b <= a.
                rgba.extend_from_slice(&[r.min(a), g.min(a), b.min(a), a]);
            }
            PremultipliedImage::from_vec(Size::new(w, h), rgba)
        }
        Pixels::Png(bytes) => crate::image::decode_png(bytes).ok()?,
        Pixels::Mask(_) => return None,
    };

    let (src_w, src_h) = (img.size.width, img.size.height);
    if src_w == 0 || src_h == 0 {
        return None;
    }

    // Downsample only when the strike exceeds MAX_DIMENSION or either strike
    // axis is more than 2x larger than the target ppem (e.g. a 160ppem Apple
    // emoji strike drawn for a 24px label). Scale each axis against its own
    // ppem so anisotropic CBDT strikes keep their logical proportions.
    let mut effective_ppem_x = ppem_x;
    let mut effective_ppem_y = ppem_y;
    let oversize = src_w > MAX_DIMENSION || src_h > MAX_DIMENSION;
    if oversize || ppem_x.max(ppem_y) > target_ppem * 2.0 {
        let mut factor_x = if ppem_x > target_ppem * 2.0 { target_ppem / ppem_x } else { 1.0 };
        let mut factor_y = if ppem_y > target_ppem * 2.0 { target_ppem / ppem_y } else { 1.0 };
        let max_dim = MAX_DIMENSION as f32;
        if src_w as f32 * factor_x > max_dim {
            factor_x = max_dim / src_w as f32;
        }
        if src_h as f32 * factor_y > max_dim {
            factor_y = max_dim / src_h as f32;
        }
        let dst_w = ((src_w as f32 * factor_x).round() as u32).clamp(1, MAX_DIMENSION);
        let dst_h = ((src_h as f32 * factor_y).round() as u32).clamp(1, MAX_DIMENSION);
        if dst_w < src_w || dst_h < src_h {
            img = downsample_premul_rgba(&img, dst_w, dst_h);
            effective_ppem_x = ppem_x * (dst_w as f32 / src_w as f32);
            effective_ppem_y = ppem_y * (dst_h as f32 / src_h as f32);
        }
    }

    let advance_1x = if let Some(adv_px) = bitmap.h_advance() {
        adv_px as f32 * (SDF_FONT_SIZE as f32) / ppem_x
    } else {
        face.scaler().map_or(0.0, |scaler| scaler.linear_glyph_metrics().h_advance(id))
    };
    let advance = advance_1x.round().max(0.0) as u32;

    let extents = bitmap.extents();
    let fu_to_1x = (SDF_FONT_SIZE as f32) / f32::from(upem);
    let left_1x = (bitmap.x_bearing() as f32 + extents.x_bearing) * fu_to_1x;
    let top_1x = (bitmap.y_bearing() as f32 + extents.y_bearing) * fu_to_1x;
    let texture_scale_x = effective_ppem_x / (SDF_FONT_SIZE as f32);
    let texture_scale_y = effective_ppem_y / (SDF_FONT_SIZE as f32);
    if !texture_scale_x.is_finite() || texture_scale_x <= 0.0 || !texture_scale_y.is_finite() || texture_scale_y <= 0.0
    {
        return None;
    }

    let metrics = GlyphMetrics {
        width: (img.size.width as f32 / texture_scale_x).ceil() as u32,
        height: (img.size.height as f32 / texture_scale_y).ceil() as u32,
        left: left_1x,
        top: top_1x - (SDF_FONT_SIZE as f32 + f32::from(Glyph::BORDER_SIZE)),
        advance,
        texture_scale: [texture_scale_x, texture_scale_y],
        paint: GlyphPaint::FIXED,
    };

    Some(Glyph { id: glyph, bitmap: GlyphBitmap::Color(img), metrics })
}

/// Box/area-filter downsampling of a premultiplied sRGBA image in linear light.
fn downsample_premul_rgba(src: &PremultipliedImage, dst_w: u32, dst_h: u32) -> PremultipliedImage {
    let (sw, sh) = (src.size.width as usize, src.size.height as usize);
    let (dw, dh) = (dst_w as usize, dst_h as usize);
    let src_px = src.data.as_chunks::<4>().0;
    let mut out = vec![0u8; dw * dh * 4];
    let dst_px = out.as_chunks_mut::<4>().0;
    let scale_x = sw as f32 / dw as f32;
    let scale_y = sh as f32 / dh as f32;

    for dy in 0..dh {
        let sy0 = dy as f32 * scale_y;
        let sy1 = (dy + 1) as f32 * scale_y;
        let iy0 = (sy0.floor() as usize).min(sh.saturating_sub(1));
        let iy1 = (sy1.ceil() as usize).min(sh);
        for dx in 0..dw {
            let sx0 = dx as f32 * scale_x;
            let sx1 = (dx + 1) as f32 * scale_x;
            let ix0 = (sx0.floor() as usize).min(sw.saturating_sub(1));
            let ix1 = (sx1.ceil() as usize).min(sw);
            let mut acc = [0.0f32; 4];
            let mut w_sum = 0.0f32;
            for iy in iy0..iy1 {
                let wy = (sy1.min((iy + 1) as f32) - sy0.max(iy as f32)).max(0.0);
                let row = iy * sw;
                for ix in ix0..ix1 {
                    let wx = (sx1.min((ix + 1) as f32) - sx0.max(ix as f32)).max(0.0);
                    let w = wx * wy;
                    w_sum += w;
                    if let Some(&[r, g, b, a]) = src_px.get(row + ix)
                        && a > 0
                    {
                        let af = f32::from(a) / 255.0;
                        let r_lin = srgb_to_linear((f32::from(r) / 255.0 / af).clamp(0.0, 1.0)) * af;
                        let g_lin = srgb_to_linear((f32::from(g) / 255.0 / af).clamp(0.0, 1.0)) * af;
                        let b_lin = srgb_to_linear((f32::from(b) / 255.0 / af).clamp(0.0, 1.0)) * af;
                        acc[0] += r_lin * w;
                        acc[1] += g_lin * w;
                        acc[2] += b_lin * w;
                        acc[3] += af * w;
                    }
                }
            }
            if w_sum > 0.0
                && let Some(dst) = dst_px.get_mut(dy * dw + dx)
            {
                let inv = 1.0 / w_sum;
                let pix = [acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv];
                let a_f = pix[3].clamp(0.0, 1.0);
                let a = to_u8(a_f);
                if a > 0 {
                    let lin = unpremul(pix);
                    dst[0] = to_u8(linear_to_srgb(lin[0]) * a_f).min(a);
                    dst[1] = to_u8(linear_to_srgb(lin[1]) * a_f).min(a);
                    dst[2] = to_u8(linear_to_srgb(lin[2]) * a_f).min(a);
                    dst[3] = a;
                }
            }
        }
    }
    PremultipliedImage::from_vec(Size::new(dst_w, dst_h), out)
}

#[expect(clippy::too_many_arguments, reason = "internal helper passing raster dimensions and scratch buffers")]
fn paint_to_rgba(
    color_glyph: &ColorGlyph<'_>,
    outlines: OutlineGlyphs<'_>,
    palette: &[[u8; 4]],
    plan: &PaintPlan,
    scale: f32,
    left_px: f32,
    top_px: f32,
    width: usize,
    height: usize,
    scratch: &mut ColrScratch,
) -> Option<PremultipliedImage> {
    let mut painter = SoftwarePainter::new(outlines, palette, plan, scale, left_px, top_px, width, height, scratch);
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
    palette: &'a [[u8; 4]],
    dynamic: bool,
    flatten_groups: bool,
    plane: u32,
    output: Vec<u8>,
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
        palette: &'a [[u8; 4]],
        plan: &PaintPlan,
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
            dynamic: plan.planes != FIXED,
            flatten_groups: plan.planes != FIXED && !plan.needs_isolation,
            plane: 0,
            output: Vec::with_capacity(width * ((height + 2) * plan.count as usize - 2) * 4),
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

    /// Resolves a CPAL color entry (or `0xFFFF` foreground color) into
    /// premultiplied linear-light RGBA, as required by OpenType CPAL/COLR for
    /// gradient interpolation and blending.
    fn resolve_color(&self, palette_index: u16, alpha_multiplier: f32) -> Rgba {
        let a_mul = alpha_multiplier.clamp(0.0, 1.0);
        if self.plane == MASK {
            return if palette_index == FOREGROUND_PALETTE_INDEX { [a_mul; 4] } else { [0.0; 4] };
        }
        let [red, green, blue, alpha] = if palette_index == FOREGROUND_PALETTE_INDEX {
            if self.dynamic {
                return [0.0; 4];
            }
            [0, 0, 0, 255]
        } else if let Some(&rgba) = self.palette.get(usize::from(palette_index)) {
            rgba
        } else {
            return [0.0; 4];
        };
        let r = srgb_to_linear(f32::from(red) / 255.0);
        let g = srgb_to_linear(f32::from(green) / 255.0);
        let b = srgb_to_linear(f32::from(blue) / 255.0);
        let a = (f32::from(alpha) / 255.0) * a_mul;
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

    fn paint_brush(&mut self, brush: &Brush<'_>) {
        match *brush {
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

    fn flush(&mut self) {
        // The atlas adds the outermost padding. Two transparent rows
        // between planes keep linear filtering inside each padded quad.
        if !self.output.is_empty() {
            self.output.resize(self.output.len() + 8 * self.width, 0);
        }
        let start = self.output.len();
        self.output.resize(start + self.width * self.height * 4, 0);
        if let Some(bottom) = self.layers.first_mut() {
            for (dst, src) in self.output[start..].as_chunks_mut::<4>().0.iter_mut().zip(bottom) {
                let src = std::mem::take(src);
                if self.plane == MASK {
                    *dst = [to_u8(src[3]); 4];
                    continue;
                }
                let a_f = src[3].clamp(0.0, 1.0);
                // Round the fixed part of a mixed gradient down at ties.
                // Its foreground mask rounds up, so two halves sum to 255.
                let a = if self.plane == GRADIENT { 255 - to_u8(1.0 - a_f) } else { to_u8(a_f) };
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
    }

    fn finish(mut self) -> PremultipliedImage {
        self.flush();
        let rows = self.output.len() / (4 * self.width);
        PremultipliedImage::from_vec(Size::new(self.width as u32, rows as u32), self.output)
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
        if self.dynamic {
            let kind = ink(&brush);
            if self.plane != 0 && (kind != FIXED || self.plane != FIXED) {
                self.flush();
            }
            self.plane = kind;
            if kind == GRADIENT {
                // Gradient stops interpolate in premultiplied linear RGB.
                // Split the same brush into a fixed part and a foreground
                // weight, reusing the outline's clip mask for both.
                self.paint_brush(&brush);
                self.flush();
                self.plane = MASK;
            }
        }
        self.paint_brush(&brush);
    }

    fn push_layer(&mut self, _composite_mode: CompositeMode) {
        // Source-over is associative when there is no group clip.
        if self.flatten_groups {
            return;
        }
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
