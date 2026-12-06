//! 2D polygon geometry utilities: ring classification, tile-cut detection,
//! ring cleanup, rotating-calipers bounding rectangle, roof frames, and earcut
//! triangulation.
//!
//! Tile coordinates have `+x` east and `+y` south (left-handed with `+z` up).
//! Normalized exterior rings have positive signed area (clockwise on screen)
//! and normalized hole rings have negative signed area (counter-clockwise on
//! screen). For any directed edge `a -> b` of a normalized ring, `(dy, -dx)`
//! points outward from the building solid and `(-dy, dx)` points inward.

use glam::DVec2;
use mln_plugin::{PointI16, TILE_EXTENT};

/// Minimum vertex count for a valid polygon ring.
pub(crate) const MIN_RING_VERTICES: usize = 3;
/// Minimum polygon ring area in squared tile units.
pub(crate) const MIN_RING_AREA: f64 = 1.0;
/// Jitter / spike snap distance in tile units.
const CLEAN_EPS: f64 = 0.5;

/// Outermost tile-buffer coordinates observed across a tile's features, used to
/// identify edges clipped by the tile generator along the source's buffer.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TileClipBounds {
    pub(crate) min_x: i16,
    pub(crate) max_x: i16,
    pub(crate) min_y: i16,
    pub(crate) max_y: i16,
    pub(crate) has_any: bool,
}

impl TileClipBounds {
    pub(crate) fn include(&mut self, p: PointI16) {
        if self.has_any {
            self.min_x = self.min_x.min(p.x);
            self.max_x = self.max_x.max(p.x);
            self.min_y = self.min_y.min(p.y);
            self.max_y = self.max_y.max(p.y);
        } else {
            self.min_x = p.x;
            self.max_x = p.x;
            self.min_y = p.y;
            self.max_y = p.y;
            self.has_any = true;
        }
    }

    /// Whether coordinate `v` lies on a plausible tile-buffer clip line (at
    /// least 64 tile units outside `[0, TILE_EXTENT]` and aligned to a 16-unit
    /// buffer step, as MVT and GeoJSON tile clippers produce).
    fn is_clip_coord(v: i16) -> bool {
        let dist = if v < 0 {
            -i32::from(v)
        } else if i32::from(v) > TILE_EXTENT {
            i32::from(v) - TILE_EXTENT
        } else {
            return false;
        };
        dist >= 64 && dist % 16 == 0
    }

    /// Whether edge `a -> b` lies on a source clip line outside `[0, TILE_EXTENT]`.
    #[must_use]
    pub(crate) fn is_cut_edge(&self, a: PointI16, b: PointI16) -> bool {
        if !self.has_any {
            return false;
        }
        let on_x = a.x == b.x
            && Self::is_clip_coord(a.x)
            && ((a.x < 0 && a.x == self.min_x) || (i32::from(a.x) > TILE_EXTENT && a.x == self.max_x));
        let on_y = a.y == b.y
            && Self::is_clip_coord(a.y)
            && ((a.y < 0 && a.y == self.min_y) || (i32::from(a.y) > TILE_EXTENT && a.y == self.max_y));
        on_x || on_y
    }
}

/// Whether edge `a -> b` runs along any axis-aligned line outside `[0, TILE_EXTENT]`.
/// Matches `fill_extrusion::rings::is_boundary_edge`.
#[must_use]
pub(crate) fn is_boundary_edge(a: PointI16, b: PointI16) -> bool {
    let outside = |v: i16| v < 0 || i32::from(v) > TILE_EXTENT;
    (a.x == b.x && outside(a.x)) || (a.y == b.y && outside(a.y))
}

/// Signed shoelace area of an integer ring in tile coordinates (`+x` east, `+y` south).
/// Positive means clockwise on screen; negative means counter-clockwise.
#[must_use]
pub(crate) fn signed_area_i16(ring: &[PointI16]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0i64;
    let mut prev = ring[n - 1];
    for &p in ring {
        sum += i64::from(prev.x) * i64::from(p.y) - i64::from(p.x) * i64::from(prev.y);
        prev = p;
    }
    0.5 * sum as f64
}

