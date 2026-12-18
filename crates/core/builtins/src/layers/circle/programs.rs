//! The circles' program.

use mln_engine::draw::POS;
use mln_engine::draw::ground::{GROUND_DEPTH, GROUND_HEIGHT};
use mln_gfx::gfx_types::AttributeDataType::UInt;
use mln_gfx::shaders::program::{
    Attribute, Define, Program, ProgramBuffer, ProgramTexture, Projection, Property, Stages, Variants, VertexWord,
};
use mln_gfx::shaders::source::Sources;

use super::ubo::{CircleDrawableUBO, CircleEvaluatedPropsUBO};
use super::{glsl, hlsl, msl, wgsl};
use crate::layers::point_grid::EXTRUDE;
use crate::layers::rows;

const ROW_DEFINES: &[&str] = &["SOURCE_ROWS"];
pub(crate) const SOURCE_ROWS: Define = CIRCLE.define("SOURCE_ROWS");

const CIRCLE_BUFFERS: &[ProgramBuffer] = &[
    ProgramBuffer::storage::<CircleDrawableUBO>("drawableVector", Stages::Vertex),
    ProgramBuffer::uniform::<CircleEvaluatedPropsUBO>("props", 0, Stages::Both),
];

const CIRCLE_ATTRIBUTES: &[Attribute] =
    &[POS, Attribute::new("feature", UInt).only_in(Variants::PerVertex), GROUND_HEIGHT];

const CIRCLE_TEXTURES: &[ProgramTexture] =
    &[ProgramTexture::texels("feature_rows", Stages::Vertex).only_in(Variants::PerVertex), GROUND_DEPTH];

const ROW_BUFFERS: &[ProgramBuffer] = &[
    CIRCLE_BUFFERS[0],
    CIRCLE_BUFFERS[1],
    ProgramBuffer::vertices("featureRows", 0, VertexWord::Float).only_in(Variants::PerVertex),
];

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
    name: "CircleShader",
    buffers: CIRCLE_BUFFERS,
    paint_params: Some(Stages::Vertex),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: CIRCLE_ATTRIBUTES,
    instance_attributes: &[],
    textures: CIRCLE_TEXTURES,
    properties: CIRCLE_PROPERTIES,
    defines: ROW_DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(ROW_DEFINES)
        .wgsl(&wgsl::CIRCLE)
        .msl(&msl::CIRCLE)
        .hlsl(&hlsl::CIRCLE)
        .glsl(&glsl::CIRCLE)
        .spirv(mln_gfx::include_spirv!("../../spirv/CircleShader.br"))
        .glsl_es(&glsl::CIRCLE_ES),
};

/// Draws each circle as an instanced 3 by 3 grid whose per-vertex `extrude`
/// coordinates curve over the globe, reading each point's position and feature row
/// index per instance from the bucket's quad buffers.
pub static CIRCLE_GRID: Program = Program {
    name: "CircleGridShader",
    buffers: CIRCLE_BUFFERS,
    paint_params: Some(Stages::Vertex),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[EXTRUDE],
    instance_attributes: CIRCLE_ATTRIBUTES,
    textures: CIRCLE_TEXTURES,
    properties: CIRCLE_PROPERTIES,
    defines: ROW_DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(ROW_DEFINES)
        .wgsl(&wgsl::CIRCLE_GRID)
        .msl(&msl::CIRCLE_GRID)
        .hlsl(&hlsl::CIRCLE_GRID)
        .glsl(&glsl::CIRCLE_GRID)
        .spirv(mln_gfx::include_spirv!("../../spirv/CircleGridShader.br"))
        .glsl_es(&glsl::CIRCLE_GRID_ES),
};

/// [`CIRCLE`] on devices that can read paint directly from a storage buffer.
pub static CIRCLE_BUFFER: Program = Program {
    name: "CircleBufferShader",
    buffers: ROW_BUFFERS,
    textures: &[ProgramTexture::UNUSED, GROUND_DEPTH],
    sources: Sources::NONE
        .vertex_prelude(&rows::BUFFER)
        .defines(ROW_DEFINES)
        .wgsl(&wgsl::CIRCLE)
        .msl(&msl::CIRCLE)
        .hlsl(&hlsl::CIRCLE)
        .glsl(&glsl::CIRCLE)
        .spirv(mln_gfx::include_spirv!("../../spirv/CircleBufferShader.br")),
    ..CIRCLE
};

/// [`CIRCLE_GRID`] on devices that can read paint directly from a storage buffer.
pub static CIRCLE_GRID_BUFFER: Program = Program {
    name: "CircleGridBufferShader",
    buffers: ROW_BUFFERS,
    textures: &[ProgramTexture::UNUSED, GROUND_DEPTH],
    sources: Sources::NONE
        .vertex_prelude(&rows::BUFFER)
        .defines(ROW_DEFINES)
        .wgsl(&wgsl::CIRCLE_GRID)
        .msl(&msl::CIRCLE_GRID)
        .hlsl(&hlsl::CIRCLE_GRID)
        .glsl(&glsl::CIRCLE_GRID)
        .spirv(mln_gfx::include_spirv!("../../spirv/CircleGridBufferShader.br")),
    ..CIRCLE_GRID
};
