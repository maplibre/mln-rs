//! Kinetic wavefront straight-skeleton roof builder for `hipped`, `mansard`,
//! and arm/courtyard gable-family roofs (`gabled`, `gambrel`, `half-hipped`,
//! `double_saltbox`, `quadruple_saltbox`, `round`, `round_gabled`).
//!
//! Between consecutive topological events (edge collapse, reflex split/merge, or
//! scheduled speed change), every active edge sweeps a clean trapezoid. Slabs
//! are post-processed into piecewise-linear (`hipped`, `mansard`, capped
//! saltboxes) or smooth curved (`round`, `round_gabled`) roof facets, while
//! stationary edges emit rising gable walls. Every generated skeleton mesh is
//! verified for closure before acceptance; any degenerate or over-budget input
//! returns `None` so the caller falls back cleanly.

use core::f64::consts::PI;

use glam::DVec2;

use crate::geometry::{CleanPolygon, RoofFrame, compass_dir, cross2, earcut_rings};
use crate::mesh::BuildingMesh;
use crate::roof::{RoofShape, verify_upper_closure};

/// Vertex budget across all rings of a skeleton polygon.
const MAX_SKELETON_VERTICES: usize = 192;
/// Maximum number of wavefront events before aborting and falling back.
const MAX_EVENTS: usize = 1024;
/// Minimum wavefront maximum inward run (in tile units) for a valid skeleton roof.
const MIN_SKELETON_RUN: f64 = 1.0;

/// Metadata for one original input edge of the polygon (outer or hole).
#[derive(Clone, Copy, Debug)]
struct SourceEdge {
    a: DVec2,
    b: DVec2,
    /// Unit vector along `a -> b`.
    dir: DVec2,
    /// Unit inward normal `(-dir.y, dir.x)` pointing into the building solid.
    inward: DVec2,
    /// Current inward speed (`1.0` moving, `0.0` stationary gable end).
    speed: f64,
    /// Optional time at which a stationary edge transitions to speed `1.0`.
    activate_at: Option<f64>,
    is_outer: bool,
    is_cut: bool,
}

/// Active vertex along a shrinking wavefront loop.
#[derive(Clone, Copy, Debug)]
struct WaveNode {
    pos: DVec2,
    vel: DVec2,
    /// Original edge index for the outgoing segment `this -> next`.
    edge_id: usize,
}

/// One swept slab of an active wavefront edge over `[t0, t1]`.
#[derive(Clone, Copy, Debug)]
struct SweptSlab {
    edge_id: usize,
    a0: DVec2,
    b0: DVec2,
    a1: DVec2,
    b1: DVec2,
    t0: f64,
    t1: f64,
    /// True if `edge_id` had speed `0.0` during `[t0, t1]` (vertical gable wall).
    stationary: bool,
}

/// Output of a wavefront simulation.
struct SkeletonResult {
    slabs: Vec<SweptSlab>,
    max_t: f64,
    /// Effective full roof run (`>= max_t`). Equals `max_t` when the wavefront
    /// closes naturally between real walls; increases when a surviving tile-cut
    /// edge truncates a wavefront early so cut halves preserve matching slopes.
    effective_max_t: f64,
    /// Active loops remaining if the simulation stopped at a cap time.
    cap_loops: Vec<Vec<DVec2>>,
    /// Per-edge count of distinct collapse pieces & area checks for terminal hip detection.
    edge_max_t: Vec<f64>,
    edge_disappeared_at_point: Vec<bool>,
}