/// Signed shoelace area of a floating-point ring (`+x` east, `+y` south).
#[must_use]
pub(crate) fn signed_area_f64(ring: &[DVec2]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    let mut prev = ring[n - 1];
    for &p in ring {
        sum += prev.x * p.y - p.x * prev.y;
        prev = p;
    }
    0.5 * sum
}

/// Groups a feature's rings into polygons (outer ring followed by zero or more
/// holes), matching MVT / `mln_style::feature::classify_rings`.
#[must_use]
pub(crate) fn classify_rings(rings: &[Vec<PointI16>]) -> Vec<Vec<Vec<PointI16>>> {
    let mut polygons: Vec<Vec<Vec<PointI16>>> = Vec::new();
    if rings.len() <= 1 {
        if let Some(first) = rings.first()
            && !first.is_empty()
        {
            polygons.push(vec![first.clone()]);
        }
        return polygons;
    }

    let mut current: Vec<Vec<PointI16>> = Vec::new();
    let mut outer_sign: i8 = 0;

    for ring in rings {
        let area = signed_area_i16(ring);
        if area == 0.0 {
            continue;
        }
        let sign = if area < 0.0 { -1 } else { 1 };
        if outer_sign == 0 {
            outer_sign = sign;
        }
        if sign == outer_sign && !current.is_empty() {
            polygons.push(core::mem::take(&mut current));
        }
        current.push(ring.clone());
    }

    if !current.is_empty() {
        polygons.push(current);
    }
    polygons
}

/// Floored mean of a polygon's vertices (exterior and holes, excluding each
/// ring's closing duplicate), matching `fill_extrusion::polygon_centroid`.
#[must_use]
pub(crate) fn polygon_centroid(rings: &[Vec<PointI16>]) -> PointI16 {
    let (mut x, mut y, mut count) = (0i64, 0i64, 0i64);
    for ring in rings {
        let closed = ring.len() > 1 && ring.first() == ring.last();
        let end = ring.len() - usize::from(closed);
        for &p in &ring[..end] {
            x += i64::from(p.x);
            y += i64::from(p.y);
            count += 1;
        }
    }
    let count = count.max(1);
    PointI16::new(x.div_euclid(count) as i16, y.div_euclid(count) as i16)
}

/// A cleaned ring in footprint-local coordinates (shifted by the footprint's
/// floored minimum corner for cross-tile determinism).
#[derive(Clone, Debug)]
pub(crate) struct CleanRing {
    pub(crate) pts: Vec<DVec2>,
    /// `edge_cut[i]` is true when the edge `pts[i] -> pts[(i + 1) % len]` is a
    /// source tile-buffer cut edge and must emit no wall.
    pub(crate) edge_cut: Vec<bool>,
}

/// A cleaned, normalized polygon ready for roof construction.
#[derive(Clone, Debug)]
pub(crate) struct CleanPolygon {
    /// Floored minimum `(x, y)` corner in tile space subtracted from all local
    /// coordinates so translated tile copies compute identical geometry.
    pub(crate) anchor: DVec2,
    /// Exterior ring (positive signed area, CW in y-down tile space).
    pub(crate) outer: CleanRing,
    /// Zero or more courtyard holes (negative signed area, CCW in y-down).
    pub(crate) holes: Vec<CleanRing>,
    /// True if any ring in the raw polygon touched a source cut line.
    pub(crate) is_cut: bool,
}

impl CleanPolygon {
    /// Returns all rings (`outer` followed by `holes`).
    pub(crate) fn rings(&self) -> impl Iterator<Item = &CleanRing> {
        core::iter::once(&self.outer).chain(self.holes.iter())
    }

    /// Total number of vertices across outer ring and all holes.
    #[must_use]
    pub(crate) fn total_vertices(&self) -> usize {
        self.outer.pts.len() + self.holes.iter().map(|h| h.pts.len()).sum::<usize>()
    }

    /// Signed area of the exterior minus holes.
    #[must_use]
    pub(crate) fn net_area(&self) -> f64 {
        let mut area = signed_area_f64(&self.outer.pts);
        for hole in &self.holes {
            area += signed_area_f64(&hole.pts);
        }
        area
    }

    /// Whether at least one edge across the exterior and holes is a real
    /// (non-cut) building wall.
    #[must_use]
    pub(crate) fn has_any_real_edge(&self) -> bool {
        self.rings().any(|r| r.edge_cut.iter().any(|&c| !c))
    }

