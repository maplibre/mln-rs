//! Model C: radial and surface-of-revolution roofs (`Pyramidal`, `Cone`, `Dome`, `Onion`).

use std::f64::consts::{FRAC_PI_2, TAU};

use glam::DVec2;

use super::frame::RoofFrame;
use super::geometry::{CleanPolygon, clip_polygon_half_plane, cross2, edge_inward_normal, triangulate_polygon};
use super::skeleton::find_inscribed_circle;
use super::{BuildingMesh, MeshBuilder, RoofShape, RoofSpec};

/// Numerical clearance tolerance (in tile units) required for a pyramidal apex to lie
/// strictly inside every inward edge half-plane of the footprint's visibility kernel.
const KERNEL_EPS: f64 = 1e-6;

/// Radial clearance (in tile units) reserved between an inscribed circle and the outer
/// footprint boundary so the surrounding eave terrace triangulates cleanly.
const TERRACE_CLEARANCE: f64 = 0.5;

/// Minimum usable circle radius (in tile units) for revolved roofs after clearance.
const MIN_REVOLVED_RADIUS: f64 = 1.0;

/// Minimum vertex count to treat an unholed footprint as directly near-round.
const NEAR_ROUND_MIN_VERTICES: usize = 12;

/// Number of segments for inscribed circles on non-round footprints.
const CIRCLE_SIDES: usize = 32;

/// Number of elevation bands for `RoofShape::Dome`.
const DOME_RINGS: usize = 10;

/// Minimum height value used in `dh/ds = -s / h` at the vertical base of a dome.
const DOME_H_FLOOR: f64 = 0.05;

