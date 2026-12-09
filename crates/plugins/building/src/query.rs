//! 3D roof- and wall-aware hit testing for `org.maplibre.building`.

use glam::{DVec2, DVec3};
use mln_plugin::{Alignment, Hit, HitCx, PointI16};

use crate::layer::{
    LAYOUT_ROOF_DIRECTION, LAYOUT_ROOF_ORIENTATION, LAYOUT_ROOF_SHAPE, SLOT_BASE, SLOT_HEIGHT, SLOT_OPACITY,
    SLOT_ROOF_ANGLE, SLOT_ROOF_HEIGHT, SLOT_TRANSLATE, SLOT_TRANSLATE_ANCHOR, meters_per_tile_unit,
    roof_spec_from_layout,
};
use crate::roof::{
    RoofSpec, build_building_mesh, classify_rings, clean_polygon, is_entirely_outside, polygon_centroid,
};

/// Minimum signed camera distance retained when clipping triangles against the camera plane.
const NEAR_CAMERA_W: f64 = 1e-4;

/// A building mesh vertex projected into viewport pixels (y up from bottom-left)
/// together with its signed distance from the camera.
#[derive(Clone, Copy, Debug)]
struct Shown {
    at: DVec2,
    distance: f64,
}

/// Per-vertex 3D tile coordinates together with projection state for camera-plane clipping.
#[derive(Clone, Copy, Debug)]
struct ProjectedVertex {
    world: DVec3,
    distance: f64,
    shown: Option<Shown>,
    occluded: bool,
}

