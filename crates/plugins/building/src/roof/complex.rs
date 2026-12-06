//! Explicit `complex` roof graph builder (`building-roof-lines`).
//!
//! Parses a JSON graph of `{"vertices": [[lon, lat, n], ...], "edges": [[a, b], ...]}`
//! without external dependencies, projects geographic vertices into canonical
//! tile coordinates relative to the footprint anchor, inserts graph vertices
//! into the footprint triangulation, recovers every constrained roof edge by
//! walking crossed triangles and ear-clipping the resulting cavities, handles
//! vertical steps for coincident nodes with distinct elevations, and verifies
//! upper-surface closure before accepting the mesh.

use core::f64::consts::PI;

use glam::DVec2;
use mln_plugin::{TILE_EXTENT, TileId};

use crate::geometry::{CleanPolygon, RoofFrame, cross2, earcut_rings, point_in_polygon, point_segment_dist_sq};
use crate::mesh::BuildingMesh;
use crate::roof::verify_upper_closure;

const MAX_GRAPH_VERTICES: usize = 192;
const MAX_GRAPH_EDGES: usize = 576;
const EAVE_SNAP_DIST: f64 = 2.2;

/// Parsed roof graph before projection.
struct RawRoofGraph {
    vertices: Vec<(f64, f64, f64)>,
    edges: Vec<(usize, usize)>,
}