    /// Whether the polygon lies completely outside the canonical
    /// `[0, TILE_EXTENT] × [0, TILE_EXTENT]` tile square (a pure buffer-zone
    /// fragment owned entirely by a neighboring tile).
    #[must_use]
    pub(crate) fn is_outside_tile(&self) -> bool {
        let (mut min_x, mut max_x, mut min_y, mut max_y) =
            (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
        for &p in &self.outer.pts {
            let w = p + self.anchor;
            min_x = min_x.min(w.x);
            max_x = max_x.max(w.x);
            min_y = min_y.min(w.y);
            max_y = max_y.max(w.y);
        }
        let extent = f64::from(TILE_EXTENT);
        max_x <= 0.0 || min_x >= extent || max_y <= 0.0 || min_y >= extent
    }
}

/// Cleans and normalizes a classified polygon (outer + holes) into a
/// translation-invariant local frame. Returns `None` if the exterior is
/// degenerate.
#[must_use]
pub(crate) fn clean_polygon(raw_rings: &[Vec<PointI16>], clip: &TileClipBounds) -> Option<CleanPolygon> {
    let raw_outer = raw_rings.first()?;
    let (outer_world, outer_cut_edges, mut is_cut) = clean_ring_points(raw_outer, true, clip)?;

    // Compute floored integer anchor from the cleaned exterior's minimum corner.
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    for &p in &outer_world {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return None;
    }
    let anchor = DVec2::new(min_x.floor(), min_y.floor());
    let outer = CleanRing { pts: outer_world.into_iter().map(|p| p - anchor).collect(), edge_cut: outer_cut_edges };

    let mut holes = Vec::new();
    for raw_hole in &raw_rings[1..] {
        if let Some((hole_world, hole_cut_edges, hole_is_cut)) = clean_ring_points(raw_hole, false, clip) {
            is_cut |= hole_is_cut;
            holes.push(CleanRing {
                pts: hole_world.into_iter().map(|p| p - anchor).collect(),
                edge_cut: hole_cut_edges,
            });
        }
    }

    Some(CleanPolygon { anchor, outer, holes, is_cut })
}

/// Cleans a single raw integer ring, normalizes its winding (`want_positive = true`
/// for exteriors, `false` for holes), and tracks which edges are tile-cut edges.
fn clean_ring_points(
    raw: &[PointI16],
    want_positive: bool,
    clip: &TileClipBounds,
) -> Option<(Vec<DVec2>, Vec<bool>, bool)> {
    let closed = raw.len() > 1 && raw.first() == raw.last();
    let base_len = raw.len().saturating_sub(usize::from(closed));
    if base_len < MIN_RING_VERTICES {
        return None;
    }

    let mut pts: Vec<PointI16> = Vec::with_capacity(base_len);
    for i in 0..base_len {
        let a = raw[i];
        let b = raw[(i + 1) % base_len];
        if a == b {
            continue;
        }
        pts.push(a);
    }

    if pts.len() < MIN_RING_VERTICES {
        return None;
    }

    // Normalize orientation before jitter/collinear pruning so edge_cut tracks cleanly.
    let raw_area = signed_area_i16(&pts);
    if raw_area.abs() < MIN_RING_AREA {
        return None;
    }
    if (want_positive && raw_area < 0.0) || (!want_positive && raw_area > 0.0) {
        pts.reverse();
    }

    // Build floating-point vertices + per-edge cut flag.
    let mut fpts: Vec<DVec2> = pts.iter().map(|p| DVec2::new(f64::from(p.x), f64::from(p.y))).collect();
    let mut cut_flags: Vec<bool> = (0..pts.len()).map(|i| clip.is_cut_edge(pts[i], pts[(i + 1) % pts.len()])).collect();

    // Iteratively drop near-duplicate vertices, spikes, and collinear points.
    loop {
        let n = fpts.len();
        if n < MIN_RING_VERTICES {
            return None;
        }
        let mut changed = false;

        // Pass 1: drop consecutive points within CLEAN_EPS.
        for i in 0..n {
            let next = (i + 1) % n;
            if fpts[i].distance(fpts[next]) < CLEAN_EPS {
                let prev = (i + n - 1) % n;
                let merged_cut = cut_flags[prev] && cut_flags[i];
                fpts.remove(i);
                cut_flags.remove(i);
                if prev < cut_flags.len() {
                    cut_flags[prev] = merged_cut;
                } else if let Some(last) = cut_flags.last_mut() {
                    *last = merged_cut;
                }
                changed = true;
                break;
            }
        }
        if changed {
            continue;
        }

        // Pass 2: drop collinear points and needle spikes within CLEAN_EPS.
        for i in 0..n {
            let prev = (i + n - 1) % n;
            let next = (i + 1) % n;
            let a = fpts[prev];
            let b = fpts[i];
            let c = fpts[next];
            let ab = b - a;
            let bc = c - b;
            let ac = c - a;
            let len_ab = ab.length();
            let len_bc = bc.length();
            let len_ac = ac.length();

            let is_spike = len_ac < CLEAN_EPS;
            let is_collinear = if len_ac > 1e-12 {
                let perp_dist = (ab.x * ac.y - ab.y * ac.x).abs() / len_ac;
                // Only drop interior collinear points if b projects between a and c,
                // or if it's a tiny foldback spike.
                let dot_ab_bc = ab.dot(bc);
                if dot_ab_bc >= 0.0 {
                    // Nearly straight continuation: drop if deviation < 1e-6 or < CLEAN_EPS with tiny angle.
                    perp_dist < CLEAN_EPS && (len_ab + len_bc - len_ac) < 1e-4
                } else {
                    // Foldback / needle spike: drop if perpendicular distance < CLEAN_EPS.
                    perp_dist < CLEAN_EPS
                }
            } else {
                true
            };

            if is_spike || is_collinear {
                let merged_cut = cut_flags[prev] && cut_flags[i];
                fpts.remove(i);
                cut_flags.remove(i);
                if prev < cut_flags.len() {
                    cut_flags[prev] = merged_cut;
                } else if let Some(last) = cut_flags.last_mut() {
                    *last = merged_cut;
                }
                changed = true;
                break;
            }
        }

        if !changed {
            break;
        }
    }

    if fpts.len() < MIN_RING_VERTICES {
        return None;
    }
    let area = signed_area_f64(&fpts);
    if area.abs() < MIN_RING_AREA {
        return None;
    }
    if (want_positive && area < 0.0) || (!want_positive && area > 0.0) {
        return None;
    }

    let is_cut = cut_flags.iter().any(|&c| c);
    Some((fpts, cut_flags, is_cut))
}

/// Orientation of a frame roof relative to its minimum-area bounding rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RoofOrientation {
    #[default]
    Along,
    Across,
}

