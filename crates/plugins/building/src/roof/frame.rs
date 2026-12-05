//! Frame-based roofs defined over a building's minimum-area bounding rectangle:
//! `gabled`, `half-hipped`, `skillion`, `gambrel`, `saltbox`, `double_saltbox`,
//! `quadruple_saltbox`, `round`, and `round_gabled`.
//!
//! Piecewise-linear roofs are modeled as the point-wise minimum of planes over
//! `(u, v)`. Every earcut triangle of the footprint (including holes) is clipped
//! against each plane's active cell via Sutherland-Hodgman, and every wall edge
//! is split at every plane-intersection breakpoint so walls meet roof facets
//! with zero cracks.

use core::f64::consts::PI;

use glam::DVec2;

use crate::geometry::{CleanPolygon, RoofFrame, compass_dir, earcut_rings};
use crate::mesh::BuildingMesh;
use crate::roof::{MIN_ROOF_SPAN, RoofShape};

/// Relative elevation snap tolerance for break lines so grazing edges do not
/// spawn sliver triangles.
const PLANE_EPS: f64 = 1e-9;

/// A linear height plane `n(u, v) = c + du * u + dv * v` in [`RoofFrame`] space.
#[derive(Clone, Copy, Debug)]
struct RoofPlane {
    c: f64,
    du: f64,
    dv: f64,
}

impl RoofPlane {
    #[inline]
    fn eval(&self, uv: DVec2) -> f64 {
        self.c + self.du * uv.x + self.dv * uv.y
    }
}

/// Builds a skillion (mono-pitch) roof.
///
/// When `direction_deg` is set, the roof slopes down along that exact compass
/// direction over the footprint's full projected extent along it. Otherwise it
/// slopes down toward `+frame.v` over `2 * frame.half_v`.
pub(crate) fn build_skillion(
    poly: &CleanPolygon,
    frame: RoofFrame,
    direction_deg: Option<f64>,
) -> Option<BuildingMesh> {
    let (downslope, min_proj, span) = if let Some(deg) = direction_deg {
        let dir = compass_dir(deg);
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for &p in &poly.outer.pts {
            let proj = p.dot(dir);
            lo = lo.min(proj);
            hi = hi.max(proj);
        }
        let s = hi - lo;
        if !s.is_finite() || s < MIN_ROOF_SPAN {
            return None;
        }
        (dir, lo, s)
    } else {
        let span = 2.0 * frame.half_v;
        if span < MIN_ROOF_SPAN {
            return None;
        }
        let min_proj = frame.center.dot(frame.v) - frame.half_v;
        (frame.v, min_proj, span)
    };

    let max_proj = min_proj + span;
    let grad = -downslope / span;
    let height_fn = |p: DVec2| ((max_proj - p.dot(downslope)) / span).clamp(0.0, 1.0);

    let mut mesh = BuildingMesh::default();
    let holes: Vec<Vec<DVec2>> = poly.holes.iter().map(|h| h.pts.clone()).collect();
    let all_pts: Vec<DVec2> = poly.rings().flat_map(|r| r.pts.iter().copied()).collect();
    let tris = earcut_rings(&poly.outer.pts, &holes);
    for [i0, i1, i2] in tris {
        if let (Some(&p0), Some(&p1), Some(&p2)) = (all_pts.get(i0), all_pts.get(i1), all_pts.get(i2)) {
            mesh.add_roof_triangle(
                p0,
                height_fn(p0),
                grad,
                p1,
                height_fn(p1),
                grad,
                p2,
                height_fn(p2),
                grad,
                span,
                false,
            );
        }
    }

    for ring in poly.rings() {
        let len = ring.pts.len();
        for i in 0..len {
            if ring.edge_cut[i] {
                continue;
            }
            let a = ring.pts[i];
            let b = ring.pts[(i + 1) % len];
            mesh.add_wall_segment(a, b, height_fn(a), height_fn(b), span);
        }
    }

    (!mesh.is_empty()).then_some(mesh)
}

