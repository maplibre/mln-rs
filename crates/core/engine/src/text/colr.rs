//! COLR paint programs and embedded bitmap strikes.

use half::f16;
use mln_style::bitmap::PremultipliedImage;
use mln_style::size::Size;
use skrifa::font::glyph::bitmap::{BitmapGlyph, BitmapSource, Pixels};
use skrifa::font::glyph::color::{Brush, ColorStop, CompositeMode, Extend, PaintSink};
use skrifa::font::glyph::outline::{DrawOptions, OutlineGlyphs, TransformSink};
use skrifa::raw::types::{BoundingBox, Matrix};
use skrifa::{DrawMemory, GlyphId, PathSink};

use super::outline::{self, Path};
use crate::text::face::{Face, SDF_FONT_SIZE};
use crate::text::glyph::{Glyph, GlyphBitmap, GlyphID, GlyphMetrics, GlyphPaint};

/// OpenType `CPAL` sentinel index meaning the application foreground color.
const FOREGROUND_PALETTE_INDEX: u16 = 0xFFFF;

/// Maximum pixel dimension of a single color glyph bitmap on each axis.
const MAX_DIMENSION: u32 = Glyph::MAX_COLOR_DIMENSION;

/// Premultiplied linear-light RGBA pixel in `[0.0, 1.0]`.
type Rgba = [f32; 4];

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

fn unpremul(c: Rgba) -> [f32; 3] {
    if c[3] <= 1e-6 {
        [0.0; 3]
    } else {
        [(c[0] / c[3]).clamp(0.0, 1.0), (c[1] / c[3]).clamp(0.0, 1.0), (c[2] / c[3]).clamp(0.0, 1.0)]
    }
}

/// Compiles one COLR glyph, retaining CPAL foreground references so the
/// same program works with different feature colors and opacities.
pub(super) fn compile(face: &Face, id: GlyphID) -> Option<Glyph> {
    let font = face.font()?;
    let palette = face.resolved_palette();
    if palette.is_empty() || font.units_per_em() == 0 {
        return None;
    }
    let gid = GlyphId::new(u32::from(id.code));
    let glyph = font.color_glyphs().get(gid)?;
    let e = glyph.extents().ok()?;
    let scale = SDF_FONT_SIZE as f32 / f32::from(font.units_per_em());
    let left = (e.x_bearing * scale).floor();
    let top = (e.y_bearing * scale).ceil();
    let width = ((e.x_bearing + e.width) * scale).ceil() - left;
    let height = top - ((e.y_bearing - e.height) * scale).floor();
    if ![left, top].iter().all(|v| (-32768.0..=32767.0).contains(v))
        || ![width, height].iter().all(|v| (1.0..=512.0).contains(v))
    {
        return None;
    }
    let mut painter = Painter {
        outlines: font.outline_glyphs(),
        palette,
        transforms: vec![Matrix::from_elements([scale, 0.0, 0.0, -scale, -left, top])],
        words: Vec::new(),
        depth: 0,
        invalid: false,
        fixed: false,
    };
    glyph.paint(&mut painter).ok()?;
    if painter.invalid || painter.depth != 0 {
        return None;
    }
    painter.words.push(0);
    let metrics = GlyphMetrics {
        width: width as u32,
        height: height as u32,
        left,
        top: top - SDF_FONT_SIZE as f32 - f32::from(Glyph::BORDER_SIZE),
        advance: face.scaler()?.linear_glyph_metrics().h_advance(gid).round() as u32,
        paint: if painter.fixed { GlyphPaint::PAINTED } else { GlyphPaint::FOREGROUND },
        ..Default::default()
    };
    Some(Glyph { id, metrics, bitmap: outline::pack(&mut painter.words)? })
}

// Each instruction starts with opcode, argument and the 16-bit address
// of the next instruction. Clip paths and stops follow their instruction.
struct Painter<'a> {
    outlines: OutlineGlyphs<'a>,
    palette: &'a [[u8; 4]],
    transforms: Vec<Matrix<f32>>,
    words: Vec<u32>,
    depth: usize,
    invalid: bool,
    fixed: bool,
}

