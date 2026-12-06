//! Building vertex layout, triangle/wall mesh accumulator, segment chunking,
//! and closure/winding verification.
//!
//! # Winding invariant
//!
//! Tile space (`+x` east, `+y` south, `+z` up) is left-handed. With back-face
//! culling enabled (`CullFaceSide::Back`, `CullFaceWinding::Ccw`), a triangle
//! `(a, b, c)` is front-facing from outside the building when
//! `dot(cross(b - a, c - a), outward_normal) < 0`.
//!
//! Specifically:
//! - Upward-facing roof triangles (`kind == 2`, `outward_normal.z > 0`) have
//!   **negative** 2D shoelace area `(b - a).cross(c - a) < 0` in `(x, y)`.
//! - Downward-facing roof undersides (`kind == 3`, `outward_normal.z < 0`) have
//!   **positive** 2D shoelace area in `(x, y)`.
//! - Wall quads along normalized ring edge `a -> b` (outward normal `(dy, -dx)`)
//!   are wound so `dot(cross(v1 - v0, v2 - v0), (nx, ny, 0)) < 0`.

use bytemuck::{Pod, Zeroable};
use glam::DVec2;
use mln_plugin::DrawRange;

use crate::geometry::cross2;

/// Maximum vertices referenced by a single `u16`-indexed draw range.
const MAX_SEGMENT_VERTICES: usize = u16::MAX as usize;

/// Vertex kind tags encoded in `BuildingVertex::roof[1]`.
pub(crate) const KIND_WALL_BOTTOM: f32 = 0.0;
pub(crate) const KIND_WALL_TOP: f32 = 1.0;
pub(crate) const KIND_ROOF: f32 = 2.0;
pub(crate) const KIND_ROOF_UNDERSIDE: f32 = 3.0;

/// One vertex of a 3D building mesh (28 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct BuildingVertex {
    /// `[x, y, run]` in tile units (`run = 0` for flat roofs).
    pub(crate) pos: [f32; 3],
    /// `[n, kind, gx, gy]`:
    /// - `n`: relative roof elevation in `[0, 1]` (`1` for flat roofs, `0` for roofless lids)
    /// - `kind`: `0` wall bottom, `1` wall top / step wall, `2` roof, `3` roof underside
    /// - `gx, gy`: outward horizontal unit normal for walls, or `dn/d(x,y)` gradient for roofs
    pub(crate) roof: [f32; 4],
}

impl BuildingVertex {
    #[inline]
    #[must_use]
    pub(crate) fn new(x: f64, y: f64, run: f64, n: f64, kind: f32, gx: f64, gy: f64) -> Self {
        Self { pos: [x as f32, y as f32, run as f32], roof: [n as f32, kind, gx as f32, gy as f32] }
    }
}

/// Per-building mesh staging buffer in footprint-local coordinates.
///
/// Built per building so that a failing roof strategy can be discarded cleanly
/// before committing into the tile's [`TileMesh`].
#[derive(Clone, Debug, Default)]
pub(crate) struct BuildingMesh {
    pub(crate) vertices: Vec<BuildingVertex>,
    pub(crate) triangles: Vec<[u32; 3]>,
}

impl BuildingMesh {
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    pub(crate) fn push_vertex(&mut self, v: BuildingVertex) -> u32 {
        let idx = self.vertices.len() as u32;
        self.vertices.push(v);
        idx
    }

    /// Emits a single upward-facing (`underside = false`) or downward-facing
    /// (`underside = true`) roof triangle, automatically normalizing winding so
    /// it is front-facing under `CullFaceMode::back_ccw()`.
    ///
    /// Drops degenerate (zero-area) triangles.
    #[expect(clippy::too_many_arguments, reason = "explicit 3-vertex positions, elevations, and gradients")]
    pub(crate) fn add_roof_triangle(
        &mut self,
        p0: DVec2,
        n0: f64,
        g0: DVec2,
        p1: DVec2,
        n1: f64,
        g1: DVec2,
        p2: DVec2,
        n2: f64,
        g2: DVec2,
        run: f64,
        underside: bool,
    ) {
        let area2 = cross2(p1 - p0, p2 - p0);
        if area2.abs() < 1e-9 {
            return;
        }
        let kind = if underside { KIND_ROOF_UNDERSIDE } else { KIND_ROOF };
        let v0 = self.push_vertex(BuildingVertex::new(p0.x, p0.y, run, n0, kind, g0.x, g0.y));
        let v1 = self.push_vertex(BuildingVertex::new(p1.x, p1.y, run, n1, kind, g1.x, g1.y));
        let v2 = self.push_vertex(BuildingVertex::new(p2.x, p2.y, run, n2, kind, g2.x, g2.y));

        // Roof top needs area2 < 0 in y-down; roof underside needs area2 > 0.
        let need_swap = if underside { area2 < 0.0 } else { area2 > 0.0 };
        if need_swap {
            self.triangles.push([v0, v2, v1]);
        } else {
            self.triangles.push([v0, v1, v2]);
        }
    }