/// Tests whether the query geometry in `cx` hits the 3D walls or roof of the
/// current building feature, returning the perspective-correct distance to the
/// nearest intersected triangle.
pub(crate) fn hit(cx: HitCx<'_>) -> Hit {
    let evaluated = cx.evaluated();
    if evaluated.paint_f32(SLOT_OPACITY).unwrap_or(1.0) <= 0.0 {
        return Hit::Miss;
    }

    let info = cx.info();
    let view = cx.view();
    let view_info = view.info();
    let width = f64::from(view_info.width);
    let height = f64::from(view_info.height);

    let query: Vec<DVec2> = info.screen_geometry.iter().map(|p| DVec2::new(p.x, height - p.y)).collect();
    if query.is_empty() {
        return Hit::Miss;
    }

    let shape_idx = cx.eval_layout_enum(LAYOUT_ROOF_SHAPE).unwrap_or(0);
    let orient_idx = cx.eval_layout_enum(LAYOUT_ROOF_ORIENTATION).unwrap_or(0);
    let raw_dir = cx.eval_layout_f32(LAYOUT_ROOF_DIRECTION).unwrap_or(-1.0);
    let spec = roof_spec_from_layout(shape_idx, orient_idx, raw_dir);

    let building_height = f64::from(cx.eval_paint_f32(SLOT_HEIGHT).unwrap_or(0.0).max(0.0));
    let building_base = f64::from(cx.eval_paint_f32(SLOT_BASE).unwrap_or(0.0).max(0.0));
    let roof_height_prop = f64::from(cx.eval_paint_f32(SLOT_ROOF_HEIGHT).unwrap_or(3.0).max(0.0));
    let roof_angle_prop = f64::from(cx.eval_paint_f32(SLOT_ROOF_ANGLE).unwrap_or(0.0).max(0.0));

    let translate = evaluated.paint_vec2(SLOT_TRANSLATE).unwrap_or_default();
    let translate_anchor = if evaluated.paint_enum(SLOT_TRANSLATE_ANCHOR).unwrap_or(0) == 0 {
        Alignment::Map
    } else {
        Alignment::Viewport
    };
    let offset = view.tile_unit_translation(info.tile_id, translate, translate_anchor).unwrap_or_default();
    let offset_x = f64::from(offset.x);
    let offset_y = f64::from(offset.y);

    let mut rings: Vec<Vec<[i16; 2]>> = Vec::with_capacity(info.feature_ring_count);
    for ring_idx in 0..info.feature_ring_count {
        let Some(ring) = cx.feature_ring(ring_idx) else {
            continue;
        };
        rings.push(ring.iter().map(|p| [p.x, p.y]).collect());
    }
    if rings.is_empty() {
        return Hit::Miss;
    }

    let mtu = meters_per_tile_unit(view, info.tile_id);
    let max_roof_height = (building_height - building_base).max(0.0);
    let angle_tan = if roof_angle_prop > 0.0 { roof_angle_prop.min(89.0).to_radians().tan() } else { 0.0 };

    let project_with_min_w = |p: DVec3, min_w: f64| -> ProjectedVertex {
        let Ok(proj) = view.project_tile_point(info.tile_id, p.x, p.y, p.z) else {
            return ProjectedVertex { world: p, distance: f64::NAN, shown: None, occluded: true };
        };
        let distance = proj.signed_distance_from_camera;
        let shown = (!proj.occluded
            && distance.is_finite()
            && distance > min_w
            && proj.clip_x.is_finite()
            && proj.clip_y.is_finite())
        .then(|| Shown {
            at: DVec2::new((proj.clip_x + 1.0) * width * 0.5, (proj.clip_y + 1.0) * height * 0.5),
            distance,
        });
        ProjectedVertex { world: p, distance, shown, occluded: proj.occluded }
    };

    let mut nearest = f64::INFINITY;
    for polygon in classify_rings(&rings) {
        if polygon.first().is_none_or(|outer| is_entirely_outside(outer)) {
            continue;
        }
        let Some(clean) = clean_polygon(&polygon) else {
            continue;
        };
        let [cx_i16, cy_i16] = polygon_centroid(&polygon);
        let ground_frame = spec
            .direction_deg
            .and_then(|_| view.tile_ground_frame(info.tile_id, f64::from(cx_i16), f64::from(cy_i16)).ok().flatten());
        let bmesh = build_building_mesh(&clean, &RoofSpec { ground_frame, ..spec });
        if bmesh.is_empty() || bmesh.vertices.is_empty() {
            continue;
        }

        let ground = if info.has_ground { cx.ground_height(PointI16::new(cx_i16, cy_i16)) } else { 0.0 };
        let base_z = if info.has_ground && building_base == 0.0 { ground - 10.0 } else { ground + building_base };

        let projected: Vec<ProjectedVertex> = bmesh
            .vertices
            .iter()
            .map(|v| {
                let wx = f64::from(v.pos[0]);
                let wy = f64::from(v.pos[1]);
                let run = f64::from(v.pos[2]);
                let n = f64::from(v.roof[0]);
                let is_wall_bottom = v.roof[1] < 0.5;

                let raw_roof_height = if roof_angle_prop > 0.0 { angle_tan * run * mtu } else { roof_height_prop };
                let roof_height = raw_roof_height.clamp(0.0, max_roof_height);
                let wall_top = building_base.max(building_height - roof_height);
                let z = if is_wall_bottom { base_z } else { wall_top + n * roof_height + ground };

                project_with_min_w(DVec3::new(wx + offset_x, wy + offset_y, z), NEAR_CAMERA_W)
            })
            .collect();

        for &[a, b, c] in &bmesh.triangles {
            let (Some(&v0), Some(&v1), Some(&v2)) =
                (projected.get(a as usize), projected.get(b as usize), projected.get(c as usize))
            else {
                continue;
            };
            if let (Some(t0), Some(t1), Some(t2)) = (v0.shown, v1.shown, v2.shown) {
                if polygons_intersect(&query, &[t0.at, t1.at, t2.at]) {
                    nearest = nearest.min(face_distance(&query, &[t0, t1, t2]));
                }
            } else {
                // Boundary vertices are interpolated at `NEAR_CAMERA_W`, so allow any strictly
                // positive projected depth (`min_w = 0.0`) to absorb floating-point rounding.
                for tri in clip_triangle_front([v0, v1, v2], |p| project_with_min_w(p, 0.0).shown) {
                    if polygons_intersect(&query, &[tri[0].at, tri[1].at, tri[2].at]) {
                        nearest = nearest.min(face_distance(&query, &tri));
                    }
                }
            }
        }
    }

    if nearest.is_finite() { Hit::AtDistance(nearest) } else { Hit::Miss }
}

