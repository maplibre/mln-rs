//! Pure-Rust 3D roof geometry generation for OSM Simple 3D Buildings.
//!
//! All geometry operates in tile coordinates (`+x` east, `+y` south, `+z` up) and
//! outputs front-facing meshes for `CullFaceSide::Back, CullFaceWinding::Ccw`.

mod frame;
mod geometry;
mod radial;
mod skeleton;

use glam::DVec2;
use mln_plugin::GroundFrame;

pub(crate) use self::geometry::{
    CleanPolygon, TILE_EXTENT, classify_rings, clean_polygon, is_entirely_outside, polygon_centroid,
};
use self::geometry::{cross2, edge_outward_normal};

/// Vertex kind tag for wall base vertices (`z = min_height`).
pub(crate) const KIND_WALL_BOTTOM: f32 = 0.0;
/// Vertex kind tag for wall top vertices (`z = eave + n * roof_height`).
pub(crate) const KIND_WALL_TOP: f32 = 1.0;
/// Vertex kind tag for upward-facing roof surfaces.
pub(crate) const KIND_ROOF: f32 = 2.0;
/// Vertex kind tag for downward-facing overhanging roof surfaces (e.g. `onion` bulge).
pub(crate) const KIND_ROOF_UNDERSIDE: f32 = 3.0;

/// Supported OSM `roof:shape` tag values in index order matching [`RoofShape::from_index`].
pub(crate) const ROOF_SHAPE_NAMES: &[&str] = &[
    "flat",
    "gabled",
    "hipped",
    "half-hipped",
    "pyramidal",
    "skillion",
    "gambrel",
    "mansard",
    "round",
    "dome",
    "onion",
    "saltbox",
    "cone",
    "half_hipped",
];

/// Minimum twice-area threshold below which degenerate roof triangles are dropped.
const TRI_AREA_EPS: f64 = 1e-9;

/// OSM Simple 3D Buildings roof shapes.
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
    Mansard,
    Round,
    Dome,
    Onion,
    Saltbox,
    Cone,
}

impl RoofShape {
    /// Maps an index into [`ROOF_SHAPE_NAMES`] to its [`RoofShape`].
    ///
    /// Index `13` (`"half_hipped"`) aliases [`RoofShape::HalfHipped`]; unknown indices
    /// map to [`RoofShape::Flat`].
    pub(crate) fn from_index(index: u32) -> Self {
        match index {
            1 => Self::Gabled,
            2 => Self::Hipped,
            3 | 13 => Self::HalfHipped,
            4 => Self::Pyramidal,
            5 => Self::Skillion,
            6 => Self::Gambrel,
            7 => Self::Mansard,
            8 => Self::Round,
            9 => Self::Dome,
            10 => Self::Onion,
            11 => Self::Saltbox,
            12 => Self::Cone,
            _ => Self::Flat,
        }
    }
}

/// Ridge orientation relative to a footprint's oriented bounding rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RoofOrientation {
    /// Ridge runs along the longer axis of the minimum-area bounding rectangle.
    #[default]
    Along,
    /// Ridge runs along the shorter axis of the minimum-area bounding rectangle.
    Across,
}

/// Roof styling parameters resolved from feature properties.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RoofSpec {
    pub(crate) shape: RoofShape,
    pub(crate) orientation: RoofOrientation,
    pub(crate) direction_deg: Option<f64>,
    pub(crate) ground_frame: Option<GroundFrame>,
}

/// Packed GPU vertex for a building wall or roof surface.
///
/// - `pos = [x, y, run]` in tile units (`run = 0` for flat roofs).
/// - `roof = [n, kind, gx, gy]`, where `n` is relative roof elevation in `[0, 1]`,
///   `kind` is one of `KIND_*`, and `(gx, gy)` is the outward horizontal unit normal
///   for walls (`kind < 1.5`) or tile-space gradient `dn/d(x, y)` for roofs (`kind >= 1.5`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct BuildingVertex {
    pub(crate) pos: [f32; 3],
    pub(crate) roof: [f32; 4],
}

/// Indexed triangle mesh for a single building footprint.
#[derive(Clone, Debug, Default)]
pub(crate) struct BuildingMesh {
    pub(crate) vertices: Vec<BuildingVertex>,
    pub(crate) triangles: Vec<[u32; 3]>,
}