    /// Emits a quad `[a0, b0, b1, a1]` sharing its 4 corner vertices across both
    /// upward-facing roof triangles, normalizing each triangle's winding.
    #[expect(clippy::too_many_arguments, reason = "explicit 4-corner quad positions, elevations, and gradients")]
    pub(crate) fn add_roof_quad(
        &mut self,
        a0: DVec2,
        b0: DVec2,
        b1: DVec2,
        a1: DVec2,
        n0: f64,
        n1: f64,
        g0: DVec2,
        g1: DVec2,
        run: f64,
    ) {
        let area_a = cross2(b0 - a0, b1 - a0);
        let area_b = cross2(b1 - a0, a1 - a0);
        let emit_a = area_a.abs() >= 1e-9;
        let emit_b = area_b.abs() >= 1e-9;
        if !emit_a && !emit_b {
            return;
        }
        let va0 = self.push_vertex(BuildingVertex::new(a0.x, a0.y, run, n0, KIND_ROOF, g0.x, g0.y));
        let vb0 = self.push_vertex(BuildingVertex::new(b0.x, b0.y, run, n0, KIND_ROOF, g0.x, g0.y));
        let vb1 = self.push_vertex(BuildingVertex::new(b1.x, b1.y, run, n1, KIND_ROOF, g1.x, g1.y));
        let va1 = self.push_vertex(BuildingVertex::new(a1.x, a1.y, run, n1, KIND_ROOF, g1.x, g1.y));
        if emit_a {
            if area_a > 0.0 {
                self.triangles.push([va0, vb1, vb0]);
            } else {
                self.triangles.push([va0, vb0, vb1]);
            }
        }
        if emit_b {
            if area_b > 0.0 {
                self.triangles.push([va0, va1, vb1]);
            } else {
                self.triangles.push([va0, vb1, va1]);
            }
        }
    }

    /// Emits flat horizontal roof triangles (`gx = gy = 0`) at constant elevation
    /// `n`, pushing `pts` once and indexing them from `tris`.
    pub(crate) fn add_flat_roof_tris(&mut self, pts: &[DVec2], tris: &[[usize; 3]], n: f64, run: f64) {
        if tris.is_empty() || pts.is_empty() {
            return;
        }
        let base_idx = self.vertices.len() as u32;
        self.vertices.reserve(pts.len());
        for &p in pts {
            self.vertices.push(BuildingVertex::new(p.x, p.y, run, n, KIND_ROOF, 0.0, 0.0));
        }
        self.triangles.reserve(tris.len());
        for &[i0, i1, i2] in tris {
            if let (Some(&p0), Some(&p1), Some(&p2)) = (pts.get(i0), pts.get(i1), pts.get(i2)) {
                let area2 = cross2(p1 - p0, p2 - p0);
                if area2.abs() < 1e-9 {
                    continue;
                }
                let (v0, v1, v2) = (base_idx + i0 as u32, base_idx + i1 as u32, base_idx + i2 as u32);
                if area2 > 0.0 {
                    self.triangles.push([v0, v2, v1]);
                } else {
                    self.triangles.push([v0, v1, v2]);
                }
            }
        }
    }

