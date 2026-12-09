//! Model A: heightfield roofs over an oriented minimum-area bounding rectangle.
//!
//! Covers `Flat`, `Skillion`, `Gabled`, `HalfHipped`, `Gambrel`, `Saltbox`, and `Round`.

use std::f64::consts::{FRAC_PI_2, PI};

use glam::DVec2;
use mln_plugin::GroundFrame;

use super::geometry::{CleanPolygon, clip_polygon_half_plane, convex_hull, intersect_half_plane, triangulate_polygon};
use super::{BuildingMesh, MeshBuilder, RoofOrientation, RoofShape, RoofSpec};

/// Number of semicircular barrel strips for `RoofShape::Round` (15 degrees each).
const ROUND_STRIPS: usize = 12;

/// Minimum cosine used when evaluating `dn/dv = -tan(theta) / half_v` near vertical eaves.
const ROUND_COS_FLOOR: f64 = 0.05;

/// Converts a compass bearing in degrees clockwise from north into a unit vector in
/// tile coordinates, projecting through `frame` when available and falling back to
/// tile north (`+x` east, `-y` north).
pub(crate) fn compass_dir(deg: f64, frame: Option<GroundFrame>) -> DVec2 {
    let rad = deg.to_radians();
    let (sin, cos) = rad.sin_cos();
    if let Some(frame) = frame {
        let dir = DVec2::new(
            sin * f64::from(frame.east.x) + cos * f64::from(frame.north.x),
            sin * f64::from(frame.east.y) + cos * f64::from(frame.north.y),
        );
        if let Some(unit) = dir.try_normalize() {
            return unit;
        }
    }
    DVec2::new(sin, -cos)
}

/// Oriented bounding frame for heightfield roofs.
///
/// `u` runs along the ridge axis and `v` runs across it (downslope for asymmetric shapes),
/// forming an orthonormal basis with `cross2(u, v) == +1.0`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoofFrame {
    pub(crate) center: DVec2,
    pub(crate) u: DVec2,
    pub(crate) v: DVec2,
    pub(crate) half_u: f64,
    pub(crate) half_v: f64,
}

impl RoofFrame {
    /// Computes the oriented minimum-area bounding frame for `poly` aligned according to `spec`.
    ///
    /// Returns `None` if the footprint has degenerate hull or zero extent along either axis.
    pub(crate) fn from_polygon(poly: &CleanPolygon, spec: &RoofSpec) -> Option<Self> {
        let hull = convex_hull(&poly.outer.pts);
        if hull.len() < 3 {
            return None;
        }

        let dir_deg = spec.direction_deg.filter(|d| d.is_finite());

        // Skillion with an explicit direction slopes directly along `compass_dir`.
        if spec.shape == RoofShape::Skillion
            && let Some(deg) = dir_deg
        {
            let v = compass_dir(deg, spec.ground_frame);
            let u = DVec2::new(v.y, -v.x);
            return project_frame(&hull, u, v);
        }

        let mabr = min_area_bounding_rect(&hull)?;
        let (long_axis, half_long, short_axis, half_short) = if mabr.span_e >= mabr.span_n {
            (mabr.e, 0.5 * mabr.span_e, mabr.n, 0.5 * mabr.span_n)
        } else {
            (mabr.n, 0.5 * mabr.span_n, mabr.e, 0.5 * mabr.span_e)
        };

        let (u, v, half_u, half_v) = if let Some(deg) = dir_deg {
            let dir = compass_dir(deg, spec.ground_frame);
            let candidates = [
                (short_axis, half_short, half_long),
                (-short_axis, half_short, half_long),
                (long_axis, half_long, half_short),
                (-long_axis, half_long, half_short),
            ];
            let mut best = candidates[0];
            let mut best_dot = best.0.dot(dir);
            for &cand in &candidates[1..] {
                let d = cand.0.dot(dir);
                if d > best_dot {
                    best_dot = d;
                    best = cand;
                }
            }
            let v = best.0;
            let u = DVec2::new(v.y, -v.x);
            (u, v, best.2, best.1)
        } else {
            let (mut u, half_u, half_v) = match spec.orientation {
                RoofOrientation::Along => (long_axis, half_long, half_short),
                RoofOrientation::Across => (short_axis, half_short, half_long),
            };
            if u.x < -1e-9 || (u.x.abs() <= 1e-9 && u.y < 0.0) {
                u = -u;
            }
            let v = DVec2::new(-u.y, u.x);
            (u, v, half_u, half_v)
        };

        if half_u <= 1e-6 || half_v <= 1e-6 {
            return None;
        }

        Some(Self { center: mabr.center, u, v, half_u, half_v })
    }
}

