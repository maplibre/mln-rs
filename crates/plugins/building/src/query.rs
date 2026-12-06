//! Depth-sorted 3D prism hit testing for `org.maplibre.building`.
//!
//! Matches `mln-rs`'s built-in `fill-extrusion` query semantics: projects each
//! building polygon's top plane (`height`) and wall quads (`base..height`,
//! translated by `building-translate` and raised over terrain by each
//! polygon's centroid ground height with the 10 m skirt when `base == 0`),
//! tests intersection against the screen-space query geometry, and returns
//! `Hit::AtDistance(f64)` for perspective-correct depth sorting.

use glam::Vec2;
use mln_plugin::{Alignment, Hit, HitCx, PointI16};

use crate::geometry::{classify_rings, is_boundary_edge, polygon_centroid};

/// A building corner projected into viewport pixels (origin at bottom-left)
/// together with its signed distance from the camera.
#[derive(Clone, Copy, Debug)]
struct Shown {
    at: Vec2,
    distance: f64,
    valid: bool,
}

/// Tests whether `cx`'s query intersects the projected 3D prism(s) of the
/// current building feature, returning [`Hit::AtDistance`] with the nearest
/// surface distance from the camera or [`Hit::Miss`].
pub(crate) fn hit_building(
    cx: HitCx<'_>,
    base_m: f64,
    height_m: f64,
    translate: mln_plugin::Vec2,
    anchor: Alignment,
) -> Hit {
    let info = cx.info();
    let view = cx.view();
    let view_info = view.info();
    let width = view_info.width as f32;
    let height = view_info.height as f32;
    if width <= 0.0 || height <= 0.0 || info.screen_geometry.is_empty() {
        return Hit::Miss;
    }

    let query: Vec<Vec2> = info.screen_geometry.iter().map(|p| Vec2::new(p.x as f32, height - p.y as f32)).collect();

    let offset = view.tile_unit_translation(info.tile_id, translate, anchor).unwrap_or_default();
    let offset_x = f64::from(offset.x);
    let offset_y = f64::from(offset.y);

    let mut raw_rings: Vec<Vec<PointI16>> = Vec::with_capacity(info.feature_ring_count);
    for idx in 0..info.feature_ring_count {
        if let Some(ring) = cx.feature_ring(idx) {
            raw_rings.push(ring.into_owned());
        }
    }

    let show = |p: PointI16, elevation_m: f64| -> Shown {
        let Ok(proj) =
            view.project_tile_point(info.tile_id, f64::from(p.x) + offset_x, f64::from(p.y) + offset_y, elevation_m)
        else {
            return Shown { at: Vec2::ZERO, distance: f64::INFINITY, valid: false };
        };
        let valid = !proj.occluded
            && proj.signed_distance_from_camera > 0.0
            && proj.clip_x.is_finite()
            && proj.clip_y.is_finite();
        let at = Vec2::new((proj.clip_x as f32 + 1.0) * width * 0.5, (proj.clip_y as f32 + 1.0) * height * 0.5);
        Shown { at, distance: proj.signed_distance_from_camera, valid }
    };

    let base_clamped = base_m.max(0.0);
    let top_clamped = height_m.max(base_clamped);

    let mut nearest = f64::INFINITY;
    for polygon in classify_rings(&raw_rings) {
        let centroid = polygon_centroid(&polygon);
        let ground = if info.has_ground { cx.ground_height(centroid) } else { 0.0 };
        let eff_base = if info.has_ground && base_clamped == 0.0 { -10.0 } else { base_clamped };

        let projected_rings: Vec<(Vec<Shown>, Vec<Shown>)> = polygon
            .iter()
            .map(|ring| {
                let bot = ring.iter().map(|&p| show(p, ground + eff_base)).collect();
                let top = ring.iter().map(|&p| show(p, ground + top_clamped)).collect();
                (bot, top)
            })
            .collect();

        // Test roof plane (outer ring minus courtyard holes).
        let roof_valid = projected_rings.first().is_some_and(|(_, top)| !top.is_empty() && top.iter().all(|s| s.valid));
        if roof_valid {
            let roof_polys: Vec<Vec<Vec2>> =
                projected_rings.iter().map(|(_, top)| top.iter().map(|s| s.at).collect()).collect();
            if meets_roof(&query, &roof_polys)
                && let Some((_, outer_top)) = projected_rings.first()
            {
                nearest = nearest.min(face_distance(&query, outer_top));
            }
        }

        // Test every non-boundary wall quad `[top[i], top[j], bot[j], bot[i]]`.
        for (ring, (bottom, top)) in polygon.iter().zip(&projected_rings) {
            let len = top.len();
            if len < 2 {
                continue;
            }
            for i in 0..len {
                let j = (i + 1) % len;
                if ring[i] == ring[j] || is_boundary_edge(ring[i], ring[j]) {
                    continue;
                }
                let face = [top[i], top[j], bottom[j], bottom[i]];
                if !face.iter().all(|s| s.valid) {
                    continue;
                }
                let quad = [face[0].at, face[1].at, face[2].at, face[3].at];
                if polygons_intersect(&query, &quad) {
                    nearest = nearest.min(face_distance(&query, &face));
                }
            }
        }
    }

    if nearest.is_finite() { Hit::AtDistance(nearest) } else { Hit::Miss }
}