/// Builds a straight-skeleton roof for `shape`. Returns `None` if the footprint
/// exceeds the vertex budget, fails numerical resolution, or fails closure.
pub(crate) fn build_skeleton_roof(
    poly: &CleanPolygon,
    shape: RoofShape,
    _frame: Option<RoofFrame>,
    direction_deg: Option<f64>,
) -> Option<BuildingMesh> {
    if poly.total_vertices() > MAX_SKELETON_VERTICES {
        return None;
    }

    let base_edges = build_source_edges(poly);
    if base_edges.len() < 3 || !base_edges.iter().any(|e| !e.is_cut) {
        return None;
    }

    // Equal-speed skeleton (with tile-cut edges held stationary at speed 0) used
    // directly for hipped/mansard/quadruple_saltbox/cut-circular profiles, and
    // as the first pass to identify terminal gable ends for gable-family arms.
    let equal_skel = run_wavefront(poly, &base_edges, None)?;
    if equal_skel.max_t < MIN_SKELETON_RUN {
        return None;
    }

    match shape {
        RoofShape::Hipped | RoofShape::Pyramidal | RoofShape::Cone => {
            let mesh = emit_linear_skeleton(poly, &base_edges, &equal_skel, equal_skel.effective_max_t, None);
            (verify_upper_closure(&mesh, poly)).then_some(mesh)
        }
        RoofShape::Mansard => {
            let mesh = emit_mansard_skeleton(poly, &base_edges, &equal_skel);
            (verify_upper_closure(&mesh, poly)).then_some(mesh)
        }
        RoofShape::Dome | RoofShape::Onion => {
            let mesh = emit_barrel_skeleton(poly, &base_edges, &equal_skel, false);
            (verify_upper_closure(&mesh, poly)).then_some(mesh)
        }
        RoofShape::QuadrupleSaltbox => {
            let cap_t = 0.3 * equal_skel.effective_max_t;
            if cap_t < 0.25 {
                return None;
            }
            let capped = run_wavefront(poly, &base_edges, Some(cap_t))?;
            let mesh = emit_capped_skeleton(poly, &base_edges, &capped, cap_t);
            (verify_upper_closure(&mesh, poly)).then_some(mesh)
        }
        RoofShape::Gabled
        | RoofShape::Gambrel
        | RoofShape::DoubleSaltbox
        | RoofShape::HalfHipped
        | RoofShape::Round
        | RoofShape::RoundGabled => {
            let terminal = find_terminal_hips(poly, &base_edges, &equal_skel, direction_deg);
            let has_terminal = terminal.iter().any(|&is_term| is_term);
            // Uncut unholed footprints with no qualifying terminal hip defer back to frame.
            // Cut footprints keep using the skeleton so cut edges remain stationary planes
            // (e.g. a middle tile of a long wing whose real ends lie in adjacent tiles).
            if !poly.is_cut && poly.holes.is_empty() && !has_terminal {
                return None;
            }

            let (arm_edges, arm_skel) = if has_terminal {
                let mut edges = base_edges.clone();
                if shape == RoofShape::HalfHipped {
                    // Half-hipped terminal ends stay stationary until `width/2 - inset`,
                    // then move inward at speed 1.
                    for (i, &is_term) in terminal.iter().enumerate() {
                        if is_term {
                            let width = edges[i].a.distance(edges[i].b);
                            let adj_len = shortest_adjacent_outer_edge(&base_edges, poly.outer.pts.len(), i);
                            let inset = (width / 6.0).min(0.4 * adj_len);
                            let delay = (0.5 * width - inset).max(0.0);
                            if delay > 1e-4 {
                                edges[i].speed = 0.0;
                                edges[i].activate_at = Some(delay);
                            }
                        }
                    }
                } else {
                    for (i, &is_term) in terminal.iter().enumerate() {
                        if is_term {
                            edges[i].speed = 0.0;
                        }
                    }
                }
                if !edges.iter().any(|e| e.speed > 0.0 || e.activate_at.is_some()) {
                    return None;
                }
                let skel = run_wavefront(poly, &edges, None)?;
                if skel.max_t < MIN_SKELETON_RUN {
                    return None;
                }
                (edges, skel)
            } else {
                (base_edges, equal_skel)
            };

            let mesh = match shape {
                RoofShape::Gabled | RoofShape::HalfHipped => {
                    emit_linear_skeleton(poly, &arm_edges, &arm_skel, arm_skel.effective_max_t, None)
                }
                RoofShape::Gambrel => emit_mansard_skeleton(poly, &arm_edges, &arm_skel),
                RoofShape::DoubleSaltbox => {
                    let cap_t = 0.3 * arm_skel.effective_max_t;
                    if cap_t < 0.25 {
                        return None;
                    }
                    let capped = run_wavefront(poly, &arm_edges, Some(cap_t))?;
                    emit_capped_skeleton(poly, &arm_edges, &capped, cap_t)
                }
                RoofShape::Round => emit_barrel_skeleton(poly, &arm_edges, &arm_skel, false),
                RoofShape::RoundGabled => emit_barrel_skeleton(poly, &arm_edges, &arm_skel, true),
                _ => return None,
            };

            (verify_upper_closure(&mesh, poly)).then_some(mesh)
        }
        _ => None,
    }
}

/// Builds the flat table of [`SourceEdge`]s for `poly` (outer edges first, then
/// hole edges in ring order).
fn build_source_edges(poly: &CleanPolygon) -> Vec<SourceEdge> {
    let mut edges = Vec::with_capacity(poly.total_vertices());
    for (ring_idx, ring) in poly.rings().enumerate() {
        let is_outer = ring_idx == 0;
        let n = ring.pts.len();
        for i in 0..n {
            let a = ring.pts[i];
            let b = ring.pts[(i + 1) % n];
            let d = b - a;
            let len = d.length();
            let dir = if len > 1e-12 { d / len } else { DVec2::X };
            let inward = DVec2::new(-dir.y, dir.x);
            let is_cut = ring.edge_cut[i];
            edges.push(SourceEdge {
                a,
                b,
                dir,
                inward,
                speed: if is_cut { 0.0 } else { 1.0 },
                activate_at: None,
                is_outer,
                is_cut,
            });
        }
    }
    edges
}

/// Identifies exterior edges whose equal-speed skeleton face is a terminal hip
/// suitable for turning into a vertical gable end on L/T/U/courtyard or cut
/// footprints.
fn find_terminal_hips(
    poly: &CleanPolygon,
    edges: &[SourceEdge],
    skel: &SkeletonResult,
    direction_deg: Option<f64>,
) -> Vec<bool> {
    let outer_n = poly.outer.pts.len();
    let mut result = vec![false; edges.len()];
    if outer_n < 4 {
        return result;
    }

    let eave_dir = direction_deg.map(compass_dir);

    for i in 0..outer_n {
        if !edges[i].is_outer || edges[i].is_cut || !skel.edge_disappeared_at_point[i] {
            continue;
        }
        let prev = (i + outer_n - 1) % outer_n;
        let next = (i + 1) % outer_n;

        // A real terminal gable end is flanked by two real (non-cut) side eaves.
        if edges[prev].is_cut || edges[next].is_cut {
            continue;
        }

        // If an explicit roof direction is set, only edges whose inward normal is
        // roughly perpendicular to the slope direction qualify as gable ends.
        if let Some(dir) = eave_dir
            && edges[i].inward.dot(dir).abs() > 0.5
        {
            continue;
        }

        // Both endpoints of edge `i` must be convex corners (cross2 > 0 in CW y-down).
        if cross2(edges[prev].dir, edges[i].dir) <= 1e-6 || cross2(edges[i].dir, edges[next].dir) <= 1e-6 {
            continue;
        }
        // Adjacent eave edges must run roughly opposite (parallel wing sides).
        if edges[prev].dir.dot(edges[next].dir) > -0.8 {
            continue;
        }
        // The edge must collapse before its side walls do, forming a single terminal triangle.
        let width = edges[i].a.distance(edges[i].b);
        let expected_t = 0.5 * width;
        if (skel.edge_max_t[i] - expected_t).abs() <= 0.15 * expected_t.max(1.0) {
            result[i] = true;
        }
    }
    result
}

