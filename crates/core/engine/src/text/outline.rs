//! Quadratic paths for the symbol shader. Coordinates are in the same
//! 24 px/em space as layout. Each atlas texel carries one little-endian
//! word, addressed relative to the glyph so pages can grow or repack.

use std::cell::Cell;

use glam::Vec2;
use half::f16;
use mln_style::size::Size;
use skrifa::{DrawMemory, GlyphId, PathSink};

use super::face::{Face, SDF_FONT_SIZE};
use super::glyph::{Glyph, GlyphBitmap, GlyphID, GlyphMetrics, GlyphPaint};

// A 16-bit offset addresses the whole program, including its clip paths.
// Reserve the atlas border even on devices limited to 2048 texels.
const STRIDE: usize = 32;
const LIMIT: usize = STRIDE * 2044;
const MAX_CURVES: usize = LIMIT / 3;

#[derive(Default)]
pub(super) struct Path {
    curves: Vec<[Vec2; 3]>,
    start: Option<Vec2>,
    at: Vec2,
    invalid: bool,
}

impl Path {
    fn push(&mut self, control: Vec2, end: Vec2) {
        if self.curves.len() >= MAX_CURVES || !control.is_finite() || !end.is_finite() || !self.at.is_finite() {
            self.invalid = true;
            return;
        }
        if self.at != end || control != end {
            self.curves.push([self.at, control, end]);
        }
        self.at = end;
    }

    // Degree reduction through the midpoint. Bisect until the cubic
    // coefficient is small in layout space, including under transforms.
    fn cubic(&mut self, b: Vec2, c: Vec2, d: Vec2, depth: u8) {
        if self.invalid {
            return;
        }
        let a = self.at;
        let error = (d - a + 3.0 * (b - c)).abs().max_element();
        if error <= 0.05 || depth == 10 {
            self.push(0.75 * (b + c) - 0.25 * (a + d), d);
        } else {
            let ab = (a + b) * 0.5;
            let bc = (b + c) * 0.5;
            let cd = (c + d) * 0.5;
            let abc = (ab + bc) * 0.5;
            let bcd = (bc + cd) * 0.5;
            self.cubic(ab, abc, (abc + bcd) * 0.5, depth + 1);
            self.cubic(bcd, cd, d, depth + 1);
        }
    }

