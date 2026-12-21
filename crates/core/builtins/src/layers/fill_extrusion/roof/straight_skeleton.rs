//! Straight skeleton of simple 2D polygons with optional holes, adapted from
//! `geo-straight-skeleton` (MIT, Copyright (c) 2026 Arinko Inc.; see
//! `LICENSE-MIT`).
//!
//! Coordinates are normalized to `[0, 1]`, rings are oriented CCW (outer) and
//! CW (holes) so each edge's inward normal is `d.perp()`, and the offset
//! wavefront advances via an indexed binary min-heap of edge-collapse and
//! reflex-split events. Every event is resolved by local surgery and parallel
//! zero-width edge zipping, then faces are assembled into flat CSR buffers in
//! [`SkeletonOut`]. All working buffers live on [`WavefrontSolver`] and are
//! reused across polygons (trimmed back if a huge polygon spikes capacity).

use std::f64::consts::{PI, TAU};

use glam::DVec2;

/// Position tolerance in normalized `[0, 1]` coordinates.
const EPS_P: f64 = 1e-12;
/// Coincident-vertex tolerance for rings touching at a shared corner.
const DUP_EPS: f64 = 1e-12;
/// Minimum normalized clearance between non-adjacent edges that do not share a
/// canonical vertex; narrower gaps are rejected as touching/non-simple.
const TOUCH_EPS: f64 = 1e-9;
/// Largest collection radius an inconsistent surgery may widen to.
const EPS_P_MAX: f64 = 1e-7;
/// Time tolerance used when merging simultaneous skeleton nodes.
const EPS_T: f64 = 1e-12;
/// Interior sectors narrower than this are treated as zero-width (zipped).
const EPS_ANG: f64 = 1e-10;
/// Minimum `|det|` of the three-line intersection system.
const EPS_DET: f64 = 1e-6;
/// Margin above `π` to classify a vertex as reflex.
const EPS_REFLEX: f64 = 1e-12;
/// An inconsistent new vertex whose rays are closer than this (radians) is
/// closed as a sliver.
const SLIVER: f64 = 1e-3;
/// Minimum normalized edge length accepted by the solver.
const MIN_EDGE_LEN: f64 = 1e-9;
/// Threshold above which persistent scratch vectors are shrunk after a build
/// so a single huge polygon does not pin megabytes per worker thread.
const SCRATCH_CAP_LIMIT: usize = 4096;

const NONE: u32 = u32::MAX;

/// Allowed difference between a trajectory time estimate and the exact
/// three-line intersection time over an interval `dt`.
#[inline]
fn time_slack(dt: f64) -> f64 {
    1e-7 + 1e-3 * dt.abs()
}

/// Counter-clockwise angle from `a` to `b`, in `[0, 2π)`.
#[inline]
fn ccw_angle(a: DVec2, b: DVec2) -> f64 {
    let ang = a.perp_dot(b).atan2(a.dot(b));
    if ang < 0.0 { ang + TAU } else { ang }
}

/// Angle of `v` in `[0, 2π)`.
#[inline]
fn vec_angle(v: DVec2) -> f64 {
    let ang = v.y.atan2(v.x);
    if ang < 0.0 { ang + TAU } else { ang }
}

#[inline]
fn trim_vec<T>(v: &mut Vec<T>, limit: usize) {
    if v.capacity() > limit {
        v.clear();
        v.shrink_to(limit);
    }
}

/// Indexed binary min-heap with at most one entry per slot. Even slots (edge
/// collapses) pop before odd slots (split events) at identical times.
#[derive(Default)]
struct EventQueue {
    heap: Vec<(f64, u32)>,
    /// `slot -> heap index + 1` (`0` = not queued).
    pos: Vec<u32>,
}

#[inline]
fn queue_less(a: (f64, u32), b: (f64, u32)) -> bool {
    a.0 < b.0 || (a.0 == b.0 && (a.1 & 1, a.1) < (b.1 & 1, b.1))
}

impl EventQueue {
    fn clear(&mut self) {
        for &(_, slot) in &self.heap {
            if let Some(entry) = self.pos.get_mut(slot as usize) {
                *entry = 0;
            }
        }
        self.heap.clear();
    }

    fn trim(&mut self, limit: usize) {
        self.clear();
        trim_vec(&mut self.heap, limit);
        trim_vec(&mut self.pos, limit * 2);
    }

    fn set(&mut self, slot: u32, time: f64) {
        let s = slot as usize;
        if s >= self.pos.len() {
            self.pos.resize(s + 1, 0);
        }
        let p = self.pos[s];
        if p == 0 {
            let i = self.heap.len();
            self.heap.push((time, slot));
            self.pos[s] = i as u32 + 1;
            self.sift_up(i);
        } else {
            let i = p as usize - 1;
            let old = self.heap[i].0;
            self.heap[i].0 = time;
            if time < old {
                self.sift_up(i);
            } else {
                self.sift_down(i);
            }
        }
    }

    fn remove(&mut self, slot: u32) {
        let s = slot as usize;
        let Some(&p) = self.pos.get(s) else { return };
        if p == 0 {
            return;
        }
        let i = p as usize - 1;
        self.pos[s] = 0;
        let Some(last) = self.heap.pop() else { return };
        if i < self.heap.len() {
            self.heap[i] = last;
            self.pos[last.1 as usize] = i as u32 + 1;
            self.sift_up(i);
            let j = self.pos[last.1 as usize] as usize - 1;
            self.sift_down(j);
        }
    }

    fn pop(&mut self) -> Option<(f64, u32)> {
        let top = *self.heap.first()?;
        self.remove(top.1);
        Some(top)
    }

    fn sift_up(&mut self, mut i: usize) {
        while i > 0 {
            let parent = (i - 1) / 2;
            if queue_less(self.heap[i], self.heap[parent]) {
                self.swap(i, parent);
                i = parent;
            } else {
                break;
            }
        }
    }

    fn sift_down(&mut self, mut i: usize) {
        let n = self.heap.len();
        loop {
            let left = 2 * i + 1;
            let right = left + 1;
            let mut smallest = i;
            if left < n && queue_less(self.heap[left], self.heap[smallest]) {
                smallest = left;
            }
            if right < n && queue_less(self.heap[right], self.heap[smallest]) {
                smallest = right;
            }
            if smallest == i {
                break;
            }
            self.swap(i, smallest);
            i = smallest;
        }
    }

    #[inline]
    fn swap(&mut self, i: usize, j: usize) {
        self.heap.swap(i, j);
        self.pos[self.heap[i].1 as usize] = i as u32 + 1;
        self.pos[self.heap[j].1 as usize] = j as u32 + 1;
    }
}

#[inline]
const fn eslot(piece: u32) -> u32 {
    2 * piece
}

#[inline]
const fn sslot(vert: u32) -> u32 {
    2 * vert + 1
}

/// Supporting line of an input edge: `n · p = c + t` at offset depth `t`.
#[derive(Clone, Copy)]
struct Line {
    d: DVec2,
    n: DVec2,
    c: f64,
}

#[derive(Clone, Copy)]
struct Vert {
    pos: DVec2,
    t0: f64,
    vel: DVec2,
    in_p: u32,
    out_p: u32,
    node: u32,
    sigma: f64,
    alive: bool,
    zip: bool,
    alive_idx: u32,
    /// Index in `reflex` / `reflex_kin` / `reflex_best`, or `NONE` if convex.
    reflex_idx: u32,
    split_line: u32,
    mark: u32,
    visit: u32,
}

#[derive(Clone, Copy)]
struct Piece {
    line: u32,
    start: u32,
    end: u32,
    alive: bool,
    alive_idx: u32,
    /// Intrusive singly-linked list of live pieces belonging to `line`.
    line_next: u32,
    mark: u32,
    modified: u32,
}

#[derive(Clone, Copy)]
struct Node {
    pos: DVec2,
    t: f64,
}

#[derive(Clone, Copy)]
struct Arc {
    a: u32,
    b: u32,
    left: u32,
    right: u32,
}

#[derive(Clone, Copy)]
enum Hit {
    Interior(u32),
    Vertex(u32),
    Nothing,
}

#[derive(Clone, Copy)]
struct Pass {
    in_p: u32,
    out_p: u32,
    sigma: f64,
    single: bool,
    split: bool,
}

#[derive(Clone, Copy)]
struct Ray {
    ang: f64,
    is_in: bool,
    pass: usize,
    cluster: u32,
    /// Position after the gap-aligned rotation, used as a deterministic
    /// tie-breaker for `sort_unstable_by` within each angular cluster.
    order: u32,
}

