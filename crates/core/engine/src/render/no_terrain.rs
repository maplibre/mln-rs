// 3D terrain in a build without the `terrain` feature.
// `TerrainElevation`, `FrameGround`, `TileGround`, `TileGroundSampler`,
// `TerrainCover`, and `Drapes` are uninhabited so `Option<Rc<FrameGround>>`
// and `Option<&TerrainCover>` are always `None`, letting LLVM eliminate
// terrain branches across `mln_engine` and `mln_builtins`.

use std::convert::Infallible;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use glam::{DVec2, Vec2};
use mln_gfx::AttributeDataType;
use mln_gfx::gpu::Gpu;
use mln_gfx::shaders::block::Block;
use mln_gfx::shaders::program::{Define, Program};
use mln_style::crs::WorldMapping;
use mln_style::geo::LatLng;
use mln_style::geometry::Point;
use mln_style::tile_id::CanonicalTileID;

use crate::camera::{Elevation, View};
use crate::draw::context::Context;
use crate::draw::objects::Mesh;
use crate::draw::resources::Resources;
use crate::draw::store::Texture;
use crate::draw::vertex::{VertexAttribute, VertexBinding};
use crate::draw::vertices::VertexBuffer;
use crate::layer::layer_drawing::ChangedBuckets;
use crate::layer::render_layer::{FrameSourceTiles, FrameStores, RenderLayer};
use crate::render::events::{RendererEvent, Repaint};
use crate::render::paint_parameters::PaintParameters;
use crate::render::update_parameters::UpdateParameters;
use crate::tile::{DataTileID, OverscaledTileID, UnwrappedTileID};
use crate::tile_store::source_tiles::SourceTiles;

/// Custom shading that a draped layer attaches to the terrain surface pass.
pub trait SurfaceShading {
    fn program(&self) -> &'static Program;

    fn shader_define(&self) -> Option<Define> {
        None
    }

    fn uniform_block(&self) -> Option<(&'static Block, &[u8])> {
        None
    }

    fn set_tiles(&mut self, _tiles: &[CanonicalTileID], _world: &WorldMapping) {}

    fn write_tile_block(&self, _tile: &CanonicalTileID, _out: &mut Vec<u8>) {}

    fn composites_neighbors(&self) -> bool {
        false
    }

    fn set_composite_neighbors(&mut self, _has_below: bool, _has_above: bool) {}

    fn write_tile_block_with_neighbors(
        &self,
        tile: &CanonicalTileID,
        _neighbor_below: Option<[f32; 4]>,
        _neighbor_above: Option<[f32; 4]>,
        out: &mut Vec<u8>,
    ) {
        self.write_tile_block(tile, out);
    }
}

/// The terrain's elevation surface. Without the `terrain` feature there is none.
pub struct TerrainElevation(Infallible);

impl fmt::Debug for TerrainElevation {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {}
    }
}

impl TerrainElevation {
    #[must_use]
    pub fn id(&self) -> u64 {
        match self.0 {}
    }

    #[must_use]
    #[expect(dead_code, reason = "used by shadow/fit.rs under dead ground branches")]
    pub(crate) fn range_in_world_box(&self, _min_x: f64, _min_y: f64, _max_x: f64, _max_y: f64) -> Option<(f64, f64)> {
        match self.0 {}
    }
}

impl Elevation for TerrainElevation {
    fn at(&self, _location: LatLng) -> Option<f64> {
        match self.0 {}
    }

    fn min_at(&self, _location: LatLng) -> Option<f64> {
        match self.0 {}
    }

    fn surface_at(&self, _world: DVec2) -> Option<f64> {
        match self.0 {}
    }

    fn range(&self) -> Option<(f64, f64)> {
        match self.0 {}
    }
}

/// Pre-resolved terrain height sampler for a tile's point bounds.
pub struct TileGroundSampler<'a>(Infallible, PhantomData<&'a ()>);

impl TileGroundSampler<'_> {
    #[inline]
    #[must_use]
    pub fn height(&mut self, _point: [i16; 2]) -> f32 {
        match self.0 {}
    }
}

/// The ground under a tile's points. Without the `terrain` feature there is none.
#[derive(Clone, Copy, Debug)]
pub struct TileGround<'a>(Infallible, PhantomData<&'a ()>);

impl<'a> TileGround<'a> {
    #[must_use]
    pub fn new(ground: &'a TerrainElevation, _tile: UnwrappedTileID) -> Self {
        match ground.0 {}
    }

