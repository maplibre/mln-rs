//! Vello coverage masks for hinted monochrome outlines and color glyph clips.

use std::cell::Cell;
use std::iter::once;

use mln_style::bitmap::AlphaImage;
use mln_style::size::Size;
use skrifa::{DrawMemory, GlyphId, PathSink};
use vello_common::fearless_simd::Level;
use vello_common::geometry::RectU16;
use vello_common::kurbo::{Affine, BezPath, ParamCurve, PathEl, Point, QuadBez, Rect};
use vello_common::peniko::Fill;
use vello_common::strip::visit_strip_fill_segments;
use vello_common::strip_generator::{StripGenerator, StripStorage};
use vello_common::tile::Tile;

use crate::text::face::{Face, SDF_FONT_SIZE};
use crate::text::glyph::{Glyph, GlyphBitmap, GlyphID, GlyphMetrics};

/// Reuse the path and the rasterizer's allocations across glyphs.
pub(super) struct Rasterizer {
    pub(super) path: BezPath,
    strips: StripGenerator,
    coverage: StripStorage,
}

impl Default for Rasterizer {
    fn default() -> Self {
        Self {
            path: BezPath::new(),
            strips: StripGenerator::new(0, 0, Level::new()),
            coverage: StripStorage::default(),
        }
    }
}

impl PathSink for Rasterizer {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to((x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to((x, y));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.path.quad_to((cx, cy), (x, y));
    }

    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        self.path.curve_to((cx, cy), (dx, dy), (x, y));
    }

    fn close(&mut self) {
        self.path.close_path();
    }
}

impl Rasterizer {
    /// Visit the covered pixels of the transformed outline.
    ///
    /// Average one 4×4 tile per pixel. This keeps Vello's quarter-pixel
    /// curve tolerance down to 1/16 px and avoids seams where contours meet.
    pub(super) fn fill(&mut self, w: usize, h: usize, transform: Affine, mut pixel: impl FnMut(usize, usize, f32)) {
        const SAMPLES: usize = Tile::WIDTH as usize * Tile::HEIGHT as usize;
        let scale = Affine::scale_non_uniform(f64::from(Tile::WIDTH), f64::from(Tile::HEIGHT));
        self.strips.reset(w as u16 * Tile::WIDTH, h as u16 * Tile::HEIGHT);
        self.coverage.clear();
        // Splitting quadratics once keeps small, tight curves from losing
        // too much area when Vello turns them into straight lines.
        let mut from = Point::ZERO;
        let path = self.path.iter().flat_map(|el| {
            let (first, second) = match el {
                PathEl::QuadTo(control, end) => {
                    let (a, b) = QuadBez::new(from, control, end).subdivide();
                    (PathEl::QuadTo(a.p1, a.p2), Some(PathEl::QuadTo(b.p1, b.p2)))
                }
                _ => (el, None),
            };
            from = el.end_point().unwrap_or_default();
            once(first).chain(second)
        });
        self.strips.generate_filled_path(path, Fill::NonZero, scale * transform, None, &mut self.coverage, None);

        visit_strip_fill_segments(
            &self.coverage.strips,
            RectU16::new(0, 0, w as u16, h as u16),
            &mut pixel,
            |pixel, strip| {
                let samples = self.coverage.alphas[strip.alpha_idx as usize..].as_chunks::<SAMPLES>().0;
                for (x, values) in (strip.tile_x0..strip.tile_x1).zip(samples) {
                    let sum: u32 = values.iter().copied().map(u32::from).sum();
                    pixel(usize::from(x), usize::from(strip.tile_y), sum as f32 / (255 * SAMPLES) as f32);
                }
            },
            |pixel, strip| {
                for x in strip.tile_x0..strip.tile_x1 {
                    pixel(usize::from(x), usize::from(strip.tile_y), 1.0);
                }
            },
        );
    }
}

thread_local! {
    static RASTERIZER: Cell<Option<Rasterizer>> = const { Cell::new(None) };
}

/// An oversized glyph keeps its advance but has an empty bitmap.
fn bitmap_box(bounds: Rect) -> (i32, i32, u32, u32) {
    let (left, bottom) = (bounds.x0.floor(), bounds.y0.floor());
    let (right, top) = (bounds.x1.ceil(), bounds.y1.ceil());
    let (width, height) = (right - left, top - bottom);
    if width <= f64::from(Glyph::MAX_DIMENSION)
        && height <= f64::from(Glyph::MAX_DIMENSION)
        && [left, bottom, right, top].iter().all(|v| (-32768.0..=32767.0).contains(v))
    {
        (left as i32, top as i32, width as u32, height as u32)
    } else {
        (0, 0, 0, 0)
    }
}

