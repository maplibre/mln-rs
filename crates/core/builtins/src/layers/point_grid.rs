//! Shared instanced point-quad / 3 by 3 globe-grid template and helpers.
//!
//! Circles instance [`PointGridTemplate`] for every point (selecting its
//! 6-index unit quad on flat projections and small globe circles, or its
//! 54-index 3 by 3 grid when a map-aligned circle curves over the globe).
//! Heatmap point buckets still store four vertices per point (`add_point_quads`)
//! and use [`PointDraw`] to lazily instance the 3 by 3 grid at `4 * stride`
//! when a globe kernel sags under the sphere.

use mln_engine::draw::ground::{FrameGround, GroundHeights, height_binding};
use mln_engine::draw::{DrawRange, IndexBuffer, Mesh, Resources, VertexBinding, VertexBuffer};
use mln_engine::tile::UnwrappedTileID;
use mln_gfx::gfx_types::AttributeDataType::Float2;
use mln_gfx::shaders::program::Attribute;

/// The per-vertex template coordinate in `[-1, 1]` read by instanced point
/// programs (`CIRCLE` and `HEATMAP_GRID`).
pub(crate) const EXTRUDE: Attribute = Attribute::new("extrude", Float2);

/// Cells along each axis of the curved point grid.
const GRID_CELLS: u16 = 3;
/// Vertices along each axis of the grid.
const GRID_SIDE: usize = GRID_CELLS as usize + 1;
/// Vertices in the template (`4 * 4`, whose four corners form the unit quad).
pub(crate) const GRID_VERTICES: usize = GRID_SIDE * GRID_SIDE;
/// Triangle indices in the unit quad (`2 * 3`), stored at the start of the
/// template index buffer.
const QUAD_INDEXES: u32 = 6;
/// Offset of the 3 by 3 grid indices in the template index buffer.
const GRID_FIRST_INDEX: u32 = QUAD_INDEXES;
/// Triangle indices in the 3 by 3 grid (`3 * 3 * 2 * 3`).
const GRID_INDEXES: u32 = GRID_CELLS as u32 * GRID_CELLS as u32 * 6;

/// Chord sag threshold, in screen pixels, above which a map-aligned point
/// switches from a single quad to the 3 by 3 grid on the globe.
///
/// A single quad whose corners sit on the sphere at angular radius `a` sinks at
/// its center by `R * (1 - cos(a * sqrt(2))) ≈ r² / R = r² * globe_extrude_scale`.
/// Half a pixel keeps curvature error sub-pixel while keeping small points and
/// zoomed-in tiles on single quads.
pub(crate) const MAX_QUAD_SAG_PX: f32 = 0.5;

/// Whether a map-aligned point of maximum screen radius `max_radius_px` sags
/// more than `max_sag_px` on a single quad at `globe_extrude_scale` (radians
/// per screen pixel) and `projection_transition`.
#[must_use]
pub(crate) fn needs_globe_grid(
    projection_transition: f32,
    globe_extrude_scale: f32,
    max_radius_px: f32,
    max_sag_px: f32,
) -> bool {
    projection_transition > 0.0
        && globe_extrude_scale > 0.0
        && max_radius_px > 0.0
        && max_radius_px * max_radius_px * globe_extrude_scale > max_sag_px
}

/// A vertex of the shared point-quad / 3 by 3 grid template.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct PointGridVertex {
    extrude: [f32; 2],
}

mln_engine::vertex_attributes!(PointGridVertex { extrude => "extrude": Float2 });

/// Shared 16-vertex template holding both a 6-index unit quad (over the four
/// corners) and a 54-index 3 by 3 grid, instanced once per point.
pub(crate) struct PointGridTemplate {
    vertices: VertexBuffer,
    indexes: IndexBuffer,
}

impl PointGridTemplate {
    /// Builds the template buffers through `res`.
    pub(crate) fn new(res: &mut Resources<'_>) -> Self {
        let vertices = grid_vertices();
        let indexes = grid_indexes();
        PointGridTemplate { vertices: res.vertices(&vertices), indexes: res.indexes(&indexes) }
    }

    /// The per-vertex binding of the template's `extrude` coordinates.
    #[must_use]
    pub(crate) fn vertex_binding(&self) -> VertexBinding {
        VertexBinding::of::<PointGridVertex>(&self.vertices)
    }

