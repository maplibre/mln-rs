//! Tile-space 2D geometry primitives, ring classification, cleaning, and clipping.

use std::cmp::Ordering;

use glam::DVec2;

/// Canonical MapLibre vector tile extent.
pub(crate) const TILE_EXTENT: i32 = 8192;

/// Collinearity sine threshold for removing collinear vertices and 180-degree foldbacks.
const COLLINEAR_SIN_EPS: f64 = 1e-9;

/// Sine threshold for removing razor-thin needle spikes (`dot < 0`).
const NEEDLE_SIN_EPS: f64 = 1e-4;

/// A normalized polygon ring in anchor-local tile coordinates.
#[derive(Clone, Debug)]
pub(crate) struct CleanRing {
    /// Ring vertices without a repeated closing point, shifted by `-CleanPolygon::anchor`.
    pub(crate) pts: Vec<DVec2>,
    /// Whether edge `i -> (i + 1) % pts.len()` lies on a tile clipping boundary.
    pub(crate) edge_cut: Vec<bool>,
}

/// A cleaned, winding-normalized building footprint in anchor-local tile coordinates.
///
/// `outer` has positive signed shoelace area (CW on screen with `+x` east, `+y` south),
/// and each hole in `holes` has negative signed shoelace area (CCW on screen).
#[derive(Clone, Debug)]
pub(crate) struct CleanPolygon {
    /// Integer floor of the cleaned exterior's minimum `(x, y)` in tile coordinates.
    pub(crate) anchor: DVec2,
    /// Exterior ring (positive signed area).
    pub(crate) outer: CleanRing,
    /// Interior courtyard rings (negative signed area).
    pub(crate) holes: Vec<CleanRing>,
}

impl CleanPolygon {
    /// Iterates over the exterior ring followed by all hole rings.
    pub(crate) fn all_rings(&self) -> impl Iterator<Item = &CleanRing> {
        std::iter::once(&self.outer).chain(self.holes.iter())
    }
}

/// Returns true if all points of `ring` lie strictly past one side of `[0, TILE_EXTENT]^2`.
#[inline]
pub(crate) fn is_entirely_outside(ring: &[[i16; 2]]) -> bool {
    ring.iter().all(|p| p[0] < 0)
        || ring.iter().all(|p| i32::from(p[0]) > TILE_EXTENT)
        || ring.iter().all(|p| p[1] < 0)
        || ring.iter().all(|p| i32::from(p[1]) > TILE_EXTENT)
}

/// Returns true if raw tile edge `a -> b` lies along an axis-aligned line outside `[0, TILE_EXTENT]`.
pub(crate) fn is_boundary_edge(a: [i16; 2], b: [i16; 2]) -> bool {
    let outside = |v: i16| v < 0 || i32::from(v) > TILE_EXTENT;
    (a[0] == b[0] && outside(a[0])) || (a[1] == b[1] && outside(a[1]))
}

/// Twice the signed shoelace area of a raw integer ring (positive for CW in y-down tile space).
fn signed_area_i64(ring: &[[i16; 2]]) -> i64 {
    let Some(&last) = ring.last() else {
        return 0;
    };
    let mut prev = last;
    let mut sum = 0i64;
    for &p in ring {
        sum += i64::from(prev[0]) * i64::from(p[1]) - i64::from(p[0]) * i64::from(prev[1]);
        prev = p;
    }
    sum
}

/// Groups an array of vector-tile rings into polygons of `[outer, hole_1, ...]`.
///
/// Uses the first non-zero-area ring's winding sign to distinguish exteriors from holes.
pub(crate) fn classify_rings(rings: &[Vec<[i16; 2]>]) -> Vec<Vec<Vec<[i16; 2]>>> {
    if rings.is_empty() {
        return Vec::new();
    }
    if rings.len() == 1 {
        return vec![rings.to_vec()];
    }

    let mut polygons = Vec::new();
    let mut polygon = Vec::new();
    let mut outer_sign: i8 = 0;

    for ring in rings {
        let area = signed_area_i64(ring);
        if area == 0 {
            continue;
        }
        let sign: i8 = if area < 0 { -1 } else { 1 };
        if outer_sign == 0 {
            outer_sign = sign;
        }
        if sign == outer_sign && !polygon.is_empty() {
            polygons.push(std::mem::take(&mut polygon));
        }
        polygon.push(ring.clone());
    }

    if !polygon.is_empty() {
        polygons.push(polygon);
    }

    polygons
}