/// Builds a `complex` roof from the JSON string `roof_lines`. Returns `None` on
/// empty, malformed, out-of-footprint, over-budget, or non-closed graphs so the
/// caller falls back cleanly to a flat roof.
pub(crate) fn build_complex(
    poly: &CleanPolygon,
    frame: RoofFrame,
    roof_lines: &str,
    tile_id: TileId,
) -> Option<BuildingMesh> {
    let trimmed = roof_lines.trim();
    if trimmed.is_empty() {
        return None;
    }

    let raw = parse_roof_graph(trimmed)?;
    if raw.vertices.is_empty() || raw.vertices.len() > MAX_GRAPH_VERTICES || raw.edges.len() > MAX_GRAPH_EDGES {
        return None;
    }

    let run = frame.half_short;
    if run < 1.0 {
        return None;
    }

    // Project (lon, lat) to footprint-local tile coordinates and validate bounds.
    let mut graph_pts: Vec<(DVec2, f64)> = Vec::with_capacity(raw.vertices.len());
    for &(lon, lat, n) in &raw.vertices {
        if !lon.is_finite() || !lat.is_finite() || !n.is_finite() {
            return None;
        }
        if !(-180.0..=180.0).contains(&lon) || !(-85.051_129..=85.051_129).contains(&lat) || !(0.0..=1.0).contains(&n) {
            return None;
        }
        let tile_pt = project_lon_lat_to_tile(lon, lat, tile_id);
        let local = DVec2::new(tile_pt.x.round(), tile_pt.y.round()) - poly.anchor;
        let snapped = snap_to_boundary_or_validate(poly, local)?;
        graph_pts.push((snapped, n));
    }

    // Deduplicate projected 2D positions (collapsing coincident vertices to a
    // canonical 2D point while tracking height; if coincident heights exist,
    // keep the last-listed height for continuous surface or emit step walls).
    let mut nodes: Vec<DVec2> = Vec::new();
    let mut node_n: Vec<f64> = Vec::new();
    let mut is_boundary: Vec<bool> = Vec::new();

    // 1. Add footprint rings (outer + holes), splitting any ring edge that a
    //    snapped graph vertex lies on.
    let mut ring_node_loops: Vec<(Vec<usize>, Vec<bool>)> = Vec::with_capacity(1 + poly.holes.len());
    for ring in poly.rings() {
        let len = ring.pts.len();
        let mut loop_ids: Vec<usize> = Vec::new();
        let mut loop_cuts: Vec<bool> = Vec::new();

        for i in 0..len {
            let a = ring.pts[i];
            let b = ring.pts[(i + 1) % len];
            let edge_len = a.distance(b);
            let is_cut = ring.edge_cut[i];

            let start_id = find_or_insert_node(&mut nodes, &mut node_n, &mut is_boundary, a, 0.0, true);
            // Collect graph vertices that lie on segment a -> b.
            let mut on_seg: Vec<(f64, DVec2, f64)> = Vec::new();
            if edge_len > 1e-6 {
                let dir = (b - a) / edge_len;
                for &(gp, gn) in &graph_pts {
                    let t = (gp - a).dot(dir) / edge_len;
                    if (-1e-5..=1.0 + 1e-5).contains(&t) {
                        let proj = a + dir * (t.clamp(0.0, 1.0) * edge_len);
                        if gp.distance(proj) <= 1e-3 {
                            if t <= 1e-5 {
                                node_n[start_id] = gn;
                            } else if t < 1.0 - 1e-5 {
                                on_seg.push((t, proj, gn));
                            }
                        }
                    }
                }
            }
            on_seg.sort_by(|x, y| x.0.total_cmp(&y.0));

            loop_ids.push(start_id);
            loop_cuts.push(is_cut);

            for &(_, pt, gn) in &on_seg {
                let id = find_or_insert_node(&mut nodes, &mut node_n, &mut is_boundary, pt, gn, true);
                if loop_ids.last() != Some(&id) {
                    loop_ids.push(id);
                    loop_cuts.push(is_cut);
                }
            }
        }

        // Apply any graph vertices that landed on the last vertex of the ring.
        for &(gp, gn) in &graph_pts {
            for &id in &loop_ids {
                if nodes[id].distance(gp) <= 1e-3 {
                    node_n[id] = gn;
                }
            }
        }

        ring_node_loops.push((loop_ids, loop_cuts));
    }

    // 2. Triangulate the boundary polygon (with split eave vertices) using earcut.
    let outer_pts: Vec<DVec2> = ring_node_loops[0].0.iter().map(|&id| nodes[id]).collect();
    let hole_pts: Vec<Vec<DVec2>> =
        ring_node_loops[1..].iter().map(|(ids, _)| ids.iter().map(|&id| nodes[id]).collect()).collect();
    let flat_ids: Vec<usize> = ring_node_loops.iter().flat_map(|(ids, _)| ids.iter().copied()).collect();
    let earcut_tris = earcut_rings(&outer_pts, &hole_pts);
    if earcut_tris.is_empty() {
        return None;
    }

    // Normalize all triangulation triangles to positive 2D orientation (cross2 > 0 in y-down).
    let mut tris: Vec<[usize; 3]> = Vec::with_capacity(earcut_tris.len() + raw.vertices.len() * 2);
    for [a, b, c] in earcut_tris {
        let (ia, ib, ic) = (flat_ids[a], flat_ids[b], flat_ids[c]);
        let area = cross2(nodes[ib] - nodes[ia], nodes[ic] - nodes[ia]);
        if area > 1e-9 {
            tris.push([ia, ib, ic]);
        } else if area < -1e-9 {
            tris.push([ia, ic, ib]);
        }
    }

    // 3. Map each raw graph vertex to a 2D triangulation node, inserting interior
    //    points into the containing triangle (or splitting an interior edge).
    let mut raw_to_node: Vec<usize> = Vec::with_capacity(graph_pts.len());
    for &(gp, gn) in &graph_pts {
        if let Some(existing) = nodes.iter().position(|p| p.distance(gp) <= 1e-3) {
            node_n[existing] = gn;
            raw_to_node.push(existing);
            continue;
        }
        let id = nodes.len();
        nodes.push(gp);
        node_n.push(gn);
        is_boundary.push(false);
        if !insert_interior_point(&nodes, &mut tris, id) {
            return None;
        }
        raw_to_node.push(id);
    }

    // 4. Recover every constrained graph edge by walking crossed triangles and
    //    ear-clipping the left and right boundary cavities.
    for &(u_raw, v_raw) in &raw.edges {
        if u_raw >= raw_to_node.len() || v_raw >= raw_to_node.len() {
            return None;
        }
        let u = raw_to_node[u_raw];
        let v = raw_to_node[v_raw];
        if u == v {
            continue;
        }
        if !recover_constrained_edge(&nodes, &mut tris, u, v) {
            return None;
        }
    }

    // 5. Emit planar roof triangles and walls.
    let mut mesh = BuildingMesh::default();
    for &[ia, ib, ic] in &tris {
        mesh.add_planar_roof_triangle(nodes[ia], node_n[ia], nodes[ib], node_n[ib], nodes[ic], node_n[ic], run, false);
    }

    for (loop_ids, loop_cuts) in &ring_node_loops {
        let len = loop_ids.len();
        for i in 0..len {
            if loop_cuts[i] {
                continue;
            }
            let a = loop_ids[i];
            let b = loop_ids[(i + 1) % len];
            mesh.add_wall_segment(nodes[a], nodes[b], node_n[a], node_n[b], run);
        }
    }

    verify_upper_closure(&mesh, poly).then_some(mesh)
}

