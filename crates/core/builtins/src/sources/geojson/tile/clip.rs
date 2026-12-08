//! Cuts features to the band between two lines parallel to an axis, and
//! wraps them around the antimeridian or cuts them at the world's edges.

use std::borrow::Cow;
use std::sync::Arc;

use super::geometry::{Bbox, Feature, Geometry, Line, Parts, Ring, Vertex, X, single_part};

/// The parts of `features` between `k1` and `k2` on `axis`. `min` and `max`
/// bound all of them on that axis: if they lie inside, they come back
/// borrowed. With `line_metrics`, each piece of a cut line becomes a feature
/// of its own, so that each has its own metrics.
pub(super) fn clip(
    axis: usize,
    features: &[Feature],
    k1: f64,
    k2: f64,
    min: f64,
    max: f64,
    line_metrics: bool,
) -> Cow<'_, [Feature]> {
    if min >= k1 && max < k2 {
        return Cow::Borrowed(features);
    }
    if max < k1 || min >= k2 {
        return Cow::Owned(Vec::new());
    }

    let mut clipped = Vec::with_capacity(features.len());
    for feature in features {
        let (min, max) = feature.bbox.range(axis);
        if min >= k1 && max < k2 {
            clipped.push(feature.clone());
            continue;
        }
        if max < k1 || min >= k2 {
            continue;
        }

        let geometry = match &feature.geometry {
            Geometry::Points(points) => {
                let mut kept = Parts::new();
                for &p in points {
                    if (k1..=k2).contains(&p.get(axis)) {
                        kept.push(p);
                    }
                }
                Geometry::Points(kept)
            }
            Geometry::Lines(lines) => {
                let mut pieces = Parts::new();
                for line in lines {
                    clip_line(axis, line, k1, k2, line_metrics, &mut pieces);
                }
                if line_metrics {
                    for piece in pieces {
                        if let Some(f) = Feature::new(
                            Geometry::Lines(single_part(piece)),
                            Arc::clone(&feature.properties),
                            feature.id.clone(),
                        ) {
                            clipped.push(f);
                        }
                    }
                    continue;
                }
                Geometry::Lines(pieces)
            }
            Geometry::Polygons(polygons) => {
                let mut clipped_polygons = Parts::new();
                for rings in polygons {
                    let mut clipped_rings = Vec::new();
                    for ring in rings {
                        let r = clip_ring(axis, ring, k1, k2);
                        if !r.points.is_empty() {
                            clipped_rings.push(r);
                        }
                    }
                    if !clipped_rings.is_empty() {
                        clipped_polygons.push(clipped_rings);
                    }
                }
                Geometry::Polygons(clipped_polygons)
            }
        };
        if let Some(f) = Feature::new(geometry, Arc::clone(&feature.properties), feature.id.clone()) {
            clipped.push(f);
        }
    }
    Cow::Owned(clipped)
}

/// Appends the pieces of `line` between `k1` and `k2` to `pieces`.
pub(super) fn clip_line(axis: usize, line: &Line, k1: f64, k2: f64, line_metrics: bool, pieces: &mut Parts<Line>) {
    let [_, .., last] = line.points[..] else { return };
    let new_piece = || Line { points: Vec::new(), length: line.length, start: line.start, end: line.end };
    let mut piece = new_piece();
    // How far along the whole line `a` is.
    let mut distance = line.start;

    for pair in line.points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (ak, bk) = (a.get(axis), b.get(axis));
        let segment = if line_metrics { (b.x - a.x).hypot(b.y - a.y) } else { 0.0 };

        if ak < k1 || ak > k2 {
            // Outside: the segment may enter at the edge it comes from. When
            // it ends on that edge, `b` starts the piece.
            let k = if ak < k1 { k1 } else { k2 };
            if (ak < k1 && bk >= k1) || (ak > k2 && bk <= k2) {
                let t = progress(axis, a, b, k);
                if bk != k {
                    piece.points.push(intersect(axis, a, b, k, t));
                }
                piece.start = distance + segment * t;
            }
        } else {
            piece.points.push(a);
        }

        // The segment may leave at either edge, entered or not.
        let exit = if bk < k1 && ak >= k1 {
            Some(k1)
        } else if bk > k2 && ak <= k2 {
            Some(k2)
        } else {
            None
        };
        if let Some(k) = exit {
            let t = progress(axis, a, b, k);
            piece.points.push(intersect(axis, a, b, k, t));
            piece.end = distance + segment * t;
            pieces.push(std::mem::replace(&mut piece, new_piece()));
        }
        distance += segment;
    }

    if (k1..=k2).contains(&last.get(axis)) {
        piece.points.push(last);
    }
    // A lone point, where the line only touches the band, isn't a line.
    if piece.points.len() > 1 {
        if line_metrics {
            piece.end = distance;
        }
        pieces.push(piece);
    }
}