/// Whether `query` meets the roof polygon (`rings[0]` outer minus `rings[1..]` holes).
pub(crate) fn meets_roof(query: &[Vec2], rings: &[Vec<Vec2>]) -> bool {
    let Some((outer, holes)) = rings.split_first() else {
        return false;
    };
    polygons_intersect(query, outer)
        && !holes.iter().any(|hole| query.iter().all(|&p| ring_contains(hole, p)) && !rings_cross(query, hole))
}

/// Perspective-correct distance from the camera to the flat projected `face`.
fn face_distance(query: &[Vec2], face: &[Shown]) -> f64 {
    let [point] = query else {
        return face.iter().map(|p| p.distance).fold(f64::INFINITY, f64::min);
    };
    let Some((a, rest)) = face.split_first() else {
        return f64::INFINITY;
    };
    let Some(i) = rest.iter().position(|b| b.at != a.at) else {
        return f64::INFINITY;
    };
    let b = rest[i];
    let (p, ab) = (point.as_dvec2() - a.at.as_dvec2(), b.at.as_dvec2() - a.at.as_dvec2());
    for c in &rest[i + 1..] {
        let ac = c.at.as_dvec2() - a.at.as_dvec2();
        let (ab_ab, ab_ac, ac_ac) = (ab.dot(ab), ab.dot(ac), ac.dot(ac));
        let denom = ab_ab * ac_ac - ab_ac * ab_ac;
        if denom.abs() < 1e-12 {
            continue;
        }
        let v = (ac_ac * p.dot(ab) - ab_ac * p.dot(ac)) / denom;
        let w = (ab_ab * p.dot(ac) - ab_ac * p.dot(ab)) / denom;
        let u = 1.0 - v - w;
        let inv = u / a.distance + v / b.distance + w / c.distance;
        let dist = 1.0 / inv;
        if dist.is_finite() && dist > 0.0 {
            return dist;
        }
    }
    f64::INFINITY
}

pub(crate) fn polygons_intersect(a: &[Vec2], b: &[Vec2]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a.iter().any(|&p| ring_contains(b, p)) || b.iter().any(|&p| ring_contains(a, p)) || rings_cross(a, b)
}

fn ring_contains(ring: &[Vec2], p: Vec2) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for (i, &pi) in ring.iter().enumerate() {
        let pj = ring[j];
        if ((pi.y > p.y) != (pj.y > p.y)) && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y) + pi.x) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn rings_cross(a: &[Vec2], b: &[Vec2]) -> bool {
    if a.len() < 2 || b.len() < 2 {
        return false;
    }
    for i in 0..a.len() {
        let (a0, a1) = (a[i], a[(i + 1) % a.len()]);
        for j in 0..b.len() {
            let (b0, b1) = (b[j], b[(j + 1) % b.len()]);
            if segments_intersect(a0, a1, b0, b1) {
                return true;
            }
        }
    }
    false
}

fn segments_intersect(a0: Vec2, a1: Vec2, b0: Vec2, b1: Vec2) -> bool {
    let r = a1 - a0;
    let s = b1 - b0;
    let denom = r.perp_dot(s);
    if denom == 0.0 {
        return false;
    }
    let qp = b0 - a0;
    let t = qp.perp_dot(s) / denom;
    let u = qp.perp_dot(r) / denom;
    (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::{Shown, face_distance, meets_roof};

    #[test]
    fn courtyard_hole_excludes_interior_queries() {
        let square = |min: f32, max: f32| {
            vec![Vec2::new(min, min), Vec2::new(max, min), Vec2::new(max, max), Vec2::new(min, max)]
        };
        let roof = [square(0.0, 20.0), square(6.0, 14.0)];
        assert!(!meets_roof(&[Vec2::splat(10.0)], &roof));
        assert!(!meets_roof(&square(8.0, 12.0), &roof));
        assert!(meets_roof(&[Vec2::splat(2.0)], &roof));
        assert!(meets_roof(&square(4.0, 12.0), &roof));
        assert!(meets_roof(&square(-2.0, 22.0), &roof));
    }

    #[test]
    fn face_distance_interpolates_perspective_inverse_depth() {
        let face = [
            Shown { at: Vec2::new(0.0, 0.0), distance: 10.0, valid: true },
            Shown { at: Vec2::new(10.0, 0.0), distance: 20.0, valid: true },
            Shown { at: Vec2::new(10.0, 10.0), distance: 20.0, valid: true },
            Shown { at: Vec2::new(0.0, 10.0), distance: 10.0, valid: true },
        ];
        // Midpoint in screen space has harmonic mean of 10 and 20: 2 / (1/10 + 1/20) = 40/3.
        let mid = face_distance(&[Vec2::new(5.0, 5.0)], &face);
        assert!((mid - 40.0 / 3.0).abs() < 1e-6, "expected 13.3333, got {mid}");
        // Box query returns nearest corner distance (10.0).
        let box_d = face_distance(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)], &face);
        assert!((box_d - 10.0).abs() < 1e-6);
    }
}