/// Reusable working buffers for [`WavefrontSolver::build_plan`] and
/// [`WavefrontSolver::surgery`].
#[derive(Default)]
struct PlanBuf {
    st: u32,
    vs: Vec<u32>,
    passes: Vec<Pass>,
    pairs: Vec<(usize, usize, bool)>,
    dead_verts: Vec<u32>,
    dead_pieces: Vec<u32>,
    whole_cycles: bool,
    consistent: bool,
}

impl PlanBuf {
    fn clear(&mut self) {
        self.vs.clear();
        self.passes.clear();
        self.pairs.clear();
        self.dead_verts.clear();
        self.dead_pieces.clear();
        self.whole_cycles = false;
        self.consistent = true;
    }

    fn is_noop(&self) -> bool {
        !self.whole_cycles && self.pairs.iter().all(|&(a, b, _)| a == b && self.passes[a].single)
    }

    fn trim(&mut self, limit: usize) {
        trim_vec(&mut self.vs, limit);
        trim_vec(&mut self.passes, limit);
        trim_vec(&mut self.pairs, limit);
        trim_vec(&mut self.dead_verts, limit);
        trim_vec(&mut self.dead_pieces, limit);
    }
}

/// Reusable working buffers for face assembly.
#[derive(Default)]
struct FaceAssembler {
    half: Vec<(u32, u32, u32)>,
    first: Vec<usize>,
    used: Vec<bool>,
}

impl FaceAssembler {
    fn trim(&mut self, limit: usize) {
        trim_vec(&mut self.half, limit);
        trim_vec(&mut self.first, limit);
        trim_vec(&mut self.used, limit);
    }
}

/// Flat CSR straight-skeleton result: vertices as `[x, y, depth]` (input
/// corners first at depth `0.0`) and one face per input edge.
#[derive(Default)]
pub(super) struct SkeletonOut {
    pub(super) vertices: Vec<[f64; 3]>,
    pub(super) face_edges: Vec<(usize, usize)>,
    pub(super) face_verts: Vec<usize>,
    pub(super) face_ranges: Vec<(usize, usize)>,
}

impl SkeletonOut {
    pub(super) fn clear(&mut self) {
        self.vertices.clear();
        self.face_edges.clear();
        self.face_verts.clear();
        self.face_ranges.clear();
    }

    #[inline]
    pub(super) fn face_count(&self) -> usize {
        self.face_edges.len()
    }

    #[inline]
    pub(super) fn face_edge(&self, k: usize) -> Option<(usize, usize)> {
        self.face_edges.get(k).copied()
    }

    #[inline]
    pub(super) fn face_vertices(&self, k: usize) -> Option<&[usize]> {
        let &(start, end) = self.face_ranges.get(k)?;
        self.face_verts.get(start..end)
    }
}

/// Segment entry for the x-sorted sweep simplicity check.
#[derive(Clone, Copy)]
struct SweepSeg {
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    a: DVec2,
    b: DVec2,
    ia: u32,
    ib: u32,
    ring: u32,
    edge: u32,
    ring_len: u32,
}

