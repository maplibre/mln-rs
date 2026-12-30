// Directional shadow mapping in a build without the `shadows` feature.
// `FrameShadow` is uninhabited so `Option<Rc<FrameShadow>>` is always `None`
// and shadow code in `mln_builtins` and the orchestrator dead-code-eliminates.

use std::convert::Infallible;
use std::rc::Rc;

use glam::DMat4;
use mln_gfx::Size;
use mln_gfx::gpu::{CompileJob, Gpu, Scissor, TargetFormats};
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use smallvec::SmallVec;

use crate::camera::View;
use crate::draw::context::Context;
use crate::draw::identity::SimpleIdentity;
use crate::draw::projection::TileTransform;
use crate::draw::store::Texture;
use crate::layer::render_layer::RenderLayer;
use crate::render::layer_composite::LayerComposite;
pub use crate::render::light::{globe_light_position, light_position};
use crate::render::light::EvaluatedLight;
use crate::render::paint_parameters::{OpenPass, PaintParameters};
use crate::render::terrain::TerrainElevation;
use crate::render::update_parameters::UpdateParameters;
use crate::tile::{OverscaledTileID, UnwrappedTileID};

pub use self::programs::{SHADOW_MAP, SHADOWS_DEFINE};

/// Scalar shadow parameters passed to shadow-receiving shaders.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShadowParams {
    pub intensity: f32,
    pub ground_darkening: f32,
    pub depth_bias: f32,
    pub penumbra: f32,
    pub texel_size: f32,
}

impl ShadowParams {
    #[must_use]
    pub const fn packed(&self) -> [f32; 4] {
        [self.intensity, self.depth_bias, self.penumbra, self.texel_size]
    }
}

/// Per-frame affine shadow receiver transform shared by all tiles of a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShadowFrameReceiver {
    pub flat_z: [f32; 4],
    pub globe_rows: [[f32; 4]; 3],
}

/// Per-tile affine shadow receiver coordinates (`32` bytes total).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShadowTileReceiver {
    pub flat: [f32; 4],
    pub globe: [f32; 4],
}

/// Projection and the parts of the atlas a bounded caster can reach.
pub struct CasterProjection {
    pub(crate) projection: ProjectionUBO,
    pub(crate) near: bool,
    pub(crate) far: bool,
}

/// A frame's active shadow map. Without the `shadows` feature there is none.
pub struct FrameShadow(Infallible);

impl FrameShadow {
    #[must_use]
    pub fn map(&self) -> &Texture {
        match self.0 {}
    }

    #[must_use]
    pub fn params(&self) -> ShadowParams {
        match self.0 {}
    }

    #[must_use]
    pub fn caster_projection(&self, _tile_id: &UnwrappedTileID, _transform: TileTransform) -> ProjectionUBO {
        match self.0 {}
    }

    #[must_use]
    pub fn bounded_caster(
        &self,
        _tile_id: &UnwrappedTileID,
        _transform: TileTransform,
        _bounds: ([i16; 2], [i16; 2]),
    ) -> Option<CasterProjection> {
        match self.0 {}
    }

    #[must_use]
    pub fn frame_receiver(&self) -> ShadowFrameReceiver {
        match self.0 {}
    }

    #[must_use]
    pub fn tile_receiver(&self, _tile_id: &UnwrappedTileID, _transform: TileTransform) -> ShadowTileReceiver {
        match self.0 {}
    }

    #[inline]
    pub(crate) fn cascades(&self) -> bool {
        match self.0 {}
    }

    #[inline]
    pub(crate) fn atlas_projection(_projection: &mut ProjectionUBO, _far: bool) {}

    #[inline]
    pub(crate) fn epoch(&self) -> u64 {
        match self.0 {}
    }
}

#[derive(Default)]
pub(crate) struct ShadowPass;

impl ShadowPass {
    #[inline]
    #[expect(dead_code, reason = "same method as with the shadows feature")]
    #[expect(clippy::too_many_arguments, reason = "same signature as with the shadows feature")]
    pub(crate) fn update(
        &mut self,
        _context: &mut Context,
        _view: &View,
        _light: &EvaluatedLight,
        _proj_matrix: &DMat4,
        _renderable_size: Size,
        _ground: Option<&TerrainElevation>,
        _content_elevation_m: (f64, f64),
        _has_layer_casters: bool,
        _enabled: bool,
    ) -> Option<Rc<FrameShadow>> {
        None
    }

