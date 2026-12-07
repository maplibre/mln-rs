//! Model B: unweighted straight-skeleton roofs (`Hipped`, `Mansard`) and
//! skeleton-guided inscribed-circle search for radial roofs.

use geo_straight_skeleton::Skeleton;
use glam::DVec2;

use super::geometry::{CleanPolygon, cmp_dvec2, signed_distance_to_polygon, triangulate_ring};
use super::{BuildingMesh, MeshBuilder};

/// Minimum skeleton peak offset (`max_t`) in tile units required to emit a skeleton roof.
const MIN_SKELETON_T: f64 = 1.0;

/// Builds the unweighted straight skeleton of `poly` in anchor-local tile coordinates.
fn build_skeleton(poly: &CleanPolygon) -> Option<Skeleton> {
    let mut rings: Vec<Vec<[f64; 2]>> = Vec::with_capacity(1 + poly.holes.len());
    rings.push(poly.outer.pts.iter().map(|p| [p.x, p.y]).collect());
    for hole in &poly.holes {
        rings.push(hole.pts.iter().map(|p| [p.x, p.y]).collect());
    }
    Skeleton::build(&rings).ok()
}

/// Builds a `Hipped` (`mansard == false`) or `Mansard` (`mansard == true`) roof mesh
/// from the polygon's unweighted straight skeleton.
///
/// Returns `None` if the skeleton fails or has `max_t < 1.0`, so the caller falls back
/// to a flat roof.
pub(crate) fn build_skeleton_mesh(poly: &CleanPolygon, mansard: bool) -> Option<BuildingMesh> {
    let sk = build_skeleton(poly)?;
    let max_t = sk.vertices.iter().map(|v| v[2]).fold(0.0_f64, f64::max);
    if !max_t.is_finite() || max_t < MIN_SKELETON_T {
        return None;
    }

    let mut builder = MeshBuilder::new(poly.anchor, max_t);
    let t_break = max_t / 3.0;
    let mut face_pts: Vec<DVec2> = Vec::new();
    let mut face_ts: Vec<f64> = Vec::new();

    for face in &sk.faces {
        if face.vertices.len() < 3 {
            continue;
        }
        let (Some(&vs), Some(&ve)) = (sk.vertices.get(face.edge.0), sk.vertices.get(face.edge.1)) else {
            continue;
        };
        let p_s = DVec2::new(vs[0], vs[1]);
        let p_e = DVec2::new(ve[0], ve[1]);
        let d_raw = p_e - p_s;
        let d_len = d_raw.length();
        if d_len <= 1e-12 {
            continue;
        }
        let d = d_raw / d_len;
        let mut inward = DVec2::new(-d.y, d.x);

        face_pts.clear();
        face_ts.clear();
        let mut valid = true;
        for &idx in &face.vertices {
            let Some(&v) = sk.vertices.get(idx) else {
                valid = false;
                break;
            };
            face_pts.push(DVec2::new(v[0], v[1]));
            face_ts.push(v[2]);
        }
        if !valid || face_pts.len() < 3 {
            continue;
        }

        // Verify `inward` points into the face using the vertex farthest from the input edge.
        let mut max_proj = 0.0_f64;
        for &p in &face_pts {
            let proj = (p - p_s).dot(inward);
            if proj.abs() > max_proj.abs() {
                max_proj = proj;
            }
        }
        if max_proj < 0.0 {
            inward = -inward;
        }

        let tris = triangulate_ring(&face_pts);
        if mansard {
            let grad_lower = inward * (2.0 / max_t);
            let grad_upper = inward * (0.5 / max_t);
            for [i0, i1, i2] in tris {
                emit_mansard_tri(
                    &mut builder,
                    [face_pts[i0], face_pts[i1], face_pts[i2]],
                    [face_ts[i0], face_ts[i1], face_ts[i2]],
                    max_t,
                    t_break,
                    grad_lower,
                    grad_upper,
                );
            }
        } else {
            let grad = inward / max_t;
            for [i0, i1, i2] in tris {
                let pts = [face_pts[i0], face_pts[i1], face_pts[i2]];
                let ns = [
                    (face_ts[i0] / max_t).clamp(0.0, 1.0),
                    (face_ts[i1] / max_t).clamp(0.0, 1.0),
                    (face_ts[i2] / max_t).clamp(0.0, 1.0),
                ];
                builder.emit_flat_roof_tri(pts, ns, grad);
            }
        }
    }

    builder.emit_eave_walls(poly, 0.0);
    Some(builder.finish())
}

/// Evaluates the two-slope mansard height profile `min(2*t/max_t, 0.5 + 0.5*t/max_t)`.
#[inline]
fn mansard_n(t: f64, max_t: f64) -> f64 {
    let r = (t / max_t).clamp(0.0, 1.0);
    (2.0 * r).min(0.5 + 0.5 * r)
}