/// Computes the area-weighted centroid of a polygon's outer ring in tile coordinates.
///
/// Falls back to vertex mean if the outer ring has zero area, or `[0, 0]` if empty.
pub(crate) fn polygon_centroid(rings: &[Vec<[i16; 2]>]) -> [i16; 2] {
    let Some(outer) = rings.first() else {
        return [0, 0];
    };
    let Some(&origin) = outer.first() else {
        return [0, 0];
    };
    let Some(&last) = outer.last() else {
        return [0, 0];
    };

    let ox = f64::from(origin[0]);
    let oy = f64::from(origin[1]);
    let mut prev_x = f64::from(last[0]) - ox;
    let mut prev_y = f64::from(last[1]) - oy;
    let mut area2 = 0.0_f64;
    let mut cx = 0.0_f64;
    let mut cy = 0.0_f64;
    let mut sum_x = 0.0_f64;
    let mut sum_y = 0.0_f64;

    for &p in outer {
        let px = f64::from(p[0]) - ox;
        let py = f64::from(p[1]) - oy;
        let cross = prev_x * py - px * prev_y;
        area2 += cross;
        cx += (prev_x + px) * cross;
        cy += (prev_y + py) * cross;
        sum_x += px;
        sum_y += py;
        prev_x = px;
        prev_y = py;
    }

    let (rx, ry) = if area2.abs() > 1e-9 {
        let denom = 3.0 * area2;
        (ox + cx / denom, oy + cy / denom)
    } else {
        let inv = 1.0 / (outer.len() as f64);
        (ox + sum_x * inv, oy + sum_y * inv)
    };

    let clamp_i16 = |v: f64| -> i16 { v.round().clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16 };
    [clamp_i16(rx), clamp_i16(ry)]
}

/// Cleans a single integer ring: deduplicates consecutive points, normalizes winding
/// (`want_positive` true for outer, false for hole), and prunes collinear points and spikes.
fn clean_raw_ring(raw: &[[i16; 2]], want_positive: bool) -> Option<(Vec<[i16; 2]>, Vec<bool>)> {
    let mut pts: Vec<[i16; 2]> = Vec::with_capacity(raw.len());
    for &p in raw {
        if pts.last() != Some(&p) {
            pts.push(p);
        }
    }
    while pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 3 {
        return None;
    }

    let area = signed_area_i64(&pts);
    if area == 0 {
        return None;
    }
    if (area > 0) != want_positive {
        pts.reverse();
    }

    // Iteratively remove consecutive duplicates, collinear vertices, and needle spikes.
    let mut changed = true;
    while changed && pts.len() >= 3 {
        changed = false;

        // Pass 1: drop consecutive duplicates (including wrap-around).
        let mut deduped: Vec<[i16; 2]> = Vec::with_capacity(pts.len());
        for &p in &pts {
            if deduped.last() != Some(&p) {
                deduped.push(p);
            }
        }
        while deduped.len() > 1 && deduped.first() == deduped.last() {
            deduped.pop();
        }
        if deduped.len() != pts.len() {
            pts = deduped;
            changed = true;
            if pts.len() < 3 {
                return None;
            }
        }

        // Pass 2: drop collinear points and sharp reversing needle spikes.
        let n = pts.len();
        let mut kept = Vec::with_capacity(n);
        for i in 0..n {
            let prev = pts[(i + n - 1) % n];
            let curr = pts[i];
            let next = pts[(i + 1) % n];
            if prev == next {
                changed = true;
                continue;
            }
            let d1 = DVec2::new(f64::from(curr[0]) - f64::from(prev[0]), f64::from(curr[1]) - f64::from(prev[1]));
            let d2 = DVec2::new(f64::from(next[0]) - f64::from(curr[0]), f64::from(next[1]) - f64::from(curr[1]));
            let len_prod = d1.length() * d2.length();
            if len_prod <= 0.0 {
                changed = true;
                continue;
            }
            let sin_mag = cross2(d1, d2).abs() / len_prod;
            let is_collinear = sin_mag <= COLLINEAR_SIN_EPS;
            let is_needle = d1.dot(d2) < 0.0 && sin_mag <= NEEDLE_SIN_EPS;
            if is_collinear || is_needle {
                changed = true;
                continue;
            }
            kept.push(curr);
        }
        if kept.len() != pts.len() {
            pts = kept;
            changed = true;
        }
    }

    if pts.len() < 3 {
        return None;
    }
    let final_area = signed_area_i64(&pts);
    if final_area == 0 || (final_area > 0) != want_positive {
        return None;
    }

    let n = pts.len();
    let mut edge_cut = Vec::with_capacity(n);
    for i in 0..n {
        edge_cut.push(is_boundary_edge(pts[i], pts[(i + 1) % n]));
    }

    Some((pts, edge_cut))
}