/// Projects `hull` onto orthonormal axes `(u, v)` to build a tight `RoofFrame`.
fn project_frame(hull: &[DVec2], u: DVec2, v: DVec2) -> Option<RoofFrame> {
    let mut u_min = f64::INFINITY;
    let mut u_max = f64::NEG_INFINITY;
    let mut v_min = f64::INFINITY;
    let mut v_max = f64::NEG_INFINITY;
    for &p in hull {
        let pu = p.dot(u);
        let pv = p.dot(v);
        u_min = u_min.min(pu);
        u_max = u_max.max(pu);
        v_min = v_min.min(pv);
        v_max = v_max.max(pv);
    }
    let half_u = 0.5 * (u_max - u_min);
    let half_v = 0.5 * (v_max - v_min);
    if half_u <= 1e-6 || half_v <= 1e-6 {
        return None;
    }
    let center = u * f64::midpoint(u_min, u_max) + v * f64::midpoint(v_min, v_max);
    Some(RoofFrame { center, u, v, half_u, half_v })
}

struct Mabr {
    center: DVec2,
    e: DVec2,
    n: DVec2,
    span_e: f64,
    span_n: f64,
}

/// Computes the minimum-area oriented bounding rectangle of a strictly convex hull in `O(H)`.
fn min_area_bounding_rect(hull: &[DVec2]) -> Option<Mabr> {
    let m = hull.len();
    if m < 3 {
        return None;
    }

    let mut best_area = f64::INFINITY;
    let mut best: Option<Mabr> = None;

    let mut max_e_idx = 0usize;
    let mut max_n_idx = 0usize;
    let mut min_e_idx = 0usize;
    let mut initialized = false;

    for i in 0..m {
        let a = hull[i];
        let b = hull[(i + 1) % m];
        let edge = b - a;
        let len = edge.length();
        if len <= 1e-12 {
            continue;
        }
        let e = edge / len;
        let n = DVec2::new(-e.y, e.x);

        if initialized {
            for _ in 0..m {
                let next = (max_e_idx + 1) % m;
                if hull[next].dot(e) > hull[max_e_idx].dot(e) {
                    max_e_idx = next;
                } else {
                    break;
                }
            }
            for _ in 0..m {
                let next = (max_n_idx + 1) % m;
                if hull[next].dot(n) > hull[max_n_idx].dot(n) {
                    max_n_idx = next;
                } else {
                    break;
                }
            }
            for _ in 0..m {
                let next = (min_e_idx + 1) % m;
                if hull[next].dot(e) < hull[min_e_idx].dot(e) {
                    min_e_idx = next;
                } else {
                    break;
                }
            }
        } else {
            initialized = true;
            let mut v_max_e = hull[0].dot(e);
            let mut v_min_e = v_max_e;
            let mut v_max_n = hull[0].dot(n);
            for (k, &p) in hull.iter().enumerate().skip(1) {
                let pe = p.dot(e);
                let pn = p.dot(n);
                if pe > v_max_e {
                    v_max_e = pe;
                    max_e_idx = k;
                }
                if pe < v_min_e {
                    v_min_e = pe;
                    min_e_idx = k;
                }
                if pn > v_max_n {
                    v_max_n = pn;
                    max_n_idx = k;
                }
            }
        }

        let min_e = hull[min_e_idx].dot(e);
        let max_e = hull[max_e_idx].dot(e);
        let min_n = a.dot(n);
        let max_n = hull[max_n_idx].dot(n);
        let span_e = max_e - min_e;
        let span_n = max_n - min_n;
        let area = span_e * span_n;

        if best.is_none() || area < best_area - 1e-9 * best_area.max(1.0) {
            best_area = area;
            let center = e * f64::midpoint(min_e, max_e) + n * f64::midpoint(min_n, max_n);
            best = Some(Mabr { center, e, n, span_e, span_n });
        }
    }

    best
}

/// A roof plane `n(p) = d0 + grad · p` in anchor-local tile space.
#[derive(Clone, Copy, Debug)]
struct RoofPlane {
    d0: f64,
    grad: DVec2,
}

