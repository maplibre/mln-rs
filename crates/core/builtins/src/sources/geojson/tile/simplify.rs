//! Ranks a line's points for simplification, by Douglas-Peucker.

use glam::DVec3;

use super::geometry::Vertex;

/// Stores the first zoom at which the point's squared distance from the
/// replacement segment exceeds the squared tolerance. Comparing in f64 here
/// keeps the zoom decision exact without storing the distance on every point.
pub(super) fn simplify(points: &mut [Vertex], tolerances: &[f64], height_scale: f64) {
    if height_scale == 0.0 {
        rank(points, tolerances, |v| DVec3::new(v.x, v.y, 0.0));
    } else {
        rank(points, tolerances, |v| DVec3::new(v.x, v.y, f64::from(v.meters) * height_scale));
    }
}

fn rank(points: &mut [Vertex], tolerances: &[f64], position: impl Fn(Vertex) -> DVec3) {
    let Some(last) = points.len().checked_sub(1) else { return };
    points[0].min_zoom = 0;
    points[last].min_zoom = 0;
    let Some(&sq_tolerance) = tolerances.last() else { return };
    let mut ranges = vec![(0, last)];
    while let Some((first, last)) = ranges.pop() {
        let (a, b) = (position(points[first]), position(points[last]));
        let mid = first + (last - first) / 2;
        let mut farthest = None;
        let mut max_sq_dist = sq_tolerance;
        let mut min_pos_to_mid = 0;
        for (i, p) in points.iter().enumerate().take(last).skip(first + 1) {
            let sq_dist = sq_seg_dist(position(*p), a, b);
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
            points[index].min_zoom = tolerances.partition_point(|&t| t >= max_sq_dist) as u8;
            if index - first > 1 {
                ranges.push((first, index));
            }
            if last - index > 1 {
                ranges.push((index, last));
            }
        }
    }
}

/// The squared distance from `p` to the segment from `a` to `b`.
fn sq_seg_dist(p: DVec3, a: DVec3, b: DVec3) -> f64 {
    let ab = b - a;
    let length_squared = ab.length_squared();
    if length_squared == 0.0 {
        return p.distance_squared(a);
    }
    let t = (p - a).dot(ab) / length_squared;
    let nearest = if t > 1.0 {
        b
    } else if t > 0.0 {
        a + ab * t
    } else {
        a
    };
    p.distance_squared(nearest)
}

#[cfg(test)]
#[path = "simplify_test.rs"]
mod tests;