    /// The template's triangle index buffer (unit quad followed by 3 by 3 grid).
    #[must_use]
    pub(crate) fn indexes(&self) -> IndexBuffer {
        self.indexes.clone()
    }

    /// The instanced unit-quad draw range for `point_count` points starting at
    /// `first_instance`.
    #[must_use]
    pub(crate) const fn quad_range(first_instance: u32, point_count: u32) -> DrawRange {
        DrawRange {
            first_index: 0,
            index_count: QUAD_INDEXES,
            base_vertex: 0,
            first_instance,
            instance_count: point_count,
        }
    }

    /// The instanced 3 by 3 grid draw range for `point_count` points starting
    /// at `first_instance`.
    #[must_use]
    pub(crate) const fn grid_range(first_instance: u32, point_count: u32) -> DrawRange {
        DrawRange {
            first_index: GRID_FIRST_INDEX,
            index_count: GRID_INDEXES,
            base_vertex: 0,
            first_instance,
            instance_count: point_count,
        }
    }

    /// The instanced 3 by 3 grid draw range for `point_count` points from
    /// instance 0.
    #[must_use]
    pub(crate) fn range(point_count: usize) -> DrawRange {
        Self::grid_range(0, point_count as u32)
    }
}

fn grid_vertices() -> Vec<PointGridVertex> {
    let coords = [-1.0_f32, -1.0 / 3.0, 1.0 / 3.0, 1.0];
    let mut vertices = Vec::with_capacity(GRID_VERTICES);
    for &y in &coords {
        for &x in &coords {
            vertices.push(PointGridVertex { extrude: [x, y] });
        }
    }
    vertices
}

fn grid_indexes() -> Vec<u16> {
    let side = GRID_CELLS + 1;
    let mut indexes = Vec::with_capacity((QUAD_INDEXES + GRID_INDEXES) as usize);
    // Unit quad over the four outer corners of the 4 by 4 vertex grid.
    let top_right = GRID_CELLS;
    let bottom_left = GRID_CELLS * side;
    let bottom_right = bottom_left + GRID_CELLS;
    indexes.extend_from_slice(&[0, top_right, bottom_right, 0, bottom_left, bottom_right]);
    for y in 0..GRID_CELLS {
        for x in 0..GRID_CELLS {
            let lower = y * side + x;
            let upper = (y + 1) * side + x;
            indexes.extend_from_slice(&[lower, lower + 1, upper + 1, lower, upper, upper + 1]);
        }
    }
    indexes
}

/// Steps `binding` by four vertices per instance, reading vertex 0 of each
/// point's quad (`add_point_quads`) once per point.
#[must_use]
pub(crate) fn per_quad(binding: VertexBinding) -> VertexBinding {
    // WebGL limits `vertexAttribPointer` strides to 255 bytes.
    debug_assert!(binding.stride as usize * 4 <= 255);
    VertexBinding { stride: binding.stride * 4, ..binding }
}

/// A tile's point draw: its default single-quad mesh, an optional lazily
/// created instanced 3 by 3 grid mesh sharing the same buffers, and the
/// terrain heights shared by both.
pub(crate) struct PointDraw {
    quad: Mesh,
    grid: Option<Mesh>,
    heights: GroundHeights,
    heights_buffer: Option<VertexBuffer>,
}

impl PointDraw {
    /// A tile draw backed by `quad`, with no grid mesh or terrain heights yet.
    #[must_use]
    pub(crate) fn new(quad: Mesh) -> Self {
        PointDraw { quad, grid: None, heights: GroundHeights::default(), heights_buffer: None }
    }

    /// Updates paint attributes on the quad mesh and, if built, on the
    /// instanced grid mesh.
    pub(crate) fn set_paint(&self, res: &mut Resources<'_>, paint: &VertexBinding) {
        self.quad.set_paint(res, paint);
        if let Some(grid) = &self.grid {
            grid.set_paint(res, &per_quad(paint.clone()));
        }
    }

