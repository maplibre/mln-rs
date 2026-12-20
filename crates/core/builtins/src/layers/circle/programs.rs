//! The circles' program.

use std::borrow::Cow;

use mln_engine::draw::POS;
use mln_engine::draw::ground::{GROUND_DEPTH, GROUND_HEIGHT};
use mln_gfx::gfx_types::AttributeDataType::{Float2, Float4};
use mln_gfx::shaders::program::{Attribute, Program, ProgramBuffer, ProgramTexture, Projection, Property, Stages};
use mln_gfx::shaders::source::Sources;

use super::ubo::{CircleDrawableUBO, CircleEvaluatedPropsUBO};
use super::{glsl, hlsl, msl, wgsl};
use crate::layers::point_grid::EXTRUDE;

const CIRCLE_BUFFERS: &[ProgramBuffer] = &[
    ProgramBuffer::storage::<CircleDrawableUBO>("drawableVector", Stages::Vertex),
    ProgramBuffer::uniform::<CircleEvaluatedPropsUBO>("props", 0, Stages::Both),
];

const CIRCLE_ATTRIBUTES: &[Attribute] = &[
    POS,
    Attribute::new("color", Float4),
    Attribute::new("radius", Float2),
    Attribute::new("blur", Float2),
    Attribute::new("opacity", Float2),
    Attribute::new("stroke_color", Float4),
    Attribute::new("stroke_width", Float2),
    Attribute::new("stroke_opacity", Float2),
    GROUND_HEIGHT,
];

const CIRCLE_TEXTURES: &[ProgramTexture] = &[ProgramTexture::UNUSED, GROUND_DEPTH];

const CIRCLE_PROPERTIES: &[Property] = &[
    Property::new("color"),
    Property::new("radius"),
    Property::new("blur"),
    Property::new("opacity"),
    Property::new("stroke_color"),
    Property::new("stroke_width"),
    Property::new("stroke_opacity"),
];

pub static CIRCLE: Program = Program {
    name: Cow::Borrowed("CircleShader"),
    buffers: Cow::Borrowed(CIRCLE_BUFFERS),
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: Cow::Borrowed(CIRCLE_ATTRIBUTES),
    instance_attributes: Cow::Borrowed(&[]),
    textures: Cow::Borrowed(CIRCLE_TEXTURES),
    properties: Cow::Borrowed(CIRCLE_PROPERTIES),
    defines: &[],
    sources: Sources::builder()
        .wgsl(&wgsl::CIRCLE)
        .msl(&msl::CIRCLE)
        .hlsl(&hlsl::CIRCLE)
        .glsl(&glsl::CIRCLE)
        .spirv(mln_gfx::include_spirv!("../../spirv/CircleShader.br"))
        .glsl_es(&glsl::CIRCLE_ES)
        .build(),
};

/// Draws each circle as an instanced 3 by 3 grid whose per-vertex `extrude`
/// coordinates curve over the globe, reading each point's position and paint
/// attributes per instance from the bucket's quad buffers.
pub static CIRCLE_GRID: Program = Program {
    name: Cow::Borrowed("CircleGridShader"),
    buffers: Cow::Borrowed(CIRCLE_BUFFERS),
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: Cow::Borrowed(&[EXTRUDE]),
    instance_attributes: Cow::Borrowed(CIRCLE_ATTRIBUTES),
    textures: Cow::Borrowed(CIRCLE_TEXTURES),
    properties: Cow::Borrowed(CIRCLE_PROPERTIES),
    defines: &[],
    sources: Sources::builder()
        .wgsl(&wgsl::CIRCLE_GRID)
        .msl(&msl::CIRCLE_GRID)
        .hlsl(&hlsl::CIRCLE_GRID)
        .glsl(&glsl::CIRCLE_GRID)
        .spirv(mln_gfx::include_spirv!("../../spirv/CircleGridShader.br"))
        .glsl_es(&glsl::CIRCLE_GRID_ES)
        .build(),
};