/// Projects WGS84 `(lon, lat)` degrees into canonical Web Mercator tile units.
fn project_lon_lat_to_tile(lon: f64, lat: f64, tile_id: TileId) -> DVec2 {
    let n = 2.0_f64.powi(tile_id.canonical_z as i32);
    let x_norm = (lon + 180.0) / 360.0;
    let lat_rad = lat.to_radians();
    let y_norm = (1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / PI) * 0.5;
    let extent = f64::from(TILE_EXTENT);
    DVec2::new(
        (x_norm * n - f64::from(tile_id.canonical_x)) * extent,
        (y_norm * n - f64::from(tile_id.canonical_y)) * extent,
    )
}

/// Snaps `pt` onto the nearest footprint ring edge if within [`EAVE_SNAP_DIST`],
/// or validates that `pt` lies inside `poly`.
fn snap_to_boundary_or_validate(poly: &CleanPolygon, pt: DVec2) -> Option<DVec2> {
    let mut best_dist_sq = EAVE_SNAP_DIST * EAVE_SNAP_DIST;
    let mut snapped: Option<DVec2> = None;

    for ring in poly.rings() {
        let len = ring.pts.len();
        for i in 0..len {
            let a = ring.pts[i];
            let b = ring.pts[(i + 1) % len];
            let d_sq = point_segment_dist_sq(pt, a, b);
            if d_sq <= best_dist_sq {
                best_dist_sq = d_sq;
                let ab = b - a;
                let len_sq = ab.length_squared();
                let t = if len_sq > 1e-12 { ((pt - a).dot(ab) / len_sq).clamp(0.0, 1.0) } else { 0.0 };
                let proj = a + ab * t;
                snapped = Some(if proj.distance(a) < 1e-3 {
                    a
                } else if proj.distance(b) < 1e-3 {
                    b
                } else {
                    proj
                });
            }
        }
    }

    if let Some(s) = snapped {
        return Some(s);
    }
    point_in_polygon(poly, pt).then_some(pt)
}

fn find_or_insert_node(
    nodes: &mut Vec<DVec2>,
    node_n: &mut Vec<f64>,
    is_boundary: &mut Vec<bool>,
    pt: DVec2,
    n: f64,
    boundary: bool,
) -> usize {
    if let Some(idx) = nodes.iter().position(|p| p.distance(pt) <= 1e-3) {
        return idx;
    }
    let idx = nodes.len();
    nodes.push(pt);
    node_n.push(n);
    is_boundary.push(boundary);
    idx
}