impl Painter<'_> {
    fn transform(&self) -> Matrix<f32> {
        self.transforms.last().copied().unwrap_or(Matrix::IDENTITY)
    }

    fn emit(&mut self, op: u8, arg: u8, write: impl FnOnce(&mut Self)) {
        if self.invalid || self.words.len() >= 65535 {
            self.invalid = true;
            return;
        }
        let index = self.words.len();
        self.words.push(0);
        write(self);
        let next = self.words.len() as u32;
        self.words[index] = u32::from(op) | (u32::from(arg) << 8) | (next << 16);
    }

    fn push(&mut self) {
        self.depth += 1;
        self.invalid |= self.depth > 16;
    }

    fn pop(&mut self) {
        self.invalid |= self.depth == 0;
        self.depth = self.depth.saturating_sub(1);
    }

    fn glyph_path(&mut self, glyph: GlyphId) -> Path {
        let mut path = Path::default();
        let mut sink = TransformSink::new(&mut path, self.transform());
        if self
            .outlines
            .get(glyph)
            .is_none_or(|outline| outline.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut sink).is_err())
        {
            self.invalid = true;
        }
        path
    }

    fn clip(&mut self, mut path: Path) {
        self.push();
        self.emit(1, 0, |p| {
            p.invalid |= path.encode(&mut p.words).is_none();
        });
    }

    fn color(&mut self, index: u16, alpha: f32, offset: f32) {
        let foreground = index == FOREGROUND_PALETTE_INDEX;
        self.fixed |= !foreground;
        let rgba = self.palette.get(usize::from(index)).copied().unwrap_or_default();
        self.words.push(u32::from_le_bytes(rgba));
        // A negative multiplier tags currentColor, including negative zero.
        let alpha = alpha.clamp(0.0, 1.0);
        let tag = f16::from_f32(if foreground { -alpha } else { alpha });
        self.words.push(u32::from(tag.to_bits()) | (u32::from(f16::from_f32(offset).to_bits()) << 16));
    }

    fn gradient(&mut self, op: u8, extend: Extend, stops: &[ColorStop], params: [f32; 6]) {
        let Some(m) = invert_matrix(self.transform()) else { return };
        if stops.is_empty() {
            return;
        }
        if stops.len() > 32760 {
            self.invalid = true;
            return;
        }
        self.emit(op, extend as u8, |p| {
            p.words.extend([m.xx, m.xy, m.dx, m.yx, m.yy, m.dy].map(f32::to_bits));
            p.words.extend(params.map(f32::to_bits));
            for stop in stops {
                p.color(stop.palette_index, stop.alpha, stop.offset);
            }
        });
    }
}

impl PaintSink for Painter<'_> {
    fn push_transform(&mut self, transform: Matrix<f32>) {
        self.transforms.push(self.transform() * transform);
    }
    fn pop_transform(&mut self) {
        if self.transforms.len() > 1 {
            self.transforms.pop();
        }
    }
    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let path = self.glyph_path(glyph);
        self.clip(path);
    }
    fn fill_glyph(&mut self, glyph: GlyphId, brush_transform: Option<Matrix<f32>>, brush: Brush<'_>) {
        // A solid brush is independent of its transform. Emit the color
        // and path together so a simple fill needs no clip stack entry.
        if let Brush::Solid { palette_index, alpha } = brush {
            let mut path = self.glyph_path(glyph);
            self.emit(9, 0, |p| {
                p.color(palette_index, alpha, 0.0);
                p.invalid |= path.encode(&mut p.words).is_none();
            });
            return;
        }
        self.push_clip_glyph(glyph);
        if let Some(transform) = brush_transform {
            self.push_transform(transform);
            self.fill(brush);
            self.pop_transform();
        } else {
            self.fill(brush);
        }
        self.pop_clip();
    }
    fn push_clip_box(&mut self, b: BoundingBox<f32>) {
        let mut path = Path::default();
        let mut sink = TransformSink::new(&mut path, self.transform());
        sink.move_to(b.x_min, b.y_min);
        sink.line_to(b.x_max, b.y_min);
        sink.line_to(b.x_max, b.y_max);
        sink.line_to(b.x_min, b.y_max);
        self.clip(path);
    }
    fn pop_clip(&mut self) {
        self.pop();
        self.emit(2, 0, |_| {});
    }
    fn push_layer(&mut self, _mode: CompositeMode) {
        self.push();
        self.emit(3, 0, |_| {});
    }
    fn pop_layer_with_mode(&mut self, mode: CompositeMode) {
        self.pop();
        self.emit(4, mode as u8, |_| {});
    }
    fn fill(&mut self, brush: Brush<'_>) {
        match brush {
            Brush::Solid { palette_index, alpha } => self.emit(5, 0, |p| p.color(palette_index, alpha, 0.0)),
            Brush::LinearGradient { p0, p1, color_stops, extend } => {
                self.gradient(6, extend, color_stops, [p0.x, p0.y, p1.x - p0.x, p1.y - p0.y, 0.0, 0.0]);
            }
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                self.gradient(7, extend, color_stops, [c0.x, c0.y, c1.x - c0.x, c1.y - c0.y, r0, r1 - r0]);
            }
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                self.gradient(8, extend, color_stops, [c0.x, c0.y, start_angle, end_angle - start_angle, 0.0, 0.0]);
            }
        }
    }
}