/// Returns the advance if the face can draw this outline.
fn draw(face: &Face, glyph: u16, outline: &mut Rasterizer) -> Option<f32> {
    let id = GlyphId::new(u32::from(glyph));
    #[cfg(all(target_vendor = "apple", feature = "system-fonts"))]
    if let Some(outlines) = face.core_text_outlines() {
        if !outlines.draw(glyph, outline) {
            return None;
        }
        // The font's own advance, which shaping uses too.
        return Some(face.scaler()?.linear_glyph_metrics().h_advance(id));
    }
    let scaled = face.scaler()?.outline(id)?;
    let metrics = scaled.draw(DrawMemory::Scratch, outline).ok()?;
    Some(metrics.h_advance.unwrap_or(0.0))
}

pub(crate) fn rasterize_glyph_at_scale(face: &Face, glyph: GlyphID, scale: u8) -> Glyph {
    RASTERIZER.with(|cell| {
        let mut rasterizer = cell.take().unwrap_or_default();
        let result = crate::text::colr::rasterize_color_glyph(face, glyph, scale, &mut rasterizer)
            .or_else(|| crate::text::colr::rasterize_bitmap_glyph(face, glyph, scale))
            .unwrap_or_else(|| rasterizer.monochrome(face, glyph));
        cell.set(Some(rasterizer));
        result
    })
}

impl Rasterizer {
    fn monochrome(&mut self, face: &Face, glyph: GlyphID) -> Glyph {
        let border = u32::from(Glyph::BORDER_SIZE);
        self.path.truncate(0);
        let advance = draw(face, glyph.code, self);
        let (left, top, width, rows) =
            if advance.is_some() && self.path.is_finite() { bitmap_box(self.path.control_box()) } else { (0, 0, 0, 0) };
        let size = Size::new(width + border * 2, rows + border * 2);
        let metrics = GlyphMetrics {
            width: size.width,
            height: size.height,
            left: left as f32,
            top: (top - SDF_FONT_SIZE - border as i32) as f32,
            advance: advance.unwrap_or_default().round() as u32,
            ..Default::default()
        };
        let mut bitmap = AlphaImage::new(size);
        if width > 0 && rows > 0 {
            let transform = Affine::translate((-f64::from(left), f64::from(top))) * Affine::FLIP_Y;
            let border = border as usize;
            self.fill(width as usize, rows as usize, transform, |x, y, alpha| {
                // Round coverage down to 256ths, saturating opaque pixels at 255.
                bitmap.data[(y + border) * size.width as usize + x + border] = (alpha * 256.0) as u8;
            });
        }
        Glyph { id: glyph, metrics, bitmap: GlyphBitmap::Alpha(bitmap) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_dimensions_are_bounded_after_rounding_outwards() {
        let bounds = |x, y| bitmap_box(Rect::new(-0.5, -0.5, x, y));
        assert_eq!(bounds(254.0, 254.0), (-1, 254, 255, 255));
        assert_eq!(bounds(254.5, 10.0), (0, 0, 0, 0));
        assert_eq!(bounds(10.0, 254.5), (0, 0, 0, 0));
        assert_eq!(bounds(32000.0, 32000.0), (0, 0, 0, 0));
    }

    #[test]
    fn curves_cover_their_area() {
        let mut rasterizer = Rasterizer::default();
        rasterizer.move_to(0.0, 0.0);
        rasterizer.quad_to(2.0, 4.0, 4.0, 0.0);
        rasterizer.close();
        let mut area = 0.0;
        rasterizer.fill(4, 2, Affine::IDENTITY, |_, _, alpha| area += alpha);
        // A parabolic segment 4 px wide and 2 px high covers 16/3 px².
        assert!((0.97..=1.0).contains(&(area / (16.0 / 3.0))), "{area}");

        rasterizer.path.truncate(0);
        rasterizer.move_to(0.0, 0.0);
        rasterizer.curve_to(0.0, 4.0, 4.0, 4.0, 4.0, 0.0);
        rasterizer.close();
        area = 0.0;
        rasterizer.fill(4, 3, Affine::IDENTITY, |_, _, alpha| area += alpha);
        assert!((0.96..=1.0).contains(&(area / 9.6)), "{area}");
    }

    #[test]
    fn full_and_partial_pixels() {
        let mut rasterizer = Rasterizer::default();
        rasterizer.move_to(1.0, 0.0);
        rasterizer.line_to(1.0, 1.0);
        rasterizer.line_to(2.5, 1.0);
        rasterizer.line_to(2.5, 0.0);
        rasterizer.close();
        let mut coverage = [0.0; 4];
        rasterizer.fill(4, 1, Affine::IDENTITY, |x, _, alpha| coverage[x] = alpha);
        assert_eq!(coverage, [0.0, 1.0, 0.5, 0.0]);
    }

    #[test]
    fn overlapping_contours_count_once() {
        let mut rasterizer = Rasterizer::default();
        for x in [0.0, 0.25] {
            rasterizer.move_to(x, 0.0);
            rasterizer.line_to(x, 1.0);
            rasterizer.line_to(x + 0.5, 1.0);
            rasterizer.line_to(x + 0.5, 0.0);
            rasterizer.close();
        }
        let mut coverage = 0.0;
        rasterizer.fill(1, 1, Affine::IDENTITY, |_, _, alpha| coverage = alpha);
        assert_eq!(coverage, 0.75);
    }
}