/// What lies of `ring` between `k1` and `k2`: the ring cut along them, and
/// closed.
#[cfg_attr(target_family = "wasm", inline(never))]
pub(super) fn clip_ring(axis: usize, ring: &Ring, k1: f64, k2: f64) -> Ring {
    let mut points = Vec::new();
    if let [_, .., last] = ring.points[..] {
        for pair in ring.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (ak, bk) = (a.get(axis), b.get(axis));
            if ak < k1 {
                if bk > k1 {
                    push_cross(&mut points, axis, a, b, k1);
                }
            } else if ak > k2 {
                if bk < k2 {
                    push_cross(&mut points, axis, a, b, k2);
                }
            } else {
                points.push(a);
            }
            if bk < k1 && ak >= k1 {
                push_cross(&mut points, axis, a, b, k1);
            } else if bk > k2 && ak <= k2 {
                push_cross(&mut points, axis, a, b, k2);
            }
        }
        if (k1..=k2).contains(&last.get(axis)) {
            points.push(last);
        }
    }
    if let (Some(&first), Some(&last)) = (points.first(), points.last())
        && !first.same_position(last)
    {
        points.push(first);
    }
    Ring { points, area: ring.area }
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn push_cross(points: &mut Vec<Vertex>, axis: usize, a: Vertex, b: Vertex, k: f64) {
    points.push(intersect(axis, a, b, k, progress(axis, a, b, k)));
}

/// How far along the segment from `a` to `b` it crosses `k` on `axis`.
#[inline]
fn progress(axis: usize, a: Vertex, b: Vertex, k: f64) -> f64 {
    (k - a.get(axis)) / (b.get(axis) - a.get(axis))
}

/// The point `t` along the segment from `a` to `b`, which is `k` on `axis`.
#[inline]
fn intersect(axis: usize, a: Vertex, b: Vertex, k: f64, t: f64) -> Vertex {
    if axis == X { Vertex::new(k, (b.y - a.y) * t + a.y, 1.0) } else { Vertex::new((b.x - a.x) * t + a.x, k, 1.0) }
}

/// `features` with a copy of what lies within `buffer` (in the unit square)
/// past either side of the world on the other side, so that tiles at the
/// antimeridian get what crosses it.
pub(super) fn wrap(features: Vec<Feature>, buffer: f64, line_metrics: bool) -> Vec<Feature> {
    let left = clip(X, &features, -1.0 - buffer, buffer, -1.0, 2.0, line_metrics);
    let right = clip(X, &features, 1.0 - buffer, 2.0 + buffer, -1.0, 2.0, line_metrics);
    if left.is_empty() && right.is_empty() {
        return features;
    }
    let mut left = left.into_owned();
    let mut right = right.into_owned();
    let center = clip(X, &features, -buffer, 1.0 + buffer, -1.0, 2.0, line_metrics);

    for f in &mut left {
        f.shift_x(1.0);
    }
    for f in &mut right {
        f.shift_x(-1.0);
    }
    let mut merged = left;
    merged.extend(center.into_owned());
    merged.append(&mut right);
    merged
}

/// `features` without what lies past `buffer` (in the unit square) beyond
/// the world's edges on `axis`.
pub(super) fn clip_to_world(axis: usize, features: Vec<Feature>, buffer: f64, line_metrics: bool) -> Vec<Feature> {
    let mut bbox = Bbox::EMPTY;
    for feature in &features {
        bbox.extend(feature.bbox);
    }
    let (min, max) = bbox.range(axis);
    if let Cow::Owned(clipped) = clip(axis, &features, -buffer, 1.0 + buffer, min, max, line_metrics) {
        clipped
    } else {
        features
    }
}

#[cfg(test)]
#[path = "clip_test.rs"]
mod tests;
