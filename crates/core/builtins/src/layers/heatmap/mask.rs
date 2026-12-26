//! Cut a fallback tile's input to the parts that its descendants leave it.
//! A kernel can still spread past the cut, including into an empty tile.

use mln_engine::draw::rows::FeatureRowVertex;
use mln_engine::layer::TileMask;
use mln_engine::tile::cut::clip_ring;
use mln_style::constants::EXTENT;
use mln_style::feature::GeometryCoordinate as Point;

use super::bucket::{HeatmapBucket, HeatmapLayoutVertex};
use super::shape::{Shape, ShapeBucket};
use crate::layers::clip_lines::clip_to_box;
use crate::layers::segments::add_point_quads;

/// Clipped pieces read the original feature's paint. The GPU owns the
/// per-vertex indices, so keep only the end of each feature's run on the CPU.
fn rows(ends: &[u32]) -> impl Iterator<Item = FeatureRowVertex> {
    let mut start = 0;
    ends.iter().enumerate().flat_map(move |(row, &end)| {
        let range = start..end;
        start = end;
        range.map(move |_| FeatureRowVertex { row: row as u32 })
    })
}

/// The uncovered rectangles are disjoint. Most segments fit entirely
/// in one of them, so stop as soon as one keeps the whole segment.
fn clip_segment(lines: &mut ShapeBucket, a: [i16; 2], b: [i16; 2], bounds: &[[i16; 4]]) {
    let segment = [a, b].map(|[x, y]| Point::new(x, y));
    let [min_x, min_y] = [a[0].min(b[0]), a[1].min(b[1])];
    let [max_x, max_y] = [a[0].max(b[0]), a[1].max(b[1])];
    for &[left, top, right, bottom] in bounds {
        if max_x < left || min_x >= right || max_y < top || min_y > bottom {
            continue;
        }
        if let Some(clipped) = clip_to_box(segment, left, top, right, bottom, bottom == EXTENT as i16) {
            lines.segment(clipped);
            if clipped == segment {
                break;
            }
        }
    }
}

/// The intersection of a triangle with a box is convex. The internal
/// edges of its triangle fan cancel in the density.
fn clip_triangle(fills: &mut ShapeBucket, edges: &mut ShapeBucket, triangle: [[i16; 2]; 3], bounds: [i16; 4]) {
    let [l, t, r, b] = bounds;
    if triangle.iter().all(|p| p[0] <= l)
        || triangle.iter().all(|p| p[0] >= r)
        || triangle.iter().all(|p| p[1] <= t)
        || triangle.iter().all(|p| p[1] >= b)
    {
        return;
    }
    if triangle.iter().all(|&[x, y]| (l..=r).contains(&x) && (t..=b).contains(&y)) {
        fills.triangle(edges, triangle.map(|[x, y]| Point::new(x, y)));
        return;
    }
    let [a, b, c] = triangle;
    let ring = clip_ring(&[a, b, c, a].map(|p| p.map(f64::from)), bounds.map(f64::from));
    let [first, tail @ .., _] = ring.as_slice() else { return };
    for pair in tail.windows(2) {
        fills.triangle(edges, [*first, pair[0], pair[1]].map(|[x, y]| Point::new(x.round() as i16, y.round() as i16)));
    }
}

impl HeatmapBucket {
    pub(super) fn masked(&self, mask: &TileMask) -> Self {
        let mut result = Self::default();
        let bounds: Vec<_> = mask
            .iter()
            .filter_map(|part| {
                let edge = |x| ((i64::from(x) * i64::from(EXTENT)) >> part.z) as i16;
                let rect = [edge(part.x), edge(part.y), edge(part.x + 1), edge(part.y + 1)];
                (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
            })
            .collect();
        if !self.centers.is_empty() {
            let mut features = rows(&self.row_ends);
            let points = self.centers.iter().filter_map(|&[x, y]| {
                let row = features.next();
                if !bounds.iter().any(|&[l, t, r, b]| (l..r).contains(&x) && (t..b).contains(&y)) {
                    return None;
                }
                if let Some(row) = row {
                    result.features.get_mut().extend([row; 4]);
                }
                Some(Point::new(x, y))
            });
            add_point_quads(result.vertices.get_mut(), &mut result.segments, 0.0, points, |a1| HeatmapLayoutVertex {
                a1,
            });
        }
        for shape in &self.shapes {
            if matches!(shape.shape, Shape::Boundary | Shape::Fold) {
                continue;
            }
            let mut features = rows(&shape.row_ends);
            let mut pieces = ShapeBucket::new(shape.shape);
            let mut edges = ShapeBucket::new(Shape::Boundary);
            for &[a, b, c] in shape.positions.as_chunks::<3>().0 {
                if matches!(shape.shape, Shape::Line) {
                    clip_segment(&mut pieces, a, b, &bounds);
                } else {
                    for &rect in &bounds {
                        clip_triangle(&mut pieces, &mut edges, [a, b, c], rect);
                    }
                }
                if let Some(row) = features.next() {
                    pieces.features.get_mut().resize(pieces.instances.len(), row);
                    edges.features.get_mut().resize(edges.instances.len(), row);
                }
            }
            for group in [pieces, edges] {
                if !group.instances.is_empty() {
                    result.shapes.push(group);
                }
            }
        }
        result
    }
}