    fn bounds(&self) -> Option<(Vec2, Vec2)> {
        let mut lo = Vec2::splat(f32::INFINITY);
        let mut hi = -lo;
        for &p in self.curves.iter().flatten() {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let lo = lo.floor();
        let hi = hi.ceil();
        (!self.invalid
            && lo.cmpge(Vec2::splat(-32768.0)).all()
            && hi.cmple(Vec2::splat(32767.0)).all()
            && (hi - lo).max_element() <= Glyph::MAX_DIMENSION as f32
            && hi.cmpgt(lo).all())
        .then_some((lo, hi))
    }

    /// Packed count and band scales, three half-float pairs per curve,
    /// then (for paths with more than four curves) a spatial
    /// index for each group of 32 curves. A bit in a prefix mask means
    /// the control box starts at or before that band. Suffix masks
    /// select boxes ending at or beyond it. Their intersections select
    /// ray candidates and curves within reach of an arbitrary halo.
    pub(super) fn encode(&mut self, words: &mut Vec<u32>) -> Option<()> {
        self.close();
        let count = self.curves.len();
        let groups = if count <= 4 { 0 } else { count.div_ceil(32) };
        if self.invalid || words.len() + 1 + 3 * count + MASK_WORDS * groups > LIMIT {
            return None;
        }
        let header = words.len();
        words.push(count as u32);
        let mut extent = Vec2::ONE;
        for p in self.curves.iter_mut().flatten() {
            let [x, y] = p.to_array().map(f16::from_f32);
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            *p = Vec2::new(x.to_f32(), y.to_f32());
            extent = extent.max(*p);
            words.push(u32::from(x.to_bits()) | (u32::from(y.to_bits()) << 16));
        }
        // Fit all bands to this path. Store the same fixed-point factors
        // the shader uses so both agree on boundaries, even at high zoom.
        let scale = (Vec2::splat(BANDS as f32 * 32.0) / extent).clamp(Vec2::ONE, Vec2::splat(255.0)).floor();
        words[header] |= (scale.x as u32) << 16 | (scale.y as u32) << 24;
        for curves in self.curves.chunks(32).take(groups) {
            words.extend(curve_masks(curves, scale / 32.0));
        }
        Some(())
    }
}

const BANDS: usize = 12;
const MASK_WORDS: usize = 4 * BANDS + 2;

// The outer bands extend to infinity for transformed contours.
// Overlap boundaries slightly to cover shader rounding.
fn curve_masks(curves: &[[Vec2; 3]], scale: Vec2) -> [u32; MASK_WORDS] {
    let band = |x: f32| (x as usize).min(BANDS - 1);
    let mut masks = [0; MASK_WORDS];
    for (i, &[a, b, c]) in curves.iter().enumerate() {
        let lo = a.min(b).min(c) * scale;
        let hi = a.max(b).max(c) * scale;
        for axis in 0..2 {
            // A segment parallel to a ray cannot cross it, but can
            // contribute to a halo, even if its control box is flat.
            if lo[axis] < hi[axis] {
                masks[4 * BANDS + axis] |= 1 << i;
            }
            masks[2 * BANDS * axis + band(lo[axis] - 0.025)] |= 1 << i;
            masks[2 * BANDS * axis + BANDS + band(hi[axis] + 0.025)] |= 1 << i;
        }
    }
    for axis in masks.as_chunks_mut::<{ 2 * BANDS }>().0 {
        for i in 1..BANDS {
            axis[i] |= axis[i - 1];
            axis[2 * BANDS - 1 - i] |= axis[2 * BANDS - i];
        }
    }
    masks
}

impl PathSink for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.at = Vec2::new(x, y);
        self.start = Some(self.at);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let end = Vec2::new(x, y);
        self.push(end, end);
    }
    fn quad_to(&mut self, x: f32, y: f32, u: f32, v: f32) {
        self.push(Vec2::new(x, y), Vec2::new(u, v));
    }
    fn curve_to(&mut self, x: f32, y: f32, u: f32, v: f32, s: f32, t: f32) {
        self.cubic(Vec2::new(x, y), Vec2::new(u, v), Vec2::new(s, t), 0);
    }
    fn close(&mut self) {
        if let Some(end) = self.start.take() {
            self.push(end, end);
        }
    }
}

pub(super) fn pack(words: &mut Vec<u32>) -> Option<GlyphBitmap> {
    if words.is_empty() || words.len() > LIMIT {
        return None;
    }
    let height = words.len().div_ceil(STRIDE);
    words.resize(height * STRIDE, 0);
    #[cfg(target_endian = "little")]
    let data = bytemuck::cast_slice(words).to_vec();
    #[cfg(target_endian = "big")]
    let data = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    Some(GlyphBitmap::Vector { size: Size::new(STRIDE as u32, height as u32), data })
}

fn draw(face: &Face, code: u16, path: &mut Path) -> Option<f32> {
    let id = GlyphId::new(u32::from(code));
    let scaler = face.scaler()?;
    #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
    if let Some(outlines) = face.core_text_outlines() {
        return outlines.draw(code, path).then(|| scaler.linear_glyph_metrics().h_advance(id));
    }
    scaler.outline(id)?.draw(DrawMemory::Scratch, path).ok()?;
    Some(scaler.linear_glyph_metrics().h_advance(id))
}

pub(super) fn glyph(face: &Face, id: GlyphID, scale: u8) -> Glyph {
    if let Some(glyph) = super::colr::compile(face, id).or_else(|| super::colr::rasterize_bitmap_glyph(face, id, scale))
    {
        return glyph;
    }
    // A map may need thousands of different glyphs from a single face.
    // Reuse the curve and program buffers across those glyphs.
    thread_local! {
        static SCRATCH: Cell<(Path, Vec<u32>)> = Cell::default();
    }
    SCRATCH.with(|cell| {
        let (mut path, mut words) = cell.take();
        path.curves.clear();
        path.start = None;
        path.at = Vec2::ZERO;
        path.invalid = false;
        words.clear();
        let result = compile(face, id, &mut path, &mut words);
        cell.set((path, words));
        result
    })
}