impl RoofPlane {
    /// Builds a plane from `(c0, cu, cv)` where `n(u, v) = c0 + cu * u + cv * v`.
    fn from_frame(frame: &RoofFrame, c0: f64, cu: f64, cv: f64) -> Self {
        let grad = frame.u * cu + frame.v * cv;
        let d0 = c0 - grad.dot(frame.center);
        Self { d0, grad }
    }

    #[inline]
    fn eval(self, p: DVec2) -> f64 {
        self.d0 + self.grad.dot(p)
    }
}

/// Triangulates `poly` with `earcut`.
fn triangulate_clean_polygon(poly: &CleanPolygon) -> Vec<[DVec2; 3]> {
    let hole_slices: Vec<&[DVec2]> = poly.holes.iter().map(|h| h.pts.as_slice()).collect();
    triangulate_polygon(&poly.outer.pts, &hole_slices)
}

/// Builds a flat roof (or eave lid when `n_level == 0.0`) with `run = 0.0`.
pub(crate) fn build_flat_mesh(poly: &CleanPolygon, n_level: f64) -> BuildingMesh {
    let mut builder = MeshBuilder::new(poly.anchor, 0.0);
    for tri in triangulate_clean_polygon(poly) {
        builder.emit_flat_roof_tri(tri, [n_level; 3], DVec2::ZERO);
    }
    builder.emit_eave_walls(poly, n_level);
    builder.finish()
}

/// Builds a Model A heightfield roof mesh for `poly` and `spec`.
///
/// Returns `None` if a valid oriented frame cannot be constructed.
pub(crate) fn build_frame_mesh(poly: &CleanPolygon, spec: &RoofSpec) -> Option<BuildingMesh> {
    let frame = RoofFrame::from_polygon(poly, spec)?;
    match spec.shape {
        RoofShape::Round => Some(build_round_mesh(poly, &frame)),
        RoofShape::Skillion => {
            let planes = [RoofPlane::from_frame(&frame, 0.5, 0.0, -0.5 / frame.half_v)];
            Some(build_piecewise_linear_mesh(poly, &planes, 2.0 * frame.half_v))
        }
        RoofShape::Gabled => {
            let inv = 1.0 / frame.half_v;
            let planes = [RoofPlane::from_frame(&frame, 1.0, 0.0, inv), RoofPlane::from_frame(&frame, 1.0, 0.0, -inv)];
            Some(build_piecewise_linear_mesh(poly, &planes, frame.half_v))
        }
        RoofShape::HalfHipped => {
            let inv_v = 1.0 / frame.half_v;
            let hip_run = (0.5 * frame.half_v).min(0.5 * frame.half_u);
            let hip_slope = 0.5 / hip_run;
            let hip_c0 = 0.5 + 0.5 * frame.half_u / hip_run;
            let planes = [
                RoofPlane::from_frame(&frame, 1.0, 0.0, inv_v),
                RoofPlane::from_frame(&frame, 1.0, 0.0, -inv_v),
                RoofPlane::from_frame(&frame, hip_c0, -hip_slope, 0.0),
                RoofPlane::from_frame(&frame, hip_c0, hip_slope, 0.0),
            ];
            Some(build_piecewise_linear_mesh(poly, &planes, frame.half_v))
        }
        RoofShape::Gambrel => {
            let inv = 1.0 / frame.half_v;
            let lower_slope = (4.0 / 3.0) * inv;
            let upper_slope = (2.0 / 3.0) * inv;
            let planes = [
                RoofPlane::from_frame(&frame, 4.0 / 3.0, 0.0, lower_slope),
                RoofPlane::from_frame(&frame, 1.0, 0.0, upper_slope),
                RoofPlane::from_frame(&frame, 1.0, 0.0, -upper_slope),
                RoofPlane::from_frame(&frame, 4.0 / 3.0, 0.0, -lower_slope),
            ];
            Some(build_piecewise_linear_mesh(poly, &planes, frame.half_v))
        }
        RoofShape::Saltbox => {
            // Ridge offset to `v = -half_v / 3` so the long catslide slope faces `+v` (2:1 ratio).
            let inv = 1.0 / frame.half_v;
            let planes = [
                RoofPlane::from_frame(&frame, 1.5, 0.0, 1.5 * inv),
                RoofPlane::from_frame(&frame, 0.75, 0.0, -0.75 * inv),
            ];
            Some(build_piecewise_linear_mesh(poly, &planes, frame.half_v))
        }
        _ => Some(build_flat_mesh(poly, 1.0)),
    }
}