/// Local orthonormal frame of a building's minimum-area bounding rectangle.
///
/// - `u` runs along the ridge (half-length `half_u`).
/// - `v` runs across the ridge, 90° clockwise from `u` on the map (half-width `half_v`).
/// - `u.x * v.y - u.y * v.x == +1.0`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoofFrame {
    pub(crate) center: DVec2,
    pub(crate) u: DVec2,
    pub(crate) v: DVec2,
    pub(crate) half_u: f64,
    pub(crate) half_v: f64,
    pub(crate) half_short: f64,
    pub(crate) bbox_area: f64,
}

impl RoofFrame {
    /// Transforms a footprint-local point `p` into `(u, v)` frame coordinates.
    #[must_use]
    pub(crate) fn project_uv(self, p: DVec2) -> DVec2 {
        let d = p - self.center;
        DVec2::new(d.dot(self.u), d.dot(self.v))
    }

    /// Transforms a `(u, v)` frame coordinate back into footprint-local space.
    #[must_use]
    pub(crate) fn unproject_uv(self, uv: DVec2) -> DVec2 {
        self.center + self.u * uv.x + self.v * uv.y
    }

    /// Converts a gradient `(dn/du, dn/dv)` in frame space into `(dn/dx, dn/dy)`
    /// in tile space.
    #[must_use]
    pub(crate) fn grad_to_tile(self, grad_u: f64, grad_v: f64) -> DVec2 {
        self.u * grad_u + self.v * grad_v
    }
}