    /// Emits a planar roof triangle, deriving its constant gradient `(dn/dx, dn/dy)`
    /// directly from `(p0, n0)`, `(p1, n1)`, `(p2, n2)`.
    #[expect(clippy::too_many_arguments, reason = "explicit 3-vertex positions and elevations")]
    pub(crate) fn add_planar_roof_triangle(
        &mut self,
        p0: DVec2,
        n0: f64,
        p1: DVec2,
        n1: f64,
        p2: DVec2,
        n2: f64,
        run: f64,
        underside: bool,
    ) {
        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let det = cross2(e1, e2);
        if det.abs() < 1e-9 {
            return;
        }
        let dn1 = n1 - n0;
        let dn2 = n2 - n0;
        let gx = (dn1 * e2.y - dn2 * e1.y) / det;
        let gy = (e1.x * dn2 - e2.x * dn1) / det;
        let g = DVec2::new(gx, gy);
        self.add_roof_triangle(p0, n0, g, p1, n1, g, p2, n2, g, run, underside);
    }

    /// Emits a vertical exterior or courtyard wall quad along edge `a -> b` of a
    /// normalized ring, from wall bottom (`kind = 0`) to wall top (`kind = 1`)
    /// at relative roof elevations `na` (at `a`) and `nb` (at `b`).
    pub(crate) fn add_wall_segment(&mut self, a: DVec2, b: DVec2, na: f64, nb: f64, run: f64) {
        let edge = b - a;
        let len = edge.length();
        if len < 1e-9 {
            return;
        }
        // Outward unit normal in y-down tile coordinates for normalized rings.
        let nx = edge.y / len;
        let ny = -edge.x / len;

        let ba = self.push_vertex(BuildingVertex::new(a.x, a.y, run, 0.0, KIND_WALL_BOTTOM, nx, ny));
        let bb = self.push_vertex(BuildingVertex::new(b.x, b.y, run, 0.0, KIND_WALL_BOTTOM, nx, ny));
        let tb = self.push_vertex(BuildingVertex::new(b.x, b.y, run, nb, KIND_WALL_TOP, nx, ny));
        let ta = self.push_vertex(BuildingVertex::new(a.x, a.y, run, na, KIND_WALL_TOP, nx, ny));

        // Verify winding:
        // Triangle (bb, ba, ta):
        //   v1 - v0 = (a - b, 0) = (-edge.x, -edge.y, 0)
        //   v2 - v0 = (a - b, +h) = (-edge.x, -edge.y, h)
        //   cross = (-edge.y * h, +edge.x * h, 0) = (-nx * len * h, -ny * len * h, 0)
        //   dot(cross, (nx, ny, 0)) = -len * h < 0  (front-facing CCW!)
        self.triangles.push([bb, ba, ta]);
        self.triangles.push([bb, ta, tb]);
    }

    /// Emits a wall strip along a normalized ring edge `a -> b`, evaluated at
    /// `height_fn(p)` and split at sorted interior parameter breakpoints `ts`
    /// in `(0, 1)`.
    pub(crate) fn add_split_wall(
        &mut self,
        a: DVec2,
        b: DVec2,
        ts: &[f64],
        run: f64,
        mut height_fn: impl FnMut(DVec2) -> f64,
    ) {
        let mut prev_t = 0.0;
        let mut prev_p = a;
        let mut prev_n = height_fn(a);

        for &t in ts {
            if t <= prev_t + 1e-7 || t >= 1.0 - 1e-7 {
                continue;
            }
            let p = a.lerp(b, t);
            let n = height_fn(p);
            self.add_wall_segment(prev_p, p, prev_n, n, run);
            prev_t = t;
            prev_p = p;
            prev_n = n;
        }
        let end_n = height_fn(b);
        self.add_wall_segment(prev_p, b, prev_n, end_n, run);
    }

    /// Checks whether every emitted triangle has valid indices, finite values,
    /// and consistent outward-facing winding (for a representative non-zero
    /// building height and roof height).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn verify_winding(&self) -> bool {
        let wall_top = 10.0_f64;
        let roof_h = 5.0_f64;
        let base = 0.0_f64;

        let pos3 = |v: &BuildingVertex| -> glam::DVec3 {
            let z = if v.roof[1] < 0.5 { base } else { wall_top + f64::from(v.roof[0]) * roof_h };
            glam::DVec3::new(f64::from(v.pos[0]), f64::from(v.pos[1]), z)
        };

        let normal3 = |v: &BuildingVertex| -> glam::DVec3 {
            let kind = v.roof[1];
            let gx = f64::from(v.roof[2]);
            let gy = f64::from(v.roof[3]);
            if kind < 1.5 {
                glam::DVec3::new(gx, gy, 0.0)
            } else {
                let sign = if kind > 2.5 { -1.0 } else { 1.0 };
                glam::DVec3::new(-roof_h * gx * sign, -roof_h * gy * sign, sign)
            }
        };