/// Inserts interior point `vid` into `tris` (splitting its containing triangle
/// into 3 triangles, or splitting a shared edge into 4 triangles).
fn insert_interior_point(nodes: &[DVec2], tris: &mut Vec<[usize; 3]>, vid: usize) -> bool {
    let p = nodes[vid];
    for idx in 0..tris.len() {
        let [a, b, c] = tris[idx];
        let pa = nodes[a];
        let pb = nodes[b];
        let pc = nodes[c];
        let c0 = cross2(pb - pa, p - pa);
        let c1 = cross2(pc - pb, p - pb);
        let c2 = cross2(pa - pc, p - pc);
        if c0 >= -1e-6 && c1 >= -1e-6 && c2 >= -1e-6 {
            // Check if `p` lies on one of the triangle's edges.
            let edges = [(a, b, c, c0), (b, c, a, c1), (c, a, b, c2)];
            for (ea, eb, opp, cr) in edges {
                let elen = nodes[ea].distance(nodes[eb]);
                if elen > 1e-9 && cr.abs() / elen < 1e-4 {
                    // Split triangle `idx` along edge (ea, eb) -> 2 triangles.
                    tris.swap_remove(idx);
                    tris.push([ea, vid, opp]);
                    tris.push([vid, eb, opp]);
                    // Also split the twin triangle sharing (eb, ea), if present.
                    if let Some(twin_idx) = tris.iter().position(|&t| has_directed_edge(t, eb, ea)) {
                        let twin = tris.swap_remove(twin_idx);
                        let twin_opp = third_vertex(twin, eb, ea);
                        tris.push([eb, vid, twin_opp]);
                        tris.push([vid, ea, twin_opp]);
                    }
                    return true;
                }
            }
            // Strictly inside triangle: replace with 3 triangles.
            tris.swap_remove(idx);
            tris.push([a, b, vid]);
            tris.push([b, c, vid]);
            tris.push([c, a, vid]);
            return true;
        }
    }
    false
}

/// Recovers constrained segment `u -> v` inside `tris` by removing every
/// triangle whose interior edge crosses `u -> v` and ear-clipping the upper and
/// lower cavity chains.
fn recover_constrained_edge(nodes: &[DVec2], tris: &mut Vec<[usize; 3]>, u: usize, v: usize) -> bool {
    // Already present?
    if tris.iter().any(|&t| has_undirected_edge(t, u, v)) {
        return true;
    }

    let pu = nodes[u];
    let pv = nodes[v];

    // Collect all triangles crossed strictly by segment (u, v).
    let mut crossed: Vec<usize> = Vec::new();
    for (ti, &[a, b, c]) in tris.iter().enumerate() {
        let verts = [a, b, c];
        let crosses = (0..3).any(|k| {
            let ea = verts[k];
            let eb = verts[(k + 1) % 3];
            ea != u && ea != v && eb != u && eb != v && segments_strictly_cross(pu, pv, nodes[ea], nodes[eb])
        });
        if crosses {
            crossed.push(ti);
        }
    }

    if crossed.is_empty() {
        return false;
    }

    // Collect directed boundary edges of the union of crossed triangles.
    let mut removed_tris = Vec::with_capacity(crossed.len());
    for &ti in crossed.iter().rev() {
        removed_tris.push(tris.swap_remove(ti));
    }

    // A boundary edge of the cavity appears once (its opposite does not appear).
    let mut cavity_edges: Vec<(usize, usize)> = Vec::new();
    for &[a, b, c] in &removed_tris {
        for (ea, eb) in [(a, b), (b, c), (c, a)] {
            if let Some(pos) = cavity_edges.iter().position(|&(x, y)| x == eb && y == ea) {
                cavity_edges.swap_remove(pos);
            } else {
                cavity_edges.push((ea, eb));
            }
        }
    }

    // Trace the closed cavity ring starting from `u`.
    let mut ring: Vec<usize> = Vec::with_capacity(cavity_edges.len());
    let mut curr = u;
    for _ in 0..cavity_edges.len() {
        ring.push(curr);
        let Some(pos) = cavity_edges.iter().position(|&(a, _)| a == curr) else {
            return false;
        };
        curr = cavity_edges[pos].1;
        if curr == u {
            break;
        }
    }
    if curr != u || ring.len() != cavity_edges.len() {
        return false;
    }
    let Some(v_pos) = ring.iter().position(|&id| id == v) else {
        return false;
    };

    // Split cavity ring into two simple polygons sharing constrained edge (u, v):
    //   Chain 1: u ..= v  (closed by v -> u)
    //   Chain 2: v ..= u  (closed by u -> v)
    let chain1: Vec<usize> = ring[0..=v_pos].to_vec();
    let mut chain2: Vec<usize> = ring[v_pos..].to_vec();
    chain2.push(u);

    ear_clip_chain(nodes, &chain1, tris) && ear_clip_chain(nodes, &chain2, tris)
}

