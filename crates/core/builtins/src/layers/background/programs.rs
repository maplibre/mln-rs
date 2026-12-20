//! The backgrounds' programs.

use std::borrow::Cow;

use mln_engine::draw::POS;
use mln_gfx::shaders::program::{Program, ProgramBuffer, Projection, Stages};
use mln_gfx::shaders::source::Sources;

use super::ubo::{BackgroundPatternDrawableUBO, BackgroundPatternPropsUBO, BackgroundPropsUBO};
use super::{glsl, hlsl, msl, wgsl};
use crate::shaders::IMAGE;

const BACKGROUND_BUFFERS: &[ProgramBuffer] =
    &[ProgramBuffer::uniform::<BackgroundPropsUBO>("props", 0, Stages::Fragment)];

const BACKGROUND_PATTERN_BUFFERS: &[ProgramBuffer] = &[
    ProgramBuffer::storage::<BackgroundPatternDrawableUBO>("drawableVector", Stages::Vertex),
    ProgramBuffer::uniform::<BackgroundPatternPropsUBO>("props", 0, Stages::Both),
];

pub static BACKGROUND: Program = Program {
    name: Cow::Borrowed("BackgroundShader"),
    buffers: Cow::Borrowed(BACKGROUND_BUFFERS),
    paint_params: Some(Stages::Fragment),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: Cow::Borrowed(&[POS]),
    instance_attributes: Cow::Borrowed(&[]),
    textures: Cow::Borrowed(&[]),
    properties: Cow::Borrowed(&[]),
    defines: &[],
    sources: Sources::builder()
        .wgsl(&wgsl::BACKGROUND)
        .msl(&msl::BACKGROUND)
        .hlsl(&hlsl::BACKGROUND)
        .glsl(&glsl::BACKGROUND)
        .spirv(mln_gfx::include_spirv!("../../spirv/BackgroundShader.br"))
        .glsl_es(&glsl::BACKGROUND_ES)
        .build(),
};

pub static BACKGROUND_PATTERN: Program = Program {
    name: Cow::Borrowed("BackgroundPatternShader"),
    buffers: Cow::Borrowed(BACKGROUND_PATTERN_BUFFERS),
    paint_params: Some(Stages::Fragment),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: Cow::Borrowed(&[POS]),
    instance_attributes: Cow::Borrowed(&[]),
    textures: Cow::Borrowed(&[IMAGE]),
    properties: Cow::Borrowed(&[]),
    defines: &[],
    sources: Sources::builder()
        .wgsl(&wgsl::BACKGROUND_PATTERN)
        .msl(&msl::BACKGROUND_PATTERN)
        .hlsl(&hlsl::BACKGROUND_PATTERN)
        .glsl(&glsl::BACKGROUND_PATTERN)
        .spirv(mln_gfx::include_spirv!("../../spirv/BackgroundPatternShader.br"))
        .glsl_es(&glsl::BACKGROUND_PATTERN_ES)
        .build(),
};