/// Builds a frame roof for any frame-supported [`RoofShape`].
pub(crate) fn build_frame_roof(poly: &CleanPolygon, shape: RoofShape, frame: RoofFrame) -> Option<BuildingMesh> {
    let a = frame.half_u;
    let b = frame.half_v;
    if a * 2.0 < MIN_ROOF_SPAN || b * 2.0 < MIN_ROOF_SPAN {
        return None;
    }

    match shape {
        RoofShape::Gabled => {
            let planes = [RoofPlane { c: 1.0, du: 0.0, dv: -1.0 / b }, RoofPlane { c: 1.0, du: 0.0, dv: 1.0 / b }];
            build_piecewise_planes(poly, frame, &planes, b)
        }
        RoofShape::HalfHipped => {
            let inset = (b / 3.0).min(0.8 * a);
            let hip_c = 1.0 + (a - inset) / b;
            let planes = [
                RoofPlane { c: 1.0, du: 0.0, dv: -1.0 / b },
                RoofPlane { c: 1.0, du: 0.0, dv: 1.0 / b },
                RoofPlane { c: hip_c, du: -1.0 / b, dv: 0.0 },
                RoofPlane { c: hip_c, du: 1.0 / b, dv: 0.0 },
            ];
            build_piecewise_planes(poly, frame, &planes, b)
        }
        RoofShape::Gambrel => {
            let planes = [
                RoofPlane { c: 1.0, du: 0.0, dv: -0.5 / b },
                RoofPlane { c: 1.0, du: 0.0, dv: 0.5 / b },
                RoofPlane { c: 2.0, du: 0.0, dv: -2.0 / b },
                RoofPlane { c: 2.0, du: 0.0, dv: 2.0 / b },
            ];
            build_piecewise_planes(poly, frame, &planes, b)
        }
        RoofShape::Saltbox => {
            // Ridge at 0.7 of total width (2b) from front (+b) => v_ridge = -0.4b.
            // Equal slopes 1 / (1.4b) on both sides => back eave at n = 4/7.
            let run = 1.4 * b;
            let planes = [
                RoofPlane { c: b / run, du: 0.0, dv: -1.0 / run },
                RoofPlane { c: (1.0 + 0.4 * b / run), du: 0.0, dv: 1.0 / run },
            ];
            build_piecewise_planes(poly, frame, &planes, run)
        }
        RoofShape::DoubleSaltbox => {
            let run = 0.3 * b;
            let planes = [
                RoofPlane { c: 1.0, du: 0.0, dv: 0.0 },
                RoofPlane { c: b / run, du: 0.0, dv: -1.0 / run },
                RoofPlane { c: b / run, du: 0.0, dv: 1.0 / run },
            ];
            build_piecewise_planes(poly, frame, &planes, run)
        }
        RoofShape::QuadrupleSaltbox => {
            let run = 0.3 * b;
            let planes = [
                RoofPlane { c: 1.0, du: 0.0, dv: 0.0 },
                RoofPlane { c: b / run, du: 0.0, dv: -1.0 / run },
                RoofPlane { c: b / run, du: 0.0, dv: 1.0 / run },
                RoofPlane { c: a / run, du: -1.0 / run, dv: 0.0 },
                RoofPlane { c: a / run, du: 1.0 / run, dv: 0.0 },
            ];
            build_piecewise_planes(poly, frame, &planes, run)
        }
        RoofShape::Round => build_barrel(poly, frame, false),
        RoofShape::RoundGabled => build_barrel(poly, frame, true),
        _ => None,
    }
}