#[derive(Clone, Copy)]
enum Forced<'a> {
    Slice(&'a [u32]),
    Touch(usize, usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlanResult {
    Ready,
    Empty,
    Corrupt,
}

#[inline]
fn point_in_ring(p: DVec2, ring: &[DVec2]) -> bool {
    let mut inside = false;
    let n = ring.len();
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if p.x < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Squared distance from `p` to the closed segment `u..v`.
#[inline]
fn point_seg_dist2(p: DVec2, u: DVec2, v: DVec2) -> f64 {
    let ab = v - u;
    let len2 = ab.length_squared();
    let t = if len2 > 0.0 { ((p - u).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    p.distance_squared(u + ab * t)
}

/// Whether two segments cross properly or touch/overlap within normalized
/// tolerance. Proper crossings use strict sign opposition so short crossing
/// segments cannot fall into a gap between orientation and distance tolerances.
#[inline]
fn segs_intersect_or_touch(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> bool {
    let o1 = (b - a).perp_dot(c - a);
    let o2 = (b - a).perp_dot(d - a);
    let o3 = (d - c).perp_dot(a - c);
    let o4 = (d - c).perp_dot(b - c);
    if ((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0)) && ((o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0)) {
        return true;
    }
    let e2 = TOUCH_EPS * TOUCH_EPS;
    point_seg_dist2(c, a, b) <= e2
        || point_seg_dist2(d, a, b) <= e2
        || point_seg_dist2(a, c, d) <= e2
        || point_seg_dist2(b, c, d) <= e2
}

fn find_root(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        let p = parent[x as usize];
        parent[x as usize] = parent[p as usize];
        x = p;
    }
    x
}

/// Reusable straight-skeleton wavefront solver.
///
/// Hot scan arrays (`alive_kin`, `alive_piece_nc`, `reflex_kin`, `reflex_best`)
/// mirror `alive_verts`, `alive_pieces`, and `reflex` in lockstep via
/// swap-remove in `push_vert`, `kill_vert`, `new_piece`, `kill_piece`,
/// `set_split`, and `zip`.
#[derive(Default)]
pub(super) struct WavefrontSolver {
    /// Normalized input points, one ring after another.
    norm_pts: Vec<DVec2>,
    ring_ranges: Vec<(usize, usize)>,
    ring_forward: Vec<bool>,
    sweep_segs: Vec<SweepSeg>,
    /// Canonical input vertex representative for vertices touching at a corner.
    canon: Vec<u32>,
    touch_order: Vec<u32>,
    touch_members: Vec<u32>,
    touch_ranges: Vec<(usize, usize)>,

    lines: Vec<Line>,
    line_head: Vec<u32>,
    verts: Vec<Vert>,
    pieces: Vec<Piece>,

    alive_verts: Vec<u32>,
    alive_kin: Vec<[f64; 5]>,
    alive_pieces: Vec<u32>,
    alive_piece_nc: Vec<[f64; 3]>,

    reflex: Vec<u32>,
    reflex_kin: Vec<[f64; 5]>,
    reflex_best: Vec<f64>,

    queue: EventQueue,
    nodes: Vec<Node>,
    n_input: usize,
    arcs: Vec<Arc>,
    now: f64,
    stamp: u32,

    zips: Vec<u32>,
    modified: Vec<u32>,
    new_verts: Vec<u32>,

    plan: PlanBuf,
    prev_plan: PlanBuf,
    rays: Vec<Ray>,
    stack: Vec<usize>,
    lone_in: Vec<usize>,
    collide_order: Vec<(f64, usize)>,

    assembler: FaceAssembler,
}

impl WavefrontSolver {
    /// Builds the straight skeleton of the polygon whose rings sit contiguously
    /// in `points` ending at each index in `ring_ends` (outer ring first, then
    /// any holes, without repeated closing vertices) into `out`. Returns
    /// `false` if the input is degenerate, non-simple, or fails to close.
    pub(super) fn build(&mut self, points: &[DVec2], ring_ends: &[usize], out: &mut SkeletonOut) -> bool {
        let ok = self.build_inner(points, ring_ends, out);
        self.trim_oversized_scratch();
        ok
    }

    fn build_inner(&mut self, points: &[DVec2], ring_ends: &[usize], out: &mut SkeletonOut) -> bool {
        out.clear();
        if ring_ends.is_empty() {
            return false;
        }

        // Validate ring lengths and compute bounding box.
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut start = 0usize;
        for &end in ring_ends {
            if end < start + 3 || end > points.len() {
                return false;
            }
            for &p in &points[start..end] {
                if !p.x.is_finite() || !p.y.is_finite() {
                    return false;
                }
                min_x = min_x.min(p.x);
                min_y = min_y.min(p.y);
                max_x = max_x.max(p.x);
                max_y = max_y.max(p.y);
            }
            start = end;
        }
        let scale = (max_x - min_x).max(max_y - min_y);
        if !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let inv_scale = 1.0 / scale;

        // Normalize points once and verify each ring has non-zero area and
        // non-degenerate edges before validating simplicity or populating state.
        self.norm_pts.clear();
        self.ring_ranges.clear();
        self.ring_forward.clear();
        start = 0;
        for (ring_idx, &end) in ring_ends.iter().enumerate() {
            let n = end - start;
            let norm_start = self.norm_pts.len();
            self.norm_pts.extend(
                points[start..end].iter().map(|p| DVec2::new((p.x - min_x) * inv_scale, (p.y - min_y) * inv_scale)),
            );
            let ring = &self.norm_pts[norm_start..norm_start + n];
            let mut area2 = 0.0;
            for j in 0..n {
                let a = ring[j];
                let b = ring[(j + 1) % n];
                let len2 = (b - a).length_squared();
                if !len2.is_finite() || len2 <= MIN_EDGE_LEN * MIN_EDGE_LEN {
                    return false;
                }
                area2 += a.perp_dot(b);
            }
            if !area2.is_finite() || area2.abs() <= 1e-12 {
                return false;
            }
            let want_ccw = ring_idx == 0;
            self.ring_ranges.push((norm_start, norm_start + n));
            self.ring_forward.push(if want_ccw { area2 > 0.0 } else { area2 < 0.0 });
            start = end;
        }

        self.find_touches();
        if !self.is_simple_input() {
            return false;
        }

        // Clear wavefront buffers without releasing capacity.
        self.lines.clear();
        self.line_head.clear();
        self.verts.clear();
        self.pieces.clear();
        self.alive_verts.clear();
        self.alive_kin.clear();
        self.alive_pieces.clear();
        self.alive_piece_nc.clear();
        self.reflex.clear();
        self.reflex_kin.clear();
        self.reflex_best.clear();
        self.queue.clear();
        self.nodes.clear();
        self.arcs.clear();
        self.zips.clear();
        self.modified.clear();
        self.new_verts.clear();
        self.now = 0.0;
        self.stamp = 0;

        // Populate input nodes, lines, pieces, and vertices in original corner
        // order so vertex indices `0..total` and `out.face_edges[k]` match the
        // caller's corner list.
        let mut corner_base = 0usize;
        for ring_idx in 0..self.ring_ranges.len() {
            let (norm_start, norm_end) = self.ring_ranges[ring_idx];
            let n = norm_end - norm_start;
            let forward = self.ring_forward[ring_idx];

            for j in 0..n {
                self.nodes.push(Node { pos: self.norm_pts[norm_start + j], t: 0.0 });
            }

            for j in 0..n {
                let (sc, ec) = if forward {
                    (corner_base + j, corner_base + (j + 1) % n)
                } else {
                    (corner_base + (j + 1) % n, corner_base + j)
                };
                let pa = self.nodes[sc].pos;
                let pb = self.nodes[ec].pos;
                let delta = pb - pa;
                let d = delta / delta.length();
                let nn = d.perp();
                self.lines.push(Line { d, n: nn, c: nn.dot(pa) });
                self.line_head.push(NONE);
                out.face_edges.push((sc, ec));
            }

            for j in 0..n {
                let line_id = (corner_base + j) as u32;
                let (sc, ec) = out.face_edges[line_id as usize];
                self.new_piece(line_id, sc as u32, ec as u32);
            }
            for j in 0..n {
                let node_id = (corner_base + j) as u32;
                let (in_p, out_p) = if forward {
                    ((corner_base + (j + n - 1) % n) as u32, (corner_base + j) as u32)
                } else {
                    ((corner_base + j) as u32, (corner_base + (j + n - 1) % n) as u32)
                };
                let d_in = self.lines[in_p as usize].d;
                let d_out = self.lines[out_p as usize].d;
                let sigma = ccw_angle(d_out, -d_in);
                let pos = self.nodes[node_id as usize].pos;
                self.push_vert(pos, 0.0, in_p, out_p, node_id, sigma, false);
            }

            corner_base += n;
        }
        self.n_input = corner_base;

        self.run() && self.assemble_faces(out) && {
            out.vertices.reserve(self.nodes.len());
            let mut finite = true;
            for nd in &self.nodes {
                let x = nd.pos.x * scale + min_x;
                let y = nd.pos.y * scale + min_y;
                let t = nd.t * scale;
                if !x.is_finite() || !y.is_finite() || !t.is_finite() {
                    finite = false;
                    break;
                }
                out.vertices.push([x, y, t]);
            }
            finite
        }
    }

    fn trim_oversized_scratch(&mut self) {
        if self.verts.capacity() <= SCRATCH_CAP_LIMIT
            && self.arcs.capacity() <= SCRATCH_CAP_LIMIT
            && self.norm_pts.capacity() <= SCRATCH_CAP_LIMIT
        {
            return;
        }
        let lim = SCRATCH_CAP_LIMIT;
        trim_vec(&mut self.norm_pts, lim);
        trim_vec(&mut self.ring_ranges, 64);
        trim_vec(&mut self.ring_forward, 64);
        trim_vec(&mut self.sweep_segs, lim);
        trim_vec(&mut self.canon, lim);
        trim_vec(&mut self.touch_order, lim);
        trim_vec(&mut self.touch_members, lim);
        trim_vec(&mut self.touch_ranges, 64);
        trim_vec(&mut self.lines, lim);
        trim_vec(&mut self.line_head, lim);
        trim_vec(&mut self.verts, lim);
        trim_vec(&mut self.pieces, lim);
        trim_vec(&mut self.alive_verts, lim);
        trim_vec(&mut self.alive_kin, lim);
        trim_vec(&mut self.alive_pieces, lim);
        trim_vec(&mut self.alive_piece_nc, lim);
        trim_vec(&mut self.reflex, lim);
        trim_vec(&mut self.reflex_kin, lim);
        trim_vec(&mut self.reflex_best, lim);
        self.queue.trim(lim);
        trim_vec(&mut self.nodes, lim);
        trim_vec(&mut self.arcs, lim);
        trim_vec(&mut self.zips, lim);
        trim_vec(&mut self.modified, lim);
        trim_vec(&mut self.new_verts, lim);
        self.plan.trim(lim);
        self.prev_plan.trim(lim);
        trim_vec(&mut self.rays, lim);
        trim_vec(&mut self.stack, lim);
        trim_vec(&mut self.lone_in, lim);
        trim_vec(&mut self.collide_order, lim);
        self.assembler.trim(lim);
    }

    /// Groups input vertices that coincide within `DUP_EPS` (e.g. courtyards
    /// touching at a corner or a pinched ring) into `canon` and CSR touch groups.
    fn find_touches(&mut self) {
        let n = self.norm_pts.len();
        self.canon.clear();
        self.canon.extend(0..n as u32);
        self.touch_members.clear();
        self.touch_ranges.clear();
        self.touch_order.clear();
        self.touch_order.extend(0..n as u32);
        self.touch_order.sort_unstable_by(|&a, &b| {
            self.norm_pts[a as usize].x.total_cmp(&self.norm_pts[b as usize].x).then(a.cmp(&b))
        });

        let e2 = DUP_EPS * DUP_EPS;
        let mut has_touches = false;
        for i in 0..n {
            let a = self.touch_order[i];
            let pa = self.norm_pts[a as usize];
            for j in i + 1..n {
                let b = self.touch_order[j];
                let pb = self.norm_pts[b as usize];
                if pb.x - pa.x > DUP_EPS {
                    break;
                }
                if pa.distance_squared(pb) <= e2 {
                    let ra = find_root(&mut self.canon, a);
                    let rb = find_root(&mut self.canon, b);
                    if ra != rb {
                        self.canon[ra.max(rb) as usize] = ra.min(rb);
                    }
                    has_touches = true;
                }
            }
        }
        if !has_touches {
            return;
        }
        for i in 0..n as u32 {
            let r = find_root(&mut self.canon, i);
            self.canon[i as usize] = r;
        }
        self.touch_order.sort_unstable_by(|&a, &b| self.canon[a as usize].cmp(&self.canon[b as usize]).then(a.cmp(&b)));
        let mut i = 0;
        while i < n {
            let root = self.canon[self.touch_order[i] as usize];
            let mut j = i + 1;
            while j < n && self.canon[self.touch_order[j] as usize] == root {
                j += 1;
            }
            if j - i >= 2 {
                let lo = self.touch_members.len();
                self.touch_members.extend_from_slice(&self.touch_order[i..j]);
                self.touch_ranges.push((lo, self.touch_members.len()));
            }
            i = j;
        }
    }

    /// Verifies that rings touching at a shared vertex do not overlap wedges:
    /// around the touch point, each vertex's exterior gap (CCW from incoming
    /// to outgoing edge) must contain no edge of another vertex in the group.
    fn check_touch_wedges(&mut self) -> bool {
        for gi in 0..self.touch_ranges.len() {
            let (lo, hi) = self.touch_ranges[gi];
            self.rays.clear();
            for (k, &v) in self.touch_members[lo..hi].iter().enumerate() {
                let vi = v as usize;
                let Some(ring_idx) = self.ring_ranges.iter().position(|&(s, e)| vi >= s && vi < e) else {
                    return false;
                };
                let (r_start, r_end) = self.ring_ranges[ring_idx];
                let n = r_end - r_start;
                let j = vi - r_start;
                let p = self.norm_pts[vi];
                let (prev, next) = if self.ring_forward[ring_idx] {
                    (self.norm_pts[r_start + (j + n - 1) % n], self.norm_pts[r_start + (j + 1) % n])
                } else {
                    (self.norm_pts[r_start + (j + 1) % n], self.norm_pts[r_start + (j + n - 1) % n])
                };
                self.rays.push(Ray { ang: vec_angle(prev - p), is_in: true, pass: k, cluster: 0, order: 0 });
                self.rays.push(Ray { ang: vec_angle(next - p), is_in: false, pass: k, cluster: 0, order: 0 });
            }
            self.rays
                .sort_unstable_by(|a, b| a.ang.total_cmp(&b.ang).then(a.is_in.cmp(&b.is_in)).then(a.pass.cmp(&b.pass)));
            let m = self.rays.len();
            let ok = (0..m).all(|i| {
                let r = self.rays[i];
                if !r.is_in {
                    return true;
                }
                let next = self.rays[(i + 1) % m];
                !next.is_in && next.pass == r.pass && next.ang != r.ang
            });
            if !ok {
                return false;
            }
        }
        true
    }

    /// Rejects self-intersecting rings, overlapping edges, crossing touch
    /// wedges, and holes outside the outer ring or nested inside another hole
    /// via x-sorted sweep-and-prune over normalized segments.
    fn is_simple_input(&mut self) -> bool {
        self.sweep_segs.clear();
        for (ring_idx, &(start, end)) in self.ring_ranges.iter().enumerate() {
            let n = end - start;
            for j in 0..n {
                let ia = start + j;
                let ib = start + (j + 1) % n;
                let a = self.norm_pts[ia];
                let b = self.norm_pts[ib];
                self.sweep_segs.push(SweepSeg {
                    min_x: a.x.min(b.x),
                    max_x: a.x.max(b.x),
                    min_y: a.y.min(b.y),
                    max_y: a.y.max(b.y),
                    a,
                    b,
                    ia: ia as u32,
                    ib: ib as u32,
                    ring: ring_idx as u32,
                    edge: j as u32,
                    ring_len: n as u32,
                });
            }
        }
        self.sweep_segs.sort_unstable_by(|u, v| u.min_x.total_cmp(&v.min_x));
        let has_touches = !self.touch_ranges.is_empty();
        let segs = &self.sweep_segs;
        let pad = TOUCH_EPS;
        let touch_e2 = TOUCH_EPS * TOUCH_EPS;
        for i in 0..segs.len() {
            let s = segs[i];
            for t in &segs[i + 1..] {
                if t.min_x > s.max_x + pad {
                    break;
                }
                if t.max_y + pad < s.min_y || t.min_y > s.max_y + pad {
                    continue;
                }
                if s.ring == t.ring {
                    let next_s = (s.edge + 1) % s.ring_len;
                    let next_t = (t.edge + 1) % t.ring_len;
                    if next_s == t.edge || next_t == s.edge {
                        let (first, second) = if next_s == t.edge { (s, *t) } else { (*t, s) };
                        let e2 = DUP_EPS * DUP_EPS;
                        if point_seg_dist2(second.b, first.a, first.b) <= e2
                            || point_seg_dist2(first.a, second.a, second.b) <= e2
                        {
                            return false;
                        }
                        continue;
                    }
                }
                if segs_intersect_or_touch(s.a, s.b, t.a, t.b) {
                    if has_touches {
                        let same = |x: u32, y: u32| self.canon[x as usize] == self.canon[y as usize];
                        let shared = [(s.ia, t.ia), (s.ia, t.ib), (s.ib, t.ia), (s.ib, t.ib)]
                            .into_iter()
                            .filter(|&(x, y)| same(x, y))
                            .count();
                        if shared == 1 {
                            let (u, w) = if same(s.ia, t.ia) {
                                (s.b, t.b)
                            } else if same(s.ia, t.ib) {
                                (s.b, t.a)
                            } else if same(s.ib, t.ia) {
                                (s.a, t.b)
                            } else {
                                (s.a, t.a)
                            };
                            if point_seg_dist2(u, t.a, t.b) > touch_e2 && point_seg_dist2(w, s.a, s.b) > touch_e2 {
                                continue;
                            }
                        }
                    }
                    return false;
                }
            }
        }
        if has_touches && !self.check_touch_wedges() {
            return false;
        }
        // Edges can only touch at shared vertices, so an edge midpoint stays
        // strictly off every other ring and decides hole containment.
        if self.ring_ranges.len() > 1 {
            let outer = &self.norm_pts[self.ring_ranges[0].0..self.ring_ranges[0].1];
            for h in 1..self.ring_ranges.len() {
                let s = self.ring_ranges[h].0;
                let p = self.norm_pts[s].midpoint(self.norm_pts[s + 1]);
                if !point_in_ring(p, outer) {
                    return false;
                }
                for g in 1..self.ring_ranges.len() {
                    if g != h && point_in_ring(p, &self.norm_pts[self.ring_ranges[g].0..self.ring_ranges[g].1]) {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn new_piece(&mut self, line: u32, start: u32, end: u32) -> u32 {
        let id = self.pieces.len() as u32;
        let head = self.line_head[line as usize];
        self.line_head[line as usize] = id;
        self.pieces.push(Piece {
            line,
            start,
            end,
            alive: true,
            alive_idx: self.alive_pieces.len() as u32,
            line_next: head,
            mark: 0,
            modified: 0,
        });
        self.alive_pieces.push(id);
        let ln = self.lines[line as usize];
        self.alive_piece_nc.push([ln.n.x, ln.n.y, ln.c]);
        id
    }

    #[expect(clippy::too_many_arguments, reason = "wavefront vertex state from surgery")]
    fn push_vert(&mut self, pos: DVec2, t: f64, in_p: u32, out_p: u32, node: u32, sigma: f64, overlap: bool) -> u32 {
        let id = self.verts.len() as u32;
        let sigma = sigma.clamp(0.0, TAU);
        let zip = overlap && sigma < EPS_ANG;
        let reflex = !zip && sigma > PI + EPS_REFLEX;
        let vel = if zip {
            DVec2::ZERO
        } else {
            let n_in = self.lines[self.pieces[in_p as usize].line as usize].n;
            let n_out = self.lines[self.pieces[out_p as usize].line as usize].n;
            let det = n_in.perp_dot(n_out);
            if det.abs() > 1e-6 && sigma > 1e-4 && sigma < TAU - 1e-4 {
                DVec2::new(n_out.y - n_in.y, n_in.x - n_out.x) / det
            } else {
                let s = sigma.clamp(f64::MIN_POSITIVE.sqrt(), TAU - EPS_ANG);
                let (sin_h, cos_h) = (0.5 * s).sin_cos();
                let d_out = self.lines[self.pieces[out_p as usize].line as usize].d;
                DVec2::new(d_out.x * cos_h - d_out.y * sin_h, d_out.x * sin_h + d_out.y * cos_h) / sin_h
            }
        };
        let reflex_idx = if reflex {
            let ri = self.reflex.len() as u32;
            self.reflex.push(id);
            self.reflex_kin.push([pos.x, pos.y, vel.x, vel.y, t]);
            self.reflex_best.push(f64::INFINITY);
            ri
        } else {
            NONE
        };
        self.verts.push(Vert {
            pos,
            t0: t,
            vel,
            in_p,
            out_p,
            node,
            sigma,
            alive: true,
            zip,
            alive_idx: self.alive_verts.len() as u32,
            reflex_idx,
            split_line: NONE,
            mark: 0,
            visit: 0,
        });
        self.alive_verts.push(id);
        self.alive_kin.push([pos.x, pos.y, vel.x, vel.y, t]);
        self.pieces[in_p as usize].end = id;
        self.pieces[out_p as usize].start = id;
        id
    }

    #[inline]
    fn pos(&self, v: u32, t: f64) -> DVec2 {
        let vv = &self.verts[v as usize];
        vv.pos + vv.vel * (t - vv.t0)
    }

    #[inline]
    fn line_of(&self, piece: u32) -> Line {
        self.lines[self.pieces[piece as usize].line as usize]
    }

    fn kill_vert(&mut self, v: u32, node: u32) {
        let vv = self.verts[v as usize];
        if !vv.alive {
            return;
        }
        let left = self.pieces[vv.in_p as usize].line;
        let right = self.pieces[vv.out_p as usize].line;
        self.arcs.push(Arc { a: vv.node, b: node, left, right });

        let v_mut = &mut self.verts[v as usize];
        v_mut.alive = false;
        let ai = v_mut.alive_idx as usize;
        let ri = v_mut.reflex_idx;
        v_mut.reflex_idx = NONE;

        self.alive_verts.swap_remove(ai);
        self.alive_kin.swap_remove(ai);
        if let Some(&moved) = self.alive_verts.get(ai) {
            self.verts[moved as usize].alive_idx = ai as u32;
        }
        if ri != NONE {
            let ri = ri as usize;
            self.reflex.swap_remove(ri);
            self.reflex_kin.swap_remove(ri);
            self.reflex_best.swap_remove(ri);
            if let Some(&moved) = self.reflex.get(ri) {
                self.verts[moved as usize].reflex_idx = ri as u32;
            }
        }
        self.queue.remove(sslot(v));
    }

    fn kill_piece(&mut self, p: u32) {
        let pc = &mut self.pieces[p as usize];
        if !pc.alive {
            return;
        }
        pc.alive = false;
        let ai = pc.alive_idx as usize;
        let line = pc.line as usize;
        let next = pc.line_next;

        self.alive_pieces.swap_remove(ai);
        self.alive_piece_nc.swap_remove(ai);
        if let Some(&moved) = self.alive_pieces.get(ai) {
            self.pieces[moved as usize].alive_idx = ai as u32;
        }

        if self.line_head[line] == p {
            self.line_head[line] = next;
        } else {
            let mut cur = self.line_head[line];
            while cur != NONE {
                let cur_next = self.pieces[cur as usize].line_next;
                if cur_next == p {
                    self.pieces[cur as usize].line_next = next;
                    break;
                }
                cur = cur_next;
            }
        }
        self.queue.remove(eslot(p));
    }

    fn node_at(&mut self, p: DVec2, t: f64) -> u32 {
        let e2 = EPS_P * EPS_P;
        for i in (self.n_input..self.nodes.len()).rev() {
            let nd = self.nodes[i];
            if nd.t < t - 4.0 * EPS_T {
                break;
            }
            if (nd.t - t).abs() <= EPS_T && nd.pos.distance_squared(p) <= e2 {
                return i as u32;
            }
        }
        let idx = self.nodes.len() as u32;
        self.nodes.push(Node { pos: p, t });
        idx
    }

    fn three_lines(&self, a: u32, b: u32, c: u32) -> Option<(DVec2, f64)> {
        let (la, lb, lc) = (self.lines[a as usize], self.lines[b as usize], self.lines[c as usize]);
        let r1 = lb.n - la.n;
        let r2 = lc.n - la.n;
        let det = r1.perp_dot(r2);
        if det.abs() < EPS_DET {
            return None;
        }
        let k1 = lb.c - la.c;
        let k2 = lc.c - la.c;
        let pos = DVec2::new((k1 * r2.y - k2 * r1.y) / det, (r1.x * k2 - r2.x * k1) / det);
        let t = la.n.dot(pos) - la.c;
        (pos.is_finite() && t.is_finite()).then_some((pos, t))
    }

    /// Refines a trajectory event `(fallback_pos, t_traj)` using the exact
    /// three-line intersection when well-conditioned and within `time_slack`.
    fn refine_event(&self, la: u32, lb: u32, lc: u32, t_traj: f64, fallback: DVec2) -> (DVec2, f64) {
        if let Some((q, t3)) = self.three_lines(la, lb, lc)
            && t3 >= self.now - EPS_T
            && (t3 - t_traj).abs() <= time_slack(t_traj - self.now)
        {
            return (q, t3.max(self.now));
        }
        (fallback, t_traj)
    }

    fn edge_collapse(&self, p: u32, t_traj: f64) -> (DVec2, f64) {
        let pc = self.pieces[p as usize];
        let (u, w) = (pc.start, pc.end);
        let la = self.pieces[self.verts[u as usize].in_p as usize].line;
        let lc = self.pieces[self.verts[w as usize].out_p as usize].line;
        let fallback = self.pos(u, t_traj).midpoint(self.pos(w, t_traj));
        self.refine_event(la, pc.line, lc, t_traj, fallback)
    }

    fn split_point(&self, r: u32, line: u32, t_traj: f64) -> (DVec2, f64) {
        let rv = &self.verts[r as usize];
        let la = self.pieces[rv.in_p as usize].line;
        let lb = self.pieces[rv.out_p as usize].line;
        self.refine_event(la, lb, line, t_traj, self.pos(r, t_traj))
    }

    fn update_edge_event(&mut self, p: u32) {
        let pc = self.pieces[p as usize];
        if !pc.alive {
            return;
        }
        let (u, w) = (pc.start, pc.end);
        let (vu, vw) = (&self.verts[u as usize], &self.verts[w as usize]);
        if vu.zip || vw.zip {
            self.queue.remove(eslot(p));
            return;
        }
        let d = self.lines[pc.line as usize].d;
        let t = self.now;
        let l0 = d.dot(self.pos(w, t) - self.pos(u, t));
        let rate = d.dot(vw.vel - vu.vel);
        if rate < 0.0 {
            let tc = t + l0.max(0.0) / -rate;
            if tc.is_finite() {
                let (_, tc) = self.edge_collapse(p, tc);
                self.queue.set(eslot(p), tc);
                return;
            }
        }
        self.queue.remove(eslot(p));
    }

    fn split_time(&self, r: u32, p: u32, pr: DVec2, dist0: f64, closing: f64, limit: f64) -> Option<f64> {
        let pc = self.pieces[p as usize];
        if pc.start == r || pc.end == r {
            return None;
        }
        let (vs, ve) = (&self.verts[pc.start as usize], &self.verts[pc.end as usize]);
        if vs.zip || ve.zip {
            return None;
        }
        let rv = &self.verts[r as usize];
        let ln = self.lines[pc.line as usize];
        let t = self.now;
        let dt_hit = dist0.max(0.0) / closing;
        let th = t + dt_hit;
        let slack = time_slack(dt_hit);
        if th.is_nan() || th >= limit + slack {
            return None;
        }
        // Fast trajectory bounds check before solving the three-line system.
        // Uses L1 velocity norms (>= Euclidean length) to avoid sqrt calls.
        {
            let q = pr + rv.vel * dt_hit;
            let ss = ln.d.dot(self.pos(pc.start, th));
            let se = ln.d.dot(self.pos(pc.end, th));
            let sq = ln.d.dot(q);
            let l1 = |v: DVec2| v.x.abs() + v.y.abs();
            let margin = 1e-6 + slack * (1.0 + l1(rv.vel) + l1(vs.vel) + l1(ve.vel));
            if se < ss - margin || sq < ss - margin || sq > se + margin {
                return None;
            }
        }
        let (q, th) = self.split_point(r, pc.line, th);
        if th >= limit {
            return None;
        }
        // A vertex created at this instant was already reconciled with
        // everything at its position by the surgery that created it.
        if th - t <= EPS_T && rv.t0 >= t - EPS_T && q.distance_squared(pr) <= EPS_P * EPS_P {
            return None;
        }
        let ss = ln.d.dot(self.pos(pc.start, th));
        let se = ln.d.dot(self.pos(pc.end, th));
        let sq = ln.d.dot(q);
        let tol = 0.5 * EPS_P;
        if se < ss - tol || sq < ss - tol || sq > se + tol {
            return None;
        }
        Some(th)
    }

    fn set_split(&mut self, r: u32, time: f64, line: u32) {
        let rv = &mut self.verts[r as usize];
        rv.split_line = line;
        if rv.reflex_idx != NONE {
            self.reflex_best[rv.reflex_idx as usize] = time;
        }
        if line == NONE {
            self.queue.remove(sslot(r));
        } else {
            self.queue.set(sslot(r), time);
        }
    }

    /// Division-free filter matching `t + d/closing < limit + time_slack(d/closing)`.
    /// Returns `(dist0, closing)` on a hit so `split_time` reuses them.
    #[inline]
    fn may_reach(nc: [f64; 3], pr: DVec2, closing: f64, t: f64, limit: f64) -> Option<(f64, f64)> {
        if closing <= 1e-12 {
            return None;
        }
        let dist0 = nc[0] * pr.x + nc[1] * pr.y - nc[2] - t;
        if dist0 < -EPS_P {
            return None;
        }
        if limit.is_finite() {
            // `t + d/closing < limit + 1e-7 + 1e-3*(d/closing)`
            // `<=> 0.999 * d < (limit - t + 1e-7) * closing`.
            let rem = limit - t + 1e-7;
            if 0.999 * dist0.max(0.0) >= rem * closing {
                return None;
            }
        }
        Some((dist0, closing))
    }

    fn rescan(&mut self, r: u32) {
        let mut best = f64::INFINITY;
        let mut best_line = NONE;
        let t = self.now;
        let pr = self.pos(r, t);
        let vel = self.verts[r as usize].vel;
        for k in 0..self.alive_pieces.len() {
            let nc = self.alive_piece_nc[k];
            let closing = 1.0 - (nc[0] * vel.x + nc[1] * vel.y);
            let Some((dist0, closing)) = Self::may_reach(nc, pr, closing, t, best) else {
                continue;
            };
            let p = self.alive_pieces[k];
            if let Some(th) = self.split_time(r, p, pr, dist0, closing, best) {
                best = th;
                best_line = self.pieces[p as usize].line;
            }
        }
        self.set_split(r, best, best_line);
    }

    fn recheck(&mut self, p: u32) {
        let line = self.pieces[p as usize].line;
        let ln = self.lines[line as usize];
        let nc = [ln.n.x, ln.n.y, ln.c];
        let t = self.now;
        for k in 0..self.reflex.len() {
            let [px, py, vx, vy, t0] = self.reflex_kin[k];
            let closing = 1.0 - (nc[0] * vx + nc[1] * vy);
            if closing <= 1e-12 {
                continue;
            }
            let limit = self.reflex_best[k];
            let dt = t - t0;
            let pr = DVec2::new(px + vx * dt, py + vy * dt);
            let Some((dist0, closing)) = Self::may_reach(nc, pr, closing, t, limit) else {
                continue;
            };
            let r = self.reflex[k];
            if let Some(th) = self.split_time(r, p, pr, dist0, closing, limit) {
                self.set_split(r, th, line);
            }
        }
    }

    /// Finds the live piece on `line` containing `q` at time `t`.
    /// First checks piece endpoints sharing a supporting line with `r` (where
    /// fast acute vertices make the tight perpendicular test unreliable), then
    /// tests interior/endpoint hits along `line`.
    fn find_on_line(&self, line: u32, r: u32, q: DVec2, t: f64) -> Hit {
        let ln = self.lines[line as usize];
        let sq = ln.d.dot(q);
        let rv = &self.verts[r as usize];
        let ra = self.pieces[rv.in_p as usize].line;
        let rb = self.pieces[rv.out_p as usize].line;

        let mut p = self.line_head[line as usize];
        while p != NONE {
            let pc = self.pieces[p as usize];
            if pc.start != r && pc.end != r {
                for (w, other) in [
                    (pc.start, self.pieces[self.verts[pc.start as usize].in_p as usize].line),
                    (pc.end, self.pieces[self.verts[pc.end as usize].out_p as usize].line),
                ] {
                    if (other == ra || other == rb) && other != line && !self.verts[w as usize].zip {
                        let lo = self.lines[other as usize];
                        if lo.d.perp_dot(ln.d).abs() > 1e-9 && self.pos(w, t).distance_squared(q) <= 1e-6 {
                            return Hit::Vertex(w);
                        }
                    }
                }
            }
            p = pc.line_next;
        }

        let mut best = Hit::Nothing;
        let mut best_perp = f64::INFINITY;
        let mut p = self.line_head[line as usize];
        while p != NONE {
            let pid = p;
            let pc = self.pieces[pid as usize];
            p = pc.line_next;
            if pc.start == r || pc.end == r {
                continue;
            }
            if self.verts[pc.start as usize].zip || self.verts[pc.end as usize].zip {
                continue;
            }
            let ss = ln.d.dot(self.pos(pc.start, t));
            let se = ln.d.dot(self.pos(pc.end, t));
            if se < ss - EPS_P || sq < ss - EPS_P || sq > se + EPS_P {
                continue;
            }
            let perp = (ln.n.dot(q) - ln.c - t).abs();
            if perp > 4.0 * EPS_P || perp >= best_perp {
                continue;
            }
            best_perp = perp;
            best = if sq - ss <= EPS_P {
                Hit::Vertex(pc.start)
            } else if se - sq <= EPS_P {
                Hit::Vertex(pc.end)
            } else {
                Hit::Interior(pid)
            };
        }
        best
    }

    #[inline]
    fn pair_sector(&self, a: &Pass, b: &Pass) -> f64 {
        let d_in = self.line_of(a.in_p).d;
        let d_out = if b.split { self.line_of(b.in_p).d } else { self.line_of(b.out_p).d };
        ccw_angle(d_out, -d_in)
    }

    /// Collects every vertex and piece passing through `p` at time `t` within
    /// `radius`, groups vertices into passes, and pairs incoming/outgoing rays.
    fn build_plan(&mut self, t: f64, p: DVec2, forced: Forced<'_>, forced_piece: u32, radius: f64) -> PlanResult {
        self.stamp = self.stamp.wrapping_add(1);
        let st = self.stamp;
        let e2 = radius * radius;
        self.plan.clear();
        self.plan.st = st;

        // 1. Collect vertices at `p`.
        let forced_slice = match forced {
            Forced::Slice(s) => s,
            Forced::Touch(lo, hi) => &self.touch_members[lo..hi],
        };
        for &v in forced_slice {
            let vv = &mut self.verts[v as usize];
            if vv.alive && vv.mark != st {
                vv.mark = st;
                self.plan.vs.push(v);
            }
        }
        for k in 0..self.alive_verts.len() {
            let [px, py, vx, vy, t0] = self.alive_kin[k];
            let dt = t - t0;
            let dx = (px + vx * dt) - p.x;
            if dx.abs() > radius {
                continue;
            }
            let dy = (py + vy * dt) - p.y;
            if dx * dx + dy * dy > e2 {
                continue;
            }
            let v = self.alive_verts[k];
            if self.verts[v as usize].mark != st {
                self.verts[v as usize].mark = st;
                self.plan.vs.push(v);
            }
        }
        if self.plan.vs.is_empty() {
            return PlanResult::Empty;
        }

        // 2. Group vertices into maximal contiguous chains ("passes") through `p`.
        let max_walk = self.alive_verts.len() + 1;
        let mut whole_cycles = false;
        let mut consistent = true;
        for vi in 0..self.plan.vs.len() {
            let v = self.plan.vs[vi];
            if self.verts[v as usize].visit == st {
                continue;
            }
            let mut s = v;
            let mut whole = false;
            let mut steps = 0usize;
            loop {
                steps += 1;
                if steps > max_walk {
                    return PlanResult::Corrupt;
                }
                let pv = self.pieces[self.verts[s as usize].in_p as usize].start;
                if self.verts[pv as usize].mark != st {
                    break;
                }
                if pv == v {
                    whole = true;
                    break;
                }
                s = pv;
            }
            if whole {
                whole_cycles = true;
                let mut c = v;
                let mut cycle_steps = 0usize;
                loop {
                    cycle_steps += 1;
                    if cycle_steps > max_walk {
                        return PlanResult::Corrupt;
                    }
                    self.verts[c as usize].visit = st;
                    self.plan.dead_verts.push(c);
                    let op = self.verts[c as usize].out_p;
                    self.plan.dead_pieces.push(op);
                    c = self.pieces[op as usize].end;
                    if c == v {
                        break;
                    }
                }
                continue;
            }
            let in_p = self.verts[s as usize].in_p;
            let mut c = s;
            let mut tsum = 0.0;
            let mut single = true;
            let mut fwd_steps = 0usize;
            loop {
                fwd_steps += 1;
                if fwd_steps > max_walk {
                    return PlanResult::Corrupt;
                }
                let cv = &mut self.verts[c as usize];
                cv.visit = st;
                tsum += PI - cv.sigma;
                self.plan.dead_verts.push(c);
                let op = cv.out_p;
                let nx = self.pieces[op as usize].end;
                if self.verts[nx as usize].mark != st {
                    break;
                }
                self.plan.dead_pieces.push(op);
                single = false;
                c = nx;
            }
            let out_p = self.verts[c as usize].out_p;
            let sigma = PI - tsum;
            // If `in_p` and `out_p` share their far vertex `a0`, the entire
            // remaining polygon vanishes at `p` (even if rounding displaced a
            // sliver tip `a0`), except for a zero-width anti-parallel strip
            // which is zipped instead.
            let a0 = self.pieces[in_p as usize].start;
            if a0 == self.pieces[out_p as usize].end && sigma.abs() > EPS_ANG {
                let av = &mut self.verts[a0 as usize];
                av.mark = st;
                av.visit = st;
                self.plan.dead_verts.push(a0);
                self.plan.dead_pieces.push(in_p);
                self.plan.dead_pieces.push(out_p);
                whole_cycles = true;
                continue;
            }
            // A chain turning by more than a half turn cannot collapse alone;
            // widening the collection radius pulls in the missing participant.
            if !(-EPS_ANG..=TAU + EPS_ANG).contains(&sigma) {
                consistent = false;
            }
            self.plan.passes.push(Pass { in_p, out_p, sigma: sigma.clamp(0.0, TAU), single, split: false });
        }

        // 3. Collect pieces passing through `p` directly as split passes.
        if forced_piece != NONE {
            let pc = self.pieces[forced_piece as usize];
            if pc.alive && self.verts[pc.start as usize].mark != st && self.verts[pc.end as usize].mark != st {
                self.pieces[forced_piece as usize].mark = st;
                self.plan.passes.push(Pass { in_p: forced_piece, out_p: NONE, sigma: PI, single: false, split: true });
            }
        }
        for k in 0..self.alive_pieces.len() {
            let nc = self.alive_piece_nc[k];
            if (nc[0] * p.x + nc[1] * p.y - nc[2] - t).abs() > radius {
                continue;
            }
            let pid = self.alive_pieces[k];
            let pc = self.pieces[pid as usize];
            if pc.mark == st || self.verts[pc.start as usize].mark == st || self.verts[pc.end as usize].mark == st {
                continue;
            }
            if self.verts[pc.start as usize].zip || self.verts[pc.end as usize].zip {
                continue;
            }
            let d = self.lines[pc.line as usize].d;
            let ss = d.dot(self.pos(pc.start, t));
            let se = d.dot(self.pos(pc.end, t));
            let sq = d.dot(p);
            if ss < sq && sq < se {
                self.pieces[pid as usize].mark = st;
                self.plan.passes.push(Pass { in_p: pid, out_p: NONE, sigma: PI, single: false, split: true });
            }
        }

        // 4. Pair incoming and outgoing rays around `p`.
        self.pair_rays(whole_cycles, &mut consistent);
        self.plan.whole_cycles = whole_cycles;
        self.plan.consistent = consistent;
        PlanResult::Ready
    }

    /// Pairs every pass's incoming ray with the outgoing ray immediately
    /// clockwise of it around the event point.
    fn pair_rays(&mut self, whole_cycles: bool, consistent: &mut bool) {
        let n_passes = self.plan.passes.len();
        if n_passes == 0 {
            return;
        }
        if n_passes == 1 {
            // Single-edge collapse: only one pass, no angular sorting needed.
            let ps = self.plan.passes[0];
            let d_in = self.line_of(ps.in_p).d;
            let d_out = if ps.split { d_in } else { self.line_of(ps.out_p).d };
            let tied = (-d_in).dot(d_out) > 0.0 && (-d_in).perp_dot(d_out).abs() < EPS_ANG;
            self.plan.pairs.push((0, 0, tied));
            return;
        }

        self.rays.clear();
        for (k, ps) in self.plan.passes.iter().enumerate() {
            let din = self.line_of(ps.in_p).d;
            let dout = if ps.split { din } else { self.line_of(ps.out_p).d };
            self.rays.push(Ray { ang: vec_angle(-din), is_in: true, pass: k, cluster: 0, order: 0 });
            self.rays.push(Ray { ang: vec_angle(dout), is_in: false, pass: k, cluster: 0, order: 0 });
        }
        self.rays
            .sort_unstable_by(|a, b| a.ang.total_cmp(&b.ang).then(a.is_in.cmp(&b.is_in)).then(a.pass.cmp(&b.pass)));

        // Rotate so the ray list starts right after the widest angular gap,
        // ensuring no tied cluster straddles the 0/2π seam.
        let nr = self.rays.len();
        let mut best = 0;
        let mut best_gap = -1.0;
        for i in 0..nr {
            let a = self.rays[i].ang;
            let b = if i + 1 < nr { self.rays[i + 1].ang } else { self.rays[0].ang + TAU };
            if b - a > best_gap {
                best_gap = b - a;
                best = (i + 1) % nr;
            }
        }
        self.rays.rotate_left(best);

        // Group nearly-coincident rays into clusters with Out before In so a
        // zero-width sector pairs as interior rather than exterior.
        let mut cl = 0u32;
        for i in 0..nr {
            if i > 0 {
                let mut d = self.rays[i].ang - self.rays[i - 1].ang;
                if d < 0.0 {
                    d += TAU;
                }
                if d >= EPS_ANG {
                    cl += 1;
                }
            }
            self.rays[i].cluster = cl;
            self.rays[i].order = i as u32;
        }
        self.rays
            .sort_unstable_by(|a, b| a.cluster.cmp(&b.cluster).then(a.is_in.cmp(&b.is_in)).then(a.order.cmp(&b.order)));
        if let Some(first_out) = self.rays.iter().position(|r| !r.is_in) {
            self.rays.rotate_left(first_out);
        }

        // Parenthesis-style stack matching: each In ray pairs with the nearest
        // preceding Out ray.
        self.stack.clear();
        self.lone_in.clear();
        for (i, r) in self.rays.iter().enumerate() {
            if r.is_in {
                if let Some(o) = self.stack.pop() {
                    self.plan.pairs.push((r.pass, self.rays[o].pass, self.rays[o].cluster == r.cluster));
                } else {
                    self.lone_in.push(i);
                }
            } else {
                self.stack.push(i);
            }
        }
        if !self.lone_in.is_empty() {
            *consistent = false;
        }

        // If a complete pairing says every single-vertex pass simply separates
        // (no-op), the passes collided within rounding: pair them cyclically
        // ordered by the bisectors of their exterior gaps.
        if !whole_cycles
            && self.lone_in.is_empty()
            && self.stack.is_empty()
            && self.plan.pairs.iter().all(|&(a, b, _)| a == b && self.plan.passes[a].single)
        {
            self.collide_order.clear();
            for (k, ps) in self.plan.passes.iter().enumerate() {
                let alpha = vec_angle(-self.line_of(ps.in_p).d);
                let mut mid = alpha + 0.5 * (TAU - ps.sigma);
                if mid >= TAU {
                    mid -= TAU;
                }
                self.collide_order.push((mid, k));
            }
            self.collide_order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let m = self.collide_order.len();
            self.plan.pairs.clear();
            for k in 0..m {
                self.plan.pairs.push((self.collide_order[(k + 1) % m].1, self.collide_order[k].1, false));
            }
        }

        // In a consistent collision, a new vertex joining two distinct passes
        // must have a sector fitting inside both parent passes' sectors.
        for &(ia, ob, tied) in &self.plan.pairs {
            if ia != ob
                && !tied
                && self.pair_sector(&self.plan.passes[ia], &self.plan.passes[ob])
                    > self.plan.passes[ia].sigma.min(self.plan.passes[ob].sigma) + 1e-9
            {
                *consistent = false;
            }
        }
        // Pair any remaining unmatched rays from an inconsistent configuration.
        for (&i, &o) in self.lone_in.iter().zip(self.stack.iter()) {
            self.plan.pairs.push((self.rays[i].pass, self.rays[o].pass, false));
        }
    }

    /// Resolves everything happening at `(p, t)`, widening the collection
    /// radius up to `EPS_P_MAX` when a plan comes out inconsistent. Returns
    /// `Some(true)` if topology changed, `Some(false)` on a no-op, and `None`
    /// if topology is unrecoverably inconsistent.
    fn surgery(&mut self, t: f64, p: DVec2, forced: Forced<'_>, forced_piece: u32, node_override: u32) -> Option<bool> {
        let mut radius = EPS_P;
        let mut has_prev = false;
        loop {
            match self.build_plan(t, p, forced, forced_piece, radius) {
                PlanResult::Empty => return Some(false),
                PlanResult::Corrupt => return None,
                PlanResult::Ready => {}
            }
            // Widening into a no-op cannot fix an inconsistency: keep the last
            // active plan so its inverted slivers can be closed below.
            if self.plan.is_noop() && has_prev {
                std::mem::swap(&mut self.plan, &mut self.prev_plan);
                break;
            }
            if self.plan.consistent || radius >= EPS_P_MAX {
                break;
            }
            radius *= 10.0;
            std::mem::swap(&mut self.plan, &mut self.prev_plan);
            has_prev = true;
        }
        if self.plan.is_noop() {
            return Some(false);
        }
        if self.plan.pairs.len() != self.plan.passes.len() {
            return None;
        }

        let st = self.plan.st;
        let node = if node_override == NONE { self.node_at(p, t) } else { node_override };

        // Apply: split interior pieces, retire collapsed elements, emit new vertices.
        for i in 0..self.plan.passes.len() {
            if self.plan.passes[i].split {
                let e = self.plan.passes[i].in_p;
                let w = self.pieces[e as usize].end;
                let line = self.pieces[e as usize].line;
                let e2p = self.new_piece(line, NONE, w);
                self.verts[w as usize].in_p = e2p;
                self.plan.passes[i].out_p = e2p;
            }
        }
        for i in 0..self.plan.dead_verts.len() {
            let v = self.plan.dead_verts[i];
            self.kill_vert(v, node);
        }
        for i in 0..self.plan.dead_pieces.len() {
            let pc = self.plan.dead_pieces[i];
            self.kill_piece(pc);
        }

        self.new_verts.clear();
        self.modified.clear();
        for i in 0..self.plan.pairs.len() {
            let (ia, ob, tied) = self.plan.pairs[i];
            let a = self.plan.passes[ia];
            let b = self.plan.passes[ob];
            let (in_p, out_p) = (a.in_p, b.out_p);
            let d_in = self.line_of(in_p).d;
            let d_out = self.line_of(out_p).d;
            let geo = ccw_angle(d_out, -d_in);
            let sigma = if tied {
                // Coincident rays: a near-2π geometric angle means zero width.
                if geo < PI { geo } else { 0.0 }
            } else if ia != ob && geo > a.sigma.min(b.sigma) + 1e-9 && TAU - geo < SLIVER {
                // Inverted sliver from a slightly late neighboring event: close
                // it as a zero-width zip vertex.
                0.0
            } else if ia == ob {
                // Single pass continuing: pick the 2π branch closest to its
                // accumulated turn angle `a.sigma`.
                let mut sg = geo;
                for cand in [geo - TAU, geo + TAU] {
                    if (cand - a.sigma).abs() < (sg - a.sigma).abs() {
                        sg = cand;
                    }
                }
                sg
            } else {
                geo
            };
            let nv = self.push_vert(p, t, in_p, out_p, node, sigma, true);
            self.new_verts.push(nv);
            for pc in [in_p, out_p] {
                if self.pieces[pc as usize].modified != st {
                    self.pieces[pc as usize].modified = st;
                    self.modified.push(pc);
                }
            }
        }

        // Schedule new events.
        for i in 0..self.new_verts.len() {
            let nv = self.new_verts[i];
            if self.verts[nv as usize].zip {
                self.zips.push(nv);
            }
        }
        for i in 0..self.modified.len() {
            let pc = self.modified[i];
            self.update_edge_event(pc);
        }
        for i in 0..self.new_verts.len() {
            let nv = self.new_verts[i];
            if self.verts[nv as usize].reflex_idx != NONE {
                self.rescan(nv);
            }
        }
        for i in 0..self.modified.len() {
            let pc = self.modified[i];
            self.recheck(pc);
        }
        Some(true)
    }

    fn zip(&mut self, z: u32, t: f64) -> bool {
        let zv = self.verts[z as usize];
        let a0 = self.pieces[zv.in_p as usize].start;
        let b1 = self.pieces[zv.out_p as usize].end;
        let u = self.line_of(zv.out_p).d;
        let pa = self.pos(a0, t);
        let pb = self.pos(b1, t);
        let la = u.dot(pa - zv.pos);
        let lb = u.dot(pb - zv.pos);
        let (q, forced, count): (DVec2, [u32; 3], usize) = if a0 == b1 {
            // Two-vertex cycle: if both ends are zero-width, close at the far
            // end; otherwise close here where the two lines already meet.
            if self.verts[a0 as usize].zip { (pa, [z, a0, NONE], 2) } else { (zv.pos, [z, a0, NONE], 2) }
        } else if (la - lb).abs() <= EPS_P {
            (pa.midpoint(pb), [z, a0, b1], 3)
        } else if la > lb {
            (pb, [z, b1, NONE], 2)
        } else {
            (pa, [z, a0, NONE], 2)
        };
        let zv_mut = &mut self.verts[z as usize];
        zv_mut.pos = q;
        zv_mut.t0 = t;
        zv_mut.vel = DVec2::ZERO;
        let ai = zv_mut.alive_idx as usize;
        self.alive_kin[ai] = [q.x, q.y, 0.0, 0.0, t];
        self.surgery(t, q, Forced::Slice(&forced[..count]), NONE, NONE).is_some()
    }

    fn drain_zips(&mut self, iters: &mut u64, budget: u64) -> bool {
        while let Some(z) = self.zips.pop() {
            if self.verts[z as usize].alive {
                *iters += 1;
                if *iters > budget {
                    return false;
                }
                let t = self.now;
                if !self.zip(z, t) {
                    return false;
                }
            }
        }
        true
    }

    fn run(&mut self) -> bool {
        // Reconnect rings touching at a shared vertex at time 0.
        for gi in 0..self.touch_ranges.len() {
            let (lo, hi) = self.touch_ranges[gi];
            let canon = self.touch_members[lo];
            let p = self.verts[canon as usize].pos;
            if self.surgery(0.0, p, Forced::Touch(lo, hi), NONE, canon).is_none() {
                return false;
            }
        }
        for k in 0..self.alive_pieces.len() {
            let p = self.alive_pieces[k];
            self.update_edge_event(p);
        }
        for k in 0..self.reflex.len() {
            let r = self.reflex[k];
            self.rescan(r);
        }

        let budget = 200 * self.n_input as u64 + 10_000;
        let mut iters = 0u64;
        if !self.drain_zips(&mut iters, budget) {
            return false;
        }
        while let Some((t, slot)) = self.queue.pop() {
            iters += 1;
            if iters > budget {
                return false;
            }
            let t = t.max(self.now);
            self.now = t;
            if slot & 1 == 0 {
                let p = slot >> 1;
                let pc = self.pieces[p as usize];
                let (q, _) = self.edge_collapse(p, t);
                if self.surgery(t, q, Forced::Slice(&[pc.start, pc.end]), NONE, NONE).is_none() {
                    return false;
                }
            } else {
                let r = slot >> 1;
                let line = self.verts[r as usize].split_line;
                let ri = self.verts[r as usize].reflex_idx;
                if ri != NONE {
                    self.reflex_best[ri as usize] = f64::INFINITY;
                }
                let (q, _) = self.split_point(r, line, t);
                let changed = match self.find_on_line(line, r, q, t) {
                    Hit::Interior(pid) => self.surgery(t, q, Forced::Slice(&[r]), pid, NONE),
                    Hit::Vertex(v) => self.surgery(t, q, Forced::Slice(&[r, v]), NONE, NONE),
                    Hit::Nothing => Some(false),
                };
                let Some(changed) = changed else { return false };
                if !changed && self.verts[r as usize].alive {
                    self.rescan(r);
                }
            }
            if !self.drain_zips(&mut iters, budget) {
                return false;
            }
        }
        self.alive_verts.is_empty()
    }

    /// Assembles one face per input edge into `out`'s flat CSR buffers.
    fn assemble_faces(&mut self, out: &mut SkeletonOut) -> bool {
        let n_faces = out.face_edges.len();
        let canon = &self.canon;
        let canon_node = |n: u32| canon.get(n as usize).copied().unwrap_or(n);
        let asm = &mut self.assembler;
        asm.half.clear();
        for a in &self.arcs {
            let (na, nb) = (canon_node(a.a), canon_node(a.b));
            if na == nb {
                continue;
            }
            asm.half.push((a.left, na, nb));
            asm.half.push((a.right, nb, na));
        }
        asm.half.sort_unstable();
        asm.half.dedup();

        asm.first.clear();
        asm.first.resize(n_faces + 1, 0);
        for &(face, _, _) in &asm.half {
            let Some(slot) = asm.first.get_mut(face as usize + 1) else { return false };
            *slot += 1;
        }
        for f in 0..n_faces {
            asm.first[f + 1] += asm.first[f];
        }
        asm.used.clear();
        asm.used.resize(asm.half.len(), false);

        out.face_verts.clear();
        out.face_ranges.clear();
        out.face_ranges.reserve(n_faces);

        for (f, &(orig_start, orig_end)) in out.face_edges.iter().enumerate() {
            let (start, end) = (canon_node(orig_start as u32), canon_node(orig_end as u32));
            let lo = asm.first[f];
            let hi = asm.first[f + 1];
            let hs = &asm.half[lo..hi];
            let range_start = out.face_verts.len();
            out.face_verts.push(orig_end);

            let mut cur = end;
            let mut prev_dir = self.nodes[end as usize].pos - self.nodes[start as usize].pos;
            let mut steps = 0usize;
            while cur != start {
                steps += 1;
                if steps > hs.len() + 1 {
                    return false;
                }
                let k0 = hs.partition_point(|h| h.1 < cur);
                // When only one unused half-arc leaves `cur`, take it directly
                // without calling `atan2`.
                let mut chosen = None;
                let mut multiple = false;
                let mut k = k0;
                while k < hs.len() && hs[k].1 == cur {
                    if !asm.used[lo + k] {
                        if chosen.is_some() {
                            multiple = true;
                            break;
                        }
                        chosen = Some(k);
                    }
                    k += 1;
                }
                let chosen = if multiple {
                    let mut best: Option<usize> = None;
                    let mut best_ang = f64::INFINITY;
                    let back = -prev_dir;
                    let mut k = k0;
                    while k < hs.len() && hs[k].1 == cur {
                        if !asm.used[lo + k] {
                            let dir = self.nodes[hs[k].2 as usize].pos - self.nodes[cur as usize].pos;
                            let a = ccw_angle(dir, back);
                            let a = if a <= 0.0 { TAU } else { a };
                            if best.is_none() || a < best_ang {
                                best = Some(k);
                                best_ang = a;
                            }
                        }
                        k += 1;
                    }
                    best
                } else {
                    chosen
                };
                let Some(k) = chosen else { return false };
                asm.used[lo + k] = true;
                let nx = hs[k].2;
                prev_dir = self.nodes[nx as usize].pos - self.nodes[cur as usize].pos;
                cur = nx;
                out.face_verts.push(if nx == start { orig_start } else { nx as usize });
            }
            out.face_ranges.push((range_start, out.face_verts.len()));
        }
        true
    }
}