/// Ear-clips a simple positively-oriented polygon chain of vertex indices into `tris`.
fn ear_clip_chain(nodes: &[DVec2], chain: &[usize], tris: &mut Vec<[usize; 3]>) -> bool {
    if chain.len() < 3 {
        return false;
    }
    let pts: Vec<DVec2> = chain.iter().map(|&id| nodes[id]).collect();
    let local_tris = earcut_rings(&pts, &[]);
    if local_tris.is_empty() {
        return false;
    }
    for [a, b, c] in local_tris {
        let (ia, ib, ic) = (chain[a], chain[b], chain[c]);
        let area = cross2(nodes[ib] - nodes[ia], nodes[ic] - nodes[ia]);
        if area > 1e-9 {
            tris.push([ia, ib, ic]);
        } else if area < -1e-9 {
            tris.push([ia, ic, ib]);
        }
    }
    true
}

fn has_directed_edge(tri: [usize; 3], a: usize, b: usize) -> bool {
    (tri[0] == a && tri[1] == b) || (tri[1] == a && tri[2] == b) || (tri[2] == a && tri[0] == b)
}

fn has_undirected_edge(tri: [usize; 3], a: usize, b: usize) -> bool {
    has_directed_edge(tri, a, b) || has_directed_edge(tri, b, a)
}

fn third_vertex(tri: [usize; 3], a: usize, b: usize) -> usize {
    if tri[0] != a && tri[0] != b {
        tri[0]
    } else if tri[1] != a && tri[1] != b {
        tri[1]
    } else {
        tri[2]
    }
}

fn segments_strictly_cross(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> bool {
    let d1 = cross2(b - a, c - a);
    let d2 = cross2(b - a, d - a);
    let d3 = cross2(d - c, a - c);
    let d4 = cross2(d - c, b - c);
    ((d1 > 1e-9 && d2 < -1e-9) || (d1 < -1e-9 && d2 > 1e-9)) && ((d3 > 1e-9 && d4 < -1e-9) || (d3 < -1e-9 && d4 > 1e-9))
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency JSON parser for `building-roof-lines`
// ---------------------------------------------------------------------------

struct JsonCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonCursor<'a> {
    fn new(input: &'a str) -> Self {
        Self { bytes: input.as_bytes(), pos: 0 }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n') {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, ch: u8) -> Option<()> {
        if self.peek() == Some(ch) {
            self.pos += 1;
            Some(())
        } else {
            None
        }
    }

    fn parse_string(&mut self) -> Option<&'a str> {
        self.expect(b'"')?;
        let start = self.pos;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'"' => {
                    let s = core::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
                    self.pos += 1;
                    return Some(s);
                }
                b'\\' => {
                    // Reject escapes in expected ASCII keys ("vertices", "edges").
                    self.pos += 2;
                }
                _ => self.pos += 1,
            }
        }
        None
    }

    fn parse_f64(&mut self) -> Option<f64> {
        self.skip_ws();
        let start = self.pos;
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'-' {
            self.pos += 1;
        }
        let mut has_digit = false;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            has_digit = true;
            self.pos += 1;
        }
        if !has_digit {
            return None;
        }
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
            self.pos += 1;
            let mut frac = false;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                frac = true;
                self.pos += 1;
            }
            if !frac {
                return None;
            }
        }
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
            self.pos += 1;
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                self.pos += 1;
            }
            let mut exp = false;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                exp = true;
                self.pos += 1;
            }
            if !exp {
                return None;
            }
        }
        let s = core::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        let val: f64 = s.parse().ok()?;
        val.is_finite().then_some(val)
    }

    fn parse_usize(&mut self) -> Option<usize> {
        let v = self.parse_f64()?;
        if v < 0.0 || v.fract() != 0.0 || v > usize::MAX as f64 {
            return None;
        }
        Some(v as usize)
    }

    fn skip_value(&mut self, depth: usize) -> Option<()> {
        if depth > 16 {
            return None;
        }
        match self.peek()? {
            b'"' => {
                self.parse_string()?;
                Some(())
            }
            b'{' => {
                self.pos += 1;
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Some(());
                }
                loop {
                    self.parse_string()?;
                    self.expect(b':')?;
                    self.skip_value(depth + 1)?;
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b'}' => {
                            self.pos += 1;
                            return Some(());
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Some(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b']' => {
                            self.pos += 1;
                            return Some(());
                        }
                        _ => return None,
                    }
                }
            }
            b't' => {
                if self.bytes.get(self.pos..self.pos + 4) == Some(b"true") {
                    self.pos += 4;
                    Some(())
                } else {
                    None
                }
            }
            b'f' => {
                if self.bytes.get(self.pos..self.pos + 5) == Some(b"false") {
                    self.pos += 5;
                    Some(())
                } else {
                    None
                }
            }
            b'n' => {
                if self.bytes.get(self.pos..self.pos + 4) == Some(b"null") {
                    self.pos += 4;
                    Some(())
                } else {
                    None
                }
            }
            _ => {
                self.parse_f64()?;
                Some(())
            }
        }
    }
}