/// Builds a piecewise-linear concave roof defined as `n(u, v) = min_k planes[k](u, v)`.
fn build_piecewise_planes(
    poly: &CleanPolygon,
    frame: RoofFrame,
    planes: &[RoofPlane],
    run: f64,
) -> Option<BuildingMesh> {
    let mut mesh = BuildingMesh::default();
    let holes: Vec<Vec<DVec2>> = poly.holes.iter().map(|h| h.pts.clone()).collect();
    let all_pts: Vec<DVec2> = poly.rings().flat_map(|r| r.pts.iter().copied()).collect();
    let tris = earcut_rings(&poly.outer.pts, &holes);
    if tris.is_empty() {
        return None;
    }

    let mut scratch_in: Vec<DVec2> = Vec::with_capacity(16);
    let mut scratch_out: Vec<DVec2> = Vec::with_capacity(16);

    for [i0, i1, i2] in tris {
        let (Some(&p0), Some(&p1), Some(&p2)) = (all_pts.get(i0), all_pts.get(i1), all_pts.get(i2)) else {
            continue;
        };
        let tri_uv = [frame.project_uv(p0), frame.project_uv(p1), frame.project_uv(p2)];

        for (k, pk) in planes.iter().enumerate() {
            scratch_in.clear();
            scratch_in.extend_from_slice(&tri_uv);

            for (j, pj) in planes.iter().enumerate() {
                if j == k {
                    continue;
                }
                // Keep region where pk(uv) <= pj(uv) <=> (pk - pj)(uv) <= 0.
                let dc = pk.c - pj.c;
                let ddu = pk.du - pj.du;
                let ddv = pk.dv - pj.dv;
                clip_polygon_halfplane(&scratch_in, &mut scratch_out, |uv| dc + ddu * uv.x + ddv * uv.y);
                core::mem::swap(&mut scratch_in, &mut scratch_out);
                if scratch_in.len() < 3 {
                    break;
                }
            }

            if scratch_in.len() < 3 {
                continue;
            }

            let grad = frame.grad_to_tile(pk.du, pk.dv);
            let uv0 = scratch_in[0];
            let w0 = frame.unproject_uv(uv0);
            let n0 = pk.eval(uv0).clamp(0.0, 1.0);

            for idx in 1..scratch_in.len() - 1 {
                let uv1 = scratch_in[idx];
                let uv2 = scratch_in[idx + 1];
                let w1 = frame.unproject_uv(uv1);
                let w2 = frame.unproject_uv(uv2);
                let n1 = pk.eval(uv1).clamp(0.0, 1.0);
                let n2 = pk.eval(uv2).clamp(0.0, 1.0);
                mesh.add_roof_triangle(w0, n0, grad, w1, n1, grad, w2, n2, grad, run, false);
            }
        }
    }

    // Emit walls split at every break line between pairs of planes.
    let mut breaks: Vec<f64> = Vec::with_capacity(16);
    for ring in poly.rings() {
        let len = ring.pts.len();
        for i in 0..len {
            if ring.edge_cut[i] {
                continue;
            }
            let a = ring.pts[i];
            let b = ring.pts[(i + 1) % len];
            let uv_a = frame.project_uv(a);
            let uv_b = frame.project_uv(b);
            breaks.clear();
            for p_idx in 0..planes.len() {
                for q_idx in (p_idx + 1)..planes.len() {
                    let fa = planes[p_idx].eval(uv_a) - planes[q_idx].eval(uv_a);
                    let fb = planes[p_idx].eval(uv_b) - planes[q_idx].eval(uv_b);
                    let diff = fb - fa;
                    if diff.abs() > 1e-12 {
                        let t = -fa / diff;
                        if t > 1e-7 && t < 1.0 - 1e-7 {
                            let uv_t = uv_a.lerp(uv_b, t);
                            let val_pq = planes[p_idx].eval(uv_t);
                            let min_val = planes.iter().map(|pl| pl.eval(uv_t)).fold(f64::INFINITY, f64::min);
                            if (val_pq - min_val).abs() <= 1e-6 {
                                breaks.push(t);
                            }
                        }
                    }
                }
            }
            breaks.sort_by(f64::total_cmp);
            mesh.add_split_wall(a, b, &breaks, run, |p| {
                let uv = frame.project_uv(p);
                planes.iter().map(|pl| pl.eval(uv)).fold(f64::INFINITY, f64::min).clamp(0.0, 1.0)
            });
        }
    }

    (!mesh.is_empty()).then_some(mesh)
}

/// One strip of a curved barrel roof over `v in [v_lo, v_hi]` with linear
/// height interpolation between `(v_lo, n_lo)` and `(v_hi, n_hi)` and smooth
/// per-vertex `dn/dv` gradients `(g_lo, g_hi)`.
#[derive(Clone, Copy, Debug)]
struct BarrelStrip {
    v_lo: f64,
    v_hi: f64,
    n_lo: f64,
    n_hi: f64,
    g_lo: f64,
    g_hi: f64,
}

impl BarrelStrip {
    fn eval(&self, v: f64) -> (f64, f64) {
        let span = self.v_hi - self.v_lo;
        let t = if span.abs() > 1e-12 { ((v - self.v_lo) / span).clamp(0.0, 1.0) } else { 0.0 };
        let n = self.n_lo + t * (self.n_hi - self.n_lo);
        let g = self.g_lo + t * (self.g_hi - self.g_lo);
        (n.clamp(0.0, 1.0), g)
    }
}