    #[must_use]
    pub fn sampler(&self, _bounds: ([i16; 2], [i16; 2])) -> TileGroundSampler<'a> {
        match self.0 {}
    }

    #[must_use]
    pub fn height(&self, _point: Vec2) -> f32 {
        match self.0 {}
    }

    #[must_use]
    pub fn visibility(&self, _view: &View, _point: Point<f64>, _elevation: f64) -> f64 {
        match self.0 {}
    }
}

/// The ground of a frame. Without the `terrain` feature there is none.
pub struct FrameGround(Infallible);

impl FrameGround {
    /// Number of grid cells along one edge of a terrain tile.
    pub const MESH_SIZE: u32 = 128;

    pub(crate) fn elevation(&self) -> &Arc<TerrainElevation> {
        match self.0 {}
    }

    #[must_use]
    pub fn height_limit(&self) -> f32 {
        match self.0 {}
    }

    #[must_use]
    pub fn tile(&self, _tile: UnwrappedTileID) -> TileGround<'_> {
        match self.0 {}
    }

    #[must_use]
    pub fn depth(&self) -> Option<&Texture> {
        match self.0 {}
    }
}

#[must_use]
pub fn point_center(a1: [i16; 2]) -> [i16; 2] {
    a1.map(|value| value >> 1)
}

