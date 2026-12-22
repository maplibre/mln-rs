//! Ranks a line's points for simplification, by Douglas-Peucker.

use glam::DVec3;

use super::geometry::Vertex;

/// Sets each point's importance: its squared distance from the segment that
/// Douglas-Peucker would replace it with, for the points farther than
/// `tolerance`, and 1 for the ends. The others keep theirs. A meter of height
/// is `height_scale` long.
pub(super) fn simplify(points: &mut [Vertex], tolerance: f64, height_scale: f64) {
    let Some(last) = points.len().checked_sub(1) else { return };
    points[0].importance = 1.0;
    points[last].importance = 1.0;

    let sq_tolerance = tolerance * tolerance;
    let mut ranges = vec![(0, last)];
    while let Some((first, last)) = ranges.pop() {
        let (a, b) = (points[first], points[last]);
        let mid = first + (last - first) / 2;
        let mut farthest = None;
        let mut max_sq_dist = sq_tolerance;
        let mut min_pos_to_mid = 0;
        for (i, p) in points.iter().enumerate().take(last).skip(first + 1) {
            let sq_dist = sq_seg_dist(*p, a, b, height_scale);
            if sq_dist > max_sq_dist {
                farthest = Some(i);
                max_sq_dist = sq_dist;
                min_pos_to_mid = i.abs_diff(mid);
            } else if sq_dist == max_sq_dist && farthest.is_some() {
                // Of points equally far, take the one nearest the middle, so
                // that degenerate lines don't recurse a level per point
                // (https://github.com/mapbox/geojson-vt/issues/104).
                let pos_to_mid = i.abs_diff(mid);
                if pos_to_mid < min_pos_to_mid {
                    farthest = Some(i);
                    min_pos_to_mid = pos_to_mid;
                }
            }
        }
        if let Some(index) = farthest {
            points[index].importance = max_sq_dist as f32;
            if index - first > 1 {
                ranges.push((first, index));
            }
            if last - index > 1 {
                ranges.push((index, last));
            }
        }
    }
}

/// The squared distance from `p` to the segment from `a` to `b`, with a
/// meter of height `height_scale` long.
fn sq_seg_dist(p: Vertex, a: Vertex, b: Vertex, height_scale: f64) -> f64 {
    let at = |v: Vertex| DVec3::new(v.x, v.y, f64::from(v.height) * height_scale);
    let (p, a, b) = (at(p), at(a), at(b));
    let along = b - a;
    let sq_length = along.length_squared();
    let t = if sq_length == 0.0 { 0.0 } else { ((p - a).dot(along) / sq_length).clamp(0.0, 1.0) };
    p.distance_squared(if t == 1.0 { b } else { a + along * t })
}

#[cfg(test)]
#[path = "simplify_test.rs"]
mod tests;