/// Builds a `round` (semicircular barrel, 6 strips per side at 15°) or
/// `round_gabled` (equilateral pointed arch, 4 strips per side at 15° with
/// crisp ridge crease at `v = 0`).
fn build_barrel(poly: &CleanPolygon, frame: RoofFrame, pointed: bool) -> Option<BuildingMesh> {
    let b = frame.half_v;
    let strips = if pointed { build_pointed_strips(b) } else { build_round_strips(b) };
    if strips.is_empty() {
        return None;
    }

    let mut mesh = BuildingMesh::default();
    let holes: Vec<Vec<DVec2>> = poly.holes.iter().map(|h| h.pts.clone()).collect();
    let all_pts: Vec<DVec2> = poly.rings().flat_map(|r| r.pts.iter().copied()).collect();
    let tris = earcut_rings(&poly.outer.pts, &holes);
    if tris.is_empty() {
        return None;
    }

    let mut scratch_in: Vec<DVec2> = Vec::with_capacity(12);
    let mut scratch_out: Vec<DVec2> = Vec::with_capacity(12);

    for [i0, i1, i2] in tris {
        let (Some(&p0), Some(&p1), Some(&p2)) = (all_pts.get(i0), all_pts.get(i1), all_pts.get(i2)) else {
            continue;
        };
        let tri_uv = [frame.project_uv(p0), frame.project_uv(p1), frame.project_uv(p2)];

        for strip in &strips {
            scratch_in.clear();
            scratch_in.extend_from_slice(&tri_uv);
            // Clip to v >= v_lo (i.e. v_lo - v <= 0) and v <= v_hi (i.e. v - v_hi <= 0).
            clip_polygon_halfplane(&scratch_in, &mut scratch_out, |uv| strip.v_lo - uv.y);
            core::mem::swap(&mut scratch_in, &mut scratch_out);
            if scratch_in.len() < 3 {
                continue;
            }
            clip_polygon_halfplane(&scratch_in, &mut scratch_out, |uv| uv.y - strip.v_hi);
            core::mem::swap(&mut scratch_in, &mut scratch_out);
            if scratch_in.len() < 3 {
                continue;
            }

            let uv0 = scratch_in[0];
            let w0 = frame.unproject_uv(uv0);
            let (n0, gv0) = strip.eval(uv0.y);
            let g0 = frame.grad_to_tile(0.0, gv0);

            for idx in 1..scratch_in.len() - 1 {
                let uv1 = scratch_in[idx];
                let uv2 = scratch_in[idx + 1];
                let w1 = frame.unproject_uv(uv1);
                let w2 = frame.unproject_uv(uv2);
                let (n1, gv1) = strip.eval(uv1.y);
                let (n2, gv2) = strip.eval(uv2.y);
                let g1 = frame.grad_to_tile(0.0, gv1);
                let g2 = frame.grad_to_tile(0.0, gv2);
                mesh.add_roof_triangle(w0, n0, g0, w1, n1, g1, w2, n2, g2, b, false);
            }
        }
    }

    // Collect all strip break v-coordinates for wall splitting.
    let mut v_breaks: Vec<f64> = strips.iter().map(|s| s.v_lo).collect();
    if let Some(last) = strips.last() {
        v_breaks.push(last.v_hi);
    }

    let eval_strip_height = |v: f64| -> f64 {
        for strip in &strips {
            if v >= strip.v_lo - 1e-9 && v <= strip.v_hi + 1e-9 {
                return strip.eval(v).0;
            }
        }
        0.0
    };

    let mut breaks: Vec<f64> = Vec::with_capacity(v_breaks.len());
    for ring in poly.rings() {
        let len = ring.pts.len();
        for i in 0..len {
            if ring.edge_cut[i] {
                continue;
            }
            let a = ring.pts[i];
            let b_pt = ring.pts[(i + 1) % len];
            let va = frame.project_uv(a).y;
            let vb = frame.project_uv(b_pt).y;
            let dv = vb - va;
            breaks.clear();
            if dv.abs() > 1e-12 {
                for &v_cut in &v_breaks {
                    let t = (v_cut - va) / dv;
                    if t > 1e-7 && t < 1.0 - 1e-7 {
                        breaks.push(t);
                    }
                }
                breaks.sort_by(f64::total_cmp);
            }
            mesh.add_split_wall(a, b_pt, &breaks, b, |p| eval_strip_height(frame.project_uv(p).y));
        }
    }

    (!mesh.is_empty()).then_some(mesh)
}

/// 12 semicircular barrel strips (15° each, `v` from `-b` to `+b`).
fn build_round_strips(b: f64) -> Vec<BarrelStrip> {
    const STEPS: usize = 12;
    let mut strips = Vec::with_capacity(STEPS);
    // Angle `theta` from PI (at v = -b) down to 0 (at v = +b) so v increases monotonically.
    for i in 0..STEPS {
        let t0 = PI * (STEPS - i) as f64 / STEPS as f64;
        let t1 = PI * (STEPS - i - 1) as f64 / STEPS as f64;
        let v_lo = b * t0.cos();
        let v_hi = b * t1.cos();
        let n_lo = t0.sin().max(0.0);
        let n_hi = t1.sin().max(0.0);
        // Smooth analytic dn/dv = -cos(theta) / (b * sin(theta)), clamped away from vertical singularity.
        let g_lo = -t0.cos() / (b * t0.sin().max(0.12));
        let g_hi = -t1.cos() / (b * t1.sin().max(0.12));
        strips.push(BarrelStrip { v_lo, v_hi, n_lo, n_hi, g_lo, g_hi });
    }
    strips
}