fn shortest_adjacent_outer_edge(edges: &[SourceEdge], outer_n: usize, idx: usize) -> f64 {
    let prev = (idx + outer_n - 1) % outer_n;
    let next = (idx + 1) % outer_n;
    edges[prev].a.distance(edges[prev].b).min(edges[next].a.distance(edges[next].b))
}

/// Computes the velocity of the corner between incoming `prev_edge` and
/// outgoing `curr_edge`, solving `vel.dot(n_prev) = s_prev` and
/// `vel.dot(n_curr) = s_curr`.
fn corner_velocity(prev_edge: &SourceEdge, curr_edge: &SourceEdge) -> Option<DVec2> {
    let n1 = prev_edge.inward;
    let n2 = curr_edge.inward;
    let s1 = prev_edge.speed;
    let s2 = curr_edge.speed;
    let det = cross2(n1, n2);
    if det.abs() > 1e-6 {
        let vx = (s1 * n2.y - s2 * n1.y) / det;
        let vy = (n1.x * s2 - n2.x * s1) / det;
        let v = DVec2::new(vx, vy);
        if v.is_finite() {
            return Some(v);
        }
        return None;
    }
    // Nearly collinear edges.
    if n1.dot(n2) > 0.0 && (s1 - s2).abs() < 1e-6 {
        return Some(n1 * s1);
    }
    None
}