impl BuildingMesh {
    /// Returns true if the mesh contains no triangles.
    pub(crate) fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }
}

/// Builds a complete wall-and-roof mesh for `poly` under `spec`.
///
/// Dispatches directly to the shape's roof model (omitting walls on out-of-tile
/// boundary edges, which the adjacent tile draws) and falls back to flat only if
/// that model returns `None`. Callers filter strictly out-of-tile polygons via
/// [`is_entirely_outside`].
pub(crate) fn build_building_mesh(poly: &CleanPolygon, spec: &RoofSpec) -> BuildingMesh {
    let mesh = match spec.shape {
        RoofShape::Flat => Some(frame::build_flat_mesh(poly, 1.0)),
        RoofShape::Skillion
        | RoofShape::Gabled
        | RoofShape::HalfHipped
        | RoofShape::Gambrel
        | RoofShape::Saltbox
        | RoofShape::Round => frame::build_frame_mesh(poly, spec),
        RoofShape::Hipped => skeleton::build_skeleton_mesh(poly, false),
        RoofShape::Mansard => skeleton::build_skeleton_mesh(poly, true),
        RoofShape::Pyramidal | RoofShape::Cone | RoofShape::Dome | RoofShape::Onion => {
            radial::build_radial_mesh(poly, spec)
        }
    };

    mesh.unwrap_or_else(|| frame::build_flat_mesh(poly, 1.0))
}

/// Accumulates anchor-local roof and wall geometry into a tile-space [`BuildingMesh`].
pub(crate) struct MeshBuilder {
    anchor: DVec2,
    run: f32,
    vertices: Vec<BuildingVertex>,
    triangles: Vec<[u32; 3]>,
}

impl MeshBuilder {
    pub(crate) fn new(anchor: DVec2, run: f64) -> Self {
        Self { anchor, run: run as f32, vertices: Vec::new(), triangles: Vec::new() }
    }

    /// Appends a vertex at anchor-local position `p` and returns its index.
    #[inline]
    fn push_vertex(&mut self, p: DVec2, n: f64, kind: f32, gx: f64, gy: f64) -> u32 {
        let idx = self.vertices.len() as u32;
        let world = p + self.anchor;
        self.vertices.push(BuildingVertex {
            pos: [world.x as f32, world.y as f32, self.run],
            roof: [n.clamp(0.0, 1.0) as f32, kind, gx as f32, gy as f32],
        });
        idx
    }

    /// Emits a roof triangle, enforcing front-facing winding (`cross2 < 0` upward,
    /// `cross2 > 0` underside) and skipping degenerate slivers.
    pub(crate) fn emit_roof_tri(&mut self, pts: [DVec2; 3], ns: [f64; 3], grads: [DVec2; 3], underside: bool) {
        let c = cross2(pts[1] - pts[0], pts[2] - pts[0]);
        if c.abs() <= TRI_AREA_EPS {
            return;
        }
        let kind = if underside { KIND_ROOF_UNDERSIDE } else { KIND_ROOF };
        let flip = if underside { c < 0.0 } else { c > 0.0 };
        let [a, b, d] = if flip { [0, 2, 1] } else { [0, 1, 2] };

        let i0 = self.push_vertex(pts[a], ns[a], kind, grads[a].x, grads[a].y);
        let i1 = self.push_vertex(pts[b], ns[b], kind, grads[b].x, grads[b].y);
        let i2 = self.push_vertex(pts[d], ns[d], kind, grads[d].x, grads[d].y);
        self.triangles.push([i0, i1, i2]);
    }

    /// Emits an upward-facing roof triangle with a constant gradient across all 3 vertices.
    #[inline]
    pub(crate) fn emit_flat_roof_tri(&mut self, pts: [DVec2; 3], ns: [f64; 3], grad: DVec2) {
        self.emit_roof_tri(pts, ns, [grad; 3], false);
    }