/// Cleans raw polygon rings (`[outer, holes...]`) into an anchor-local [`CleanPolygon`].
///
/// Returns `None` if the exterior ring is missing or degenerate after cleaning.
pub(crate) fn clean_polygon(raw_rings: &[Vec<[i16; 2]>]) -> Option<CleanPolygon> {
    let raw_outer = raw_rings.first()?;
    let (outer_raw, outer_cut) = clean_raw_ring(raw_outer, true)?;

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    for &p in &outer_raw {
        min_x = min_x.min(f64::from(p[0]));
        min_y = min_y.min(f64::from(p[1]));
    }
    let anchor = DVec2::new(min_x.floor(), min_y.floor());

    let to_local = |raw: &[[i16; 2]]| -> Vec<DVec2> {
        raw.iter().map(|&p| DVec2::new(f64::from(p[0]) - anchor.x, f64::from(p[1]) - anchor.y)).collect()
    };

    let outer = CleanRing { pts: to_local(&outer_raw), edge_cut: outer_cut };
    let mut holes = Vec::with_capacity(raw_rings.len().saturating_sub(1));
    for raw_hole in raw_rings.iter().skip(1) {
        if let Some((hole_raw, hole_cut)) = clean_raw_ring(raw_hole, false) {
            holes.push(CleanRing { pts: to_local(&hole_raw), edge_cut: hole_cut });
        }
    }

    Some(CleanPolygon { anchor, outer, holes })
}

/// 2D cross product `a.x * b.y - a.y * b.x`.
#[inline]
pub(crate) fn cross2(a: DVec2, b: DVec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// Twice the signed shoelace area of a 2D ring (positive for CW in y-down tile space).
#[cfg(test)]
pub(crate) fn signed_area_2(pts: &[DVec2]) -> f64 {
    let Some(&last) = pts.last() else {
        return 0.0;
    };
    let mut prev = last;
    let mut sum = 0.0;
    for &p in pts {
        sum += cross2(prev, p);
        prev = p;
    }
    sum
}

/// Unit outward normal of normalized directed edge `a -> b`: `(dy, -dx) / len`.
#[inline]
pub(crate) fn edge_outward_normal(a: DVec2, b: DVec2) -> Option<DVec2> {
    let d = b - a;
    let len = d.length();
    if len <= 1e-12 { None } else { Some(DVec2::new(d.y / len, -d.x / len)) }
}

/// Unit inward normal of normalized directed edge `a -> b`: `(-dy, dx) / len`.
#[inline]
pub(crate) fn edge_inward_normal(a: DVec2, b: DVec2) -> Option<DVec2> {
    let d = b - a;
    let len = d.length();
    if len <= 1e-12 { None } else { Some(DVec2::new(-d.y / len, d.x / len)) }
}

/// Canonical total ordering on `DVec2` for direction-independent edge operations.
#[inline]
pub(crate) fn cmp_dvec2(a: DVec2, b: DVec2) -> Ordering {
    a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y))
}

