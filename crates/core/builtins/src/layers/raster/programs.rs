//! The rasters' program.

use mln_engine::draw::POS;
use mln_gfx::shaders::program::{Define, Program, ProgramBuffer, ProgramTexture, Projection, Stages, Variants};
use mln_gfx::shaders::source::Sources;

use super::ubo::{RasterDrawableUBO, RasterEvaluatedPropsUBO};
use super::{glsl, hlsl, msl, wgsl};
use crate::shaders::TEXTURE_POS;

/// The define of the raster program's variants that crossfade with a parent
/// tile's image.
const RASTER_FADE_DEFINE: &str = "RASTER_FADE";
/// The define of the raster program's variants that apply hue, saturation,
/// contrast, or brightness adjustments.
const RASTER_COLOR_ADJUST_DEFINE: &str = "RASTER_COLOR_ADJUST";

/// The define of [`RASTER`]'s crossfading variants.
pub(crate) const RASTER_FADE: Define = RASTER.define(RASTER_FADE_DEFINE);
/// The define of [`RASTER`]'s color-adjusting variants.
pub(crate) const RASTER_COLOR_ADJUST: Define = RASTER.define(RASTER_COLOR_ADJUST_DEFINE);

pub static RASTER: Program = Program {
    name: "RasterShader",
    buffers: &[
        ProgramBuffer::storage::<RasterDrawableUBO>("drawableVector", Stages::Vertex),
        ProgramBuffer::uniform::<RasterEvaluatedPropsUBO>("props", 0, Stages::Both),
    ],
    paint_params: Some(Stages::Fragment),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[POS, TEXTURE_POS],
    instance_attributes: &[],
    textures: &[
        ProgramTexture::new("image0", Stages::Fragment),
        ProgramTexture::new("image1", Stages::Fragment).only_in(Variants::Defined(RASTER_FADE_DEFINE)),
    ],
    properties: &[],
    defines: &[RASTER_FADE_DEFINE, RASTER_COLOR_ADJUST_DEFINE],
    sources: Sources::NONE
        .wgsl(&wgsl::RASTER)
        .msl(&msl::RASTER)
        .hlsl(&hlsl::RASTER)
        .glsl(&glsl::RASTER)
        .spirv(mln_gfx::include_spirv!("../../spirv/RasterShader.br"))
        .glsl_es(&glsl::RASTER_ES)
        .defines(&[RASTER_COLOR_ADJUST_DEFINE]),
};