/// 8 equilateral pointed-arch strips (4 per side, 15° each, crisp crease at `v = 0`).
fn build_pointed_strips(b: f64) -> Vec<BarrelStrip> {
    const HALF_STEPS: usize = 4;
    let sqrt3 = 3.0_f64.sqrt();
    let max_theta = PI / 3.0; // 60°
    let mut strips = Vec::with_capacity(HALF_STEPS * 2);

    // Back half: v in [-b, 0], arc centered at v = +b with radius 2b.
    // theta goes from 0° (at v = -b) up to 60° (at v = 0).
    for i in 0..HALF_STEPS {
        let th0 = max_theta * i as f64 / HALF_STEPS as f64;
        let th1 = max_theta * (i + 1) as f64 / HALF_STEPS as f64;
        let v_lo = b - 2.0 * b * th0.cos();
        let v_hi = b - 2.0 * b * th1.cos();
        let n_lo = (2.0 * th0.sin() / sqrt3).clamp(0.0, 1.0);
        let n_hi = (2.0 * th1.sin() / sqrt3).clamp(0.0, 1.0);
        // dn/dv = +cos(theta) / (sqrt3 * b * sin(theta))
        let g_lo = th0.cos() / (sqrt3 * b * th0.sin().max(0.12));
        let g_hi = th1.cos() / (sqrt3 * b * th1.sin().max(0.12));
        strips.push(BarrelStrip { v_lo, v_hi, n_lo, n_hi, g_lo, g_hi });
    }

    // Front half: v in [0, +b], arc centered at v = -b with radius 2b.
    // theta goes from 60° (at v = 0) down to 0° (at v = +b).
    for i in 0..HALF_STEPS {
        let th0 = max_theta * (HALF_STEPS - i) as f64 / HALF_STEPS as f64;
        let th1 = max_theta * (HALF_STEPS - i - 1) as f64 / HALF_STEPS as f64;
        let v_lo = -b + 2.0 * b * th0.cos();
        let v_hi = -b + 2.0 * b * th1.cos();
        let n_lo = (2.0 * th0.sin() / sqrt3).clamp(0.0, 1.0);
        let n_hi = (2.0 * th1.sin() / sqrt3).clamp(0.0, 1.0);
        // dn/dv = -cos(theta) / (sqrt3 * b * sin(theta))
        let g_lo = -th0.cos() / (sqrt3 * b * th0.sin().max(0.12));
        let g_hi = -th1.cos() / (sqrt3 * b * th1.sin().max(0.12));
        strips.push(BarrelStrip { v_lo, v_hi, n_lo, n_hi, g_lo, g_hi });
    }

    strips
}

/// Clips convex polygon `input` against the half-plane `eval(p) <= 0` using
/// Sutherland-Hodgman with [`PLANE_EPS`] snapping.
pub(crate) fn clip_polygon_halfplane(input: &[DVec2], output: &mut Vec<DVec2>, eval: impl Fn(DVec2) -> f64) {
    output.clear();
    let n = input.len();
    if n < 3 {
        return;
    }

    let mut prev = input[n - 1];
    let mut prev_d = eval(prev);
    let mut prev_in = prev_d <= PLANE_EPS;

    for &curr in input {
        let curr_d = eval(curr);
        let curr_in = curr_d <= PLANE_EPS;

        if curr_in {
            if !prev_in {
                let denom = prev_d - curr_d;
                if denom.abs() > 1e-18 {
                    let t = (prev_d / denom).clamp(0.0, 1.0);
                    push_dedup(output, prev.lerp(curr, t));
                }
            }
            push_dedup(output, curr);
        } else if prev_in {
            let denom = prev_d - curr_d;
            if denom.abs() > 1e-18 {
                let t = (prev_d / denom).clamp(0.0, 1.0);
                push_dedup(output, prev.lerp(curr, t));
            }
        }

        prev = curr;
        prev_d = curr_d;
        prev_in = curr_in;
    }

    while output.len() > 1 && output.first().zip(output.last()).is_some_and(|(a, b)| a.distance_squared(*b) < 1e-14) {
        output.pop();
    }
}

#[inline]
fn push_dedup(out: &mut Vec<DVec2>, p: DVec2) {
    if out.last().is_none_or(|last| last.distance_squared(p) >= 1e-14) {
        out.push(p);
    }
}
