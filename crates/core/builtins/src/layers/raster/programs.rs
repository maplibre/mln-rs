//! The rasters' program.

use std::borrow::Cow;

use mln_engine::draw::POS;
use mln_gfx::shaders::program::{Program, ProgramBuffer, ProgramTexture, Projection, Stages};
use mln_gfx::shaders::source::Sources;

use super::ubo::{RasterDrawableUBO, RasterEvaluatedPropsUBO};
use super::{glsl, hlsl, msl, wgsl};
use crate::shaders::TEXTURE_POS;

pub static RASTER: Program = Program {
    name: Cow::Borrowed("RasterShader"),
    buffers: Cow::Borrowed(&[
        ProgramBuffer::storage::<RasterDrawableUBO>("drawableVector", Stages::Vertex),
        ProgramBuffer::uniform::<RasterEvaluatedPropsUBO>("props", 0, Stages::Both),
    ]),
    paint_params: Some(Stages::Fragment),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: Cow::Borrowed(&[POS, TEXTURE_POS]),
    instance_attributes: Cow::Borrowed(&[]),
    textures: Cow::Borrowed(&[
        ProgramTexture::new("image0", Stages::Fragment),
        ProgramTexture::new("image1", Stages::Fragment),
    ]),
    properties: Cow::Borrowed(&[]),
    defines: &[],
    sources: Sources::builder()
        .wgsl(&wgsl::RASTER)
        .msl(&msl::RASTER)
        .hlsl(&hlsl::RASTER)
        .glsl(&glsl::RASTER)
        .spirv(mln_gfx::include_spirv!("../../spirv/RasterShader.br"))
        .glsl_es(&glsl::RASTER_ES)
        .build(),
};
