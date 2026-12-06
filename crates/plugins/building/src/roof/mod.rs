//! 3D roof geometry generation covering the OSM `roof:shape` taxonomy.

pub(crate) mod complex;
pub(crate) mod frame;
pub(crate) mod radial;
pub(crate) mod skeleton;

use glam::DVec2;
use mln_plugin::TileId;

use crate::geometry::{
    CleanPolygon, RoofFrame, RoofOrientation, compute_roof_frame, earcut_rings, is_convex_cw, point_segment_dist_sq,
};
use crate::mesh::{BuildingMesh, KIND_ROOF, KIND_WALL_TOP};

/// Supported `building-roof-shape` values (matching the enum property slot order).
pub(crate) const ROOF_SHAPE_NAMES: &[&str] = &[
    "flat",
    "gabled",
    "hipped",
    "half-hipped",
    "pyramidal",
    "skillion",
    "gambrel",
    "round",
    "double_saltbox",
    "saltbox",
    "mansard",
    "dome",
    "quadruple_saltbox",
    "round_gabled",
    "onion",
    "cone",
    "many",
    "complex",
];

/// Parsed `building-roof-shape` enum variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RoofShape {
    #[default]
    Flat,
    Gabled,
    Hipped,
    HalfHipped,
    Pyramidal,
    Skillion,
    Gambrel,
    Round,
    DoubleSaltbox,
    Saltbox,
    Mansard,
    Dome,
    QuadrupleSaltbox,
    RoundGabled,
    Onion,
    Cone,
    Many,
    Complex,
}

impl RoofShape {
    #[must_use]
    pub(crate) fn from_index(index: u32) -> Self {
        match index {
            1 => Self::Gabled,
            2 => Self::Hipped,
            3 => Self::HalfHipped,
            4 => Self::Pyramidal,
            5 => Self::Skillion,
            6 => Self::Gambrel,
            7 => Self::Round,
            8 => Self::DoubleSaltbox,
            9 => Self::Saltbox,
            10 => Self::Mansard,
            11 => Self::Dome,
            12 => Self::QuadrupleSaltbox,
            13 => Self::RoundGabled,
            14 => Self::Onion,
            15 => Self::Cone,
            16 => Self::Many,
            17 => Self::Complex,
            _ => Self::Flat,
        }
    }
}

/// Per-feature roof layout parameters evaluated on the tile worker.
#[derive(Clone, Debug)]
pub(crate) struct RoofSpec<'a> {
    pub(crate) shape: RoofShape,
    pub(crate) orientation: RoofOrientation,
    /// Degrees clockwise from north, or `None` when negative/unset.
    pub(crate) direction_deg: Option<f64>,
    /// Optional JSON roof graph for `RoofShape::Complex`.
    pub(crate) roof_lines: &'a str,
    pub(crate) tile_id: TileId,
}

/// Minimum bounding-rectangle width/height (in tile units) required to build a
/// non-flat roof.
pub(crate) const MIN_ROOF_SPAN: f64 = 2.0;

/// Builds the complete wall + roof [`BuildingMesh`] (in `poly`'s local anchor
/// frame) for one cleaned polygon.
///
/// Never panics on degenerate or hostile footprints; falls back cleanly to a
/// flat roof (or roofless lid for unsolvable tile-cut copies).
#[must_use]
pub(crate) fn build_building_mesh(poly: &CleanPolygon, spec: &RoofSpec<'_>) -> BuildingMesh {
    if matches!(spec.shape, RoofShape::Flat | RoofShape::Many) {
        return build_flat(poly);
    }
    if spec.shape == RoofShape::Pyramidal && !poly.holes.is_empty() {
        return build_flat(poly);
    }

    let frame = compute_roof_frame(&poly.outer.pts, spec.orientation, spec.direction_deg);
    let fallback = |p: &CleanPolygon| {
        if p.is_cut {
            let est_run = frame.map_or(0.0, |f| estimate_cut_run(spec.shape, f));
            build_roofless(p, est_run)
        } else {
            build_flat(p)
        }
    };

    if poly.is_cut {
        // Pure buffer-zone fragments owned entirely by a neighboring tile draw
        // roofless at eaves so they never poke through the neighbor's roof.
        if poly.is_outside_tile() {
            return fallback(poly);
        }
        // A building covering the entire tile + buffer has no real walls in this
        // tile; draw its interior roof deck flat at full height (with no walls).
        if !poly.has_any_real_edge() {
            return build_flat(poly);
        }
    }

    match spec.shape {
        RoofShape::Flat | RoofShape::Many => build_flat(poly),
        RoofShape::Complex => {
            if let Some(f) = frame
                && let Some(mesh) = complex::build_complex(poly, f, spec.roof_lines, spec.tile_id)
            {
                return mesh;
            }
            fallback(poly)
        }
        RoofShape::Hipped | RoofShape::Mansard => {
            if let Some(mesh) = skeleton::build_skeleton_roof(poly, spec.shape, frame, spec.direction_deg) {
                return mesh;
            }
            fallback(poly)
        }
        RoofShape::Pyramidal => {
            if poly.is_cut {
                if let Some(mesh) = skeleton::build_skeleton_roof(poly, RoofShape::Pyramidal, frame, spec.direction_deg)
                {
                    return mesh;
                }
                return fallback(poly);
            }
            if let Some(f) = frame
                && f.half_short * 2.0 >= MIN_ROOF_SPAN
                && let Some(mesh) = radial::build_radial(poly, spec.shape, f)
            {
                return mesh;
            }
            build_flat(poly)
        }
        RoofShape::Cone | RoofShape::Dome | RoofShape::Onion => {
            if poly.is_cut {
                if is_near_circular_cut(poly)
                    && let Some(mesh) = skeleton::build_skeleton_roof(poly, spec.shape, frame, spec.direction_deg)
                {
                    return mesh;
                }
                return fallback(poly);
            }
            if let Some(f) = frame
                && f.half_short * 2.0 >= MIN_ROOF_SPAN
                && let Some(mesh) = radial::build_radial(poly, spec.shape, f)
            {
                return mesh;
            }
            build_flat(poly)
        }
        RoofShape::Skillion => {
            if poly.is_cut {
                if spec.direction_deg.is_some()
                    && let Some(f) = frame
                    && let Some(mesh) = frame::build_skillion(poly, f, spec.direction_deg)
                {
                    return mesh;
                }
                return fallback(poly);
            }
            if let Some(f) = frame
                && let Some(mesh) = frame::build_skillion(poly, f, spec.direction_deg)
            {
                return mesh;
            }
            build_flat(poly)
        }
        RoofShape::Saltbox => {
            if poly.is_cut {
                if spec.direction_deg.is_some()
                    && let Some(f) = frame
                    && f.half_u * 2.0 >= MIN_ROOF_SPAN
                    && f.half_v * 2.0 >= MIN_ROOF_SPAN
                    && cut_edges_perpendicular_to_axis(poly, f.u)
                    && let Some(mesh) = frame::build_frame_roof(poly, spec.shape, f)
                {
                    return mesh;
                }
                return fallback(poly);
            }
            let Some(f) = frame else {
                return build_flat(poly);
            };
            if f.half_u * 2.0 < MIN_ROOF_SPAN || f.half_v * 2.0 < MIN_ROOF_SPAN {
                return build_flat(poly);
            }
            if let Some(mesh) = frame::build_frame_roof(poly, spec.shape, f) {
                return mesh;
            }
            build_flat(poly)
        }
        RoofShape::Gabled
        | RoofShape::Gambrel
        | RoofShape::HalfHipped
        | RoofShape::DoubleSaltbox
        | RoofShape::QuadrupleSaltbox
        | RoofShape::Round
        | RoofShape::RoundGabled => {
            if poly.is_cut {
                // Route cut footprints through the straight skeleton so tile-cut
                // edges act as stationary cut planes rather than artificial eaves.
                if let Some(mesh) = skeleton::build_skeleton_roof(poly, spec.shape, frame, spec.direction_deg) {
                    return mesh;
                }
                return fallback(poly);
            }
            let Some(f) = frame else {
                return build_flat(poly);
            };
            if f.half_u * 2.0 < MIN_ROOF_SPAN || f.half_v * 2.0 < MIN_ROOF_SPAN {
                return build_flat(poly);
            }
            // Decide whether to attempt arm/courtyard straight-skeleton roof:
            // Unholed footprints filling >= 98% of their bounding rectangle keep
            // the frame profile (honoring orientation and direction).
            // Capped and barrel profiles also keep the frame on convex unholed footprints.
            let fill_ratio = if f.bbox_area > 0.0 { poly.net_area() / f.bbox_area } else { 0.0 };
            let use_frame_directly = poly.holes.is_empty()
                && (fill_ratio >= 0.98
                    || (matches!(
                        spec.shape,
                        RoofShape::DoubleSaltbox
                            | RoofShape::QuadrupleSaltbox
                            | RoofShape::Round
                            | RoofShape::RoundGabled
                    ) && is_convex_cw(&poly.outer.pts)));

            if !use_frame_directly
                && let Some(mesh) = skeleton::build_skeleton_roof(poly, spec.shape, Some(f), spec.direction_deg)
            {
                return mesh;
            }

            if let Some(mesh) = frame::build_frame_roof(poly, spec.shape, f) {
                return mesh;
            }
            build_flat(poly)
        }
    }
}