/// Evaluates `n(p) = min_k plane_k(p)`.
fn eval_min_planes(planes: &[RoofPlane], p: DVec2) -> f64 {
    planes.iter().map(|pl| pl.eval(p)).fold(f64::INFINITY, f64::min)
}

/// Clips every `earcut` triangle against each plane's active cell and splits walls at
/// active break lines so the roof and walls meet with zero T-junctions.
fn build_piecewise_linear_mesh(poly: &CleanPolygon, planes: &[RoofPlane], run: f64) -> BuildingMesh {
    let mut builder = MeshBuilder::new(poly.anchor, run);
    let tris = triangulate_clean_polygon(poly);

    for tri in &tris {
        for (k, &pk) in planes.iter().enumerate() {
            let mut cell = tri.to_vec();
            for (j, &pj) in planes.iter().enumerate() {
                if j == k {
                    continue;
                }
                let normal = pk.grad - pj.grad;
                let rhs = pj.d0 - pk.d0;
                if normal.length_squared() <= 1e-24 {
                    if rhs < 0.0 {
                        cell.clear();
                        break;
                    }
                    continue;
                }
                cell = clip_polygon_half_plane(&cell, normal, rhs);
                if cell.len() < 3 {
                    break;
                }
            }
            if cell.len() < 3 {
                continue;
            }
            let p0 = cell[0];
            let n0 = pk.eval(p0);
            for m in 1..cell.len() - 1 {
                let p1 = cell[m];
                let p2 = cell[m + 1];
                builder.emit_flat_roof_tri([p0, p1, p2], [n0, pk.eval(p1), pk.eval(p2)], pk.grad);
            }
        }
    }

    // Emit walls split at every active break line between pairs of planes.
    let mut splits: Vec<(f64, DVec2)> = Vec::new();
    for ring in poly.all_rings() {
        let count = ring.pts.len();
        for i in 0..count {
            if ring.edge_cut[i] {
                continue;
            }
            let a = ring.pts[i];
            let b = ring.pts[(i + 1) % count];
            let ab = b - a;
            let ab_len2 = ab.length_squared();
            if ab_len2 <= 1e-24 {
                continue;
            }

            splits.clear();
            for k in 0..planes.len() {
                for j in (k + 1)..planes.len() {
                    let normal = planes[k].grad - planes[j].grad;
                    let rhs = planes[j].d0 - planes[k].d0;
                    if normal.length_squared() <= 1e-24 {
                        continue;
                    }
                    let fa = normal.dot(a) - rhs;
                    let fb = normal.dot(b) - rhs;
                    if (fa < 0.0 && fb > 0.0) || (fa > 0.0 && fb < 0.0) {
                        let p_split = intersect_half_plane(a, b, normal, rhs);
                        let nk = planes[k].eval(p_split);
                        let min_n = eval_min_planes(planes, p_split);
                        if nk <= min_n + 1e-7 {
                            let t = (p_split - a).dot(ab) / ab_len2;
                            if t > 1e-9 && t < 1.0 - 1e-9 {
                                splits.push((t, p_split));
                            }
                        }
                    }
                }
            }

            emit_split_wall(&mut builder, a, b, &mut splits, |p| eval_min_planes(planes, p));
        }
    }

    builder.finish()
}