/// Clips a triangle crossing `signed_distance_from_camera == NEAR_CAMERA_W` against the
/// front of the camera plane, returning `0..=2` visible triangles.
fn clip_triangle_front(tri: [ProjectedVertex; 3], project: impl Fn(DVec3) -> Option<Shown>) -> Vec<[Shown; 3]> {
    if tri.iter().any(|v| v.occluded || !v.distance.is_finite()) || tri.iter().all(|v| v.distance <= NEAR_CAMERA_W) {
        return Vec::new();
    }

    let mut clipped: Vec<Shown> = Vec::with_capacity(4);
    let mut prev = tri[2];
    let mut prev_in = prev.distance > NEAR_CAMERA_W;

    for curr in tri {
        let curr_in = curr.distance > NEAR_CAMERA_W;
        if prev_in != curr_in {
            let denom = prev.distance - curr.distance;
            if denom.abs() <= 1e-12 {
                return Vec::new();
            }
            let t = ((prev.distance - NEAR_CAMERA_W) / denom).clamp(0.0, 1.0);
            let Some(edge_shown) = project(prev.world.lerp(curr.world, t)) else {
                return Vec::new();
            };
            clipped.push(edge_shown);
        }
        if curr_in {
            let Some(curr_shown) = curr.shown else {
                return Vec::new();
            };
            clipped.push(curr_shown);
        }
        prev = curr;
        prev_in = curr_in;
    }

    match clipped.as_slice() {
        [a, b, c] => vec![[*a, *b, *c]],
        [a, b, c, d] => vec![[*a, *b, *c], [*a, *c, *d]],
        _ => Vec::new(),
    }
}

/// Computes the perspective-correct `1/z` distance to `face` at screen point `point`
/// using `f64` signed-area barycentric coordinates (avoiding dot-product cancellation
/// on long, thin triangles clipped near the camera plane).
fn point_face_distance(point: DVec2, face: &[Shown; 3]) -> f64 {
    let [a, b, c] = *face;
    let denom = (b.at - a.at).perp_dot(c.at - b.at);
    if denom.abs() <= 1e-12 {
        return a.distance.min(b.distance).min(c.distance);
    }
    let u = (b.at - point).perp_dot(c.at - b.at) / denom;
    let v = (c.at - point).perp_dot(a.at - c.at) / denom;
    let w = (a.at - point).perp_dot(b.at - a.at) / denom;
    let inverse = u / a.distance + v / b.distance + w / c.distance;
    if inverse > 0.0 {
        let distance = 1.0 / inverse;
        if distance.is_finite() {
            return distance;
        }
    }
    a.distance.min(b.distance).min(c.distance)
}

/// Computes the minimum perspective-correct distance from the camera over the
/// intersection of `query` and the projected triangle `face`.
///
/// Since `1 / distance` is affine across a projected triangle, its maximum
/// (minimum distance) over `query ∩ face` occurs at an extreme vertex: a query
/// vertex inside `face`, a `face` vertex inside `query`, or an edge intersection.
fn face_distance(query: &[DVec2], face: &[Shown; 3]) -> f64 {
    if let [point] = query {
        return point_face_distance(*point, face);
    }

    let tri = [face[0].at, face[1].at, face[2].at];
    let mut best = f64::INFINITY;

    for &p in query {
        if ring_contains(&tri, p) {
            best = best.min(point_face_distance(p, face));
        }
    }
    if query.len() >= 3 {
        for v in face {
            if ring_contains(query, v.at) {
                best = best.min(v.distance);
            }
        }
    }
    for i in 0..query.len() {
        let (q0, q1) = (query[i], query[(i + 1) % query.len()]);
        for j in 0..3 {
            if let Some(hit_pt) = segment_intersection(q0, q1, tri[j], tri[(j + 1) % 3]) {
                best = best.min(point_face_distance(hit_pt, face));
            }
        }
    }

    if best.is_finite() { best } else { face[0].distance.min(face[1].distance).min(face[2].distance) }
}

fn polygons_intersect(a: &[DVec2], b: &[DVec2]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if let [point] = a {
        return ring_contains(b, *point);
    }
    a.iter().any(|&p| ring_contains(b, p))
        || (a.len() >= 3 && b.iter().any(|&p| ring_contains(a, p)))
        || rings_cross(a, b)
}

fn ring_contains(ring: &[DVec2], p: DVec2) -> bool {
    let mut inside = false;
    let mut j = ring.len().saturating_sub(1);
    for (i, &pi) in ring.iter().enumerate() {
        let pj = ring[j];
        if ((pi.y > p.y) != (pj.y > p.y)) && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y) + pi.x) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn rings_cross(a: &[DVec2], b: &[DVec2]) -> bool {
    for i in 0..a.len() {
        let (a0, a1) = (a[i], a[(i + 1) % a.len()]);
        for j in 0..b.len() {
            let (b0, b1) = (b[j], b[(j + 1) % b.len()]);
            if segment_intersection(a0, a1, b0, b1).is_some() {
                return true;
            }
        }
    }
    false
}