/// Point-in-ring test using the standard ray-casting even-odd rule.
pub(crate) fn point_in_ring(p: DVec2, ring: &[DVec2]) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let a = ring[i];
        let b = ring[j];
        if (a.y > p.y) != (b.y > p.y) {
            let x_cross = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if p.x < x_cross {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Returns true if `p` lies inside `poly.outer` and outside every hole.
pub(crate) fn point_in_polygon(p: DVec2, poly: &CleanPolygon) -> bool {
    point_in_ring(p, &poly.outer.pts) && !poly.holes.iter().any(|h| point_in_ring(p, &h.pts))
}

/// Euclidean distance from point `p` to closed line segment `a -> b`.
pub(crate) fn point_to_segment_dist(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= 1e-24 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Signed distance from `p` to `poly`'s boundary (positive inside, negative outside).
pub(crate) fn signed_distance_to_polygon(p: DVec2, poly: &CleanPolygon) -> f64 {
    let mut min_dist = f64::INFINITY;
    for ring in poly.all_rings() {
        let n = ring.pts.len();
        for i in 0..n {
            let a = ring.pts[i];
            let b = ring.pts[(i + 1) % n];
            let d = point_to_segment_dist(p, a, b);
            if d < min_dist {
                min_dist = d;
            }
        }
    }
    if !min_dist.is_finite() {
        return 0.0;
    }
    if point_in_polygon(p, poly) { min_dist } else { -min_dist }
}

/// Triangulates a polygon with optional holes using `earcut`, returning `[DVec2; 3]` triangles.
pub(crate) fn triangulate_polygon(outer: &[DVec2], holes: &[&[DVec2]]) -> Vec<[DVec2; 3]> {
    if outer.len() < 3 {
        return Vec::new();
    }

    let total_pts = outer.len() + holes.iter().map(|h| h.len()).sum::<usize>();
    let mut flat: Vec<DVec2> = Vec::with_capacity(total_pts);
    let mut hole_indices: Vec<usize> = Vec::with_capacity(holes.len());

    flat.extend_from_slice(outer);
    for &hole in holes {
        if hole.len() < 3 {
            continue;
        }
        hole_indices.push(flat.len());
        flat.extend_from_slice(hole);
    }

    let mut earcut = earcut::Earcut::<f64>::new();
    let mut indices: Vec<usize> = Vec::new();
    earcut.earcut(flat.iter().map(|p| [p.x, p.y]), &hole_indices, &mut indices);

    let mut tris = Vec::with_capacity(indices.len() / 3);
    for &[i0, i1, i2] in indices.as_chunks::<3>().0 {
        if let (Some(&p0), Some(&p1), Some(&p2)) = (flat.get(i0), flat.get(i1), flat.get(i2)) {
            tris.push([p0, p1, p2]);
        }
    }
    tris
}

/// Triangulates a single simple ring using `earcut`, returning vertex index triples.
pub(crate) fn triangulate_ring(ring: &[DVec2]) -> Vec<[usize; 3]> {
    if ring.len() < 3 {
        return Vec::new();
    }
    if ring.len() == 3 {
        return vec![[0, 1, 2]];
    }
    let mut earcut = earcut::Earcut::<f64>::new();
    let mut indices: Vec<usize> = Vec::new();
    let no_holes: [usize; 0] = [];
    earcut.earcut(ring.iter().map(|p| [p.x, p.y]), &no_holes, &mut indices);

    let mut tris = Vec::with_capacity(indices.len() / 3);
    for &[i0, i1, i2] in indices.as_chunks::<3>().0 {
        if i0 < ring.len() && i1 < ring.len() && i2 < ring.len() {
            tris.push([i0, i1, i2]);
        }
    }
    tris
}

/// Computes the strictly convex hull of `pts` via Andrew's monotone chain.
///
/// Vertices are returned in positive-signed-area order (CW in y-down tile coordinates),
/// with no collinear vertices.
pub(crate) fn convex_hull(pts: &[DVec2]) -> Vec<DVec2> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut sorted = pts.to_vec();
    sorted.sort_by(|&a, &b| cmp_dvec2(a, b));
    sorted.dedup();
    if sorted.len() < 3 {
        return sorted;
    }

    let mut lower: Vec<DVec2> = Vec::with_capacity(sorted.len());
    for &p in &sorted {
        while lower.len() >= 2 {
            let a = lower[lower.len() - 2];
            let b = lower[lower.len() - 1];
            if cross2(b - a, p - a) <= 0.0 {
                lower.pop();
            } else {
                break;
            }
        }
        lower.push(p);
    }

    let mut upper: Vec<DVec2> = Vec::with_capacity(sorted.len());
    for &p in sorted.iter().rev() {
        while upper.len() >= 2 {
            let a = upper[upper.len() - 2];
            let b = upper[upper.len() - 1];
            if cross2(b - a, p - a) <= 0.0 {
                upper.pop();
            } else {
                break;
            }
        }
        upper.push(p);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Intersects segment `a -> b` with the line `normal · p = rhs`.
///
/// Orders endpoints canonically so `(a, b)` and `(b, a)` produce bit-identical points,
/// and `(-normal, -rhs)` produces the exact same point as `(normal, rhs)`.
pub(crate) fn intersect_half_plane(a: DVec2, b: DVec2, normal: DVec2, rhs: f64) -> DVec2 {
    let (lo, hi) = if cmp_dvec2(a, b).is_le() { (a, b) } else { (b, a) };
    let f_lo = normal.dot(lo) - rhs;
    let f_hi = normal.dot(hi) - rhs;
    let denom = f_lo - f_hi;
    if denom.abs() <= 1e-24 {
        return 0.5 * (lo + hi);
    }
    let t = (f_lo / denom).clamp(0.0, 1.0);
    lo + (hi - lo) * t
}

/// Removes consecutive points within `eps` distance (including wrap-around).
fn dedup_ring_pts(pts: &mut Vec<DVec2>, eps: f64) {
    let eps2 = eps * eps;
    let mut write = 0usize;
    for i in 0..pts.len() {
        let p = pts[i];
        if write == 0 || pts[write - 1].distance_squared(p) > eps2 {
            pts[write] = p;
            write += 1;
        }
    }
    pts.truncate(write);
    while pts.len() > 1 && pts.first().zip(pts.last()).is_some_and(|(a, b)| a.distance_squared(*b) <= eps2) {
        pts.pop();
    }
}

/// Clips a polygon to the half-plane `{ p : normal · p <= rhs }` via Sutherland-Hodgman.
pub(crate) fn clip_polygon_half_plane(poly: &[DVec2], normal: DVec2, rhs: f64) -> Vec<DVec2> {
    let n = poly.len();
    if n < 3 {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(n + 1);
    let mut prev = poly[n - 1];
    let mut prev_f = normal.dot(prev) - rhs;

    for &curr in poly {
        let curr_f = normal.dot(curr) - rhs;
        let prev_in = prev_f <= 0.0;
        let curr_in = curr_f <= 0.0;
        if prev_in != curr_in && prev_f != 0.0 && curr_f != 0.0 {
            out.push(intersect_half_plane(prev, curr, normal, rhs));
        }
        if curr_in {
            out.push(curr);
        }
        prev = curr;
        prev_f = curr_f;
    }

    dedup_ring_pts(&mut out, 1e-11);
    if out.len() < 3 {
        out.clear();
    }
    out
}