    /// Emits a wall quad along normalized directed edge `a -> b` from `KIND_WALL_BOTTOM`
    /// up to `KIND_WALL_TOP` at relative heights `na` and `nb`.
    pub(crate) fn emit_wall_segment(&mut self, a: DVec2, b: DVec2, na: f64, nb: f64) {
        let Some(outward) = edge_outward_normal(a, b) else {
            return;
        };
        let ba = self.push_vertex(a, 0.0, KIND_WALL_BOTTOM, outward.x, outward.y);
        let bb = self.push_vertex(b, 0.0, KIND_WALL_BOTTOM, outward.x, outward.y);
        let tb = self.push_vertex(b, nb, KIND_WALL_TOP, outward.x, outward.y);
        let ta = self.push_vertex(a, na, KIND_WALL_TOP, outward.x, outward.y);
        self.triangles.push([bb, ba, ta]);
        self.triangles.push([bb, ta, tb]);
    }

    /// Emits constant-height walls up to `n_top` on every non-cut edge of `poly`.
    pub(crate) fn emit_eave_walls(&mut self, poly: &CleanPolygon, n_top: f64) {
        for ring in poly.all_rings() {
            let count = ring.pts.len();
            for i in 0..count {
                if ring.edge_cut[i] {
                    continue;
                }
                let a = ring.pts[i];
                let b = ring.pts[(i + 1) % count];
                self.emit_wall_segment(a, b, n_top, n_top);
            }
        }
    }