fn segment_intersection(a0: DVec2, a1: DVec2, b0: DVec2, b1: DVec2) -> Option<DVec2> {
    let r = a1 - a0;
    let s = b1 - b0;
    let denom = r.perp_dot(s);
    if denom == 0.0 {
        return None;
    }
    let qp = b0 - a0;
    let t = qp.perp_dot(s) / denom;
    let u = qp.perp_dot(r) / denom;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then(|| a0 + r * t)
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;
    use glam::{DVec2, DVec3};

    use super::{NEAR_CAMERA_W, ProjectedVertex, Shown, clip_triangle_front, face_distance, polygons_intersect};

    #[test]
    fn face_distance_interpolates_perspective_correctly_for_points() {
        // Right triangle with depths 10, 20, 20 at its corners.
        let tri = [
            Shown { at: DVec2::new(0.0, 0.0), distance: 10.0 },
            Shown { at: DVec2::new(10.0, 0.0), distance: 20.0 },
            Shown { at: DVec2::new(0.0, 10.0), distance: 20.0 },
        ];
        // At the midpoint between (0,0) [d=10] and (10,0) [d=20]:
        // 1/d = 0.5/10 + 0.5/20 = 0.075 => d = 40/3.
        let mid = [DVec2::new(5.0, 0.0)];
        assert_abs_diff_eq!(face_distance(&mid, &tri), 40.0 / 3.0, epsilon = 1e-6);

        // At vertex (0,0), distance is 10.
        assert_abs_diff_eq!(face_distance(&[DVec2::new(0.0, 0.0)], &tri), 10.0, epsilon = 1e-6);

        // For a multi-point polygon query, returns minimum depth over the overlap.
        let box_query = [DVec2::new(0.0, 0.0), DVec2::new(5.0, 0.0), DVec2::new(5.0, 5.0), DVec2::new(0.0, 5.0)];
        assert_abs_diff_eq!(face_distance(&box_query, &tri), 10.0, epsilon = 1e-6);
    }

    #[test]
    fn face_distance_handles_degenerate_collinear_triangle() {
        let tri = [
            Shown { at: DVec2::new(0.0, 0.0), distance: 15.0 },
            Shown { at: DVec2::new(5.0, 0.0), distance: 12.0 },
            Shown { at: DVec2::new(10.0, 0.0), distance: 18.0 },
        ];
        assert_abs_diff_eq!(face_distance(&[DVec2::new(5.0, 0.0)], &tri), 12.0, epsilon = 1e-6);
    }

    #[test]
    fn polygons_intersect_covers_point_box_and_crossing_triangles() {
        let tri = [DVec2::new(0.0, 0.0), DVec2::new(10.0, 0.0), DVec2::new(5.0, 10.0)];
        // Point inside vs outside.
        assert!(polygons_intersect(&[DVec2::new(5.0, 3.0)], &tri));
        assert!(!polygons_intersect(&[DVec2::new(9.5, 9.5)], &tri));

        // Box strictly inside triangle.
        let inner_box = [DVec2::new(4.0, 2.0), DVec2::new(6.0, 2.0), DVec2::new(6.0, 4.0), DVec2::new(4.0, 4.0)];
        assert!(polygons_intersect(&inner_box, &tri));

        // Large box fully enclosing triangle.
        let outer_box =
            [DVec2::new(-5.0, -5.0), DVec2::new(15.0, -5.0), DVec2::new(15.0, 15.0), DVec2::new(-5.0, 15.0)];
        assert!(polygons_intersect(&outer_box, &tri));

        // Thin crossing rectangle with no corner inside the triangle and no triangle corner inside it.
        let crossing_bar = [DVec2::new(-2.0, 4.0), DVec2::new(12.0, 4.0), DVec2::new(12.0, 5.0), DVec2::new(-2.0, 5.0)];
        assert!(polygons_intersect(&crossing_bar, &tri));

        // Disjoint box misses.
        let far_box = [DVec2::new(20.0, 20.0), DVec2::new(25.0, 20.0), DVec2::new(25.0, 25.0), DVec2::new(20.0, 25.0)];
        assert!(!polygons_intersect(&far_box, &tri));
    }

    #[test]
    fn clip_triangle_front_retains_visible_portion_and_box_depth_stays_in_overlap() {
        // Simple perspective projection: camera at origin looking down +z (depth = p.z).
        // Mirrors production: original vertices require `z > NEAR_CAMERA_W`, clipped boundary
        // vertices allow any `z > 0.0` (so rounding at `NEAR_CAMERA_W` does not drop the edge).
        let project = |p: DVec3, min_w: f64| -> Option<Shown> {
            (p.z > min_w)
                .then(|| Shown { at: DVec2::new(p.x / p.z * 100.0 + 100.0, p.y / p.z * 100.0 + 100.0), distance: p.z })
        };
        let make = |x: f64, y: f64, z: f64| ProjectedVertex {
            world: DVec3::new(x, y, z),
            distance: z,
            shown: project(DVec3::new(x, y, z), NEAR_CAMERA_W),
            occluded: false,
        };

        // Edge from depth -1.0 to 2.0: linear interpolation at `NEAR_CAMERA_W` rounds to
        // `9.999999999998899e-5 < NEAR_CAMERA_W`, which must still be retained.
        let tri = [make(0.0, -1.0, -1.0), make(-1.0, 1.0, 2.0), make(1.0, 1.0, 2.0)];
        let tris = clip_triangle_front(tri, |p| project(p, 0.0));
        assert_eq!(tris.len(), 2);

        // Point (100, 110) hits the visible front portion at finite positive depth.
        let q = [DVec2::new(100.0, 110.0)];
        let hit_dist = tris
            .iter()
            .filter(|t| polygons_intersect(&q, &[t[0].at, t[1].at, t[2].at]))
            .map(|t| face_distance(&q, t))
            .fold(f64::INFINITY, f64::min);
        assert!(hit_dist.is_finite() && hit_dist > 0.5 && hit_dist < 2.0);

        // Box query overlapping only `x in [90, 100]` of a clipped triangle (near corner at
        // `NEAR_CAMERA_W`, far corners at `20.0`) must return the exact harmonic overlap depth
        // at `x = 90` (`u = 0.1`), NOT the unclipped corner depth `NEAR_CAMERA_W`.
        let clipped_tri = [
            Shown { at: DVec2::new(0.0, 0.0), distance: NEAR_CAMERA_W },
            Shown { at: DVec2::new(100.0, 0.0), distance: 20.0 },
            Shown { at: DVec2::new(100.0, 100.0), distance: 20.0 },
        ];
        let far_box = [DVec2::new(90.0, 0.0), DVec2::new(100.0, 0.0), DVec2::new(100.0, 10.0), DVec2::new(90.0, 10.0)];
        assert!(polygons_intersect(&far_box, &[clipped_tri[0].at, clipped_tri[1].at, clipped_tri[2].at]));
        let box_dist = face_distance(&far_box, &clipped_tri);
        let expected = 1.0 / (0.1 / NEAR_CAMERA_W + 0.9 / 20.0);
        assert_abs_diff_eq!(box_dist, expected, epsilon = 1e-9);
        assert!(box_dist > 5.0 * NEAR_CAMERA_W);

        // Long, thin clipped triangle whose clipped corner projects far off-screen:
        // signed-area `f64` barycentrics must avoid dot-product cancellation and return
        // the overlap depth (~8.00012), not the off-query `0.0001` corner depth.
        let thin_tri = [
            Shown { at: DVec2::new(-10_000_000.0, -10_000_000.0), distance: NEAR_CAMERA_W },
            Shown { at: DVec2::new(100.0, 100.0), distance: 20.0 },
            Shown { at: DVec2::new(200.0, 200.0625), distance: 20.0 },
        ];
        let thin_box =
            [DVec2::new(125.0, 120.0), DVec2::new(150.0, 120.0), DVec2::new(150.0, 160.0), DVec2::new(125.0, 160.0)];
        assert!(polygons_intersect(&thin_box, &[thin_tri[0].at, thin_tri[1].at, thin_tri[2].at]));
        let thin_dist = face_distance(&thin_box, &thin_tri);
        assert_abs_diff_eq!(thin_dist, 8.00012, epsilon = 1e-3);
    }
}