pub fn point_bounds(mut points: impl Iterator<Item = [i16; 2]>) -> ([i16; 2], [i16; 2]) {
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

/// Ground heights cache. Without the `terrain` feature it holds nothing.
#[derive(Default)]
pub struct GroundHeights;

impl GroundHeights {
    pub fn is_valid_for(&mut self, ground: &FrameGround, _tile: UnwrappedTileID) -> bool {
        match ground.0 {}
    }

    pub fn write_for(
        &mut self,
        _res: &mut Resources<'_>,
        ground: &FrameGround,
        _tile: UnwrappedTileID,
        _bounds: ([i16; 2], [i16; 2]),
        _heights: &[f32],
    ) -> Option<VertexBuffer> {
        match ground.0 {}
    }

    pub fn stand(
        &mut self,
        _res: &mut Resources<'_>,
        ground: &FrameGround,
        _tile: UnwrappedTileID,
        _centers: impl Iterator<Item = [i16; 2]> + Clone,
    ) -> Option<VertexBuffer> {
        match ground.0 {}
    }

    pub fn write_with_offsets(
        &mut self,
        _res: &mut Resources<'_>,
        ground: &FrameGround,
        _tile: UnwrappedTileID,
        _points: impl Iterator<Item = ([i16; 2], f32)> + Clone,
    ) -> Option<VertexBuffer> {
        match ground.0 {}
    }
}

#[must_use]
pub fn height_binding(heights: &VertexBuffer, name: &'static str) -> VertexBinding {
    let attribute = VertexAttribute { name, format: AttributeDataType::Float, offset: 0 };
    VertexBinding::new(heights, size_of::<f32>() as u32, vec![attribute])
}

pub struct StandingDraw {
    pub mesh: Mesh,
}

impl StandingDraw {
    #[must_use]
    pub fn new(mesh: Mesh) -> Self {
        StandingDraw { mesh }
    }

    #[inline]
    pub fn stand(
        &mut self,
        _res: &mut Resources<'_>,
        _ground: Option<&FrameGround>,
        _tile: UnwrappedTileID,
        _name: &'static str,
        _centers: &[[i16; 2]],
    ) {
    }
}

pub(crate) struct TerrainTile {
    pub(crate) id: OverscaledTileID,
}

#[derive(Default)]
pub(crate) struct ElevationRanges;

impl ElevationRanges {
    #[inline]
    #[expect(dead_code, reason = "same method as with the terrain feature")]
    pub(crate) fn range(&self, _tile: CanonicalTileID) -> Option<(f64, f64)> {
        None
    }

    #[inline]
    pub(crate) fn culling_range(&self, _tile: CanonicalTileID) -> Option<(f64, f64)> {
        None
    }
}

pub(crate) struct TerrainCover {
    _never: Infallible,
    pub(crate) source_id: String,
    pub(crate) tiles: Vec<TerrainTile>,
    pub(crate) dem_tiles: Vec<DataTileID>,
    pub(crate) ranges: ElevationRanges,
}

#[expect(dead_code, reason = "same enum as with the terrain feature")]
#[derive(Clone, Copy, Debug)]
pub(crate) enum Draped {
    Plain(f32),
    Blends(f32),
    Lit(f32),
    OnGround,
}

#[derive(Default)]
pub(crate) struct DrapeStacks;

#[expect(dead_code, reason = "same methods as with the terrain feature")]
impl DrapeStacks {
    #[inline]
    pub(crate) fn of(_layers: impl IntoIterator<Item = (u32, Option<Draped>)>) -> Self {
        DrapeStacks
    }

    #[inline]
    pub(crate) fn lights_before_blending(&self, _stack: usize) -> bool {
        false
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        0
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        true
    }

    #[inline]
    pub(crate) fn layers(&self, _stack: usize) -> &[u32] {
        &[]
    }

    #[inline]
    pub(crate) fn lit_layer(&self, _stack: usize) -> Option<usize> {
        None
    }

    #[inline]
    pub(crate) fn starts(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::empty()
    }
}

pub(crate) struct Drapes(Infallible);

#[expect(dead_code, reason = "same methods as with the terrain feature")]
impl Drapes {
    pub(crate) fn key_layer(
        &mut self,
        _stack: usize,
        _layer: &dyn RenderLayer,
        _source: Option<FrameSourceTiles<'_>>,
        _lit: bool,
        _blend_light: Option<[f32; 4]>,
    ) {
        match self.0 {}
    }

    pub(crate) fn choose(
        &mut self,
        _parameters: &PaintParameters<'_>,
        _global_state: &Arc<mln_style::expression::GlobalStateMap>,
        _time_point: Option<mln_style::time::Instant>,
        _allow_defer: bool,
    ) {
        match self.0 {}
    }

    pub(crate) fn update_layer(
        &mut self,
        _stack: usize,
        _gpu: &mut dyn Gpu,
        _parameters: &mut PaintParameters<'_>,
        _layer: &mut dyn RenderLayer,
        _source: Option<FrameSourceTiles<'_>>,
        _stores: FrameStores<'_>,
    ) {
        match self.0 {}
    }

    pub(crate) fn finish_update(&mut self, _context: &mut Context) {
        match self.0 {}
    }
}

#[derive(Default)]
pub(crate) struct RenderTerrain;

#[expect(dead_code, reason = "same methods as with the terrain feature")]
impl RenderTerrain {
    #[inline]
    pub(crate) fn update<'a>(
        &mut self,
        _parameters: &UpdateParameters,
        _dem: impl FnOnce(&str) -> Option<&'a SourceTiles>,
    ) -> Option<&TerrainCover> {
        None
    }

    #[inline]
    pub(crate) fn make_shader(&mut self, _gpu: &mut dyn Gpu, _context: &mut Context, _parameters: &UpdateParameters) {}

    #[inline]
    pub(crate) fn bind<'a>(
        &mut self,
        _dem: impl FnOnce(&str) -> Option<&'a SourceTiles>,
        parameters: &UpdateParameters,
        events: &mut Vec<RendererEvent>,
    ) -> bool {
        let seen = parameters.elevation.as_deref();
        if seen.is_some() {
            events.push(RendererEvent::TerrainElevation(None));
        }
        seen.is_none()
    }

    #[inline]
    pub(crate) fn ground(&self) -> Option<&Arc<TerrainElevation>> {
        None
    }

    #[inline]
    pub(crate) fn update_ground(
        &mut self,
        _parameters: &mut PaintParameters<'_>,
        _stands: bool,
        _reads_depth: bool,
    ) -> Option<Rc<FrameGround>> {
        None
    }

    #[inline]
    pub(crate) fn clear_offscreen(&mut self) {}

    #[inline]
    pub(crate) fn cover(&self) -> Option<&TerrainCover> {
        None
    }

    #[inline]
    pub(crate) fn update_dems<'a>(
        &mut self,
        _parameters: &mut PaintParameters<'_>,
        _dem: impl FnOnce(&str) -> Option<&'a SourceTiles>,
    ) {
    }

    #[inline]
    pub(crate) fn begin_drapes(&mut self, _parameters: &mut PaintParameters<'_>, _stacks: usize) -> Option<&mut Drapes> {
        None
    }

    #[inline]
    pub(crate) fn update_draws(
        &mut self,
        _gpu: &mut dyn Gpu,
        _parameters: &mut PaintParameters<'_>,
        _stacks: &DrapeStacks,
        _layers: &mut [Box<dyn RenderLayer>],
        _passes: (bool, bool),
    ) {
    }

    #[inline]
    pub(crate) fn drape_repaint(&self) -> Repaint {
        Repaint::Idle
    }

    #[inline]
    pub(crate) fn mark_changed(&mut self, _changed: &ChangedBuckets) {}

    #[inline]
    pub(crate) fn redraw_drapes(&mut self) {}

    #[inline]
    pub(crate) fn handle_wrap_jump(&mut self) {}

    #[inline]
    pub(crate) fn invalidate_ground_depth(&mut self) {}

    #[inline]
    pub(crate) fn shadow_group(&self) -> Option<&crate::draw::draws::Group> {
        None
    }

    #[inline]
    pub(crate) fn shadow_group_mut(&mut self) -> Option<&mut crate::draw::draws::Group> {
        None
    }

    #[inline]
    pub(crate) fn upload(&mut self, _gpu: &mut dyn Gpu, _context: &mut Context) {}

    #[inline]
    pub(crate) fn upload_drapes(&mut self, _gpu: &mut dyn Gpu, _parameters: &mut PaintParameters<'_>) {}

    #[inline]
    pub(crate) fn render_drapes(&mut self, _gpu: &mut dyn Gpu, _parameters: &mut PaintParameters<'_>) {}

    #[inline]
    pub(crate) fn count(&self, _context: &mut Context) {}

    #[inline]
    pub(crate) fn render(&mut self, _stack: usize, _gpu: &mut dyn Gpu, _parameters: &mut PaintParameters<'_>) {}

    #[inline]
    pub(crate) fn render_ground(&mut self, _gpu: &mut dyn Gpu, _parameters: &mut PaintParameters<'_>) {}

    #[inline]
    pub(crate) fn render_depth(&mut self, _gpu: &mut dyn Gpu, _parameters: &mut PaintParameters<'_>) {}

    #[inline]
    pub(crate) fn clear_data(&mut self, _events: &mut Vec<RendererEvent>) {}
}

pub mod ubo {
    use mln_gfx::shaders::block::uniform_block;

    uniform_block! {
        pub struct TerrainDrawableUBO {
            pub dem_coords: [f32; 4],
            pub drape_coords: [f32; 4],
            pub dem_scale: [f32; 4],
            pub shadow_flat: [f32; 4],
            pub shadow_globe: [f32; 4],
        }
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct TerrainProps {
        pub unpack: [f32; 4],
        pub unpack_scale: f32,
        pub exaggeration: f32,
        pub skirt_length: f32,
    }

    uniform_block! {
        pub struct TerrainSurfaceUBO {
            pub unpack: [f32; 4],
            pub unpack_scale: f32,
            pub exaggeration: f32,
            pub skirt_length: f32,
            pub ground_darkening: f32,
            pub light_dir: [f32; 4],
            pub globe_light_dir: [f32; 4],
            pub light_ambient: [f32; 4],
            pub light_direct: [f32; 4],
            pub shadow_filter: [f32; 4],
            pub shadow_flat_z: [f32; 4],
            pub shadow_globe_row0: [f32; 4],
            pub shadow_globe_row1: [f32; 4],
            pub shadow_globe_row2: [f32; 4],
        }
    }

    impl TerrainSurfaceUBO {
        #[must_use]
        pub const fn new(props: &TerrainProps) -> TerrainSurfaceUBO {
            TerrainSurfaceUBO {
                unpack: props.unpack,
                unpack_scale: props.unpack_scale,
                exaggeration: props.exaggeration,
                skirt_length: props.skirt_length,
                ground_darkening: 0.0,
                light_dir: [0.0; 4],
                globe_light_dir: [0.0; 4],
                light_ambient: [0.0; 4],
                light_direct: [0.0; 4],
                shadow_filter: [0.0; 4],
                shadow_flat_z: [0.0; 4],
                shadow_globe_row0: [0.0; 4],
                shadow_globe_row1: [0.0; 4],
                shadow_globe_row2: [0.0; 4],
            }
        }
    }
}

pub mod programs {
    use mln_gfx::gfx_types::AttributeDataType::{Float, Short4};
    use mln_gfx::shaders::program::{Attribute, Program, ProgramBuffer, ProgramTexture, Projection, Stages, Variants};
    use mln_gfx::shaders::source::Sources;

    use super::ubo::{TerrainDrawableUBO, TerrainSurfaceUBO};
    use crate::render::shadow::{SHADOW_MAP, SHADOWS_DEFINE};

    pub const GROUND_HEIGHT: Attribute = Attribute::new("ground_height", Float).only_in(Variants::Standing);

    pub const GROUND_DEPTH: ProgramTexture =
        ProgramTexture::texels("ground_depth", Stages::Vertex).only_in(Variants::Standing);

    pub const GROUND_DEM: ProgramTexture = ProgramTexture::texels("ground_dem", Stages::Vertex);

    pub const DRAPE: ProgramTexture = ProgramTexture::new("drape", Stages::Fragment);

    pub const DRAPE_BELOW: ProgramTexture = ProgramTexture::new("drape_below", Stages::Fragment);

    pub const DRAPE_ABOVE: ProgramTexture = ProgramTexture::new("drape_above", Stages::Fragment);

    pub const COMPOSITE_TEXTURES: &[ProgramTexture] = &[SHADOW_MAP, DRAPE, GROUND_DEM, DRAPE_BELOW, DRAPE_ABOVE];

    pub const TERRAIN_DRAWABLE: ProgramBuffer =
        ProgramBuffer::storage::<TerrainDrawableUBO>("drawableVector", Stages::Vertex);

    pub const TERRAIN_SURFACE: ProgramBuffer = ProgramBuffer::uniform::<TerrainSurfaceUBO>("terrain", 0, Stages::Vertex);

    pub const TERRAIN_SURFACE_BOTH: ProgramBuffer = ProgramBuffer { stages: Stages::Both, ..TERRAIN_SURFACE };

    pub const LIGHTING_DEFINE: &str = "LIGHTING";

    pub static TERRAIN: Program = Program {
        name: "TerrainShader",
        buffers: &[TERRAIN_DRAWABLE, TERRAIN_SURFACE_BOTH],
        paint_params: Some(Stages::Fragment),
        projection: Projection::PerDraw,
        clip_layer_depth: false,
        attributes: &[Attribute::new("pos", Short4)],
        instance_attributes: &[],
        textures: &[SHADOW_MAP, DRAPE, GROUND_DEM],
        properties: &[],
        defines: &[SHADOWS_DEFINE, LIGHTING_DEFINE],
        sources: Sources::NONE,
    };
}

pub(crate) mod glsl {
    use mln_gfx::shaders::source::GlslEsDeclarations;

    pub const TERRAIN_DECLARATIONS: GlslEsDeclarations =
        GlslEsDeclarations { highp_samplers: &["ground_dem"], ..GlslEsDeclarations::DEFAULT };
}

pub(crate) mod hlsl {
    use mln_gfx::shaders::source::HlslSource;

    pub const GROUND_HEIGHT: &str = "";
    pub const SURFACE_SLOPE: &str = "";
    pub const SURFACE_LIGHTING: &str = "";
    pub const TERRAIN: HlslSource = HlslSource { shared: "", vertex: &[], fragment: &[] };
}

pub(crate) mod wgsl {
    pub const TERRAIN_PRELUDE: &str = "";
}

#[doc(hidden)]
#[macro_export]
macro_rules! terrain_glsl_ground_height {
    () => {
        ""
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! terrain_glsl_terrain_props {
    () => {
        ""
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! terrain_glsl_surface {
    () => {
        $crate::__private::mln_gfx::shaders::source::GlslSource { vertex: "", fragment: "" }
    };
    ($a:expr, $b:expr, $c:expr, $d:expr, $e:expr) => {{
        let _ = ($a, $b, $c, $d, $e);
        $crate::__private::mln_gfx::shaders::source::GlslSource { vertex: "", fragment: "" }
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! terrain_hlsl_surface {
    () => {
        $crate::__private::mln_gfx::shaders::source::HlslSource { shared: "", vertex: &[], fragment: &[] }
    };
    ($a:expr, $b:expr, $c:expr, $d:expr) => {{
        let _ = ($a, $b, $c, $d);
        $crate::__private::mln_gfx::shaders::source::HlslSource { shared: "", vertex: &[], fragment: &[] }
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! terrain_msl_ground_height {
    () => {
        ""
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! terrain_msl_surface {
    () => {
        $crate::__private::mln_gfx::shaders::source::MslSource {
            vertex_main_function: "",
            fragment_main_function: "",
            source: "",
            fast_math: false,
        }
    };
    ($a:expr, $b:expr, $c:expr, $d:expr) => {{
        let _ = ($a, $b, $c, $d);
        $crate::__private::mln_gfx::shaders::source::MslSource {
            vertex_main_function: "",
            fragment_main_function: "",
            source: "",
            fast_math: false,
        }
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! terrain_wgsl_ground_height {
    () => {
        ""
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! terrain_wgsl_surface {
    () => {
        $crate::__private::mln_gfx::shaders::source::WgslSource { vertex: None, fragment: None, prelude: None }
    };
    ($a:expr, $b:expr, $c:expr, $d:expr) => {{
        let _ = ($a, $b, $c, $d);
        $crate::__private::mln_gfx::shaders::source::WgslSource { vertex: None, fragment: None, prelude: None }
    }};
}