    #[inline]
    pub(crate) fn set_casters(&mut self, _terrain: Option<u64>, _groups: SmallVec<[SimpleIdentity; 4]>) -> bool {
        false
    }

    #[inline]
    #[expect(dead_code, reason = "same method as with the shadows feature")]
    pub(crate) fn finish_pass(&mut self) {}

    #[inline]
    pub(crate) fn invalidate(&mut self) {}

    #[inline]
    #[must_use]
    pub(crate) fn targets(&self) -> Option<TargetFormats> {
        None
    }

    #[inline]
    #[expect(dead_code, reason = "same method as with the shadows feature")]
    pub(crate) fn atlas_scissors(size: Size) -> (Scissor, Option<Scissor>) {
        (Scissor::whole(size), None)
    }

    #[inline]
    #[expect(dead_code, reason = "same method as with the shadows feature")]
    pub(crate) fn pass(&mut self, _gpu: &mut dyn Gpu, _context: &mut Context) -> Option<OpenPass> {
        None
    }

    #[inline]
    pub(crate) fn clear(&mut self) {}
}

#[derive(Default)]
pub(crate) struct GroundShadowPass;

impl GroundShadowPass {
    #[inline]
    pub(crate) fn update(
        &mut self,
        _gpu: &mut dyn Gpu,
        _parameters: &mut PaintParameters<'_>,
        _update_parameters: &UpdateParameters,
        _background_mix: Option<f32>,
        _layers: &mut [Box<dyn RenderLayer>],
        _globe_cover: &[OverscaledTileID],
    ) {
    }

    #[inline]
    pub(crate) fn before_layer(&self) -> usize {
        0
    }

    #[inline]
    pub(crate) fn clear(&mut self) {}

    #[inline]
    #[must_use]
    pub(crate) fn is_active(&self) -> bool {
        false
    }

    #[inline]
    pub(crate) fn prepare_pipelines(
        &self,
        _gpu: &mut dyn Gpu,
        _context: &mut Context,
        _layer_composite: &mut LayerComposite,
        _targets: TargetFormats,
        _spawn: &mut dyn FnMut(CompileJob),
    ) {
    }

    #[inline]
    pub(crate) fn upload(&mut self, _gpu: &mut dyn Gpu, _context: &mut Context) {}

    #[inline]
    pub(crate) fn render(&mut self, _gpu: &mut dyn Gpu, _parameters: &mut PaintParameters<'_>) {}
}

pub(crate) mod fit {
    use glam::DVec2;
    use mln_style::range::Range;

    use crate::camera::View;
    use crate::render::light::EvaluatedLight;

    pub(crate) struct ShadowFit;

    impl ShadowFit {
        #[inline]
        #[expect(dead_code, reason = "same method as with the shadows feature")]
        pub(crate) fn receiver_bounds(_view: &View, _content: Range<f32>, _raised: Range<f32>) -> (f64, f64) {
            (0.0, 0.0)
        }
    }

    #[inline]
    pub(crate) fn shadow_displacement(_light: &EvaluatedLight, _view: &View) -> DVec2 {
        DVec2::ZERO
    }
}

pub(crate) mod programs {
    use mln_gfx::shaders::program::{ProgramTexture, Stages, Variants};

    pub const SHADOWS_DEFINE: &str = "SHADOWS";

    pub const SHADOW_MAP: ProgramTexture =
        ProgramTexture::depth_compare("shadow_map", Stages::Fragment).only_in(Variants::Defined(SHADOWS_DEFINE));
}

pub(crate) mod hlsl {
    pub const SHADOW_PROJECT: &str = "";
    pub const SHADOW_SAMPLE: &str = "";
}

#[doc(hidden)]
#[macro_export]
macro_rules! shadow_glsl_project {
    () => {
        ""
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! shadow_glsl_sample {
    () => {
        ""
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! shadow_msl_project {
    () => {
        ""
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! shadow_msl_sample {
    () => {
        ""
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! shadow_wgsl_project {
    () => {
        ""
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! shadow_wgsl_sample {
    () => {
        ""
    };
}