/// Builds a 12-strip semicircular barrel vault roof (`RoofShape::Round`).
fn build_round_mesh(poly: &CleanPolygon, frame: &RoofFrame) -> BuildingMesh {
    let mut builder = MeshBuilder::new(poly.anchor, frame.half_v);
    let tris = triangulate_clean_polygon(poly);

    let center_v = frame.center.dot(frame.v);
    let mut v_bounds = [0.0_f64; ROUND_STRIPS + 1];
    let mut d_bounds = [0.0_f64; ROUND_STRIPS + 1];
    let mut n_bounds = [0.0_f64; ROUND_STRIPS + 1];
    for i in 0..=ROUND_STRIPS {
        let theta = -FRAC_PI_2 + (i as f64) * (PI / ROUND_STRIPS as f64);
        v_bounds[i] = frame.half_v * theta.sin();
        d_bounds[i] = center_v + v_bounds[i];
        n_bounds[i] = theta.cos().max(0.0);
    }

    let strip_height = |strip: usize, v: f64| -> f64 {
        let v0 = v_bounds[strip];
        let v1 = v_bounds[strip + 1];
        let span = v1 - v0;
        let frac = if span > 1e-12 { ((v - v0) / span).clamp(0.0, 1.0) } else { 0.0 };
        n_bounds[strip] + frac * (n_bounds[strip + 1] - n_bounds[strip])
    };

    let round_height = |p: DVec2| -> f64 {
        let v = (p - frame.center).dot(frame.v);
        if v <= v_bounds[0] || v >= v_bounds[ROUND_STRIPS] {
            return 0.0;
        }
        for i in 0..ROUND_STRIPS {
            if v <= v_bounds[i + 1] {
                return strip_height(i, v);
            }
        }
        0.0
    };

    let round_grad = |p: DVec2| -> DVec2 {
        let v = (p - frame.center).dot(frame.v);
        let s = (v / frame.half_v).clamp(-1.0, 1.0);
        let cos_t = (1.0 - s * s).max(0.0).sqrt().max(ROUND_COS_FLOOR);
        frame.v * (-(s / cos_t) / frame.half_v)
    };

    for tri in &tris {
        for i in 0..ROUND_STRIPS {
            let mut cell = tri.to_vec();
            if i > 0 {
                cell = clip_polygon_half_plane(&cell, -frame.v, -d_bounds[i]);
                if cell.len() < 3 {
                    continue;
                }
            }
            if i + 1 < ROUND_STRIPS {
                cell = clip_polygon_half_plane(&cell, frame.v, d_bounds[i + 1]);
                if cell.len() < 3 {
                    continue;
                }
            }
            if cell.len() < 3 {
                continue;
            }
            let p0 = cell[0];
            let n0 = strip_height(i, (p0 - frame.center).dot(frame.v));
            let g0 = round_grad(p0);
            for m in 1..cell.len() - 1 {
                let p1 = cell[m];
                let p2 = cell[m + 1];
                let n1 = strip_height(i, (p1 - frame.center).dot(frame.v));
                let n2 = strip_height(i, (p2 - frame.center).dot(frame.v));
                builder.emit_roof_tri([p0, p1, p2], [n0, n1, n2], [g0, round_grad(p1), round_grad(p2)], false);
            }
        }
    }

    // Split non-cut walls at all interior strip boundaries.
    let mut splits: Vec<(f64, DVec2)> = Vec::new();
    for ring in poly.all_rings() {
        let count = ring.pts.len();
        for i in 0..count {
            if ring.edge_cut[i] {
                continue;
            }
            let a = ring.pts[i];
            let b = ring.pts[(i + 1) % count];
            let ab = b - a;
            let ab_len2 = ab.length_squared();
            if ab_len2 <= 1e-24 {
                continue;
            }

            splits.clear();
            let va = frame.v.dot(a);
            let vb = frame.v.dot(b);
            for &d in &d_bounds[1..ROUND_STRIPS] {
                let fa = va - d;
                let fb = vb - d;
                if (fa < 0.0 && fb > 0.0) || (fa > 0.0 && fb < 0.0) {
                    let p_split = intersect_half_plane(a, b, frame.v, d);
                    let t = (p_split - a).dot(ab) / ab_len2;
                    if t > 1e-9 && t < 1.0 - 1e-9 {
                        splits.push((t, p_split));
                    }
                }
            }

            emit_split_wall(&mut builder, a, b, &mut splits, round_height);
        }
    }

    builder.finish()
}

/// Emits wall segments along `a -> b` split at deduplicated interior points in `splits`.
fn emit_split_wall(
    builder: &mut MeshBuilder,
    a: DVec2,
    b: DVec2,
    splits: &mut [(f64, DVec2)],
    eval_n: impl Fn(DVec2) -> f64,
) {
    splits.sort_by(|x, y| x.0.total_cmp(&y.0));

    let mut prev = a;
    let mut prev_n = eval_n(a);
    let min_sep2 = 1e-14;

    for &(_, p) in &*splits {
        if p.distance_squared(prev) <= min_sep2 || p.distance_squared(b) <= min_sep2 {
            continue;
        }
        let pn = eval_n(p);
        builder.emit_wall_segment(prev, p, prev_n, pn);
        prev = p;
        prev_n = pn;
    }

    builder.emit_wall_segment(prev, b, prev_n, eval_n(b));
}