    pub(crate) fn finish(self) -> BuildingMesh {
        BuildingMesh { vertices: self.vertices, triangles: self.triangles }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::f64::consts::TAU;

    use glam::DVec3;

    use super::frame::compass_dir;
    use super::geometry::signed_area_2;
    use super::*;

    const ALL_SHAPES: [RoofShape; 13] = [
        RoofShape::Flat,
        RoofShape::Gabled,
        RoofShape::Hipped,
        RoofShape::HalfHipped,
        RoofShape::Pyramidal,
        RoofShape::Skillion,
        RoofShape::Gambrel,
        RoofShape::Mansard,
        RoofShape::Round,
        RoofShape::Dome,
        RoofShape::Onion,
        RoofShape::Saltbox,
        RoofShape::Cone,
    ];

    fn rect_ring(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<[i16; 2]> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    fn l_shape_ring(ox: i16, oy: i16) -> Vec<[i16; 2]> {
        vec![[ox, oy], [ox + 200, oy], [ox + 200, oy + 80], [ox + 80, oy + 80], [ox + 80, oy + 200], [ox, oy + 200]]
    }

    fn circle_ring(cx: f64, cy: f64, r: f64, sides: usize) -> Vec<[i16; 2]> {
        (0..sides)
            .map(|i| {
                let a = (i as f64) * (TAU / sides as f64);
                [(cx + r * a.cos()).round() as i16, (cy + r * a.sin()).round() as i16]
            })
            .collect()
    }

    fn translate_rings(rings: &[Vec<[i16; 2]>], dx: i16, dy: i16) -> Vec<Vec<[i16; 2]>> {
        rings.iter().map(|r| r.iter().map(|&[x, y]| [x + dx, y + dy]).collect()).collect()
    }

    /// Asserts that every vertex is finite with `n in [0, 1]` and every triangle has
    /// front-facing winding (`dot(cross(p1 - p0, p2 - p0), outward) < 0`).
    fn verify_winding(mesh: &BuildingMesh, label: &str) {
        for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
            let v0 = mesh.vertices[i0 as usize];
            let v1 = mesh.vertices[i1 as usize];
            let v2 = mesh.vertices[i2 as usize];

            for v in [v0, v1, v2] {
                assert!(v.pos.iter().all(|c| c.is_finite()), "{label} tri {ti}: non-finite pos");
                assert!(v.roof.iter().all(|c| c.is_finite()), "{label} tri {ti}: non-finite roof");
                assert!((-1e-5..=1.0 + 1e-5).contains(&v.roof[0]), "{label} tri {ti}: n out of [0, 1]: {}", v.roof[0]);
            }

            let kind = v0.roof[1];
            if kind < 1.5 {
                let z = |v: BuildingVertex| -> f64 {
                    if v.roof[1] < 0.5 { 0.0 } else { 10.0 + 5.0 * f64::from(v.roof[0]) }
                };
                let p0 = DVec3::new(f64::from(v0.pos[0]), f64::from(v0.pos[1]), z(v0));
                let p1 = DVec3::new(f64::from(v1.pos[0]), f64::from(v1.pos[1]), z(v1));
                let p2 = DVec3::new(f64::from(v2.pos[0]), f64::from(v2.pos[1]), z(v2));
                let outward = DVec3::new(f64::from(v0.roof[2]), f64::from(v0.roof[3]), 0.0);
                assert!((outward.length() - 1.0).abs() < 1e-4, "{label} tri {ti}: wall normal not unit: {outward:?}");
                let dot = (p1 - p0).cross(p2 - p0).dot(outward);
                assert!(dot < 0.0, "{label} tri {ti}: wall back-facing (dot={dot})");
            } else {
                let p0 = DVec2::new(f64::from(v0.pos[0]), f64::from(v0.pos[1]));
                let p1 = DVec2::new(f64::from(v1.pos[0]), f64::from(v1.pos[1]));
                let p2 = DVec2::new(f64::from(v2.pos[0]), f64::from(v2.pos[1]));
                let c = cross2(p1 - p0, p2 - p0);
                if kind < 2.5 {
                    assert!(c < 0.0, "{label} tri {ti}: upward roof back-facing (cross2={c})");
                } else {
                    assert!(c > 0.0, "{label} tri {ti}: underside roof back-facing (cross2={c})");
                }
            }
        }
    }

    /// Asserts that all roof and wall faces form a watertight oriented manifold above the
    /// open bottom rim (`KIND_WALL_BOTTOM -> KIND_WALL_BOTTOM` edges excluded).
    fn verify_upper_closure(mesh: &BuildingMesh, label: &str) {
        type VertexKey = (i64, i64, i64);

        let key = |v: BuildingVertex| -> VertexKey {
            let z = if v.roof[1] < 0.5 { -1.0 } else { f64::from(v.roof[0]) };
            (
                (f64::from(v.pos[0]) * 1024.0).round() as i64,
                (f64::from(v.pos[1]) * 1024.0).round() as i64,
                (z * 1024.0).round() as i64,
            )
        };

        let mut edges: BTreeMap<(VertexKey, VertexKey), i32> = BTreeMap::new();
        for &[i0, i1, i2] in &mesh.triangles {
            let vs = [mesh.vertices[i0 as usize], mesh.vertices[i1 as usize], mesh.vertices[i2 as usize]];
            for e in 0..3 {
                let a = vs[e];
                let b = vs[(e + 1) % 3];
                if a.roof[1] < 0.5 && b.roof[1] < 0.5 {
                    continue;
                }
                let ka = key(a);
                let kb = key(b);
                if ka == kb {
                    continue;
                }
                if ka < kb {
                    *edges.entry((ka, kb)).or_insert(0) += 1;
                } else {
                    *edges.entry((kb, ka)).or_insert(0) -= 1;
                }
            }
        }

        let unbalanced: Vec<_> = edges.into_iter().filter(|&(_, count)| count != 0).collect();
        assert!(
            unbalanced.is_empty(),
            "{label}: {} unbalanced upper half-edges (first 5: {:?})",
            unbalanced.len(),
            &unbalanced[..unbalanced.len().min(5)]
        );
    }

    #[test]
    fn roof_shape_from_index_matches_names() {
        assert_eq!(ROOF_SHAPE_NAMES.len(), 14);
        let expected = [
            RoofShape::Flat,
            RoofShape::Gabled,
            RoofShape::Hipped,
            RoofShape::HalfHipped,
            RoofShape::Pyramidal,
            RoofShape::Skillion,
            RoofShape::Gambrel,
            RoofShape::Mansard,
            RoofShape::Round,
            RoofShape::Dome,
            RoofShape::Onion,
            RoofShape::Saltbox,
            RoofShape::Cone,
            RoofShape::HalfHipped,
        ];
        for (i, &shape) in expected.iter().enumerate() {
            assert_eq!(RoofShape::from_index(i as u32), shape);
        }
        assert_eq!(RoofShape::from_index(99), RoofShape::Flat);
    }

    #[test]
    fn all_13_shapes_on_rectangle_are_wound_and_closed() {
        let poly = clean_polygon(&[rect_ring(100, 100, 300, 200)]).expect("valid rect");
        for shape in ALL_SHAPES {
            let spec = RoofSpec { shape, ..RoofSpec::default() };
            let mesh = build_building_mesh(&poly, &spec);
            let label = format!("rect/{shape:?}");
            assert!(!mesh.is_empty(), "{label}: empty mesh");
            verify_winding(&mesh, &label);
            verify_upper_closure(&mesh, &label);

            let run = mesh.vertices[0].pos[2];
            if shape == RoofShape::Flat {
                assert_eq!(run, 0.0, "{label}: flat run should be 0");
            } else {
                assert!(run > 0.0, "{label}: non-flat run should be > 0, got {run}");
            }
            if shape == RoofShape::Onion {
                assert!(
                    mesh.vertices.iter().any(|v| v.roof[1] == KIND_ROOF_UNDERSIDE),
                    "{label}: onion must emit underside triangles"
                );
            }
        }
    }

    #[test]
    fn translated_tile_copies_are_bit_identical() {
        let shapes_and_polys =
            [("rect", vec![rect_ring(100, 200, 340, 320)]), ("l_shape", vec![l_shape_ring(120, 160)])];
        let (dx, dy) = (4096_i16, 2048_i16);

        for (name, raw) in shapes_and_polys {
            let poly_a = clean_polygon(&raw).expect("poly_a");
            let poly_b = clean_polygon(&translate_rings(&raw, dx, dy)).expect("poly_b");

            for shape in ALL_SHAPES {
                let spec = RoofSpec { shape, ..RoofSpec::default() };
                let mesh_a = build_building_mesh(&poly_a, &spec);
                let mesh_b = build_building_mesh(&poly_b, &spec);

                assert_eq!(mesh_a.triangles, mesh_b.triangles, "{name}/{shape:?} triangles differ");
                assert_eq!(mesh_a.vertices.len(), mesh_b.vertices.len(), "{name}/{shape:?} vertex count differs");
                for (vi, (va, vb)) in mesh_a.vertices.iter().zip(mesh_b.vertices.iter()).enumerate() {
                    assert_eq!(va.pos[2].to_bits(), vb.pos[2].to_bits(), "{name}/{shape:?} v{vi} run differs");
                    for c in 0..4 {
                        assert_eq!(
                            va.roof[c].to_bits(),
                            vb.roof[c].to_bits(),
                            "{name}/{shape:?} v{vi} roof[{c}] differs"
                        );
                    }
                    assert!(
                        (vb.pos[0] - va.pos[0] - f32::from(dx)).abs() < 1e-2,
                        "{name}/{shape:?} v{vi} x shift mismatch"
                    );
                    assert!(
                        (vb.pos[1] - va.pos[1] - f32::from(dy)).abs() < 1e-2,
                        "{name}/{shape:?} v{vi} y shift mismatch"
                    );
                }
            }
        }
    }

    #[test]
    fn courtyard_polygons_are_wound_and_closed() {
        let outer = rect_ring(100, 100, 400, 400);
        let hole = rect_ring(200, 200, 300, 300);
        let poly = clean_polygon(&[outer, hole]).expect("courtyard");
        assert_eq!(poly.holes.len(), 1);
        assert!(signed_area_2(&poly.outer.pts) > 0.0);
        assert!(signed_area_2(&poly.holes[0].pts) < 0.0);

        for shape in ALL_SHAPES {
            let spec = RoofSpec { shape, ..RoofSpec::default() };
            let mesh = build_building_mesh(&poly, &spec);
            let label = format!("courtyard/{shape:?}");
            assert!(!mesh.is_empty(), "{label}: empty mesh");
            verify_winding(&mesh, &label);
            verify_upper_closure(&mesh, &label);

            if shape == RoofShape::Pyramidal {
                // Pyramidal requires unholed footprint and falls back to flat.
                assert_eq!(mesh.vertices[0].pos[2], 0.0, "{label}: should fall back to flat");
            }
        }
    }

    #[test]
    fn l_shape_polygons_are_wound_and_closed() {
        let poly = clean_polygon(&[l_shape_ring(100, 100)]).expect("l_shape");
        for shape in ALL_SHAPES {
            let spec = RoofSpec { shape, ..RoofSpec::default() };
            let mesh = build_building_mesh(&poly, &spec);
            let label = format!("l_shape/{shape:?}");
            assert!(!mesh.is_empty(), "{label}: empty mesh");
            verify_winding(&mesh, &label);
            verify_upper_closure(&mesh, &label);
        }
    }

    #[test]
    fn near_round_footprints_revolve_directly() {
        let raw = circle_ring(500.0, 500.0, 100.0, 16);
        let poly = clean_polygon(&[raw]).expect("circle");
        assert_eq!(poly.outer.pts.len(), 16);

        for shape in [RoofShape::Cone, RoofShape::Dome, RoofShape::Onion] {
            let spec = RoofSpec { shape, ..RoofSpec::default() };
            let mesh = build_building_mesh(&poly, &spec);
            let label = format!("circle/{shape:?}");
            assert!(!mesh.is_empty(), "{label}: empty mesh");
            verify_winding(&mesh, &label);
            verify_upper_closure(&mesh, &label);

            if shape == RoofShape::Cone {
                let roof_tris = mesh.triangles.iter().filter(|t| mesh.vertices[t[0] as usize].roof[1] >= 1.5).count();
                assert_eq!(roof_tris, 16, "direct cone revolution should have 16 roof triangles");
            }
            if shape == RoofShape::Onion {
                assert!(mesh.vertices.iter().any(|v| v.roof[1] == KIND_ROOF_UNDERSIDE));
            }
        }
    }

    #[test]
    fn orientation_and_direction_control_ridge_and_slope() {
        let poly = clean_polygon(&[rect_ring(100, 100, 400, 200)]).expect("300x100 rect");

        // Gabled Along (ridge along X, half_v = 50) vs Across (ridge along Y, half_v = 150).
        let along = build_building_mesh(
            &poly,
            &RoofSpec { shape: RoofShape::Gabled, orientation: RoofOrientation::Along, ..RoofSpec::default() },
        );
        let across = build_building_mesh(
            &poly,
            &RoofSpec { shape: RoofShape::Gabled, orientation: RoofOrientation::Across, ..RoofSpec::default() },
        );
        assert!((along.vertices[0].pos[2] - 50.0).abs() < 1e-3);
        assert!((across.vertices[0].pos[2] - 150.0).abs() < 1e-3);

        // Gabled with explicit east direction (90 deg) snaps downslope to X -> ridge along Y.
        let dir_east = build_building_mesh(
            &poly,
            &RoofSpec {
                shape: RoofShape::Gabled,
                orientation: RoofOrientation::Along,
                direction_deg: Some(90.0),
                ground_frame: None,
            },
        );
        assert!((dir_east.vertices[0].pos[2] - 150.0).abs() < 1e-3);

        // Skillion at arbitrary bearing 37 deg slopes directly down along compass_dir(37).
        let skillion = build_building_mesh(
            &poly,
            &RoofSpec {
                shape: RoofShape::Skillion,
                orientation: RoofOrientation::Along,
                direction_deg: Some(37.0),
                ground_frame: None,
            },
        );
        verify_winding(&skillion, "skillion/37");
        verify_upper_closure(&skillion, "skillion/37");
        let roof_v = skillion.vertices.iter().find(|v| v.roof[1] == KIND_ROOF).expect("skillion roof vertex");
        let grad = DVec2::new(f64::from(roof_v.roof[2]), f64::from(roof_v.roof[3])).normalize();
        let downslope = compass_dir(37.0, None);
        // Gradient points uphill (opposite downslope).
        assert!(grad.dot(downslope) < -0.9999, "grad={grad:?}, downslope={downslope:?}");

        // Saltbox at 0 deg (long slope facing north) vs 180 deg (long slope facing south):
        // the steeper slope magnitude is on the opposite side of the center.
        let sb_north = build_building_mesh(
            &poly,
            &RoofSpec {
                shape: RoofShape::Saltbox,
                orientation: RoofOrientation::Along,
                direction_deg: Some(0.0),
                ground_frame: None,
            },
        );
        let sb_south = build_building_mesh(
            &poly,
            &RoofSpec {
                shape: RoofShape::Saltbox,
                orientation: RoofOrientation::Along,
                direction_deg: Some(180.0),
                ground_frame: None,
            },
        );
        verify_winding(&sb_north, "saltbox/0");
        verify_upper_closure(&sb_north, "saltbox/0");
        verify_winding(&sb_south, "saltbox/180");
        verify_upper_closure(&sb_south, "saltbox/180");

        let ridge_y = |mesh: &BuildingMesh| -> f32 {
            mesh.vertices
                .iter()
                .filter(|v| v.roof[1] == KIND_ROOF && v.roof[0] > 0.99)
                .map(|v| v.pos[1])
                .next()
                .expect("ridge vertex")
        };
        // Center y is 150. Facing north (-y) puts ridge south (> 150); facing south (+y) puts ridge north (< 150).
        assert!(ridge_y(&sb_north) > 155.0, "north-facing saltbox ridge should be south of center");
        assert!(ridge_y(&sb_south) < 145.0, "south-facing saltbox ridge should be north of center");
    }

    #[test]
    fn straddling_buildings_keep_3d_roofs_without_boundary_walls() {
        // Unclipped building straddling x = 0 (left wall at x = -64 in East tile, right wall at x = 8392 in West tile).
        let east_ring = rect_ring(-64, 100, 200, 300);
        let west_ring = rect_ring(TILE_EXTENT as i16 - 64, 100, TILE_EXTENT as i16 + 200, 300);
        assert!(!is_entirely_outside(&east_ring));
        assert!(!is_entirely_outside(&west_ring));
        assert!(is_entirely_outside(&rect_ring(-200, 100, -64, 300)));

        let east = clean_polygon(&[east_ring]).expect("east");
        let west = clean_polygon(&[west_ring]).expect("west");
        assert!(east.outer.edge_cut.iter().any(|&c| c));
        assert!(west.outer.edge_cut.iter().any(|&c| c));

        let spec = RoofSpec { shape: RoofShape::Gabled, ..RoofSpec::default() };
        let mesh_e = build_building_mesh(&east, &spec);
        let mesh_w = build_building_mesh(&west, &spec);
        verify_winding(&mesh_e, "straddle_east");
        verify_winding(&mesh_w, "straddle_west");
        // Both halves build full 3D roofs (non-zero run, ridge reaches n = 1.0).
        assert!(mesh_e.vertices.iter().any(|v| v.pos[2] > 0.0));
        assert!(mesh_e.vertices.iter().any(|v| v.roof[1] == KIND_ROOF && v.roof[0] > 0.99));
        assert!(mesh_w.vertices.iter().any(|v| v.roof[1] == KIND_ROOF && v.roof[0] > 0.99));
        // Neither half emits a wall on its out-of-tile boundary edge.
        assert!(!mesh_e.vertices.iter().any(|v| v.roof[1] < 1.5 && v.roof[2] < -0.5));
        assert!(!mesh_w.vertices.iter().any(|v| v.roof[1] < 1.5 && v.roof[2] > 0.5));
    }

    #[test]
    fn pyramidal_finds_visibility_kernel_on_asymmetric_star_shaped_l() {
        // Broad horizontal arm pulls inscribed-circle search outside the kernel,
        // while the visibility kernel contains (30, 100).
        let l_ring = vec![[0, 0], [600, 0], [600, 200], [60, 200], [60, 500], [0, 500]];
        let poly = clean_polygon(&[l_ring]).expect("star-shaped L");
        let mesh = build_building_mesh(&poly, &RoofSpec { shape: RoofShape::Pyramidal, ..RoofSpec::default() });
        verify_winding(&mesh, "pyramidal_star_l");
        verify_upper_closure(&mesh, "pyramidal_star_l");
        // Must produce a true pyramid (non-zero run, eave vertices at n = 0 and apex at n = 1), not a flat fallback.
        assert!(mesh.vertices.iter().any(|v| v.pos[2] > 0.0));
        assert!(mesh.vertices.iter().any(|v| v.roof[1] == KIND_ROOF && v.roof[0] == 0.0));
        assert!(mesh.vertices.iter().any(|v| v.roof[1] == KIND_ROOF && v.roof[0] == 1.0));

        // Narrow positive-width kernel: inward-facing edges on x - y = 301 and x - y = 300
        // leave a strip with clearance <= 1 / (2 * sqrt(2)) ~= 0.354 tile units (< 0.5).
        let narrow_ring = vec![[301, 0], [401, 100], [600, 100], [600, 300], [500, 200], [300, 200]];
        let narrow_poly = clean_polygon(&[narrow_ring]).expect("narrow-kernel star");
        let narrow_mesh =
            build_building_mesh(&narrow_poly, &RoofSpec { shape: RoofShape::Pyramidal, ..RoofSpec::default() });
        verify_winding(&narrow_mesh, "pyramidal_narrow_kernel");
        verify_upper_closure(&narrow_mesh, "pyramidal_narrow_kernel");
        assert!(narrow_mesh.vertices.iter().any(|v| v.pos[2] > 0.0));
        assert!(narrow_mesh.vertices.iter().any(|v| v.roof[1] == KIND_ROOF && v.roof[0] == 0.0));
        assert!(narrow_mesh.vertices.iter().any(|v| v.roof[1] == KIND_ROOF && v.roof[0] == 1.0));
    }

    #[test]
    fn onion_stays_within_footprint_and_emits_underside() {
        let poly = clean_polygon(&[circle_ring(200.0, 200.0, 80.0, 16)]).expect("16-gon");
        let mesh = build_building_mesh(&poly, &RoofSpec { shape: RoofShape::Onion, ..RoofSpec::default() });
        verify_winding(&mesh, "onion_bounds");
        verify_upper_closure(&mesh, "onion_bounds");
        assert!(mesh.vertices.iter().any(|v| v.roof[1] == KIND_ROOF_UNDERSIDE));
        // Every roof vertex remains within the base footprint radius (zero overhang when collapsed to height 0).
        let center = DVec2::new(200.0, 200.0);
        let max_base_r = poly.outer.pts.iter().map(|&p| (p + poly.anchor).distance(center)).fold(0.0_f64, f64::max);
        for v in &mesh.vertices {
            let r = DVec2::new(f64::from(v.pos[0]), f64::from(v.pos[1])).distance(center);
            assert!(r <= max_base_r + 1e-3, "onion vertex r={r} exceeded base radius {max_base_r}");
        }
    }

    #[test]
    fn ring_classification_centroid_and_cleaning() {
        let poly1_outer = rect_ring(0, 0, 100, 100);
        let mut poly1_hole = rect_ring(20, 20, 80, 80);
        poly1_hole.reverse();
        let poly2_outer = rect_ring(200, 0, 300, 100);

        let classified = classify_rings(&[poly1_outer.clone(), poly1_hole, poly2_outer]);
        assert_eq!(classified.len(), 2);
        assert_eq!(classified[0].len(), 2);
        assert_eq!(classified[1].len(), 1);

        assert_eq!(polygon_centroid(&[poly1_outer]), [50, 50]);
        assert_eq!(polygon_centroid(&[]), [0, 0]);

        // Collinear vertex, duplicate vertex, closing point, and zero-width needle spike.
        let noisy =
            vec![[0, 0], [50, 0], [100, 0], [100, 0], [100, 100], [50, 100], [50, 50], [50, 100], [0, 100], [0, 0]];
        let cleaned = clean_polygon(&[noisy]).expect("cleaned noisy rect");
        assert_eq!(cleaned.outer.pts.len(), 4);
    }

    #[test]
    fn hostile_and_degenerate_footprints_never_panic() {
        assert!(clean_polygon(&[]).is_none());
        assert!(clean_polygon(&[vec![]]).is_none());
        assert!(clean_polygon(&[vec![[0, 0], [10, 0]]]).is_none());
        assert!(clean_polygon(&[vec![[0, 0], [50, 0], [100, 0]]]).is_none());
        assert!(clean_polygon(&[vec![[0, 0], [100, 100], [100, 0], [0, 100]]]).is_none());

        let tricky_cases: &[(&str, Vec<Vec<[i16; 2]>>)] = &[
            ("tiny_1x1", vec![rect_ring(10, 10, 11, 11)]),
            ("sliver_500x1", vec![rect_ring(100, 100, 600, 101)]),
            ("extreme_i16", vec![rect_ring(-30000, -30000, -29000, -29000)]),
            ("figure8_asymmetric", vec![vec![[0, 0], [200, 0], [200, 200], [0, 0], [10, 50], [50, 10]]]),
        ];

        for (name, raw) in tricky_cases {
            let Some(poly) = clean_polygon(raw) else {
                continue;
            };
            for shape in ALL_SHAPES {
                for direction_deg in [None, Some(f64::NAN), Some(f64::INFINITY), Some(45.0)] {
                    let spec =
                        RoofSpec { shape, orientation: RoofOrientation::Along, direction_deg, ground_frame: None };
                    let mesh = build_building_mesh(&poly, &spec);
                    verify_winding(&mesh, &format!("{name}/{shape:?}/{direction_deg:?}"));
                }
            }
        }
    }
}