/// 8-step (9-point) onion dome profile as `(radius_scale, height_fraction)`.
///
/// Pinches inward to a neck above the base (`s = 0.80`), swells back to full base radius
/// (`s = 1.00`, emitting `KIND_ROOF_UNDERSIDE` on bands where `s1 > s0`), then tapers to a
/// pointed finial. Keeping `s <= 1.0` ensures the roof never extends past the building's
/// indexed footprint or leaves an overhanging flange when roof height animates to zero.
const ONION_PROFILE: [(f64, f64); 9] = [
    (1.00, 0.00),
    (0.80, 0.14),
    (0.95, 0.28),
    (1.00, 0.42),
    (0.86, 0.56),
    (0.56, 0.70),
    (0.26, 0.82),
    (0.09, 0.92),
    (0.00, 1.00),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RevolvedKind {
    Cone,
    Dome,
    Onion,
}

/// Builds a Model C radial roof mesh for `poly` and `spec`.
///
/// Returns `None` if the footprint cannot support the requested shape (for example,
/// `Pyramidal` with holes or empty visibility kernel, or revolved shapes whose inscribed
/// radius after clearance is below `1.0`), so the caller falls back to a flat roof.
pub(crate) fn build_radial_mesh(poly: &CleanPolygon, spec: &RoofSpec) -> Option<BuildingMesh> {
    let frame = RoofFrame::from_polygon(poly, spec)?;
    match spec.shape {
        RoofShape::Pyramidal => build_pyramidal_mesh(poly, frame.center),
        RoofShape::Cone => build_revolved_mesh(poly, frame.center, RevolvedKind::Cone),
        RoofShape::Dome => build_revolved_mesh(poly, frame.center, RevolvedKind::Dome),
        RoofShape::Onion => build_revolved_mesh(poly, frame.center, RevolvedKind::Onion),
        _ => None,
    }
}

/// Returns the minimum signed inward distance from `apex` to all edges of `outer`,
/// or `None` if any edge is degenerate.
fn kernel_min_margin(outer: &[DVec2], apex: DVec2) -> Option<f64> {
    let n = outer.len();
    if n < 3 {
        return None;
    }
    let mut min_h = f64::INFINITY;
    for i in 0..n {
        let a = outer[i];
        let b = outer[(i + 1) % n];
        let inward = edge_inward_normal(a, b)?;
        let h = (apex - a).dot(inward);
        if h < min_h {
            min_h = h;
        }
    }
    Some(min_h)
}

/// Computes an interior point of `outer`'s visibility kernel by intersecting all
/// inward edge half-planes.
fn visibility_kernel_apex(outer: &[DVec2]) -> Option<DVec2> {
    let n = outer.len();
    if n < 3 {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &p in outer {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }

    let mut kernel =
        vec![DVec2::new(min_x, min_y), DVec2::new(max_x, min_y), DVec2::new(max_x, max_y), DVec2::new(min_x, max_y)];

    for i in 0..n {
        let a = outer[i];
        let b = outer[(i + 1) % n];
        let inward = edge_inward_normal(a, b)?;
        // Keep `(p - a).dot(inward) >= 0` <=> `(-inward).dot(p) <= -a.dot(inward)`.
        kernel = clip_polygon_half_plane(&kernel, -inward, -a.dot(inward));
        if kernel.len() < 3 {
            return None;
        }
    }

    let sum = kernel.iter().copied().fold(DVec2::ZERO, |acc, p| acc + p);
    Some(sum / (kernel.len() as f64))
}

/// Builds a planar-faceted `Pyramidal` roof over an unholed star-shaped footprint.
fn build_pyramidal_mesh(poly: &CleanPolygon, frame_center: DVec2) -> Option<BuildingMesh> {
    if !poly.holes.is_empty() {
        return None;
    }

    let outer = &poly.outer.pts;
    let (apex, min_h) = if let Some(h) = kernel_min_margin(outer, frame_center)
        && h > KERNEL_EPS
    {
        (frame_center, h)
    } else {
        let center = visibility_kernel_apex(outer)?;
        let h = kernel_min_margin(outer, center)?;
        if h <= KERNEL_EPS {
            return None;
        }
        (center, h)
    };

    let mut builder = MeshBuilder::new(poly.anchor, min_h);
    let n = outer.len();
    for i in 0..n {
        let a = outer[i];
        let b = outer[(i + 1) % n];
        let inward = edge_inward_normal(a, b)?;
        let h = (apex - a).dot(inward);
        if h <= 1e-12 {
            return None;
        }
        builder.emit_flat_roof_tri([a, b, apex], [0.0, 0.0, 1.0], inward / h);
    }
    builder.emit_eave_walls(poly, 0.0);
    Some(builder.finish())
}

/// Checks if an unholed footprint is near-round (>= 12 vertices, all radii within 5% of
/// max radius, star-shaped from `center`), returning its mean radius if so.
fn near_round_mean_radius(poly: &CleanPolygon, center: DVec2) -> Option<f64> {
    if !poly.holes.is_empty() || poly.outer.pts.len() < NEAR_ROUND_MIN_VERTICES {
        return None;
    }

    let pts = &poly.outer.pts;
    let n = pts.len();
    let mut min_r = f64::INFINITY;
    let mut max_r = 0.0_f64;
    let mut sum_r = 0.0_f64;

    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let ra = a - center;
        let rb = b - center;
        let r = ra.length();
        min_r = min_r.min(r);
        max_r = max_r.max(r);
        sum_r += r;

        // Require strictly star-shaped CW traversal around `center`.
        let inward = edge_inward_normal(a, b)?;
        if (center - a).dot(inward) <= 0.0 || cross2(ra, rb) <= 0.0 {
            return None;
        }
    }

    if max_r < MIN_REVOLVED_RADIUS || min_r < 0.95 * max_r {
        return None;
    }

    Some(sum_r / (n as f64))
}

/// Builds a `Cone`, `Dome`, or `Onion` roof directly on near-round footprints, or over
/// an inscribed 32-sided circle surrounded by a flat eave terrace on general footprints.
fn build_revolved_mesh(poly: &CleanPolygon, frame_center: DVec2, kind: RevolvedKind) -> Option<BuildingMesh> {
    if let Some(mean_r) = near_round_mean_radius(poly, frame_center) {
        let mut builder = MeshBuilder::new(poly.anchor, mean_r);
        emit_spindle(&mut builder, frame_center, &poly.outer.pts, kind);
        builder.emit_eave_walls(poly, 0.0);
        return Some(builder.finish());
    }

    let (center, raw_r) = find_inscribed_circle(poly, frame_center)?;
    let radius = raw_r - TERRACE_CLEARANCE;
    if radius < MIN_REVOLVED_RADIUS {
        return None;
    }

    // Build a 32-sided CW circle (positive signed area in y-down tile space).
    let mut circle = Vec::with_capacity(CIRCLE_SIDES);
    for i in 0..CIRCLE_SIDES {
        let angle = (i as f64) * (TAU / CIRCLE_SIDES as f64);
        let (sin_a, cos_a) = angle.sin_cos();
        circle.push(center + DVec2::new(radius * cos_a, radius * sin_a));
    }

    let mut builder = MeshBuilder::new(poly.anchor, radius);
    emit_spindle(&mut builder, center, &circle, kind);

    // Triangulate the surrounding flat eave terrace with courtyard holes + reversed circle.
    let rev_circle: Vec<DVec2> = circle.iter().rev().copied().collect();
    let mut hole_slices: Vec<&[DVec2]> = Vec::with_capacity(poly.holes.len() + 1);
    for hole in &poly.holes {
        hole_slices.push(&hole.pts);
    }
    hole_slices.push(&rev_circle);
    for tri in triangulate_polygon(&poly.outer.pts, &hole_slices) {
        builder.emit_flat_roof_tri(tri, [0.0; 3], DVec2::ZERO);
    }

    builder.emit_eave_walls(poly, 0.0);
    Some(builder.finish())
}

/// Revolves `kind`'s profile around `center` starting from the CW `base_ring`.
fn emit_spindle(builder: &mut MeshBuilder, center: DVec2, base_ring: &[DVec2], kind: RevolvedKind) {
    match kind {
        RevolvedKind::Cone => emit_cone_spindle(builder, center, base_ring),
        RevolvedKind::Dome => emit_dome_spindle(builder, center, base_ring),
        RevolvedKind::Onion => emit_onion_spindle(builder, center, base_ring),
    }
}

/// Unit bisector direction of two unit radial vectors `ha` and `hb`.
#[inline]
fn radial_bisector(ha: DVec2, hb: DVec2) -> DVec2 {
    let sum = ha + hb;
    if sum.length_squared() > 1e-12 { sum.normalize() } else { ha }
}

/// Emits a `Cone` spindle (2-point profile `[(1, 0), (0, 1)]`) with per-face bisector
/// gradients at the apex.
fn emit_cone_spindle(builder: &mut MeshBuilder, center: DVec2, base_ring: &[DVec2]) {
    let n = base_ring.len();
    for i in 0..n {
        let a = base_ring[i];
        let b = base_ring[(i + 1) % n];
        let ra = a - center;
        let rb = b - center;
        let la = ra.length();
        let lb = rb.length();
        if la <= 1e-12 || lb <= 1e-12 {
            continue;
        }
        let ha = ra / la;
        let hb = rb / lb;
        let grad_a = -ha / la;
        let grad_b = -hb / lb;
        let grad_apex = -radial_bisector(ha, hb) / f64::midpoint(la, lb);
        builder.emit_roof_tri([b, a, center], [0.0, 0.0, 1.0], [grad_b, grad_a, grad_apex], false);
    }
}

/// Emits a 10-ring hemisphere `Dome` spindle (`s = sqrt(1 - h^2)`) with flat apex normal.
fn emit_dome_spindle(builder: &mut MeshBuilder, center: DVec2, base_ring: &[DVec2]) {
    let mut profile = [(0.0_f64, 0.0_f64, 0.0_f64); DOME_RINGS + 1];
    for (k, entry) in profile.iter_mut().enumerate() {
        if k == DOME_RINGS {
            *entry = (0.0, 1.0, 0.0);
        } else {
            let phi = (k as f64 / DOME_RINGS as f64) * FRAC_PI_2;
            let s = phi.cos();
            let h = phi.sin();
            let dh_ds = -s / h.max(DOME_H_FLOOR);
            *entry = (s, h, dh_ds);
        }
    }

    let n = base_ring.len();
    for k in 0..DOME_RINGS {
        let (s0, h0, sl0) = profile[k];
        let (s1, h1, sl1) = profile[k + 1];
        let is_cap = k + 1 == DOME_RINGS;

        for i in 0..n {
            let a = base_ring[i];
            let b = base_ring[(i + 1) % n];
            let ra = a - center;
            let rb = b - center;
            let la = ra.length();
            let lb = rb.length();
            if la <= 1e-12 || lb <= 1e-12 {
                continue;
            }
            let ha = ra / la;
            let hb = rb / lb;

            let pa0 = if k == 0 { a } else { center + ra * s0 };
            let pb0 = if k == 0 { b } else { center + rb * s0 };
            let ga0 = ha * (sl0 / la);
            let gb0 = hb * (sl0 / lb);

            if is_cap {
                builder.emit_roof_tri([pb0, pa0, center], [h0, h0, 1.0], [gb0, ga0, DVec2::ZERO], false);
            } else {
                let pa1 = center + ra * s1;
                let pb1 = center + rb * s1;
                let ga1 = ha * (sl1 / la);
                let gb1 = hb * (sl1 / lb);
                builder.emit_roof_tri([pb0, pa0, pa1], [h0, h0, h1], [gb0, ga0, ga1], false);
                builder.emit_roof_tri([pb0, pa1, pb1], [h0, h1, h1], [gb0, ga1, gb1], false);
            }
        }
    }
}

/// Emits a 9-step `Onion` spindle with overhanging underside bands (`s1 > s0`).
fn emit_onion_spindle(builder: &mut MeshBuilder, center: DVec2, base_ring: &[DVec2]) {
    const BANDS: usize = ONION_PROFILE.len() - 1;

    let mut band_slopes = [0.0_f64; BANDS];
    let mut band_underside = [false; BANDS];
    for b in 0..BANDS {
        let (s0, h0) = ONION_PROFILE[b];
        let (s1, h1) = ONION_PROFILE[b + 1];
        band_underside[b] = s1 > s0;
        let ds = s1 - s0;
        band_slopes[b] = if ds.abs() > 1e-12 { ((h1 - h0) / ds).clamp(-20.0, 20.0) } else { -20.0 };
    }

    let n = base_ring.len();
    for b in 0..BANDS {
        let (s0, h0) = ONION_PROFILE[b];
        let (s1, h1) = ONION_PROFILE[b + 1];
        let underside = band_underside[b];
        let sl0 = if b > 0 && band_underside[b - 1] == underside {
            f64::midpoint(band_slopes[b - 1], band_slopes[b])
        } else {
            band_slopes[b]
        };
        let sl1 = if b + 1 < BANDS && band_underside[b + 1] == underside {
            f64::midpoint(band_slopes[b], band_slopes[b + 1])
        } else {
            band_slopes[b]
        };
        let is_cap = s1 <= 0.0;

        for i in 0..n {
            let a = base_ring[i];
            let b_pt = base_ring[(i + 1) % n];
            let ra = a - center;
            let rb = b_pt - center;
            let la = ra.length();
            let lb = rb.length();
            if la <= 1e-12 || lb <= 1e-12 {
                continue;
            }
            let ha = ra / la;
            let hb = rb / lb;

            let pa0 = if b == 0 { a } else { center + ra * s0 };
            let pb0 = if b == 0 { b_pt } else { center + rb * s0 };
            let ga0 = ha * (sl0 / la);
            let gb0 = hb * (sl0 / lb);

            if is_cap {
                let grad_apex = radial_bisector(ha, hb) * (sl1 / f64::midpoint(la, lb));
                builder.emit_roof_tri([pb0, pa0, center], [h0, h0, h1], [gb0, ga0, grad_apex], underside);
            } else {
                let pa1 = center + ra * s1;
                let pb1 = center + rb * s1;
                let ga1 = ha * (sl1 / la);
                let gb1 = hb * (sl1 / lb);
                builder.emit_roof_tri([pb0, pa0, pa1], [h0, h0, h1], [gb0, ga0, ga1], underside);
                builder.emit_roof_tri([pb0, pa1, pb1], [h0, h1, h1], [gb0, ga1, gb1], underside);
            }
        }
    }
}
