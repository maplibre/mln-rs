// Globe rendering in a build without the `globe` feature.

/// The Y coordinate of a vertex at the north pole.
pub const NORTH_POLE_Y: i16 = -32768;
/// The Y coordinate of a vertex at the south pole.
pub const SOUTH_POLE_Y: i16 = 32767;

pub(crate) mod tile_mesh {
    use mln_style::subdivision_granularity::SubdivisionGranularityExpression;
    use mln_style::tile_id::CanonicalTileID;

    /// A grid over a tile on the globe. Without the `globe` feature it is empty.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct TileMesh {
        pub vertices: Vec<[i16; 2]>,
        pub triangles: Vec<[u16; 3]>,
    }

    #[must_use]
    pub fn tile_mesh(
        _canonical: &CanonicalTileID,
        _generate_borders: bool,
        _granularity: SubdivisionGranularityExpression,
    ) -> TileMesh {
        TileMesh::default()
    }
}

pub(crate) mod depth_pass {
    use std::collections::BTreeMap;

    use glam::DMat4;
    use mln_gfx::gpu::Gpu;
    use mln_gfx::shaders::layer_ubo::ProjectionUBO;
    use mln_gfx::{AttributeDataType, DrawMode};
    use mln_style::tile_id::CanonicalTileID;

    use crate::camera::View;
    use crate::draw::context::Context;
    use crate::draw::indexes::DrawIndexes;
    use crate::draw::objects::{DrawGeometry, raw_vertices};
    use crate::render::paint_parameters::PaintParameters;
    use crate::render::update_parameters::UpdateParameters;
    use crate::tile::OverscaledTileID;

    #[derive(Default)]
    pub(crate) struct GlobeDepthPass;

    impl GlobeDepthPass {
        #[inline]
        pub(crate) fn update(
            &mut self,
            _gpu: &mut dyn Gpu,
            _context: &mut Context,
            _state: &View,
            _update_parameters: &UpdateParameters,
            _needed: bool,
        ) -> Vec<OverscaledTileID> {
            Vec::new()
        }

        #[inline]
        pub(crate) fn upload(&mut self, _gpu: &mut dyn Gpu, _context: &mut Context) {}

        #[inline]
        #[expect(dead_code, reason = "same method as with the globe feature")]
        pub(crate) fn render(&mut self, _gpu: &mut dyn Gpu, _parameters: &mut PaintParameters<'_>) {}
    }

    #[expect(dead_code, reason = "used by shadow/ground.rs under dead is_globe() branches")]
    type MeshKey = (u8, bool, bool);

    #[inline]
    #[expect(dead_code, reason = "used by shadow/ground.rs under dead is_globe() branches")]
    pub(crate) fn globe_ground_cover(_view: &View, _update_parameters: &UpdateParameters) -> Vec<OverscaledTileID> {
        Vec::new()
    }

    #[inline]
    #[expect(dead_code, reason = "used by shadow/ground.rs under dead is_globe() branches")]
    pub(crate) fn globe_ground_geometry(_canonical: &CanonicalTileID) -> DrawGeometry {
        DrawGeometry {
            vertices: raw_vertices("pos", Vec::new(), 0, AttributeDataType::Short2),
            vertex_count: 0,
            mode: DrawMode::Triangles(),
            ranges: Vec::new(),
            indexes: DrawIndexes::new(Vec::new()),
            instances: None,
        }
    }

    #[inline]
    #[expect(dead_code, reason = "used by shadow/ground.rs under dead is_globe() branches")]
    pub(crate) fn globe_ground_projection(
        _view: &View,
        _proj_matrix: Option<&DMat4>,
        _tile_id: &OverscaledTileID,
        _depth_setback: f64,
    ) -> ProjectionUBO {
        ProjectionUBO::default()
    }

    #[inline]
    #[expect(dead_code, reason = "used by shadow/ground.rs under dead is_globe() branches")]
    pub(crate) fn evict_meshes<T>(_meshes: &mut BTreeMap<MeshKey, (T, u64)>, _frame: u64) {}
}