/// 2D cross product `(a.x * b.y - a.y * b.x)`.
#[inline]
#[must_use]
pub(crate) fn cross2(a: DVec2, b: DVec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// Compass direction (degrees clockwise from north) as a unit vector in tile
/// coordinates (`+x` east, `+y` south).
#[must_use]
pub(crate) fn compass_dir(degrees: f64) -> DVec2 {
    let rad = degrees.to_radians();
    DVec2::new(rad.sin(), -rad.cos())
}

/// Computes the convex hull of `pts` using Andrew's monotone chain.
#[must_use]
pub(crate) fn convex_hull(pts: &[DVec2]) -> Vec<DVec2> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut sorted = pts.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    sorted.dedup_by(|a, b| a.distance_squared(*b) < 1e-18);
    if sorted.len() < 3 {
        return sorted;
    }

    let mut lower: Vec<DVec2> = Vec::with_capacity(sorted.len());
    for &p in &sorted {
        while lower.len() >= 2
            && cross2(lower[lower.len() - 1] - lower[lower.len() - 2], p - lower[lower.len() - 2]) <= 0.0
        {
            lower.pop();
        }
        lower.push(p);
    }

    let mut upper: Vec<DVec2> = Vec::with_capacity(sorted.len());
    for &p in sorted.iter().rev() {
        while upper.len() >= 2
            && cross2(upper[upper.len() - 1] - upper[upper.len() - 2], p - upper[upper.len() - 2]) <= 0.0
        {
            upper.pop();
        }
        upper.push(p);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Computes the minimum-area bounding rectangle of `outer_pts` and orients its
/// [`RoofFrame`] according to `orientation` and optional `direction_deg`
/// (negative means unset).
#[must_use]
pub(crate) fn compute_roof_frame(
    outer_pts: &[DVec2],
    orientation: RoofOrientation,
    direction_deg: Option<f64>,
) -> Option<RoofFrame> {
    let hull = convex_hull(outer_pts);
    if hull.len() < 3 {
        return None;
    }

    let mut best_area = f64::INFINITY;
    let mut best_u = DVec2::X;
    let mut best_v = DVec2::Y;
    let mut best_min_u = 0.0;
    let mut best_max_u = 0.0;
    let mut best_min_v = 0.0;
    let mut best_max_v = 0.0;

    let m = hull.len();
    for i in 0..m {
        let edge = hull[(i + 1) % m] - hull[i];
        let len = edge.length();
        if len < 1e-12 {
            continue;
        }
        let u = edge / len;
        let v = DVec2::new(-u.y, u.x);

        let (mut min_u, mut max_u) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut min_v, mut max_v) = (f64::INFINITY, f64::NEG_INFINITY);
        for &p in &hull {
            let pu = p.dot(u);
            let pv = p.dot(v);
            min_u = min_u.min(pu);
            max_u = max_u.max(pu);
            min_v = min_v.min(pv);
            max_v = max_v.max(pv);
        }
        let width_u = max_u - min_u;
        let width_v = max_v - min_v;
        let area = width_u * width_v;
        if area < best_area - 1e-9 {
            best_area = area;
            best_u = u;
            best_v = v;
            best_min_u = min_u;
            best_max_u = max_u;
            best_min_v = min_v;
            best_max_v = max_v;
        }
    }

    if !best_area.is_finite() || best_area <= 0.0 {
        return None;
    }

    let half_0 = 0.5 * (best_max_u - best_min_u);
    let half_1 = 0.5 * (best_max_v - best_min_v);
    let center = best_u * f64::midpoint(best_min_u, best_max_u) + best_v * f64::midpoint(best_min_v, best_max_v);

    // Canonicalize long and short axes.
    let (long_axis, half_long, short_axis, half_short) =
        if half_0 >= half_1 { (best_u, half_0, best_v, half_1) } else { (best_v, half_1, best_u, half_0) };

    let (u, v, half_u, half_v) = if let Some(dir_deg) = direction_deg {
        let dir = compass_dir(dir_deg);
        let dot_long = dir.dot(long_axis).abs();
        let dot_short = dir.dot(short_axis).abs();
        // Front face (+v) turns toward the axis closest to `dir`; ties use `short_axis`.
        let (mut chosen_v, chosen_half_v, chosen_half_u) = if dot_long > dot_short + 1e-9 {
            (long_axis, half_long, half_short)
        } else {
            (short_axis, half_short, half_long)
        };
        if chosen_v.dot(dir) < 0.0 {
            chosen_v = -chosen_v;
        }
        // u is 90° CCW from v in y-down tile coords so cross2(u, v) == +1.
        let chosen_u = DVec2::new(chosen_v.y, -chosen_v.x);
        (chosen_u, chosen_v, chosen_half_u, chosen_half_v)
    } else {
        let (mut chosen_u, chosen_half_u, chosen_half_v) = match orientation {
            RoofOrientation::Along => (long_axis, half_long, half_short),
            RoofOrientation::Across => (short_axis, half_short, half_long),
        };
        // Canonical sign for u: point toward +x (or +y when vertical).
        if chosen_u.x < -1e-12 || (chosen_u.x.abs() <= 1e-12 && chosen_u.y < 0.0) {
            chosen_u = -chosen_u;
        }
        let chosen_v = DVec2::new(-chosen_u.y, chosen_u.x);
        (chosen_u, chosen_v, chosen_half_u, chosen_half_v)
    };

    Some(RoofFrame { center, u, v, half_u, half_v, half_short, bbox_area: best_area })
}

/// Triangulates `outer` and `holes` using `earcut`, returning index triples
/// into the concatenated vertex list (`outer` followed by each hole in order).
#[must_use]
pub(crate) fn earcut_rings(outer: &[DVec2], holes: &[Vec<DVec2>]) -> Vec<[usize; 3]> {
    if outer.len() < 3 {
        return Vec::new();
    }
    let mut flat: Vec<[f64; 2]> = Vec::with_capacity(outer.len() + holes.iter().map(Vec::len).sum::<usize>());
    let mut hole_indices: Vec<u32> = Vec::with_capacity(holes.len());

    for &p in outer {
        flat.push([p.x, p.y]);
    }
    for hole in holes {
        if hole.len() < 3 {
            continue;
        }
        hole_indices.push(flat.len() as u32);
        for &p in hole {
            flat.push([p.x, p.y]);
        }
    }

    let mut earcut = earcut::Earcut::new();
    let mut indices: Vec<u32> = Vec::new();
    earcut.earcut(flat, &hole_indices, &mut indices);
    indices.as_chunks::<3>().0.iter().map(|&[a, b, c]| [a as usize, b as usize, c as usize]).collect()
}

/// Point-in-ring test (ray casting).
#[must_use]
pub(crate) fn point_in_ring(ring: &[DVec2], p: DVec2) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let pi = ring[i];
        let pj = ring[j];
        if ((pi.y > p.y) != (pj.y > p.y)) && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y) + pi.x) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Point-in-polygon test (inside exterior and not inside any hole).
