//! Radial roof builders: `pyramidal`, `cone`, `dome`, and `onion`.
//!
//! - `pyramidal` requires an unholed footprint whose bounding-rectangle center
//!   lies at least 0.5 tile units inside every edge (inside the polygon kernel);
//!   otherwise it falls back to flat.
//! - `cone`, `dome`, and `onion` rise directly from near-round unholed
//!   footprints (>= 12 corners, all within 5% of max radius, star-shaped from
//!   center). On irregular footprints or footprints with courtyards, they find
//!   a deterministic maximum inscribed circle and rise as a 32-sided radial roof
//!   above a flat terrace at the eaves (`n = 0`), keeping courtyards open.

use core::f64::consts::TAU;

use glam::DVec2;

use crate::geometry::{CleanPolygon, RoofFrame, cross2, earcut_rings, signed_distance_to_polygon};
use crate::mesh::BuildingMesh;
use crate::roof::RoofShape;

/// Number of sides for the inscribed-circle base of `cone`, `dome`, and `onion`
/// on non-round footprints.
const INSCRIBED_CIRCLE_SIDES: usize = 32;

/// Minimum clearance between an inscribed circle and polygon boundaries (in tile units).
const TERRACE_CLEARANCE: f64 = 0.5;

/// Minimum usable inscribed circle radius after applying [`TERRACE_CLEARANCE`].
const MIN_INSCRIBED_RADIUS: f64 = 1.0;

/// `OSM2World` `OnionRoof` spindle profile steps `(relative_height, radius_scale)`.
/// Between `h = 0.15` and `h = 0.52` the bulge overhangs outward (`scale > 1.0`),
/// and where `scale` increases with `h` (`ds/dh > 0`) the band faces downward
/// (`underside = true`, `kind = 3`).
const ONION_PROFILE: &[(f64, f64)] = &[
    (0.00, 1.00),
    (0.15, 0.80),
    (0.30, 1.05),
    (0.45, 1.10),
    (0.58, 0.92),
    (0.70, 0.58),
    (0.82, 0.25),
    (0.92, 0.08),
    (1.00, 0.00),
];

/// Builds a radial roof (`pyramidal`, `cone`, `dome`, or `onion`).
pub(crate) fn build_radial(poly: &CleanPolygon, shape: RoofShape, frame: RoofFrame) -> Option<BuildingMesh> {
    match shape {
        RoofShape::Pyramidal => build_pyramidal(poly, frame),
        RoofShape::Cone | RoofShape::Dome | RoofShape::Onion => build_circular_radial(poly, shape, frame),
        _ => None,
    }
}

/// Checks whether `center` lies strictly inside the kernel of CW exterior ring
/// `outer`, at least `margin` tile units inside every directed edge.
fn is_in_kernel(outer: &[DVec2], center: DVec2, margin: f64) -> bool {
    let n = outer.len();
    if n < 3 {
        return false;
    }
    for i in 0..n {
        let a = outer[i];
        let b = outer[(i + 1) % n];
        let edge = b - a;
        let len = edge.length();
        if len < 1e-12 {
            return false;
        }
        // Inward normal for CW y-down ring is (-edge.y, edge.x) / len.
        // Signed inward distance of `center` from edge a -> b:
        let inward_dist = cross2(edge, center - a) / len;
        if inward_dist < margin {
            return false;
        }
    }
    true
}

/// Checks whether an unholed footprint is already near-round (>= 12 corners,
/// all within 5% of max radius, star-shaped with >= 0.5 margin from center).
fn is_near_round(poly: &CleanPolygon, center: DVec2) -> bool {
    if !poly.holes.is_empty() || poly.outer.pts.len() < 12 {
        return false;
    }
    if !is_in_kernel(&poly.outer.pts, center, 0.5) {
        return false;
    }
    let mut min_r = f64::INFINITY;
    let mut max_r = 0.0_f64;
    for &p in &poly.outer.pts {
        let r = p.distance(center);
        min_r = min_r.min(r);
        max_r = max_r.max(r);
    }
    max_r >= MIN_INSCRIBED_RADIUS && min_r >= 0.95 * max_r
}

/// Builds a flat-shaded pyramidal roof over an unholed polygon whose center lies
/// inside its kernel.
fn build_pyramidal(poly: &CleanPolygon, frame: RoofFrame) -> Option<BuildingMesh> {
    if !poly.holes.is_empty() {
        return None;
    }
    let center = frame.center;
    if !is_in_kernel(&poly.outer.pts, center, 0.5) {
        return None;
    }

    let run = frame.half_short;
    let mut mesh = BuildingMesh::default();
    let pts = &poly.outer.pts;
    let n = pts.len();
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        mesh.add_planar_roof_triangle(a, 0.0, b, 0.0, center, 1.0, run, false);
        if !poly.outer.edge_cut[i] {
            mesh.add_wall_segment(a, b, 0.0, 0.0, run);
        }
    }

    (!mesh.is_empty()).then_some(mesh)
}