/// Runs the kinetic wavefront simulation for `poly` with initial edge speeds
/// `initial_edges`, stopping either when all loops collapse or at `stop_at`.
fn run_wavefront(poly: &CleanPolygon, initial_edges: &[SourceEdge], stop_at: Option<f64>) -> Option<SkeletonResult> {
    #[derive(Clone, Copy)]
    enum Event {
        Cap,
        Activate(usize),
        Collapse { loop_idx: usize, node_idx: usize },
        Split { src_loop: usize, src_node: usize, dst_loop: usize, dst_node: usize },
    }

    let mut edges = initial_edges.to_vec();
    let mut loops: Vec<Vec<WaveNode>> = Vec::with_capacity(1 + poly.holes.len());

    // Initialize active loops from outer ring + holes.
    let mut edge_offset = 0usize;
    for ring in poly.rings() {
        let n = ring.pts.len();
        let mut nodes = Vec::with_capacity(n);
        for i in 0..n {
            let prev_id = edge_offset + (i + n - 1) % n;
            let curr_id = edge_offset + i;
            let vel = corner_velocity(&edges[prev_id], &edges[curr_id])?;
            nodes.push(WaveNode { pos: ring.pts[i], vel, edge_id: curr_id });
        }
        loops.push(nodes);
        edge_offset += n;
    }

    let mut slabs: Vec<SweptSlab> = Vec::with_capacity(edges.len() * 4);
    let mut edge_max_t = vec![0.0_f64; edges.len()];
    let mut edge_disappeared_at_point = vec![false; edges.len()];
    let mut t_now = 0.0_f64;
    let mut effective_max_t = 0.0_f64;

    for _step in 0..MAX_EVENTS {
        loops.retain(|l| l.len() >= 3);
        if loops.is_empty() {
            break;
        }

        // 1. Find earliest event dt >= 0 across:
        //    (a) edge collapses
        //    (b) reflex vertex split/merge collisions
        //    (c) scheduled speed activations (half-hipped)
        //    (d) optional stop_at cap time
        let mut best_dt = f64::INFINITY;
        let mut best_event: Option<Event> = None;

        if let Some(cap) = stop_at {
            let dt = (cap - t_now).max(0.0);
            if dt < best_dt {
                best_dt = dt;
                best_event = Some(Event::Cap);
            }
        }

        for (eid, edge) in edges.iter().enumerate() {
            if let Some(act_t) = edge.activate_at
                && act_t > t_now + 1e-9
            {
                let dt = act_t - t_now;
                if dt < best_dt {
                    best_dt = dt;
                    best_event = Some(Event::Activate(eid));
                }
            }
        }

        // Edge collapse events.
        for (li, lp) in loops.iter().enumerate() {
            let m = lp.len();
            for i in 0..m {
                let a = lp[i];
                let b = lp[(i + 1) % m];
                let u = edges[a.edge_id].dir;
                let len0 = (b.pos - a.pos).dot(u);
                let dlen = (b.vel - a.vel).dot(u);
                if dlen < -1e-12 {
                    let dt = (-len0 / dlen).max(0.0);
                    if dt < best_dt - 1e-12 {
                        best_dt = dt;
                        best_event = Some(Event::Collapse { loop_idx: li, node_idx: i });
                    }
                }
            }
        }

        // Reflex split/merge events.
        for (src_li, src_lp) in loops.iter().enumerate() {
            let m = src_lp.len();
            for i in 0..m {
                let prev = src_lp[(i + m - 1) % m];
                let curr = src_lp[i];
                // Reflex corner in CW y-down has cross2(dir_prev, dir_curr) < 0.
                if cross2(edges[prev.edge_id].dir, edges[curr.edge_id].dir) >= -1e-7 {
                    continue;
                }
                for (dst_li, dst_lp) in loops.iter().enumerate() {
                    let dm = dst_lp.len();
                    for j in 0..dm {
                        // Skip incident edges.
                        if src_li == dst_li && (j == i || (j + 1) % dm == i) {
                            continue;
                        }
                        let u_node = dst_lp[j];
                        let w_node = dst_lp[(j + 1) % dm];
                        let dst_edge = &edges[u_node.edge_id];
                        let dist0 = (curr.pos - u_node.pos).dot(dst_edge.inward);
                        let ddist = curr.vel.dot(dst_edge.inward) - dst_edge.speed;
                        if dist0 >= -1e-5 && ddist < -1e-12 {
                            let dt = (-dist0 / ddist).max(0.0);
                            if dt >= best_dt - 1e-12 {
                                continue;
                            }
                            let hit_p = curr.pos + curr.vel * dt;
                            let u_at = u_node.pos + u_node.vel * dt;
                            let w_at = w_node.pos + w_node.vel * dt;
                            let seg_len = (w_at - u_at).dot(dst_edge.dir);
                            let proj = (hit_p - u_at).dot(dst_edge.dir);
                            if seg_len > 1e-5 && proj >= -1e-4 && proj <= seg_len + 1e-4 {
                                best_dt = dt;
                                best_event =
                                    Some(Event::Split { src_loop: src_li, src_node: i, dst_loop: dst_li, dst_node: j });
                            }
                        }
                    }
                }
            }
        }

        let event = best_event?;
        if !best_dt.is_finite() || best_dt > 1e6 {
            return None;
        }

        // 2. Advance every active loop by `best_dt` and emit swept slabs.
        let t_next = t_now + best_dt;
        if best_dt > 1e-9 {
            for lp in &mut loops {
                let m = lp.len();
                for i in 0..m {
                    let a0 = lp[i].pos;
                    let b0 = lp[(i + 1) % m].pos;
                    let a1 = a0 + lp[i].vel * best_dt;
                    let b1 = b0 + lp[(i + 1) % m].vel * best_dt;
                    let eid = lp[i].edge_id;
                    let stationary = edges[eid].speed <= 1e-9;
                    slabs.push(SweptSlab { edge_id: eid, a0, b0, a1, b1, t0: t_now, t1: t_next, stationary });
                    edge_max_t[eid] = edge_max_t[eid].max(t_next);
                }
                for node in lp.iter_mut() {
                    node.pos += node.vel * best_dt;
                }
            }
        }
        t_now = t_next;

        // 3. Apply the topological event.
        match event {
            Event::Cap => {
                let cap_loops: Vec<Vec<DVec2>> = loops.iter().map(|lp| lp.iter().map(|n| n.pos).collect()).collect();
                return Some(SkeletonResult {
                    slabs,
                    max_t: t_now,
                    effective_max_t: effective_max_t.max(t_now),
                    cap_loops,
                    edge_max_t,
                    edge_disappeared_at_point,
                });
            }
            Event::Activate(eid) => {
                edges[eid].speed = 1.0;
                edges[eid].activate_at = None;
                recompute_all_velocities(&mut loops, &edges)?;
            }
            Event::Collapse { loop_idx, node_idx } => {
                let lp = &mut loops[loop_idx];
                if node_idx < lp.len() {
                    let collapsed_eid = lp[node_idx].edge_id;
                    edge_disappeared_at_point[collapsed_eid] = true;
                }
                collapse_zero_edges(&mut loops, &edges, &mut edge_disappeared_at_point, t_now, &mut effective_max_t)?;
            }
            Event::Split { src_loop, src_node, dst_loop, dst_node } => {
                apply_split_event(&mut loops, src_loop, src_node, dst_loop, dst_node)?;
                collapse_zero_edges(&mut loops, &edges, &mut edge_disappeared_at_point, t_now, &mut effective_max_t)?;
            }
        }
    }

    if !loops.is_empty() {
        // Did not converge within event budget.
        return None;
    }

    Some(SkeletonResult {
        slabs,
        max_t: t_now,
        effective_max_t: effective_max_t.max(t_now),
        cap_loops: Vec::new(),
        edge_max_t,
        edge_disappeared_at_point,
    })
}

