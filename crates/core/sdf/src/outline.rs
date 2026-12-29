//! Signed distances to closed contours in an alpha bitmap.

use ab_glyph_rasterizer::{Point, Rasterizer, point};
use glam::Vec4;

use crate::{SdfScratch, transform};

/// One piece of an outline, in the caller's coordinates.
#[derive(Clone, Copy)]
pub enum Segment {
    Line(Point, Point),
    Quad(Point, Point, Point),
    Cubic(Point, Point, Point, Point),
}

fn times(p: Point, k: f32) -> Point {
    point(p.x * k, p.y * k)
}

/// Emits a quadratic Bézier curve as 2^k lines of
/// equal parameter steps, the fewest that keep the curve's second difference
/// within a quarter pixel on each axis (a sixteenth of a pixel off the
/// curve at most).
fn draw_quad(line: &mut impl FnMut(Point, Point), p0: Point, p1: Point, p2: Point) {
    let a = p0 - times(p1, 2.0) + p2;
    let mut deviation = a.x.abs().max(a.y.abs());
    let mut pieces = 1u32;
    while deviation > 0.25 && pieces < 1 << 16 {
        deviation /= 4.0;
        pieces *= 2;
    }
    let mut from = p0;
    for i in 1..=pieces {
        let t = i as f32 / pieces as f32;
        let u = 1.0 - t;
        let to = if i == pieces { p2 } else { times(p0, u * u) + times(p1, 2.0 * u * t) + times(p2, t * t) };
        line(from, to);
        from = to;
    }
}

/// Emits a cubic Bézier curve as lines, halving it until
/// both control points lie within half a pixel, on each axis, of where a
/// straight line would put them.
fn draw_cubic(line: &mut impl FnMut(Point, Point), p0: Point, p1: Point, p2: Point, p3: Point, depth: u32) {
    let off = |v: Point| v.x.abs() > 0.5 || v.y.abs() > 0.5;
    if depth < 16 && (off(times(p3, 2.0) - times(p2, 3.0) + p0) || off(p3 - times(p1, 3.0) + times(p0, 2.0))) {
        let half = |a: Point, b: Point| times(a + b, 0.5);
        let (p01, p12, p23) = (half(p0, p1), half(p1, p2), half(p2, p3));
        let (p012, p123) = (half(p01, p12), half(p12, p23));
        let mid = half(p012, p123);
        draw_cubic(line, p0, p01, p012, mid, depth + 1);
        draw_cubic(line, mid, p123, p23, p3, depth + 1);
    } else {
        line(p0, p3);
    }
}

/// Maps the contours into the bitmap and emits their straight edges.
pub fn flatten(segments: &[Segment], to_bitmap: impl Fn(Point) -> Point, mut line: impl FnMut(Point, Point)) {
    for segment in segments {
        match *segment {
            Segment::Line(a, b) => line(to_bitmap(a), to_bitmap(b)),
            Segment::Quad(a, b, c) => draw_quad(&mut line, to_bitmap(a), to_bitmap(b), to_bitmap(c)),
            Segment::Cubic(a, b, c, d) => {
                draw_cubic(&mut line, to_bitmap(a), to_bitmap(b), to_bitmap(c), to_bitmap(d), 0);
            }
        }
    }
}

/// Squared distances from texel centers to the closest part of the outline.
/// Only segments within six layout units can affect the encoded value.
#[derive(Default)]
pub struct Distances {
    squared: Vec<Vec4>,
    stride: usize,
    budget: usize,
    scratch: SdfScratch,
}

impl Distances {
    /// Draws closed contours into an empty coverage raster.
    /// `density` is the number of texels per layout pixel.
    /// The transform maps each control point to a finite point inside the
    /// bitmap. Overlapping contours use the coverage of their union.
    #[must_use]
    pub fn draw(
        &mut self,
        coverage: &mut Rasterizer,
        density: f32,
        segments: &[Segment],
        to_bitmap: impl Fn(Point) -> Point,
    ) -> Vec<u8> {
        let (width, height) = coverage.dimensions();
        if width == 0 || height == 0 {
            return Vec::new();
        }
        let reach = 6.0 * density;
        self.stride = width.div_ceil(4);
        self.squared.clear();
        self.squared.resize(self.stride * height, Vec4::splat(reach * reach));
        // Cap work on pathological paths. Past this many distance comparisons
        // the already accumulated coverage supplies a bounded-cost field.
        self.budget = 2_000_000;
        flatten(segments, to_bitmap, |a, b| {
            coverage.draw_line(a, b);
            self.add_line(a, b, reach);
        });
        self.finish(width, height, coverage, 8.0 * density)
    }

    fn add_line(&mut self, a: Point, b: Point, reach: f32) {
        let delta = b - a;
        let len2 = delta.x * delta.x + delta.y * delta.y;
        if len2 == 0.0 || self.budget == 0 {
            return;
        }
        let inv = len2.recip();
        let span = |a: f32, b: f32, limit: usize| {
            let lo = (a.min(b) - reach - 0.5).ceil() as usize;
            let hi = (a.max(b) + reach + 0.5).floor() as usize;
            lo.min(limit)..hi.min(limit)
        };
        // Round out to four texels at a time. Beyond the search radius
        // a segment cannot lower a stored distance.
        let xs = span(a.x, b.x, self.stride * 4);
        let xs = xs.start / 4..xs.end.div_ceil(4);
        let ys = span(a.y, b.y, self.squared.len() / self.stride);
        self.budget = self.budget.saturating_sub(4 * xs.len() * ys.len());
        if self.budget == 0 {
            return;
        }
        let first = Vec4::new(0.5, 1.5, 2.5, 3.5) + Vec4::splat((xs.start * 4) as f32 - a.x);
        for y in ys {
            let dy = Vec4::splat(y as f32 + 0.5 - a.y);
            let row = y * self.stride;
            let mut dx = first;
            for distance in &mut self.squared[row + xs.start..row + xs.end] {
                let t = ((dx * delta.x + dy * delta.y) * inv).clamp(Vec4::ZERO, Vec4::ONE);
                let x = dx - t * delta.x;
                let y = dy - t * delta.y;
                *distance = distance.min(x * x + y * y);
                dx += Vec4::splat(4.0);
            }
        }
    }

    fn finish(&mut self, width: usize, height: usize, coverage: &Rasterizer, radius: f32) -> Vec<u8> {
        let mut bitmap = vec![0; width * height];
        // A contour inside another filled contour isn't an edge of the
        // silhouette. Measure the union in that case, including for fonts
        // that omit the overlap flag.
        let mut overlap = self.budget == 0;
        if !overlap {
            coverage.for_each_pixel_2d(|x, y, alpha| {
                let (x, y) = (x as usize, y as usize);
                overlap |= alpha > 1.001;
                let squared = self.squared[y * self.stride + x / 4][x % 4];
                let distance = squared.sqrt().copysign(alpha - 0.5);
                bitmap[y * width + x] = (255.0 * (0.75 + distance / radius)).round() as u8;
            });
        }
        if overlap {
            coverage.for_each_pixel(|i, alpha| bitmap[i] = (alpha * 255.0).round() as u8);
            return transform(&bitmap, width, f64::from(radius), 0.25, &mut self.scratch);
        }
        bitmap
    }
}