/// Whether a tile-cut polygon looks like a clipped circular/polygonal cupola
/// (unholed, convex, at least 4 real edges, and gentle < 60° turns between
/// consecutive real edges), as opposed to a rectangular/irregular building
/// whose radial roof sits on a flat terrace.
fn is_near_circular_cut(poly: &CleanPolygon) -> bool {
    if !poly.holes.is_empty() || !is_convex_cw(&poly.outer.pts) {
        return false;
    }
    let pts = &poly.outer.pts;
    let cuts = &poly.outer.edge_cut;
    let n = pts.len();
    let real_count = cuts.iter().filter(|&&c| !c).count();
    if real_count < 4 {
        return false;
    }
    for i in 0..n {
        let prev = (i + n - 1) % n;
        if cuts[prev] || cuts[i] {
            continue;
        }
        let d_prev = (pts[i] - pts[prev]).normalize_or_zero();
        let d_curr = (pts[(i + 1) % n] - pts[i]).normalize_or_zero();
        if d_prev.dot(d_curr) <= 0.5 {
            return false;
        }
    }
    true
}

/// Whether every cut edge of `poly` runs roughly perpendicular to ridge axis
/// `axis` (so the cross-ridge span `half_v` is unaffected by the cut).
fn cut_edges_perpendicular_to_axis(poly: &CleanPolygon, axis: DVec2) -> bool {
    for ring in poly.rings() {
        let n = ring.pts.len();
        for i in 0..n {
            if !ring.edge_cut[i] {
                continue;
            }
            let dir = (ring.pts[(i + 1) % n] - ring.pts[i]).normalize_or_zero();
            if dir.dot(axis).abs() > 0.3 {
                return false;
            }
        }
    }
    true
}

/// Estimates the horizontal run for a cut tile copy (only read by `building-roof-angle`).
fn estimate_cut_run(shape: RoofShape, frame: RoofFrame) -> f64 {
    match shape {
        RoofShape::Flat | RoofShape::Many => 0.0,
        RoofShape::Skillion => 2.0 * frame.half_v,
        RoofShape::Saltbox => 1.4 * frame.half_v,
        RoofShape::DoubleSaltbox | RoofShape::QuadrupleSaltbox => 0.3 * frame.half_v,
        RoofShape::Pyramidal | RoofShape::Cone | RoofShape::Dome | RoofShape::Onion | RoofShape::Complex => {
            frame.half_short
        }
        _ => frame.half_v,
    }
}

/// Builds a flat-roofed building (`n = 1.0`, `run = 0.0`, walls up to `n = 1.0`).
#[must_use]
pub(crate) fn build_flat(poly: &CleanPolygon) -> BuildingMesh {
    build_constant_lid(poly, 1.0, 0.0)
}

/// Builds a roofless building lid at eaves (`n = 0.0`, `run = est_run`, walls up to `n = 0.0`).
#[must_use]
pub(crate) fn build_roofless(poly: &CleanPolygon, run: f64) -> BuildingMesh {
    build_constant_lid(poly, 0.0, run)
}

fn build_constant_lid(poly: &CleanPolygon, n: f64, run: f64) -> BuildingMesh {
    let mut mesh = BuildingMesh::default();
    let holes: Vec<Vec<DVec2>> = poly.holes.iter().map(|h| h.pts.clone()).collect();
    let all_pts: Vec<DVec2> = poly.rings().flat_map(|r| r.pts.iter().copied()).collect();
    let tris = earcut_rings(&poly.outer.pts, &holes);
    mesh.add_flat_roof_tris(&all_pts, &tris, n, run);

    for ring in poly.rings() {
        let len = ring.pts.len();
        for i in 0..len {
            if ring.edge_cut[i] {
                continue;
            }
            let a = ring.pts[i];
            let b = ring.pts[(i + 1) % len];
            mesh.add_wall_segment(a, b, n, n, run);
        }
    }
    mesh
}