/// Interpolates the crossing point where `t == t_break` along edge `a -> b` using
/// canonical endpoint ordering so adjacent skeleton faces split shared arcs identically.
fn interp_scalar_edge(a: DVec2, ta: f64, b: DVec2, tb: f64, t_break: f64) -> DVec2 {
    let (p_lo, t_lo, p_hi, t_hi) = if cmp_dvec2(a, b).is_le() { (a, ta, b, tb) } else { (b, tb, a, ta) };
    let denom = t_hi - t_lo;
    if denom.abs() <= 1e-24 {
        return 0.5 * (p_lo + p_hi);
    }
    let frac = ((t_break - t_lo) / denom).clamp(0.0, 1.0);
    p_lo + (p_hi - p_lo) * frac
}

/// Splits a skeleton face triangle along the isoline `t == t_break` and emits lower
/// and upper mansard triangles with their respective slope gradients.
fn emit_mansard_tri(
    builder: &mut MeshBuilder,
    pts: [DVec2; 3],
    ts: [f64; 3],
    max_t: f64,
    t_break: f64,
    grad_lower: DVec2,
    grad_upper: DVec2,
) {
    let has_above = ts.iter().any(|&t| t > t_break);
    let has_below = ts.iter().any(|&t| t < t_break);

    if !has_above {
        let ns = [mansard_n(ts[0], max_t), mansard_n(ts[1], max_t), mansard_n(ts[2], max_t)];
        builder.emit_flat_roof_tri(pts, ns, grad_lower);
        return;
    }
    if !has_below {
        let ns = [mansard_n(ts[0], max_t), mansard_n(ts[1], max_t), mansard_n(ts[2], max_t)];
        builder.emit_flat_roof_tri(pts, ns, grad_upper);
        return;
    }

    let mut lower: Vec<(DVec2, f64)> = Vec::with_capacity(4);
    let mut upper: Vec<(DVec2, f64)> = Vec::with_capacity(4);

    for i in 0..3 {
        let j = (i + 1) % 3;
        let (pa, ta) = (pts[i], ts[i]);
        let (pb, tb) = (pts[j], ts[j]);

        if ta <= t_break {
            lower.push((pa, ta));
        }
        if ta >= t_break {
            upper.push((pa, ta));
        }
        if (ta < t_break && tb > t_break) || (ta > t_break && tb < t_break) {
            let mid = interp_scalar_edge(pa, ta, pb, tb, t_break);
            lower.push((mid, t_break));
            upper.push((mid, t_break));
        }
    }

    if lower.len() >= 3 {
        let (p0, t0) = lower[0];
        let n0 = mansard_n(t0, max_t);
        for m in 1..lower.len() - 1 {
            let (p1, t1) = lower[m];
            let (p2, t2) = lower[m + 1];
            builder.emit_flat_roof_tri([p0, p1, p2], [n0, mansard_n(t1, max_t), mansard_n(t2, max_t)], grad_lower);
        }
    }

    if upper.len() >= 3 {
        let (p0, t0) = upper[0];
        let n0 = mansard_n(t0, max_t);
        for m in 1..upper.len() - 1 {
            let (p1, t1) = upper[m];
            let (p2, t2) = upper[m + 1];
            builder.emit_flat_roof_tri([p0, p1, p2], [n0, mansard_n(t1, max_t), mansard_n(t2, max_t)], grad_upper);
        }
    }
}

/// Finds a large inscribed circle `(center, radius)` inside `poly` by evaluating exact
/// signed distance at `frame_center`, every interior straight-skeleton node (`time > 0`),
/// and every interior skeleton arc midpoint.
///
/// Tie-breaks deterministically: larger distance, then `frame_center` / ridge midpoint
/// over skeleton nodes, then lexicographical `(x, y)` coordinates.
pub(crate) fn find_inscribed_circle(poly: &CleanPolygon, frame_center: DVec2) -> Option<(DVec2, f64)> {
    const DIST_TIE_EPS: f64 = 1e-9;

    // Priority: 2 = frame_center, 1 = ridge arc midpoint, 0 = skeleton node.
    let mut best: Option<(DVec2, f64, u8)> = None;

    let mut consider = |pt: DVec2, prio: u8| {
        if !pt.x.is_finite() || !pt.y.is_finite() {
            return;
        }
        let dist = signed_distance_to_polygon(pt, poly);
        if !dist.is_finite() || dist <= 0.0 {
            return;
        }
        let better = match best {
            None => true,
            Some((b_pt, b_dist, b_prio)) => {
                if dist > b_dist + DIST_TIE_EPS {
                    true
                } else if (dist - b_dist).abs() <= DIST_TIE_EPS {
                    prio > b_prio || (prio == b_prio && cmp_dvec2(pt, b_pt).is_lt())
                } else {
                    false
                }
            }
        };
        if better {
            best = Some((pt, dist, prio));
        }
    };

    consider(frame_center, 2);

    if let Some(sk) = build_skeleton(poly) {
        for &v in &sk.vertices {
            if v[2] > 0.0 {
                consider(DVec2::new(v[0], v[1]), 0);
            }
        }
        for (a, b) in sk.arcs() {
            if let (Some(&va), Some(&vb)) = (sk.vertices.get(a), sk.vertices.get(b))
                && va[2] > 0.0
                && vb[2] > 0.0
            {
                let mid = DVec2::new(f64::midpoint(va[0], vb[0]), f64::midpoint(va[1], vb[1]));
                consider(mid, 1);
            }
        }
    }

    best.map(|(pt, dist, _)| (pt, dist))
}