/// Removes collapsed edges (length <= `1e-4`), prunes zero-area anti-parallel
/// ridge hairpins, drops collapsed/zero-area loops, and recomputes velocities.
fn collapse_zero_edges(
    loops: &mut Vec<Vec<WaveNode>>,
    edges: &[SourceEdge],
    disappeared: &mut [bool],
    t_now: f64,
    effective_max_t: &mut f64,
) -> Option<()> {
    for lp in loops.iter_mut() {
        let mut changed = true;
        while changed && lp.len() >= 3 {
            changed = false;
            let m = lp.len();
            // 1. Remove zero-length edges.
            for i in 0..m {
                let next = (i + 1) % m;
                let eid = lp[i].edge_id;
                let len = (lp[next].pos - lp[i].pos).dot(edges[eid].dir);
                if len <= 1e-4 {
                    disappeared[eid] = true;
                    let mid = 0.5 * (lp[i].pos + lp[next].pos);
                    lp[next].pos = mid;
                    lp.remove(i);
                    changed = true;
                    break;
                }
            }
            if changed {
                continue;
            }
            // 2. Prune zero-area anti-parallel ridge hairpins where opposite
            //    eaves meet head-on along a ridge line or a cut boundary.
            let m = lp.len();
            for i in 0..m {
                let prev = (i + m - 1) % m;
                let next = (i + 1) % m;
                let e_prev = &edges[lp[prev].edge_id];
                let e_curr = &edges[lp[i].edge_id];
                let anti_dot = e_prev.inward.dot(e_curr.inward);
                if anti_dot < -0.9999 {
                    let prev_len = lp[prev].pos.distance(lp[i].pos);
                    let curr_len = lp[i].pos.distance(lp[next].pos);
                    let anti_det = cross2(e_prev.inward, e_curr.inward).abs();
                    // Only prune genuine zero-width foldbacks; slightly tapering
                    // opposite eaves keep sweeping down the ridge until closed.
                    if anti_det > 1e-6 && prev_len.min(curr_len) * anti_det > 1e-2 {
                        continue;
                    }
                    if (e_prev.is_cut || e_curr.is_cut) && prev_len.min(curr_len) > 1e-2 {
                        *effective_max_t = effective_max_t.max(t_now + 0.5 * prev_len.min(curr_len));
                    }
                    if (prev_len - curr_len).abs() <= 1e-3 {
                        // Exact hairpin: both back-to-back edges collapse together.
                        if prev_len <= 1e-3 {
                            disappeared[lp[prev].edge_id] = true;
                        }
                        if curr_len <= 1e-3 {
                            disappeared[lp[i].edge_id] = true;
                        }
                        // Remove higher index first to preserve lower index.
                        if i > prev {
                            lp.remove(i);
                            lp.remove(prev);
                        } else {
                            lp.remove(prev);
                            lp.remove(i);
                        }
                        changed = true;
                        break;
                    } else if prev_len < curr_len {
                        // Short incoming edge folded back along longer outgoing edge.
                        if prev_len <= 1e-3 {
                            disappeared[lp[prev].edge_id] = true;
                        }
                        lp[prev].edge_id = lp[i].edge_id;
                        lp.remove(i);
                        changed = true;
                        break;
                    }
                    // Short outgoing edge folded back along longer incoming edge.
                    if curr_len <= 1e-3 {
                        disappeared[lp[i].edge_id] = true;
                    }
                    lp.remove(i);
                    changed = true;
                    break;
                }
            }
        }
        // Drop loops collapsed to < 3 vertices, or to a sub-millitile cluster
        // with negligible area; larger thin triangles keep stepping to close.
        let pts: Vec<DVec2> = lp.iter().map(|n| n.pos).collect();
        let area = crate::geometry::signed_area_f64(&pts);
        let all_edges_tiny =
            lp.len() >= 3 && lp.iter().enumerate().all(|(i, n)| n.pos.distance(lp[(i + 1) % lp.len()].pos) <= 1e-3);
        if lp.len() < 3 || (area.abs() <= 1e-6 && all_edges_tiny) {
            let m = lp.len();
            for i in 0..m {
                let next = (i + 1) % m;
                let eid = lp[i].edge_id;
                let rem = lp[i].pos.distance(lp[next].pos);
                if rem <= 1e-3 {
                    disappeared[eid] = true;
                } else if edges[eid].is_cut {
                    *effective_max_t = effective_max_t.max(t_now + 0.5 * rem);
                }
            }
            lp.clear();
        }
    }
    loops.retain(|l| l.len() >= 3);
    recompute_all_velocities(loops, edges)
}

/// Recomputes every active corner's velocity from its incoming and outgoing edges.
fn recompute_all_velocities(loops: &mut [Vec<WaveNode>], edges: &[SourceEdge]) -> Option<()> {
    for lp in loops.iter_mut() {
        let m = lp.len();
        for i in 0..m {
            let prev_id = lp[(i + m - 1) % m].edge_id;
            let curr_id = lp[i].edge_id;
            lp[i].vel = corner_velocity(&edges[prev_id], &edges[curr_id])?;
        }
    }
    Some(())
}

/// Performs a split (same loop -> 2 loops) or merge (2 loops -> 1 loop) where
/// reflex vertex `(src_loop, src_node)` hits edge `(dst_loop, dst_node)`.
fn apply_split_event(
    loops: &mut Vec<Vec<WaveNode>>,
    src_loop: usize,
    src_node: usize,
    dst_loop: usize,
    dst_node: usize,
) -> Option<()> {
    if src_loop == dst_loop {
        let lp = loops.swap_remove(src_loop);
        let m = lp.len();
        if m < 4 {
            return None;
        }
        let hit_pos = lp[src_node].pos;
        let split_eid = lp[dst_node].edge_id;
        let v_edge_id = lp[src_node].edge_id;

        // Loop A: starts at hit_pos with outgoing edge `v_edge_id`, walks from
        // (src_node + 1) around to dst_node (inclusive, ending at hit_pos along split_eid).
        let mut loop_a = Vec::new();
        loop_a.push(WaveNode { pos: hit_pos, vel: DVec2::ZERO, edge_id: v_edge_id });
        let mut idx = (src_node + 1) % m;
        while idx != (dst_node + 1) % m {
            loop_a.push(lp[idx]);
            idx = (idx + 1) % m;
        }

        // Loop B: starts at hit_pos with outgoing edge `split_eid`, walks from
        // (dst_node + 1) around to (src_node - 1) inclusive.
        let mut loop_b = Vec::new();
        loop_b.push(WaveNode { pos: hit_pos, vel: DVec2::ZERO, edge_id: split_eid });
        let mut idx_b = (dst_node + 1) % m;
        while idx_b != src_node {
            loop_b.push(lp[idx_b]);
            idx_b = (idx_b + 1) % m;
        }

        if loop_a.len() >= 3 {
            loops.push(loop_a);
        }
        if loop_b.len() >= 3 {
            loops.push(loop_b);
        }
    } else {
        // Merge two loops (e.g. exterior and courtyard hole).
        let (hi, lo) = if src_loop > dst_loop { (src_loop, dst_loop) } else { (dst_loop, src_loop) };
        let hi_lp = loops.remove(hi);
        let lo_lp = loops.remove(lo);
        let (src_lp, dst_lp) = if src_loop > dst_loop { (hi_lp, lo_lp) } else { (lo_lp, hi_lp) };

        let hit_pos = src_lp[src_node].pos;
        let split_eid = dst_lp[dst_node].edge_id;
        let sm = src_lp.len();
        let dm = dst_lp.len();

        // Merged loop:
        // 1. hit_pos with outgoing src_lp[src_node].edge_id -> walk src_lp around to src_node - 1
        // 2. hit_pos with outgoing split_eid -> walk dst_lp from dst_node + 1 around to dst_node
        let mut merged = Vec::with_capacity(sm + dm + 1);
        merged.push(WaveNode { pos: hit_pos, vel: DVec2::ZERO, edge_id: src_lp[src_node].edge_id });
        for k in 1..sm {
            merged.push(src_lp[(src_node + k) % sm]);
        }
        merged.push(WaveNode { pos: hit_pos, vel: DVec2::ZERO, edge_id: split_eid });
        for k in 1..=dm {
            merged.push(dst_lp[(dst_node + k) % dm]);
        }
        if merged.len() >= 3 {
            loops.push(merged);
        }
    }

    Some(())
}