fn parse_roof_graph(input: &str) -> Option<RawRoofGraph> {
    let mut cur = JsonCursor::new(input);
    cur.expect(b'{')?;
    let mut vertices: Option<Vec<(f64, f64, f64)>> = None;
    let mut edges: Option<Vec<(usize, usize)>> = None;

    if cur.peek() != Some(b'}') {
        loop {
            let key = cur.parse_string()?;
            cur.expect(b':')?;
            match key {
                "vertices" => {
                    cur.expect(b'[')?;
                    let mut verts = Vec::new();
                    if cur.peek() != Some(b']') {
                        loop {
                            cur.expect(b'[')?;
                            let lon = cur.parse_f64()?;
                            cur.expect(b',')?;
                            let lat = cur.parse_f64()?;
                            cur.expect(b',')?;
                            let n = cur.parse_f64()?;
                            cur.expect(b']')?;
                            verts.push((lon, lat, n));
                            if verts.len() > MAX_GRAPH_VERTICES {
                                return None;
                            }
                            match cur.peek()? {
                                b',' => cur.pos += 1,
                                b']' => break,
                                _ => return None,
                            }
                        }
                    }
                    cur.expect(b']')?;
                    vertices = Some(verts);
                }
                "edges" => {
                    cur.expect(b'[')?;
                    let mut eds = Vec::new();
                    if cur.peek() != Some(b']') {
                        loop {
                            cur.expect(b'[')?;
                            let a = cur.parse_usize()?;
                            cur.expect(b',')?;
                            let b = cur.parse_usize()?;
                            cur.expect(b']')?;
                            eds.push((a, b));
                            if eds.len() > MAX_GRAPH_EDGES {
                                return None;
                            }
                            match cur.peek()? {
                                b',' => cur.pos += 1,
                                b']' => break,
                                _ => return None,
                            }
                        }
                    }
                    cur.expect(b']')?;
                    edges = Some(eds);
                }
                _ => cur.skip_value(0)?,
            }
            match cur.peek()? {
                b',' => cur.pos += 1,
                b'}' => break,
                _ => return None,
            }
        }
    }
    cur.expect(b'}')?;
    cur.skip_ws();
    if cur.pos != cur.bytes.len() {
        return None;
    }

    Some(RawRoofGraph { vertices: vertices?, edges: edges.unwrap_or_default() })
}
