//! 3D roof geometry generation covering the OSM `roof:shape` taxonomy.

pub(crate) mod complex;
pub(crate) mod frame;
pub(crate) mod radial;
pub(crate) mod skeleton;

use glam::DVec2;
use mln_plugin::TileId;

use crate::geometry::{CleanPolygon, RoofFrame, RoofOrientation, compute_roof_frame, earcut_rings, is_convex_cw};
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
/// flat roof (or roofless lid for tile-cut copies).
#[must_use]
pub(crate) fn build_building_mesh(poly: &CleanPolygon, spec: &RoofSpec<'_>) -> BuildingMesh {
    let frame = compute_roof_frame(&poly.outer.pts, spec.orientation, spec.direction_deg);

    // Tile-cut copies draw roofless (lid at eaves `n = 0`), except flat/many and
    // holed pyramidal which always draw flat.
    if poly.is_cut {
        if matches!(spec.shape, RoofShape::Flat | RoofShape::Many)
            || (spec.shape == RoofShape::Pyramidal && !poly.holes.is_empty())
        {
            return build_flat(poly);
        }
        let est_run = frame.map_or(0.0, |f| estimate_cut_run(spec.shape, f));
        return build_roofless(poly, est_run);
    }

    match spec.shape {
        RoofShape::Flat | RoofShape::Many => build_flat(poly),
        RoofShape::Complex => {
            if let Some(f) = frame
                && let Some(mesh) = complex::build_complex(poly, f, spec.roof_lines, spec.tile_id)
            {
                return mesh;
            }
            build_flat(poly)
        }
        RoofShape::Hipped | RoofShape::Mansard => {
            if let Some(mesh) = skeleton::build_skeleton_roof(poly, spec.shape, frame, spec.direction_deg) {
                return mesh;
            }
            build_flat(poly)
        }
        RoofShape::Pyramidal | RoofShape::Cone | RoofShape::Dome | RoofShape::Onion => {
            if let Some(f) = frame
                && f.half_short * 2.0 >= MIN_ROOF_SPAN
                && let Some(mesh) = radial::build_radial(poly, spec.shape, f)
            {
                return mesh;
            }
            build_flat(poly)
        }
        RoofShape::Skillion => {
            if let Some(f) = frame
                && let Some(mesh) = frame::build_skillion(poly, f, spec.direction_deg)
            {
                return mesh;
            }
            build_flat(poly)
        }
        RoofShape::Gabled
        | RoofShape::Gambrel
        | RoofShape::HalfHipped
        | RoofShape::Saltbox
        | RoofShape::DoubleSaltbox
        | RoofShape::QuadrupleSaltbox
        | RoofShape::Round
        | RoofShape::RoundGabled => {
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
    for [i0, i1, i2] in tris {
        if let (Some(&p0), Some(&p1), Some(&p2)) = (all_pts.get(i0), all_pts.get(i1), all_pts.get(i2)) {
            mesh.add_roof_triangle(p0, n, DVec2::ZERO, p1, n, DVec2::ZERO, p2, n, DVec2::ZERO, run, false);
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
/// edges) of `mesh` has no unpaired boundary edges on a non-cut footprint.
///
/// Every roof / upper-wall directed half-edge `(u, v)` should cancel against
/// `(v, u)` in the closed 3D shell.
#[must_use]
pub(crate) fn verify_upper_closure(mesh: &BuildingMesh) -> bool {
    use std::collections::BTreeMap;

    if mesh.triangles.is_empty() {
        return false;
    }

    let mut edge_balance: BTreeMap<(QuantizedVertex, QuantizedVertex), i32> = BTreeMap::new();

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
            // Only count horizontal/sloped roof edges and wall-top edges;
            // skip vertical wall-side edges connecting bottom to top (already filtered above).
            // For step walls where both vertices have kind == 1, all 3 edges have a_upper && b_upper.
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
                *edge_balance.entry((qa, qb)).or_insert(0) += 1;
            } else {
                *edge_balance.entry((qb, qa)).or_insert(0) -= 1;
            }
        }
    }

    edge_balance.values().all(|&count| count == 0)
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
            assert!(verify_upper_closure(&mesh), "{shape:?} failed upper closure check");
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
            assert!(verify_upper_closure(&mesh), "{shape:?} with courtyard failed closure check");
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
            assert!(verify_upper_closure(&mesh), "{shape:?} on L-shape failed closure check");
        }
    }

    #[test]
    fn onion_emits_overhanging_underside_triangles_and_round_footprint_skips_terrace() {
        let round_raw = vec![regular_ngon(250.0, 250.0, 80.0, 16)];
        let clean_round = clean_polygon(&round_raw, &TileClipBounds::default()).unwrap();

        for shape in [RoofShape::Cone, RoofShape::Dome, RoofShape::Onion] {
            let mesh = build_building_mesh(&clean_round, &spec(shape));
            assert!(mesh.verify_winding(), "{shape:?} on 16-gon failed winding");
            assert!(verify_upper_closure(&mesh), "{shape:?} on 16-gon failed closure");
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

    #[test]
    fn cut_tile_copies_draw_roofless_for_sloped_and_flat_for_flat() {
        // Polygon clipped at x = -64 (outermost negative x in tile).
        let raw = vec![rect(-64, 100, 100, 220)];
        let mut clip = TileClipBounds::default();
        for &p in &raw[0] {
            clip.include(p);
        }
        let clean = clean_polygon(&raw, &clip).unwrap();
        assert!(clean.is_cut);

        let gabled_cut = build_building_mesh(&clean, &spec(RoofShape::Gabled));
        assert!(!gabled_cut.is_empty());
        assert!(gabled_cut.verify_winding());
        // Roofless copy has all roof vertices at n == 0.0.
        assert!(gabled_cut.vertices.iter().all(|v| v.roof[0] == 0.0));

        let flat_cut = build_building_mesh(&clean, &spec(RoofShape::Flat));
        assert!(!flat_cut.is_empty());
        assert!(flat_cut.vertices.iter().any(|v| v.roof[0] == 1.0));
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
        assert!(verify_upper_closure(&mesh));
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
            assert!(verify_upper_closure(&mesh), "skeleton L-shape closure failed for {shape:?}");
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