/// Emits a linear-slope skeleton mesh (`n(t) = t / run`) plus walls.
fn emit_linear_skeleton(
    poly: &CleanPolygon,
    edges: &[SourceEdge],
    skel: &SkeletonResult,
    run: f64,
    cap_t: Option<f64>,
) -> BuildingMesh {
    let mut mesh = BuildingMesh::default();
    let max_t = cap_t.unwrap_or(run).max(1e-6);
    let profile = |t: f64| (t / max_t).clamp(0.0, 1.0);

    for (si, slab) in skel.slabs.iter().enumerate() {
        if slab.stationary {
            continue;
        }
        let n0 = profile(slab.t0);
        let n1 = profile(slab.t1);
        let grad = edges[slab.edge_id].inward / max_t;
        let top_splits = top_edge_split_points(&skel.slabs, si);
        emit_roof_slab(&mut mesh, slab.a0, slab.b0, slab.a1, slab.b1, &top_splits, n0, n1, grad, grad, run);
    }

    emit_skeleton_walls(&mut mesh, poly, edges, &skel.slabs, profile, &[], run);
    mesh
}

/// Emits a capped skeleton mesh (`double_saltbox` / `quadruple_saltbox`) with
/// flat top cap polygons at `n = 1.0`.
fn emit_capped_skeleton(poly: &CleanPolygon, edges: &[SourceEdge], skel: &SkeletonResult, cap_t: f64) -> BuildingMesh {
    let mut mesh = emit_linear_skeleton(poly, edges, skel, cap_t, Some(cap_t));

    // Classify remaining cap loops into outer/hole groups by signed area and earcut.
    let mut outers: Vec<Vec<DVec2>> = Vec::new();
    let mut holes: Vec<Vec<DVec2>> = Vec::new();
    for lp in &skel.cap_loops {
        if lp.len() < 3 {
            continue;
        }
        let area = crate::geometry::signed_area_f64(lp);
        if area > 1e-6 {
            outers.push(lp.clone());
        } else if area < -1e-6 {
            holes.push(lp.clone());
        }
    }

    for outer in &outers {
        let local_holes: Vec<Vec<DVec2>> = holes
            .iter()
            .filter(|h| h.first().is_some_and(|&p| crate::geometry::point_in_ring(outer, p)))
            .cloned()
            .collect();
        let all_pts: Vec<DVec2> =
            outer.iter().copied().chain(local_holes.iter().flat_map(|h| h.iter().copied())).collect();
        let tris = earcut_rings(outer, &local_holes);
        mesh.add_flat_roof_tris(&all_pts, &tris, 1.0, cap_t);
    }

    mesh
}

/// Emits a two-slope mansard / gambrel skeleton mesh:
/// `n(t) = min(2t / run, 0.5 + 0.5t / run)`, splitting slabs cleanly at `t = run / 3`.
fn emit_mansard_skeleton(poly: &CleanPolygon, edges: &[SourceEdge], skel: &SkeletonResult) -> BuildingMesh {
    let mut mesh = BuildingMesh::default();
    let run = skel.effective_max_t.max(1e-6);
    let t_break = run / 3.0;
    let profile = |t: f64| (2.0 * t / run).min(0.5 + 0.5 * t / run).clamp(0.0, 1.0);

    for (si, slab) in skel.slabs.iter().enumerate() {
        if slab.stationary {
            continue;
        }

        let inward = edges[slab.edge_id].inward;
        let top_splits = top_edge_split_points(&skel.slabs, si);
        let emit_piece =
            |m: &mut BuildingMesh, a0: DVec2, b0: DVec2, a1: DVec2, b1: DVec2, splits: &[DVec2], t0: f64, t1: f64| {
                let mid_t = f64::midpoint(t0, t1);
                let slope = if mid_t <= t_break { 2.0 / run } else { 0.5 / run };
                let grad = inward * slope;
                emit_roof_slab(m, a0, b0, a1, b1, splits, profile(t0), profile(t1), grad, grad, run);
            };

        if slab.t0 < t_break - 1e-7 && slab.t1 > t_break + 1e-7 {
            let frac = (t_break - slab.t0) / (slab.t1 - slab.t0);
            let am = slab.a0.lerp(slab.a1, frac);
            let bm = slab.b0.lerp(slab.b1, frac);
            emit_piece(&mut mesh, slab.a0, slab.b0, am, bm, &[], slab.t0, t_break);
            emit_piece(&mut mesh, am, bm, slab.a1, slab.b1, &top_splits, t_break, slab.t1);
        } else {
            emit_piece(&mut mesh, slab.a0, slab.b0, slab.a1, slab.b1, &top_splits, slab.t0, slab.t1);
        }
    }

    emit_skeleton_walls(&mut mesh, poly, edges, &skel.slabs, profile, &[t_break], run);
    mesh
}