    /// Over `ground`, samples the ground height under each point's center in
    /// `tile` (`centers` has one entry per point) and binds it to the quad mesh
    /// and, if built, the grid mesh.
    pub(crate) fn stand(
        &mut self,
        res: &mut Resources<'_>,
        ground: Option<&FrameGround>,
        tile: UnwrappedTileID,
        name: &'static str,
        centers: &[[i16; 2]],
    ) {
        let Some(ground) = ground.filter(|ground| !self.heights.is_valid_for(ground, tile)) else {
            return;
        };
        let bounds = point_bounds(centers.iter().copied());
        let tile_ground = ground.tile(tile);
        let mut heights = Vec::with_capacity(centers.len() * 4);
        for &[x, y] in centers {
            let height = tile_ground.height(glam::Vec2::new(f32::from(x), f32::from(y)));
            heights.extend([height; 4]);
        }
        if let Some(buffer) = self.heights.write_for(res, ground, tile, bounds, &heights) {
            let binding = height_binding(&buffer, name);
            self.quad.set_paint(res, &binding);
            if let Some(grid) = &self.grid {
                grid.set_paint(res, &per_quad(binding));
            }
            self.heights_buffer = Some(buffer);
        }
    }

    /// Returns the quad mesh when `use_grid` is false, or the instanced 3 by 3
    /// grid mesh when `use_grid` is true (building it once via `build_grid`,
    /// which receives the cached terrain-height buffer if any).
    pub(crate) fn mesh(
        &mut self,
        use_grid: bool,
        build_grid: impl FnOnce(Option<&VertexBuffer>) -> Option<Mesh>,
    ) -> &Mesh {
        if !use_grid {
            return &self.quad;
        }
        if self.grid.is_none() {
            self.grid = build_grid(self.heights_buffer.as_ref());
        }
        self.grid.as_ref().unwrap_or(&self.quad)
    }
}

fn point_bounds(mut points: impl Iterator<Item = [i16; 2]>) -> ([i16; 2], [i16; 2]) {
    let Some(first) = points.next() else {
        return ([0, 0], [0, 0]);
    };
    let (mut min, mut max) = (first, first);
    for [x, y] in points {
        min[0] = min[0].min(x);
        min[1] = min[1].min(y);
        max[0] = max[0].max(x);
        max[1] = max[1].max(y);
    }
    (min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_template_covers_unit_square_with_valid_indices() {
        let vertices = grid_vertices();
        let indexes = grid_indexes();
        assert_eq!(vertices.len(), GRID_VERTICES);
        assert_eq!(indexes.len(), (QUAD_INDEXES + GRID_INDEXES) as usize);
        assert_eq!(vertices[0].extrude, [-1.0, -1.0]);
        assert_eq!(vertices[GRID_VERTICES - 1].extrude, [1.0, 1.0]);
        let quad_corners: Vec<[f32; 2]> =
            indexes[..QUAD_INDEXES as usize].iter().map(|&i| vertices[usize::from(i)].extrude).collect();
        assert_eq!(quad_corners, [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]]);
        assert!(indexes.iter().all(|&i| usize::from(i) < vertices.len()));
    }

    #[test]
    fn needs_globe_grid_matches_sag_threshold() {
        // Globe radius at zoom z is about 81.5 * 2^z pixels (globe_extrude_scale ≈ 1 / R).
        let z1 = 1.0 / 163.0;
        let z2 = 1.0 / 326.0;
        let z3 = 1.0 / 652.0;
        let z5 = 1.0 / 2608.0;
        assert!(!needs_globe_grid(0.0, z1, 40.0, MAX_QUAD_SAG_PX));
        assert!(!needs_globe_grid(1.0, z1, 0.0, MAX_QUAD_SAG_PX));
        assert!(!needs_globe_grid(1.0, z2, 5.0, MAX_QUAD_SAG_PX));
        assert!(!needs_globe_grid(1.0, z5, 25.0, MAX_QUAD_SAG_PX));
        assert!(needs_globe_grid(1.0, z1, 24.0, MAX_QUAD_SAG_PX));
        assert!(needs_globe_grid(1.0, z3, 40.0, MAX_QUAD_SAG_PX));
        // A heatmap draws at half resolution.
        assert!(!needs_globe_grid(1.0, z2, 12.0 * 1.28, 2.0 * MAX_QUAD_SAG_PX));
        assert!(needs_globe_grid(1.0, z1, 60.0 * 1.28, 2.0 * MAX_QUAD_SAG_PX));
    }
}