        for &[i0, i1, i2] in &self.triangles {
            let (Some(v0), Some(v1), Some(v2)) =
                (self.vertices.get(i0 as usize), self.vertices.get(i1 as usize), self.vertices.get(i2 as usize))
            else {
                return false;
            };
            for v in [v0, v1, v2] {
                if !v.pos.iter().all(|c| c.is_finite()) || !v.roof.iter().all(|c| c.is_finite()) {
                    return false;
                }
            }
            let p0 = pos3(v0);
            let p1 = pos3(v1);
            let p2 = pos3(v2);
            let cross = (p1 - p0).cross(p2 - p0);
            if cross.length_squared() < 1e-12 {
                continue;
            }
            let n = normal3(v0) + normal3(v1) + normal3(v2);
            if cross.dot(n) >= 0.0 {
                return false;
            }
        }
        true
    }
}

/// Whole-tile vertex, index, and draw-range accumulator.
///
/// Automatically splits draw ranges so every `u16` index stays within
/// `0..=65535` relative to its range's `base_vertex`.
#[derive(Default)]
pub(crate) struct TileMesh {
    pub(crate) vertices: Vec<BuildingVertex>,
    pub(crate) indexes: Vec<u16>,
    pub(crate) ranges: Vec<DrawRange>,
    /// Start vertex index of the current draw range.
    seg_base: usize,
    /// First index in `indexes` of the current draw range.
    seg_first_index: usize,
}

impl TileMesh {
    /// Commits a footprint-local [`BuildingMesh`] shifted by `anchor` into the
    /// tile's buffers, returning the number of vertices appended.
    pub(crate) fn append(&mut self, mesh: &BuildingMesh, anchor: DVec2) -> usize {
        if mesh.triangles.is_empty() || mesh.vertices.is_empty() {
            return 0;
        }
        let start_verts = self.vertices.len();

        // If the building fits inside one segment (typical), copy directly.
        if mesh.vertices.len() <= MAX_SEGMENT_VERTICES {
            if self.vertices.len() - self.seg_base + mesh.vertices.len() > MAX_SEGMENT_VERTICES {
                self.flush_range();
            }
            let local_base = (self.vertices.len() - self.seg_base) as u16;
            let ax = anchor.x as f32;
            let ay = anchor.y as f32;
            self.vertices.extend(
                mesh.vertices
                    .iter()
                    .map(|v| BuildingVertex { pos: [v.pos[0] + ax, v.pos[1] + ay, v.pos[2]], roof: v.roof }),
            );
            for &[a, b, c] in &mesh.triangles {
                self.indexes.push(local_base + a as u16);
                self.indexes.push(local_base + b as u16);
                self.indexes.push(local_base + c as u16);
            }
        } else {
            // Very large building exceeding 65535 vertices: emit triangle-by-triangle
            // into chunked segments (duplicating only the vertices of each chunk).
            let ax = anchor.x as f32;
            let ay = anchor.y as f32;
            for &[a, b, c] in &mesh.triangles {
                if self.vertices.len() - self.seg_base + 3 > MAX_SEGMENT_VERTICES {
                    self.flush_range();
                }
                let local_base = (self.vertices.len() - self.seg_base) as u16;
                for idx in [a, b, c] {
                    if let Some(v) = mesh.vertices.get(idx as usize) {
                        self.vertices
                            .push(BuildingVertex { pos: [v.pos[0] + ax, v.pos[1] + ay, v.pos[2]], roof: v.roof });
                    }
                }
                self.indexes.push(local_base);
                self.indexes.push(local_base + 1);
                self.indexes.push(local_base + 2);
            }
        }

        self.vertices.len() - start_verts
    }

    /// Finalizes the trailing draw range.
    pub(crate) fn finish(&mut self) {
        self.flush_range();
    }

    fn flush_range(&mut self) {
        let count = self.indexes.len() - self.seg_first_index;
        if count > 0 {
            self.ranges.push(DrawRange {
                first_index: self.seg_first_index as u32,
                index_count: count as u32,
                base_vertex: self.seg_base as i32,
                first_instance: 0,
                instance_count: 1,
            });
        }
        self.seg_base = self.vertices.len();
        self.seg_first_index = self.indexes.len();
    }
}
