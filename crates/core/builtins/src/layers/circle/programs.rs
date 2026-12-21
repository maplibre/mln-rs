//! The circles' program.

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

/// Draws each circle by instancing a shared template (a unit quad on flat
/// projections and small globe circles, or a 3 by 3 grid when a map-aligned
/// circle curves over the globe), reading each point's position, paint
/// attributes, and terrain height once per point.
pub static CIRCLE: Program = Program {
    name: "CircleShader",
    buffers: CIRCLE_BUFFERS,
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[EXTRUDE],
    instance_attributes: CIRCLE_ATTRIBUTES,
    textures: CIRCLE_TEXTURES,
    properties: CIRCLE_PROPERTIES,
    defines: &[],
    sources: Sources::NONE
        .wgsl(&wgsl::CIRCLE)
        .msl(&msl::CIRCLE)
        .hlsl(&hlsl::CIRCLE)
        .glsl(&glsl::CIRCLE)
        .spirv(mln_gfx::include_spirv!("../../spirv/CircleShader.br"))
        .glsl_es(&glsl::CIRCLE_ES),
};