fn compile(face: &Face, id: GlyphID, path: &mut Path, words: &mut Vec<u32>) -> Glyph {
    let mut result = Glyph { id, ..Default::default() };
    let Some(advance) = draw(face, id.code, path) else { return result };
    result.metrics.advance = advance.round() as u32;
    path.close();
    let Some((lo, hi)) = path.bounds() else { return result };
    for p in path.curves.iter_mut().flatten() {
        *p = Vec2::new(p.x - lo.x, hi.y - p.y);
    }
    let Some(bitmap) = path.encode(words).and_then(|()| pack(words)) else { return result };
    result.bitmap = bitmap;
    result.metrics = GlyphMetrics {
        width: (hi.x - lo.x) as u32,
        height: (hi.y - lo.y) as u32,
        left: lo.x,
        top: hi.y - SDF_FONT_SIZE as f32 - f32::from(Glyph::BORDER_SIZE),
        advance: result.metrics.advance,
        paint: GlyphPaint::OUTLINE,
        ..Default::default()
    };
    result
}

/// Absolute area of a non-overlapping outline in thousandths of a square
/// layout unit. Integrate x dy - y dx along each quadratic.
#[cfg(test)]
pub(super) fn area(glyph: &Glyph) -> u64 {
    assert_eq!(glyph.metrics.paint, GlyphPaint::OUTLINE);
    let words = glyph.bitmap.data().as_chunks::<4>().0;
    let header = u32::from_le_bytes(words[0]);
    let mut sum = 0.0;
    for curve in words[1..].as_chunks::<3>().0.iter().take((header & 65535) as usize) {
        let [a, b, c] = curve
            .map(|[x, y, z, w]| Vec2::new(f16::from_le_bytes([x, y]).to_f32(), f16::from_le_bytes([z, w]).to_f32()));
        sum += 2.0 * (a.perp_dot(b) + b.perp_dot(c)) + a.perp_dot(c);
    }
    (sum.abs() * (1000.0 / 6.0)).round() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halo_candidates_include_flat_edges_that_cannot_cross_a_ray() {
        let mut curves = [[Vec2::splat(20.0); 3]; 32];
        curves[0] = [Vec2::new(-5.0, 4.0), Vec2::new(2.0, 4.0), Vec2::new(9.0, 4.0)];
        curves[31] = [Vec2::new(6.0, 0.0), Vec2::new(6.0, 3.0), Vec2::new(6.0, 30.0)];
        let masks = curve_masks(&curves, Vec2::ONE);
        // The box spans bands 5 to 7 horizontally and 3 to 5 vertically.
        let halo = masks[7] & masks[BANDS + 5] & masks[2 * BANDS + 5] & masks[3 * BANDS + 3];
        assert_eq!(halo, 1 | (1 << 31));
        assert_eq!(halo & masks[4 * BANDS], 1);
        assert_eq!(halo & masks[4 * BANDS + 1], 1 << 31);
    }

    #[test]
    fn mask_boundaries_include_both_adjacent_bands_and_the_outer_ranges() {
        let curve = [Vec2::new(-9.0, 12.0), Vec2::new(10.0, 30.0), Vec2::new(12.0, 90.0)];
        let masks = curve_masks(&[curve], Vec2::splat(0.5));
        assert_eq!(masks[0], 1);
        assert_eq!(masks[BANDS + 6], 1);
        assert_eq!(masks[BANDS + 7], 0);
        assert_eq!(masks[2 * BANDS + 4], 0);
        assert_eq!(masks[2 * BANDS + 5], 1);
        assert_eq!(masks[4 * BANDS - 1], 1);
    }

    #[test]
    fn oversized_and_nonfinite_contours_cannot_address_another_glyph() {
        let mut path = Path::default();
        path.move_to(-0.5, -0.5);
        path.line_to(254.0, 254.0);
        assert_eq!(path.bounds(), Some((Vec2::splat(-1.0), Vec2::splat(254.0))));
        path.line_to(254.5, 10.0);
        assert!(path.bounds().is_none());
        path.line_to(f32::NAN, 0.0);
        assert!(path.encode(&mut Vec::new()).is_none());
        assert!(pack(&mut vec![0; LIMIT + 1]).is_none());
    }
}