#[must_use]
pub(crate) fn point_in_polygon(poly: &CleanPolygon, p: DVec2) -> bool {
    if !point_in_ring(&poly.outer.pts, p) {
        return false;
    }
    !poly.holes.iter().any(|h| point_in_ring(&h.pts, p))
}

/// Squared distance from point `p` to segment `a -> b`.
#[must_use]
pub(crate) fn point_segment_dist_sq(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq < 1e-18 {
        return p.distance_squared(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = a + ab * t;
    p.distance_squared(proj)
}

/// Signed distance from `p` to the boundary of `poly` (positive inside, negative outside).
#[must_use]
pub(crate) fn signed_distance_to_polygon(poly: &CleanPolygon, p: DVec2) -> f64 {
    let mut min_dist_sq = f64::INFINITY;
    for ring in poly.rings() {
        let n = ring.pts.len();
        for i in 0..n {
            let d = point_segment_dist_sq(p, ring.pts[i], ring.pts[(i + 1) % n]);
            min_dist_sq = min_dist_sq.min(d);
        }
    }
    let dist = min_dist_sq.sqrt();
    if point_in_polygon(poly, p) { dist } else { -dist }
}

/// Whether `ring` is convex (all turns right-handed / non-negative cross in
/// CW y-down coordinates).
#[must_use]
pub(crate) fn is_convex_cw(ring: &[DVec2]) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    for i in 0..n {
        let a = ring[(i + n - 1) % n];
        let b = ring[i];
        let c = ring[(i + 1) % n];
        if cross2(b - a, c - b) < -1e-9 {
            return false;
        }
    }
    true
}