/// Builds `cone`, `dome`, or `onion`: directly on near-round footprints, or via
/// an inscribed 32-gon circle + flat terrace on irregular / courtyard footprints.
fn build_circular_radial(poly: &CleanPolygon, shape: RoofShape, frame: RoofFrame) -> Option<BuildingMesh> {
    let mut mesh = BuildingMesh::default();
    let profile = radial_profile(shape);

    if is_near_round(poly, frame.center) {
        let run = frame.half_short;
        emit_radial_spindle(&mut mesh, &poly.outer.pts, frame.center, &profile, run, shape == RoofShape::Dome);
        for i in 0..poly.outer.pts.len() {
            if !poly.outer.edge_cut[i] {
                let a = poly.outer.pts[i];
                let b = poly.outer.pts[(i + 1) % poly.outer.pts.len()];
                mesh.add_wall_segment(a, b, 0.0, 0.0, run);
            }
        }
        return (!mesh.is_empty()).then_some(mesh);
    }

    // Irregular or courtyard footprint: find maximum inscribed circle.
    let (center, raw_radius) = find_inscribed_circle(poly, frame)?;
    let radius = raw_radius - TERRACE_CLEARANCE;
    if radius < MIN_INSCRIBED_RADIUS {
        return None;
    }

    // 32-gon circle ring oriented CW in y-down for the radial roof base.
    let mut circle_cw: Vec<DVec2> = Vec::with_capacity(INSCRIBED_CIRCLE_SIDES);
    for i in 0..INSCRIBED_CIRCLE_SIDES {
        let angle = TAU * i as f64 / INSCRIBED_CIRCLE_SIDES as f64;
        circle_cw.push(center + DVec2::new(angle.cos(), angle.sin()) * radius);
    }

    // Emit the radial dome/cone/onion rising from the inscribed circle.
    emit_radial_spindle(&mut mesh, &circle_cw, center, &profile, radius, shape == RoofShape::Dome);

    // Triangulate the flat terrace at `n = 0`: outer ring with courtyard holes
    // PLUS the inscribed circle as an additional CCW hole!
    let mut terrace_holes: Vec<Vec<DVec2>> = poly.holes.iter().map(|h| h.pts.clone()).collect();
    let mut circle_ccw = circle_cw;
    circle_ccw.reverse();
    terrace_holes.push(circle_ccw);

    let all_pts: Vec<DVec2> =
        poly.outer.pts.iter().copied().chain(terrace_holes.iter().flat_map(|h| h.iter().copied())).collect();
    let tris = earcut_rings(&poly.outer.pts, &terrace_holes);
    for [i0, i1, i2] in tris {
        if let (Some(&p0), Some(&p1), Some(&p2)) = (all_pts.get(i0), all_pts.get(i1), all_pts.get(i2)) {
            mesh.add_roof_triangle(p0, 0.0, DVec2::ZERO, p1, 0.0, DVec2::ZERO, p2, 0.0, DVec2::ZERO, radius, false);
        }
    }

    // Emit exterior and courtyard walls up to the eaves (`n = 0`).
    for ring in poly.rings() {
        let len = ring.pts.len();
        for i in 0..len {
            if !ring.edge_cut[i] {
                let a = ring.pts[i];
                let b = ring.pts[(i + 1) % len];
                mesh.add_wall_segment(a, b, 0.0, 0.0, radius);
            }
        }
    }

    (!mesh.is_empty()).then_some(mesh)
}

/// Returns `(height_n, radius_scale)` profile rings from base `(0, 1)` to apex `(1, 0)`.
fn radial_profile(shape: RoofShape) -> Vec<(f64, f64)> {
    match shape {
        RoofShape::Dome => {
            const RINGS: usize = 10;
            (0..=RINGS)
                .map(|i| {
                    let h = i as f64 / RINGS as f64;
                    let s = (1.0 - h * h).max(0.0).sqrt();
                    (h, s)
                })
                .collect()
        }
        RoofShape::Onion => ONION_PROFILE.to_vec(),
        _ => vec![(0.0, 1.0), (1.0, 0.0)],
    }
}