/// Emits a curved barrel (`round`: 6 bands of 15°) or pointed-arch
/// (`round_gabled`: 4 bands of 15°) skeleton roof over stationary-end arms.
fn emit_barrel_skeleton(
    poly: &CleanPolygon,
    edges: &[SourceEdge],
    skel: &SkeletonResult,
    pointed: bool,
) -> BuildingMesh {
    let mut mesh = BuildingMesh::default();
    let run = skel.effective_max_t.max(1e-6);

    // Build profile breakpoints `(t_k, n_k, dn_dt_k)` from t = 0 to t = run.
    let mut knots: Vec<(f64, f64, f64)> = Vec::new();
    if pointed {
        let sqrt3 = 3.0_f64.sqrt();
        let max_th = PI / 3.0;
        for i in 0..=4 {
            let th = max_th * f64::from(i) / 4.0;
            // Distance inward from eave: t = 2*run*(1 - cos(th)) so at 60° t = run.
            let t = 2.0 * run * (1.0 - th.cos());
            let n = (2.0 * th.sin() / sqrt3).clamp(0.0, 1.0);
            let dn_dt = th.cos() / (sqrt3 * run * th.sin().max(0.12));
            knots.push((t, n, dn_dt));
        }
    } else {
        for i in 0..=6 {
            let th = (PI * 0.5) * f64::from(i) / 6.0;
            // Distance inward from eave: t = run*(1 - cos(th)).
            let t = run * (1.0 - th.cos());
            let n = th.sin().clamp(0.0, 1.0);
            let dn_dt = th.cos() / (run * th.sin().max(0.12));
            knots.push((t, n, dn_dt));
        }
    }

    let knot_ts: Vec<f64> = knots.iter().map(|&(t, _, _)| t).collect();

    let eval_profile = |t: f64| -> (f64, f64) {
        for w in knots.windows(2) {
            let (t0, n0, g0) = w[0];
            let (t1, n1, g1) = w[1];
            if t >= t0 - 1e-7 && t <= t1 + 1e-7 {
                let f = if (t1 - t0).abs() > 1e-12 { ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 0.0 };
                return (n0 + f * (n1 - n0), g0 + f * (g1 - g0));
            }
        }
        (1.0, 0.0)
    };

    for (si, slab) in skel.slabs.iter().enumerate() {
        if slab.stationary {
            continue;
        }
        // Slice slab across all knot t-values strictly inside (slab.t0, slab.t1).
        let mut cuts = vec![slab.t0];
        for &tk in &knot_ts {
            if tk > slab.t0 + 1e-7 && tk < slab.t1 - 1e-7 {
                cuts.push(tk);
            }
        }
        cuts.push(slab.t1);
        let span = (slab.t1 - slab.t0).max(1e-12);
        let inward = edges[slab.edge_id].inward;
        let top_splits = top_edge_split_points(&skel.slabs, si);
        let last_band = cuts.len().saturating_sub(2);

        for (bi, w) in cuts.windows(2).enumerate() {
            let (ta, tb) = (w[0], w[1]);
            let fa = (ta - slab.t0) / span;
            let fb = (tb - slab.t0) / span;
            let a0 = slab.a0.lerp(slab.a1, fa);
            let b0 = slab.b0.lerp(slab.b1, fa);
            let a1 = slab.a0.lerp(slab.a1, fb);
            let b1 = slab.b0.lerp(slab.b1, fb);
            let (na, ga) = eval_profile(ta);
            let (nb, gb) = eval_profile(tb);
            let splits = if bi == last_band { top_splits.as_slice() } else { &[] };
            emit_roof_slab(&mut mesh, a0, b0, a1, b1, splits, na, nb, inward * ga, inward * gb, run);
        }
    }

    emit_skeleton_walls(&mut mesh, poly, edges, &skel.slabs, |t| eval_profile(t).0, &knot_ts, run);
    mesh
}

/// Finds any vertices of other slabs at the same time `slabs[idx].t1` that lie
/// strictly inside segment `a1 -> b1`, sorted from `a1` toward `b1`, so split
/// and merge events leave zero T-junctions on the emitted mesh.
fn top_edge_split_points(slabs: &[SweptSlab], idx: usize) -> Vec<DVec2> {
    let slab = slabs[idx];
    let edge = slab.b1 - slab.a1;
    let len_sq = edge.length_squared();
    if len_sq < 1e-8 {
        return Vec::new();
    }
    let len = len_sq.sqrt();
    let dir = edge / len;
    let mut hits: Vec<(f64, DVec2)> = Vec::new();

    for (other_idx, other) in slabs.iter().enumerate() {
        if other_idx == idx {
            continue;
        }
        let mut candidates = [None; 4];
        let mut count = 0usize;
        if (other.t1 - slab.t1).abs() <= 1e-4 {
            candidates[count] = Some(other.a1);
            count += 1;
            candidates[count] = Some(other.b1);
            count += 1;
        }
        if (other.t0 - slab.t1).abs() <= 1e-4 {
            candidates[count] = Some(other.a0);
            count += 1;
            candidates[count] = Some(other.b0);
            count += 1;
        }
        for p in candidates.into_iter().take(count).flatten() {
            let rel = p - slab.a1;
            let s = rel.dot(dir);
            if s > 1e-3 && s < len - 1e-3 {
                let perp = cross2(dir, rel).abs();
                if perp <= 1e-3 {
                    hits.push((s, slab.a1 + dir * s));
                }
            }
        }
    }

    hits.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut dedup: Vec<DVec2> = Vec::with_capacity(hits.len());
    for (_, p) in hits {
        if dedup.last().is_none_or(|last| last.distance(p) > 1e-3) {
            dedup.push(p);
        }
    }
    dedup
}