/// Quantized 3D key used to check whether roof and wall-top edges pair up into
/// a closed surface with no open seams.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct QuantizedVertex {
    x: i64,
    y: i64,
    n: i64,
}

impl QuantizedVertex {
    fn from_vertex(x: f32, y: f32, n: f32) -> Self {
        Self {
            x: (f64::from(x) * 100.0).round() as i64,
            y: (f64::from(y) * 100.0).round() as i64,
            n: (f64::from(n) * 1000.0).round() as i64,
        }
    }
}

/// Verifies that the upper surface (roof triangles, step walls, and wall-top
/// edges) of `mesh` has no unpaired boundary edges, allowing open roof boundary
/// edges that lie on `poly`'s tile-cut segments (where exterior walls are
/// intentionally omitted).
///
/// Every non-cut roof / upper-wall directed half-edge `(u, v)` should cancel
/// against `(v, u)` in the closed 3D shell.
#[must_use]
pub(crate) fn verify_upper_closure(mesh: &BuildingMesh, poly: &CleanPolygon) -> bool {
    const CUT_TOL_SQ: f64 = 0.05 * 0.05;

    if mesh.triangles.is_empty() {
        return false;
    }

    let mut half_edges: Vec<(QuantizedVertex, QuantizedVertex, i8)> = Vec::with_capacity(mesh.triangles.len() * 3);

    for &[i0, i1, i2] in &mesh.triangles {
        let (Some(v0), Some(v1), Some(v2)) =
            (mesh.vertices.get(i0 as usize), mesh.vertices.get(i1 as usize), mesh.vertices.get(i2 as usize))
        else {
            return false;
        };
        let verts = [v0, v1, v2];
        // Skip wall-bottom edges (kind 0), keep roof (kind 2/3) and wall-top edges (both kind 1).
        for k in 0..3 {
            let a = verts[k];
            let b = verts[(k + 1) % 3];
            let a_upper = a.roof[1] >= KIND_WALL_TOP - 0.5;
            let b_upper = b.roof[1] >= KIND_WALL_TOP - 0.5;
            if !a_upper || !b_upper {
                continue;
            }
            let qa = QuantizedVertex::from_vertex(a.pos[0], a.pos[1], a.roof[0]);
            let qb = QuantizedVertex::from_vertex(b.pos[0], b.pos[1], b.roof[0]);
            if qa == qb {
                continue;
            }
            // Only vertical edges on step walls might not match exterior wall sides;
            // exterior wall vertical edges connect kind 0 -> kind 1 so are excluded.
            let is_vertical =
                qa.x == qb.x && qa.y == qb.y && a.roof[1] < KIND_ROOF - 0.5 && b.roof[1] < KIND_ROOF - 0.5;
            if is_vertical {
                continue;
            }
            if qa < qb {
                half_edges.push((qa, qb, 1));
            } else {
                half_edges.push((qb, qa, -1));
            }
        }
    }

    half_edges.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let cut_segments: Vec<(DVec2, DVec2)> = if poly.is_cut {
        poly.rings()
            .flat_map(|ring| {
                let n = ring.pts.len();
                (0..n).filter_map(move |i| ring.edge_cut[i].then_some((ring.pts[i], ring.pts[(i + 1) % n])))
            })
            .collect()
    } else {
        Vec::new()
    };

    let mut i = 0;
    while i < half_edges.len() {
        let (qa, qb, mut count) = (half_edges[i].0, half_edges[i].1, i32::from(half_edges[i].2));
        i += 1;
        while i < half_edges.len() && half_edges[i].0 == qa && half_edges[i].1 == qb {
            count += i32::from(half_edges[i].2);
            i += 1;
        }
        if count == 0 {
            continue;
        }
        if !poly.is_cut || count.abs() != 1 {
            return false;
        }
        let pa = DVec2::new(qa.x as f64 / 100.0, qa.y as f64 / 100.0);
        let pb = DVec2::new(qb.x as f64 / 100.0, qb.y as f64 / 100.0);
        let on_cut = cut_segments.iter().any(|&(sa, sb)| {
            point_segment_dist_sq(pa, sa, sb) <= CUT_TOL_SQ && point_segment_dist_sq(pb, sa, sb) <= CUT_TOL_SQ
        });
        if !on_cut {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use mln_plugin::{PointI16, TILE_EXTENT};

    use super::*;
    use crate::geometry::{TileClipBounds, clean_polygon};
    use crate::mesh::{KIND_ROOF_UNDERSIDE, TileMesh};

    fn pt(x: i16, y: i16) -> PointI16 {
        PointI16::new(x, y)
    }

    fn rect(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<PointI16> {
        vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1), pt(x0, y0)]
    }

    fn hole_rect(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<PointI16> {
        vec![pt(x0, y0), pt(x0, y1), pt(x1, y1), pt(x1, y0), pt(x0, y0)]
    }

    fn l_shape() -> Vec<PointI16> {
        vec![pt(100, 100), pt(300, 100), pt(300, 180), pt(180, 180), pt(180, 300), pt(100, 300), pt(100, 100)]
    }

    fn regular_ngon(cx: f64, cy: f64, r: f64, sides: usize) -> Vec<PointI16> {
        let mut ring: Vec<PointI16> = (0..sides)
            .map(|i| {
                let a = TAU * i as f64 / sides as f64;
                pt((cx + r * a.cos()).round() as i16, (cy + r * a.sin()).round() as i16)
            })
            .collect();
        ring.push(ring[0]);
        ring
    }

    fn spec(shape: RoofShape) -> RoofSpec<'static> {
        RoofSpec {
            shape,
            orientation: RoofOrientation::Along,
            direction_deg: None,
            roof_lines: "",
            tile_id: TileId::from_canonical(16, 32768, 32768),
        }
    }

    const ALL_NON_COMPLEX_SHAPES: &[RoofShape] = &[
        RoofShape::Flat,
        RoofShape::Many,
        RoofShape::Gabled,
        RoofShape::Hipped,
        RoofShape::HalfHipped,
        RoofShape::Pyramidal,
        RoofShape::Skillion,
        RoofShape::Gambrel,
        RoofShape::Round,
        RoofShape::DoubleSaltbox,
        RoofShape::Saltbox,
        RoofShape::Mansard,
        RoofShape::Dome,
        RoofShape::QuadrupleSaltbox,
        RoofShape::RoundGabled,
        RoofShape::Onion,
        RoofShape::Cone,
    ];

    #[test]
    fn every_roof_shape_has_valid_winding_and_closure_on_rectangle() {
        let raw = vec![rect(100, 100, 300, 220)];
        let clean = clean_polygon(&raw, &TileClipBounds::default()).unwrap();

        for &shape in ALL_NON_COMPLEX_SHAPES {
            let mesh = build_building_mesh(&clean, &spec(shape));
            assert!(!mesh.is_empty(), "{shape:?} produced an empty mesh");
            assert!(mesh.verify_winding(), "{shape:?} failed outward winding check");
            assert!(verify_upper_closure(&mesh, &clean), "{shape:?} failed upper closure check");
        }
    }

    #[test]
    fn roof_geometry_is_bit_identical_across_translated_tile_copies() {
        let base_raw = vec![rect(100, 100, 260, 180)];
        let shifted_raw = vec![rect(100 + TILE_EXTENT as i16, 100 - 4096, 260 + TILE_EXTENT as i16, 180 - 4096)];
        let clean_a = clean_polygon(&base_raw, &TileClipBounds::default()).unwrap();
        let clean_b = clean_polygon(&shifted_raw, &TileClipBounds::default()).unwrap();

        for &shape in ALL_NON_COMPLEX_SHAPES {
            let mesh_a = build_building_mesh(&clean_a, &spec(shape));
            let mesh_b = build_building_mesh(&clean_b, &spec(shape));
            assert_eq!(mesh_a.vertices, mesh_b.vertices, "{shape:?} vertices differed across translated copy");
            assert_eq!(mesh_a.triangles, mesh_b.triangles, "{shape:?} triangles differed across translated copy");
        }
    }

    #[test]
    fn courtyards_remain_closed_and_properly_wound() {
        let raw = vec![rect(100, 100, 400, 400), hole_rect(180, 180, 320, 320)];
        let clean = clean_polygon(&raw, &TileClipBounds::default()).unwrap();

        for &shape in ALL_NON_COMPLEX_SHAPES {
            let mesh = build_building_mesh(&clean, &spec(shape));
            assert!(!mesh.is_empty(), "{shape:?} with courtyard produced an empty mesh");
            assert!(mesh.verify_winding(), "{shape:?} with courtyard failed winding check");
            assert!(verify_upper_closure(&mesh, &clean), "{shape:?} with courtyard failed closure check");
        }
    }

    #[test]
    fn l_shaped_arms_build_closed_skeleton_and_frame_roofs() {
        let raw = vec![l_shape()];
        let clean = clean_polygon(&raw, &TileClipBounds::default()).unwrap();

        for &shape in ALL_NON_COMPLEX_SHAPES {
            let mesh = build_building_mesh(&clean, &spec(shape));
            assert!(!mesh.is_empty(), "{shape:?} on L-shape produced an empty mesh");
            assert!(mesh.verify_winding(), "{shape:?} on L-shape failed winding check");
            assert!(verify_upper_closure(&mesh, &clean), "{shape:?} on L-shape failed closure check");
        }
    }

    #[test]
    fn onion_emits_overhanging_underside_triangles_and_round_footprint_skips_terrace() {
        let round_raw = vec![regular_ngon(250.0, 250.0, 80.0, 16)];
        let clean_round = clean_polygon(&round_raw, &TileClipBounds::default()).unwrap();

        for shape in [RoofShape::Cone, RoofShape::Dome, RoofShape::Onion] {
            let mesh = build_building_mesh(&clean_round, &spec(shape));
            assert!(mesh.verify_winding(), "{shape:?} on 16-gon failed winding");
            assert!(verify_upper_closure(&mesh, &clean_round), "{shape:?} on 16-gon failed closure");
            if shape == RoofShape::Onion {
                assert!(
                    mesh.vertices.iter().any(|v| (v.roof[1] - KIND_ROOF_UNDERSIDE).abs() < 0.1),
                    "onion roof must emit underside (kind=3) vertices for overhanging bulge"
                );
            }
        }
    }

    #[test]
    fn direction_and_orientation_rotate_frame_roofs() {
        let raw = vec![rect(100, 100, 300, 200)];
        let clean = clean_polygon(&raw, &TileClipBounds::default()).unwrap();

        let along = build_building_mesh(&clean, &spec(RoofShape::Gabled));
        let across =
            build_building_mesh(&clean, &RoofSpec { orientation: RoofOrientation::Across, ..spec(RoofShape::Gabled) });
        assert_ne!(along.vertices, across.vertices, "along vs across gabled must differ");
        assert!(across.verify_winding());

        let sk_north = build_building_mesh(&clean, &RoofSpec { direction_deg: Some(0.0), ..spec(RoofShape::Skillion) });
        let sk_east = build_building_mesh(&clean, &RoofSpec { direction_deg: Some(90.0), ..spec(RoofShape::Skillion) });
        assert_ne!(sk_north.vertices, sk_east.vertices, "skillion direction 0 vs 90 must differ");
        assert!(sk_north.verify_winding() && sk_east.verify_winding());
    }

    fn clip_bounds_for(rings: &[Vec<PointI16>]) -> TileClipBounds {
        let mut clip = TileClipBounds::default();
        for ring in rings {
            for &p in ring {
                clip.include(p);
            }
        }
        clip
    }

    /// Evaluates the roof surface elevation `n` at world point `(wx, wy)` in
    /// `mesh` (whose vertices are relative to `anchor`), returning the highest
    /// roof triangle covering `(wx, wy)`.
    fn sample_roof_n(mesh: &BuildingMesh, anchor: DVec2, wx: f64, wy: f64) -> Option<f64> {
        let p = DVec2::new(wx, wy) - anchor;
        let mut best: Option<f64> = None;
        for &[i0, i1, i2] in &mesh.triangles {
            let v0 = mesh.vertices[i0 as usize];
            let v1 = mesh.vertices[i1 as usize];
            let v2 = mesh.vertices[i2 as usize];
            if v0.roof[1] < KIND_ROOF - 0.5 || v1.roof[1] < KIND_ROOF - 0.5 || v2.roof[1] < KIND_ROOF - 0.5 {
                continue;
            }
            let a = DVec2::new(f64::from(v0.pos[0]), f64::from(v0.pos[1]));
            let b = DVec2::new(f64::from(v1.pos[0]), f64::from(v1.pos[1]));
            let c = DVec2::new(f64::from(v2.pos[0]), f64::from(v2.pos[1]));
            let denom = crate::geometry::cross2(b - a, c - a);
            if denom.abs() < 1e-9 {
                continue;
            }
            let w0 = crate::geometry::cross2(c - b, p - b) / denom;
            let w1 = crate::geometry::cross2(a - c, p - c) / denom;
            let w2 = 1.0 - w0 - w1;
            if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                let n = w0 * f64::from(v0.roof[0]) + w1 * f64::from(v1.roof[0]) + w2 * f64::from(v2.roof[0]);
                best = Some(best.map_or(n, |cur| cur.max(n)));
            }
        }
        best
    }

    fn has_wall_on_x(mesh: &BuildingMesh, anchor: DVec2, target_x: f64) -> bool {
        mesh.triangles.iter().any(|&[i0, i1, i2]| {
            let verts = [mesh.vertices[i0 as usize], mesh.vertices[i1 as usize], mesh.vertices[i2 as usize]];
            verts.iter().all(|v| v.roof[1] < KIND_ROOF - 0.5 && (f64::from(v.pos[0]) + anchor.x - target_x).abs() < 0.1)
        })
    }

    fn roof_stats(mesh: &BuildingMesh) -> (f32, f32, f32) {
        let mut min_n = f32::INFINITY;
        let mut max_n = f32::NEG_INFINITY;
        let mut max_grad = 0.0_f32;
        for v in &mesh.vertices {
            if v.roof[1] >= KIND_ROOF - 0.5 {
                min_n = min_n.min(v.roof[0]);
                max_n = max_n.max(v.roof[0]);
                max_grad = max_grad.max(v.roof[2].hypot(v.roof[3]));
            }
        }
        (min_n, max_n, max_grad)
    }

    #[test]
    fn cut_tile_sloped_wings_keep_matching_roofs_across_seam() {
        // Mimic `mln_engine::tile::cut::Cut` at z = 18 (extent = 8192, buffer = 256):
        // A 2400 x 1200 wing spanning x = [7000, 9400], y = [2000, 3200] across seam x = 8192.
        // West tile clips at x = 8448 (8192 + 256); East tile shifts by -8192 and clips at x = -256.
        let west_raw = vec![rect(7000, 2000, 8448, 3200)];
        let east_raw = vec![rect(-256, 2000, 1208, 3200)];
        let west_clean = clean_polygon(&west_raw, &clip_bounds_for(&west_raw)).unwrap();
        let east_clean = clean_polygon(&east_raw, &clip_bounds_for(&east_raw)).unwrap();
        assert!(west_clean.is_cut && east_clean.is_cut);

        for shape in [
            RoofShape::Hipped,
            RoofShape::Mansard,
            RoofShape::Gabled,
            RoofShape::Gambrel,
            RoofShape::HalfHipped,
            RoofShape::DoubleSaltbox,
            RoofShape::QuadrupleSaltbox,
            RoofShape::Round,
            RoofShape::RoundGabled,
        ] {
            let west_mesh = build_building_mesh(&west_clean, &spec(shape));
            let east_mesh = build_building_mesh(&east_clean, &spec(shape));

            for (label, mesh, clean, cut_x) in
                [("west", &west_mesh, &west_clean, 8448.0), ("east", &east_mesh, &east_clean, -256.0)]
            {
                assert!(!mesh.is_empty(), "{shape:?} {label} half empty");
                assert!(mesh.verify_winding(), "{shape:?} {label} half failed winding");
                assert!(verify_upper_closure(mesh, clean), "{shape:?} {label} half failed closure");
                assert!(!has_wall_on_x(mesh, clean.anchor, cut_x), "{shape:?} {label} half emitted wall on cut edge");
                let (min_n, max_n, max_grad) = roof_stats(mesh);
                assert!(min_n <= 0.05 && max_n >= 0.95, "{shape:?} {label} half n did not span 0..1: {min_n}..{max_n}");
                assert!(max_grad > 1e-4, "{shape:?} {label} half has zero roof gradient");
            }

            // Sample heights along the tile seam x = 8192 (0 in east tile) across the wing width.
            for y in [2050.0, 2200.0, 2400.0, 2600.0, 2800.0, 3000.0, 3150.0] {
                let nw = sample_roof_n(&west_mesh, west_clean.anchor, 8192.0, y)
                    .unwrap_or_else(|| panic!("{shape:?} west missing roof at y={y}"));
                let ne = sample_roof_n(&east_mesh, east_clean.anchor, 0.0, y)
                    .unwrap_or_else(|| panic!("{shape:?} east missing roof at y={y}"));
                assert!((nw - ne).abs() < 1e-3, "{shape:?} seam mismatch at y={y}: west={nw}, east={ne}");
            }
        }
    }

    #[test]
    fn cut_tile_square_mansard_and_pyramidal_tower_keep_sloped_roofs() {
        // 40m x 40m square tower (2400 x 2400) split 50/50 across x = 8192 with ±256 buffer.
        let west_raw = vec![rect(7000, 2000, 8448, 4400)];
        let east_raw = vec![rect(-256, 2000, 1208, 4400)];
        let west_clean = clean_polygon(&west_raw, &clip_bounds_for(&west_raw)).unwrap();
        let east_clean = clean_polygon(&east_raw, &clip_bounds_for(&east_raw)).unwrap();
        assert!(west_clean.is_cut && east_clean.is_cut);

        for shape in [RoofShape::Mansard, RoofShape::Hipped, RoofShape::Pyramidal] {
            let west_mesh = build_building_mesh(&west_clean, &spec(shape));
            let east_mesh = build_building_mesh(&east_clean, &spec(shape));

            for (label, mesh, clean, cut_x) in
                [("west", &west_mesh, &west_clean, 8448.0), ("east", &east_mesh, &east_clean, -256.0)]
            {
                assert!(mesh.verify_winding(), "{shape:?} tower {label} failed winding");
                assert!(verify_upper_closure(mesh, clean), "{shape:?} tower {label} failed closure");
                assert!(!has_wall_on_x(mesh, clean.anchor, cut_x), "{shape:?} tower {label} emitted wall on cut edge");
                let (min_n, max_n, max_grad) = roof_stats(mesh);
                assert!(min_n <= 0.05 && max_n >= 0.95, "{shape:?} tower {label} n={min_n}..{max_n}");
                assert!(max_grad > 1e-4, "{shape:?} tower {label} zero gradient");
            }

            // Ridge at center y = 3200 reaches full height n = 1 on both halves near the seam.
            let nw_ridge = sample_roof_n(&west_mesh, west_clean.anchor, 8200.0, 3200.0).unwrap();
            let ne_ridge = sample_roof_n(&east_mesh, east_clean.anchor, 8.0, 3200.0).unwrap();
            assert!((nw_ridge - 1.0).abs() < 1e-3 && (ne_ridge - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn cut_tile_middle_segment_and_truncated_sliver_behave_cleanly() {
        // Middle tile of a long wing cut on BOTH west (-256) and east (8448).
        let mid_raw = vec![rect(-256, 2000, 8448, 3200)];
        let mid_clean = clean_polygon(&mid_raw, &clip_bounds_for(&mid_raw)).unwrap();
        assert!(mid_clean.is_cut);
        for shape in [RoofShape::Gabled, RoofShape::Gambrel, RoofShape::Hipped, RoofShape::Mansard, RoofShape::Round] {
            let mesh = build_building_mesh(&mid_clean, &spec(shape));
            assert!(mesh.verify_winding(), "{shape:?} middle tile failed winding");
            assert!(verify_upper_closure(&mesh, &mid_clean), "{shape:?} middle tile failed closure");
            assert!(!has_wall_on_x(&mesh, mid_clean.anchor, -256.0));
            assert!(!has_wall_on_x(&mesh, mid_clean.anchor, 8448.0));
            let (min_n, max_n, max_grad) = roof_stats(&mesh);
            assert!(min_n <= 0.05 && max_n >= 0.95 && max_grad > 1e-4, "{shape:?} middle tile not sloped");
        }

        // Narrow end sliver crossing x = 8192 (dx = 348 < half-width 600) must normalize
        // against effective_max_t = 600 so it matches the uncut neighbor rather than spiking to n = 1.
        let sliver_raw = vec![rect(8100, 2000, 8448, 3200)];
        let sliver_clean = clean_polygon(&sliver_raw, &clip_bounds_for(&sliver_raw)).unwrap();
        let hipped_sliver = build_building_mesh(&sliver_clean, &spec(RoofShape::Hipped));
        assert!(hipped_sliver.verify_winding());
        assert!(verify_upper_closure(&hipped_sliver, &sliver_clean));
        let n_at_seam = sample_roof_n(&hipped_sliver, sliver_clean.anchor, 8192.0, 2600.0).unwrap();
        assert!((n_at_seam - 92.0 / 600.0).abs() < 1e-3, "expected 92/600 = 0.1533, got {n_at_seam}");

        // Pure buffer-zone fragment entirely outside [0, TILE_EXTENT] draws roofless at n = 0.
        let buf_raw = vec![rect(8250, 2000, 8448, 3200)];
        let buf_clean = clean_polygon(&buf_raw, &clip_bounds_for(&buf_raw)).unwrap();
        assert!(buf_clean.is_cut && buf_clean.is_outside_tile());
        let buf_mesh = build_building_mesh(&buf_clean, &spec(RoofShape::Mansard));
        assert!(buf_mesh.verify_winding());
        assert!(buf_mesh.vertices.iter().all(|v| v.roof[0] == 0.0));

        // Building covering the entire tile + buffer (all 4 edges cut) draws flat deck at n = 1 with no walls.
        let full_raw = vec![rect(-256, -256, 8448, 8448)];
        let full_clean = clean_polygon(&full_raw, &clip_bounds_for(&full_raw)).unwrap();
        assert!(full_clean.is_cut && !full_clean.has_any_real_edge());
        let full_mesh = build_building_mesh(&full_clean, &spec(RoofShape::Mansard));
        assert!(full_mesh.verify_winding());
        assert!(full_mesh.vertices.iter().all(|v| v.roof[1] >= KIND_ROOF - 0.5 && v.roof[0] == 1.0));
    }

    #[test]
    fn cut_tile_skillion_circular_dome_and_single_edge_clip_bounds() {
        // Explicit-direction Skillion cut perpendicular to slope keeps exact matching slope.
        let west_raw = vec![rect(7000, 2000, 8448, 3200)];
        let east_raw = vec![rect(-256, 2000, 1208, 3200)];
        let west_clean = clean_polygon(&west_raw, &clip_bounds_for(&west_raw)).unwrap();
        let east_clean = clean_polygon(&east_raw, &clip_bounds_for(&east_raw)).unwrap();
        let sk_spec = RoofSpec { direction_deg: Some(180.0), ..spec(RoofShape::Skillion) };
        let sk_w = build_building_mesh(&west_clean, &sk_spec);
        let sk_e = build_building_mesh(&east_clean, &sk_spec);
        assert!(sk_w.verify_winding() && sk_e.verify_winding());
        assert!(!has_wall_on_x(&sk_w, west_clean.anchor, 8448.0));
        assert!(!has_wall_on_x(&sk_e, east_clean.anchor, -256.0));
        let nw = sample_roof_n(&sk_w, west_clean.anchor, 8192.0, 2300.0).unwrap();
        let ne = sample_roof_n(&sk_e, east_clean.anchor, 0.0, 2300.0).unwrap();
        assert!((nw - ne).abs() < 1e-3 && (nw - 0.75).abs() < 1e-3);

        // Cut circular 16-gon Dome & Cone split across x = 8192 keep curved/conical roofs.
        let mut ring_pts = vec![pt(8448, 2057), pt(8448, 3143)];
        let mut arc: Vec<PointI16> =
            regular_ngon(8192.0, 2600.0, 600.0, 16).into_iter().take(16).filter(|p| p.x < 8440).collect();
        arc.sort_by(|a, b| {
            let mut aa = (f64::from(a.y) - 2600.0).atan2(f64::from(a.x) - 8192.0);
            let mut bb = (f64::from(b.y) - 2600.0).atan2(f64::from(b.x) - 8192.0);
            if aa < 0.0 {
                aa += TAU;
            }
            if bb < 0.0 {
                bb += TAU;
            }
            aa.total_cmp(&bb)
        });
        ring_pts.extend(arc);
        ring_pts.push(ring_pts[0]);
        let dome_raw = vec![ring_pts];
        let dome_clean = clean_polygon(&dome_raw, &clip_bounds_for(&dome_raw)).unwrap();
        assert!(dome_clean.is_cut);
        for shape in [RoofShape::Dome, RoofShape::Cone] {
            let mesh = build_building_mesh(&dome_clean, &spec(shape));
            assert!(mesh.verify_winding(), "cut {shape:?} failed winding");
            assert!(verify_upper_closure(&mesh, &dome_clean), "cut {shape:?} failed closure");
            assert!(!has_wall_on_x(&mesh, dome_clean.anchor, 8448.0));
            let (min_n, max_n, max_grad) = roof_stats(&mesh);
            assert!(min_n <= 0.05 && max_n >= 0.95 && max_grad > 1e-4, "cut {shape:?} not sloped");
        }

        // Single-feature z=18 tile clipped only on north edge y = -256 (south at y = 3000):
        // TileClipBounds must mark only the north edge cut.
        let north_raw = vec![rect(1000, -256, 3000, 3000)];
        let north_clean = clean_polygon(&north_raw, &clip_bounds_for(&north_raw)).unwrap();
        assert!(north_clean.is_cut);
        assert_eq!(north_clean.outer.edge_cut.iter().filter(|&&c| c).count(), 1);

        // Wing cut parallel to its ridge across y = 8192 (±256 buffer):
        // Both halves stay sloped with matching ridge height at true center y = 8100.
        let n_raw = vec![rect(2000, 7500, 4400, 8448)];
        let s_raw = vec![rect(2000, -256, 4400, 508)];
        let n_clean = clean_polygon(&n_raw, &clip_bounds_for(&n_raw)).unwrap();
        let s_clean = clean_polygon(&s_raw, &clip_bounds_for(&s_raw)).unwrap();
        for shape in [RoofShape::Hipped, RoofShape::Mansard, RoofShape::Gabled, RoofShape::Gambrel] {
            let n_mesh = build_building_mesh(&n_clean, &spec(shape));
            let s_mesh = build_building_mesh(&s_clean, &spec(shape));
            assert!(n_mesh.verify_winding() && s_mesh.verify_winding());
            assert!(verify_upper_closure(&n_mesh, &n_clean) && verify_upper_closure(&s_mesh, &s_clean));
            let nn = sample_roof_n(&n_mesh, n_clean.anchor, 3200.0, 8100.0).unwrap();
            let ns = sample_roof_n(&s_mesh, s_clean.anchor, 3200.0, 8100.0 - f64::from(TILE_EXTENT)).unwrap();
            assert!((nn - ns).abs() < 1e-3 && nn > 0.4, "{shape:?} parallel-cut mismatch: n={nn}, s={ns}");
        }

        // Cut L-shaped building (reflex corner + cut east arm) stays closed and sloped.
        let cut_l = vec![vec![
            pt(7000, 2000),
            pt(8448, 2000),
            pt(8448, 2800),
            pt(7800, 2800),
            pt(7800, 4000),
            pt(7000, 4000),
            pt(7000, 2000),
        ]];
        let cut_l_clean = clean_polygon(&cut_l, &clip_bounds_for(&cut_l)).unwrap();
        assert!(cut_l_clean.is_cut);
        for shape in [RoofShape::Mansard, RoofShape::Hipped, RoofShape::Gabled, RoofShape::Gambrel] {
            let mesh = build_building_mesh(&cut_l_clean, &spec(shape));
            assert!(mesh.verify_winding(), "cut L-shape {shape:?} failed winding");
            assert!(verify_upper_closure(&mesh, &cut_l_clean), "cut L-shape {shape:?} failed closure");
            assert!(!has_wall_on_x(&mesh, cut_l_clean.anchor, 8448.0));
            let (min_n, max_n, max_grad) = roof_stats(&mesh);
            assert!(min_n <= 0.05 && max_n >= 0.95 && max_grad > 1e-4, "cut L-shape {shape:?} not sloped");
        }
    }

    #[test]
    fn rotated_quantized_and_cut_footprints_stay_closed_and_sloped() {
        // Real z=18 quantized footprints where opposite eaves differ by 0.1°–2.5°
        // or collapse to a sub-unit final triangle before closing.
        let cases: &[(&str, Vec<PointI16>, bool, &[RoofShape])] = &[
            (
                "rotated wing cut on north edge (near-parallel eaves)",
                vec![pt(2240, 5248), pt(5116, -256), pt(6780, -256), pt(3584, 5888), pt(2240, 5248)],
                true,
                &[RoofShape::Gambrel, RoofShape::Gabled, RoofShape::Hipped, RoofShape::Mansard, RoofShape::Round],
            ),
            (
                "rotated wing cut on east edge (1.2 deg ridge taper)",
                vec![pt(7456, 7104), pt(7808, 6272), pt(8448, 6575), pt(8448, 7600), pt(7456, 7104)],
                true,
                &[RoofShape::Hipped, RoofShape::Mansard, RoofShape::Gambrel],
            ),
            (
                "rotated corner-cut wing (two adjacent cut edges)",
                vec![pt(256, 6624), pt(1504, 7104), pt(989, 8448), pt(-256, 8448), pt(-256, 7871), pt(256, 6624)],
                true,
                &[RoofShape::Gambrel, RoofShape::Hipped, RoofShape::Mansard],
            ),
            (
                "uncut rotated square tower at z=18 scale (sub-unit final triangle)",
                vec![pt(6080, 6112), pt(7040, 6592), pt(6560, 7584), pt(5568, 7072), pt(6080, 6112)],
                false,
                &[RoofShape::Mansard, RoofShape::Hipped],
            ),
        ];

        for (label, ring, expect_cut, shapes) in cases {
            let raw = vec![ring.clone()];
            let clean = clean_polygon(&raw, &clip_bounds_for(&raw)).unwrap();
            assert_eq!(clean.is_cut, *expect_cut, "{label}: unexpected is_cut");
            for &shape in *shapes {
                let mesh = build_building_mesh(&clean, &spec(shape));
                assert!(mesh.verify_winding(), "{label} ({shape:?}) failed winding");
                assert!(verify_upper_closure(&mesh, &clean), "{label} ({shape:?}) failed closure");
                let (min_n, max_n, max_grad) = roof_stats(&mesh);
                assert!(
                    min_n <= 0.05 && max_n >= 0.95 && max_grad > 1e-4,
                    "{label} ({shape:?}) fell back to flat/roofless: n={min_n}..{max_n}, grad={max_grad}"
                );
            }
        }
    }

    #[test]
    fn complex_roof_graph_builds_valid_mesh_and_rejects_bad_json() {
        // Tile (16, 32768, 32768) has origin at (lon=0, lat=0), spanning ~0.005493° x ~0.005493°.
        let tile = TileId::from_canonical(16, 32768, 32768);
        // Compute tile coordinates of lon=0.001, lat=-0.001 to place a footprint around it.
        let raw = vec![rect(1000, 1000, 2000, 2000)];
        let clean = clean_polygon(&raw, &TileClipBounds::default()).unwrap();

        // Center of [1000, 2000] is (1500, 1500) in tile (16, 32768, 32768).
        let n_tiles = 2.0_f64.powi(16);
        let x_norm = (32768.0 + 1500.0 / f64::from(TILE_EXTENT)) / n_tiles;
        let y_norm = (32768.0 + 1500.0 / f64::from(TILE_EXTENT)) / n_tiles;
        let lon = x_norm * 360.0 - 180.0;
        let lat = (core::f64::consts::PI * (1.0 - 2.0 * y_norm)).sinh().atan().to_degrees();

        let json = format!(r#"{{"vertices":[[{lon:.8},{lat:.8},1.0]],"edges":[]}}"#);
        let complex_spec = RoofSpec {
            shape: RoofShape::Complex,
            orientation: RoofOrientation::Along,
            direction_deg: None,
            roof_lines: &json,
            tile_id: tile,
        };
        let mesh = build_building_mesh(&clean, &complex_spec);
        assert!(!mesh.is_empty());
        assert!(mesh.verify_winding());
        assert!(verify_upper_closure(&mesh, &clean));
        assert!(mesh.vertices.iter().any(|v| (v.roof[0] - 1.0).abs() < 1e-4));

        // Bad JSON falls back to flat cleanly without panicking.
        for bad in ["", "{bad", r#"{"vertices":[[999,999,1]]}"#, r#"{"vertices":[[0,0,2.0]]}"#] {
            let bad_spec = RoofSpec { roof_lines: bad, ..complex_spec };
            let fallback = build_building_mesh(&clean, &bad_spec);
            assert!(!fallback.is_empty());
            assert!(fallback.verify_winding());
        }
    }

    #[test]
    fn hostile_and_degenerate_footprints_never_panic() {
        let clip = TileClipBounds::default();
        let degenerates: &[Vec<Vec<PointI16>>] = &[
            vec![],
            vec![vec![]],
            vec![vec![pt(0, 0)]],
            vec![vec![pt(0, 0), pt(10, 0)]],
            // Zero-area line / spike
            vec![vec![pt(0, 0), pt(100, 0), pt(50, 0), pt(0, 0)]],
            // Collinear jitter + valid box
            vec![vec![pt(0, 0), pt(50, 0), pt(100, 0), pt(100, 100), pt(0, 100), pt(0, 0)]],
            // Very thin sliver (< 2 tile units wide)
            vec![rect(0, 0, 1, 100)],
            // Over 192 vertices (triggers skeleton budget fallback)
            vec![regular_ngon(500.0, 500.0, 200.0, 210)],
        ];

        for raw in degenerates {
            if let Some(clean) = clean_polygon(raw, &clip) {
                for &shape in ALL_NON_COMPLEX_SHAPES {
                    let mesh = build_building_mesh(&clean, &spec(shape));
                    assert!(mesh.verify_winding(), "winding failed on degenerate input for {shape:?}");
                }
            }
        }
    }

    #[test]
    fn skeleton_builds_directly_for_hipped_mansard_and_l_shaped_arms() {
        let l_clean = clean_polygon(&[l_shape()], &TileClipBounds::default()).unwrap();
        for shape in [
            RoofShape::Hipped,
            RoofShape::Mansard,
            RoofShape::Gabled,
            RoofShape::Gambrel,
            RoofShape::DoubleSaltbox,
            RoofShape::QuadrupleSaltbox,
            RoofShape::HalfHipped,
            RoofShape::Round,
            RoofShape::RoundGabled,
        ] {
            let skel = skeleton::build_skeleton_roof(&l_clean, shape, None, None);
            assert!(skel.is_some(), "skeleton failed directly on L-shape for {shape:?}");
            let mesh = skel.unwrap();
            assert!(mesh.verify_winding(), "skeleton L-shape winding failed for {shape:?}");
            assert!(verify_upper_closure(&mesh, &l_clean), "skeleton L-shape closure failed for {shape:?}");
        }

        let court_clean =
            clean_polygon(&[rect(100, 100, 400, 400), hole_rect(180, 180, 320, 320)], &TileClipBounds::default())
                .unwrap();
        for shape in [RoofShape::Hipped, RoofShape::Mansard, RoofShape::QuadrupleSaltbox] {
            let skel = skeleton::build_skeleton_roof(&court_clean, shape, None, None);
            assert!(skel.is_some(), "skeleton failed directly on courtyard for {shape:?}");
        }

        // Non-square courtyard where horizontal and vertical wings have unequal widths.
        let asym_court =
            clean_polygon(&[rect(0, 0, 520, 480), hole_rect(150, 140, 370, 340)], &TileClipBounds::default()).unwrap();
        for shape in [RoofShape::Hipped, RoofShape::Mansard] {
            let skel = skeleton::build_skeleton_roof(&asym_court, shape, None, None);
            assert!(skel.is_some(), "skeleton failed on asymmetric courtyard for {shape:?}");
        }
    }

    #[test]
    fn tile_mesh_chunks_draw_ranges_when_exceeding_u16_vertices() {
        let raw = vec![rect(10, 10, 100, 100)];
        let clean = clean_polygon(&raw, &TileClipBounds::default()).unwrap();
        let bmesh = build_building_mesh(&clean, &spec(RoofShape::Gabled));
        let mut tile = TileMesh::default();
        // Repeat enough copies to exceed 65535 vertices.
        let copies = (u16::MAX as usize / bmesh.vertices.len()) + 2;
        for _ in 0..copies {
            tile.append(&bmesh, clean.anchor);
        }
        tile.finish();
        assert!(tile.ranges.len() >= 2, "expected multiple draw ranges for > 65535 vertices");
        let total_idx: u32 = tile.ranges.iter().map(|r| r.index_count).sum();
        assert_eq!(total_idx as usize, tile.indexes.len());
    }
}