/// Emits smooth-shaded radial spindle rings from `base_ring` (CW in y-down)
/// around `center` following `profile = [(h, scale)]`.
fn emit_radial_spindle(
    mesh: &mut BuildingMesh,
    base_ring: &[DVec2],
    center: DVec2,
    profile: &[(f64, f64)],
    run: f64,
    flat_apex: bool,
) {
    let n_verts = base_ring.len();
    if n_verts < 3 || profile.len() < 2 {
        return;
    }

    // Precompute radial unit vectors and radii from center to each base vertex.
    let radial: Vec<(DVec2, f64)> = base_ring
        .iter()
        .map(|&p| {
            let d = p - center;
            let r = d.length().max(1e-6);
            (d / r, r)
        })
        .collect();

    for band in 0..profile.len() - 1 {
        let (h0, s0) = profile[band];
        let (h1, s1) = profile[band + 1];
        let dh = h1 - h0;
        let ds = s1 - s0;
        let is_apex = s1 < 1e-6;
        // Overhanging underside where radius expands upward (s1 > s0 while h1 > h0).
        let underside = ds > 1e-6;

        // Effective slope dn/dr along the radial direction (r increases outward).
        // Since r(h) = R * s(h), dr/dh = R * ds/dh => dn/dr = dh / (R * ds).
        let slope_scale = |r_base: f64| -> f64 {
            let dr = r_base * ds;
            if dr.abs() < 1e-6 * r_base {
                // Nearly vertical band: strong gradient in sign of ds (or outward if s0 > s1).
                let sign = if underside { 1.0 } else { -1.0 };
                sign * 8.0 / r_base.max(1.0)
            } else {
                (dh / dr).clamp(-12.0 / r_base.max(1.0), 12.0 / r_base.max(1.0))
            }
        };

        for i in 0..n_verts {
            let j = (i + 1) % n_verts;
            let (dir_i, r_i) = radial[i];
            let (dir_j, r_j) = radial[j];

            let p0_i = center + dir_i * (r_i * s0);
            let p0_j = center + dir_j * (r_j * s0);

            let g_i = dir_i * slope_scale(r_i);
            let g_j = dir_j * slope_scale(r_j);

            if is_apex {
                let g_apex = if flat_apex {
                    DVec2::ZERO
                } else {
                    // Cone / onion tip: each face gets its own apex vertex oriented along the bisector.
                    let mid = (dir_i + dir_j).normalize_or_zero();
                    let r_mid = f64::midpoint(r_i, r_j);
                    mid * slope_scale(r_mid)
                };
                mesh.add_roof_triangle(p0_i, h0, g_i, p0_j, h0, g_j, center, h1, g_apex, run, false);
            } else {
                let p1_i = center + dir_i * (r_i * s1);
                let p1_j = center + dir_j * (r_j * s1);
                // Smooth radial quad split into two triangles.
                mesh.add_roof_triangle(p0_i, h0, g_i, p0_j, h0, g_j, p1_j, h1, g_j, run, underside);
                mesh.add_roof_triangle(p0_i, h0, g_i, p1_j, h1, g_j, p1_i, h1, g_i, run, underside);
            }
        }
    }
}

/// Deterministic polylabel-style quadtree subdivision search maximizing the
/// signed distance to all exterior and hole boundaries of `poly`.
fn find_inscribed_circle(poly: &CleanPolygon, frame: RoofFrame) -> Option<(DVec2, f64)> {
    #[derive(Clone, Copy)]
    struct Cell {
        center: DVec2,
        half: f64,
        dist: f64,
        max_possible: f64,
    }

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &p in &poly.outer.pts {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let width = max_x - min_x;
    let height = max_y - min_y;
    let cell_size = width.min(height);
    if !cell_size.is_finite() || cell_size < 1e-6 {
        return None;
    }

    let precision = 0.5_f64.max(frame.half_short / 128.0);
    let sqrt2 = 2.0_f64.sqrt();

    let make_cell = |center: DVec2, half: f64| -> Cell {
        let dist = signed_distance_to_polygon(poly, center);
        Cell { center, half, dist, max_possible: dist + half * sqrt2 }
    };

    // Seed with an initial grid covering the bounding box + frame center.
    let mut queue: Vec<Cell> = Vec::with_capacity(64);
    let mut best = make_cell(frame.center, 0.0);

    let cols = ((width / cell_size).ceil() as usize).clamp(1, 32);
    let rows = ((height / cell_size).ceil() as usize).clamp(1, 32);
    let half = 0.5 * cell_size;
    for iy in 0..rows {
        for ix in 0..cols {
            let c = DVec2::new(min_x + (ix as f64 + 0.5) * cell_size, min_y + (iy as f64 + 0.5) * cell_size);
            let cell = make_cell(c, half);
            if cell.dist > best.dist {
                best = cell;
            }
            queue.push(cell);
        }
    }

    // Deterministic bounded best-first expansion (capped at 512 subdivisions).
    let mut iterations = 0usize;
    while !queue.is_empty() && iterations < 512 {
        iterations += 1;
        // Pick cell with largest max_possible (tie-break deterministically by center coords).
        let mut best_idx = 0;
        for i in 1..queue.len() {
            let a = queue[i];
            let b = queue[best_idx];
            if a.max_possible > b.max_possible + 1e-12
                || ((a.max_possible - b.max_possible).abs() <= 1e-12
                    && (a.center.x < b.center.x || (a.center.x == b.center.x && a.center.y < b.center.y)))
            {
                best_idx = i;
            }
        }
        let cell = queue.swap_remove(best_idx);
        if cell.max_possible - best.dist <= precision {
            continue;
        }
        let h = 0.5 * cell.half;
        if h < 1e-4 {
            continue;
        }
        for (dx, dy) in [(-h, -h), (h, -h), (-h, h), (h, h)] {
            let child = make_cell(cell.center + DVec2::new(dx, dy), h);
            if child.dist > best.dist {
                best = child;
            }
            if child.max_possible - best.dist > precision {
                queue.push(child);
            }
        }
    }

    (best.dist > 0.0).then_some((best.center, best.dist))
}