/// Emits triangles covering a swept roof trapezoid `[a0, b0, b1, a1]`,
/// splitting its top edge `a1 -> b1` at any interior `top_splits` to eliminate
/// T-junctions at skeleton split/merge events.
#[expect(clippy::too_many_arguments, reason = "explicit trapezoid corners and gradients")]
fn emit_roof_slab(
    mesh: &mut BuildingMesh,
    a0: DVec2,
    b0: DVec2,
    a1: DVec2,
    b1: DVec2,
    top_splits: &[DVec2],
    n0: f64,
    n1: f64,
    g0: DVec2,
    g1: DVec2,
    run: f64,
) {
    let top_collapsed = a1.distance_squared(b1) < 1e-10;
    let bot_collapsed = a0.distance_squared(b0) < 1e-10;
    if bot_collapsed && top_collapsed {
        return;
    }
    if top_collapsed {
        let apex = 0.5 * (a1 + b1);
        mesh.add_roof_triangle(a0, n0, g0, b0, n0, g0, apex, n1, g1, run, false);
    } else if bot_collapsed {
        let base = 0.5 * (a0 + b0);
        let mut prev = a1;
        for &mid in top_splits {
            mesh.add_roof_triangle(base, n0, g0, mid, n1, g1, prev, n1, g1, run, false);
            prev = mid;
        }
        mesh.add_roof_triangle(base, n0, g0, b1, n1, g1, prev, n1, g1, run, false);
    } else if top_splits.is_empty() {
        mesh.add_roof_quad(a0, b0, b1, a1, n0, n1, g0, g1, run);
    } else {
        // Fan cleanly from a0 across [b0, b1, ...top_splits.rev(), a1].
        mesh.add_roof_triangle(a0, n0, g0, b0, n0, g0, b1, n1, g1, run, false);
        let mut prev = b1;
        for &mid in top_splits.iter().rev() {
            mesh.add_roof_triangle(a0, n0, g0, prev, n1, g1, mid, n1, g1, run, false);
            prev = mid;
        }
        mesh.add_roof_triangle(a0, n0, g0, prev, n1, g1, a1, n1, g1, run, false);
    }
}

/// Emits all exterior and courtyard walls for a skeleton roof.
///
/// Moving eave edges receive a single wall up to `n = 0`. Stationary gable
/// edges collect their exact rising roofline vertices from their stationary
/// slabs (including any `extra_ts` profile breakpoints such as mansard knees or
/// barrel strip knots) and emit one contiguous crack-free wall strip from
/// `base` up to the gable roofline.
fn emit_skeleton_walls(
    mesh: &mut BuildingMesh,
    poly: &CleanPolygon,
    edges: &[SourceEdge],
    slabs: &[SweptSlab],
    n_of_t: impl Fn(f64) -> f64,
    extra_ts: &[f64],
    run: f64,
) {
    let mut eid = 0usize;
    for ring in poly.rings() {
        let len = ring.pts.len();
        for _i in 0..len {
            let edge = &edges[eid];
            if !edge.is_cut {
                let stationary_slabs: Vec<&SweptSlab> =
                    slabs.iter().filter(|s| s.edge_id == eid && s.stationary).collect();
                if stationary_slabs.is_empty() {
                    mesh.add_wall_segment(edge.a, edge.b, 0.0, 0.0, run);
                } else {
                    // Collect all roofline profile points `(s_along_edge, pos, n)` along edge `a -> b`.
                    let edge_len = edge.a.distance(edge.b);
                    let mut profile_pts: Vec<(f64, DVec2, f64)> = Vec::new();
                    profile_pts.push((0.0, edge.a, 0.0));
                    profile_pts.push((edge_len, edge.b, 0.0));

                    for slab in &stationary_slabs {
                        let mut ts = vec![slab.t0, slab.t1];
                        for &tk in extra_ts {
                            if tk > slab.t0 + 1e-7 && tk < slab.t1 - 1e-7 {
                                ts.push(tk);
                            }
                        }
                        let span = (slab.t1 - slab.t0).max(1e-12);
                        for &t in &ts {
                            let f = ((t - slab.t0) / span).clamp(0.0, 1.0);
                            let pa = slab.a0.lerp(slab.a1, f);
                            let pb = slab.b0.lerp(slab.b1, f);
                            let n = n_of_t(t);
                            profile_pts.push(((pa - edge.a).dot(edge.dir), pa, n));
                            profile_pts.push(((pb - edge.a).dot(edge.dir), pb, n));
                        }
                    }

                    // Sort along the edge and keep the highest `n` at coincident positions.
                    profile_pts.sort_by(|x, y| x.0.total_cmp(&y.0));
                    let mut merged: Vec<(f64, DVec2, f64)> = Vec::with_capacity(profile_pts.len());
                    for (s, p, n) in profile_pts {
                        if let Some(last) = merged.last_mut()
                            && (s - last.0).abs() <= 1e-4
                        {
                            if n > last.2 {
                                last.2 = n;
                            }
                        } else {
                            merged.push((s, p, n));
                        }
                    }

                    for w in merged.windows(2) {
                        mesh.add_wall_segment(w[0].1, w[1].1, w[0].2, w[1].2, run);
                    }
                }
            }
            eid += 1;
        }
    }
}
