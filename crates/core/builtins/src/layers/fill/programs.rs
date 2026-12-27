//! The fills' programs.

use mln_engine::draw::POS;
use mln_gfx::gfx_types::AttributeDataType::{Short2, Short4, UInt};
use mln_gfx::shaders::program::{
    Attribute, Define, Program, ProgramBuffer, ProgramTexture, Projection, Property, Stages, Variants, VertexWord,
};
use mln_gfx::shaders::source::Sources;

use super::ubo::{
    FillDrawableUBO, FillDrawableUnionUBO, FillEvaluatedPropsUBO, FillOutlineDrawableUBO, FillPatternDrawableUBO,
    FillPatternTilePropsUBO, FillTilePropsUnionUBO,
};
use super::{glsl, hlsl, msl, wgsl};
use crate::layers::rows;
use crate::shaders::IMAGE;

/// The define of the fill programs' variants that clip to their tile.
pub(crate) const TILE_CLIP: Define = FILL.define("TILE_CLIP");

/// The fills' buffers: the draws of a layer's fill programs write one buffer
/// of draws and one of tiles. The tiles' buffer takes the uniform block's
/// slot 0. The patterns' vertex stages read the uniform block too.
const FILL_PROPS: ProgramBuffer = ProgramBuffer::uniform::<FillEvaluatedPropsUBO>("props", 1, Stages::Fragment);

const FILL_BUFFERS: &[ProgramBuffer] = &[
    ProgramBuffer::union_storage::<FillDrawableUBO, FillDrawableUnionUBO>("drawableVector", Stages::Vertex),
    FILL_PROPS,
];

const FILL_OUTLINE_BUFFERS: &[ProgramBuffer] = &[
    ProgramBuffer::union_storage::<FillOutlineDrawableUBO, FillDrawableUnionUBO>("drawableVector", Stages::Vertex),
    FILL_PROPS,
];

const FILL_PATTERN_BUFFERS: &[ProgramBuffer] = &[
    ProgramBuffer::union_storage::<FillPatternDrawableUBO, FillDrawableUnionUBO>("drawableVector", Stages::Vertex),
    ProgramBuffer::union_storage::<FillPatternTilePropsUBO, FillTilePropsUnionUBO>("tilePropsVector", Stages::Both),
    ProgramBuffer { stages: Stages::Both, ..FILL_PROPS },
];

const FEATURE: Attribute = Attribute::new("feature", UInt).only_in(Variants::PerVertex);
const ROW_TEXTURE: ProgramTexture = ProgramTexture::texels("feature_rows", Stages::Vertex).only_in(Variants::PerVertex);
const ROW_BUFFER: ProgramBuffer =
    ProgramBuffer::vertices("featureRows", 0, VertexWord::Float4).only_in(Variants::PerVertex);

const DEFINES: &[&str] = &["TILE_CLIP", "SOURCE_ROWS", "ROUNDED_CORNERS"];
pub(crate) const ROUNDED_CORNERS: Define = FILL.define("ROUNDED_CORNERS");
pub(crate) const SOURCE_ROWS: Define = FILL.define("SOURCE_ROWS");

/// An outline instance's vertex, and where its segment of the outline ends.
const FILL_OUTLINE_POS: Attribute = Attribute::new("outline_pos", Short2);

const FILL_OUTLINE_END: Attribute = Attribute::new("outline_end", Short2);

/// How a vertex moves with the corner distance (`FillArcVertex`).
const FILL_ARC: Attribute = Attribute::new("arc", Short4).only_in(Variants::Defined("ROUNDED_CORNERS"));

/// How an outline instance's vertex and its segment's end move with the
/// corner distance.
const FILL_OUTLINE_POS_ARC: Attribute =
    Attribute::new("outline_pos_arc", Short4).only_in(Variants::Defined("ROUNDED_CORNERS"));

const FILL_OUTLINE_END_ARC: Attribute =
    Attribute::new("outline_end_arc", Short4).only_in(Variants::Defined("ROUNDED_CORNERS"));

const FILL_PROPERTIES: &[Property] = &[Property::new("color"), Property::new("opacity")];
const FILL_OUTLINE_PROPERTIES: &[Property] = &[Property::new("opacity"), Property::new("outline_color")];
const FILL_PATTERN_PROPERTIES: &[Property] = &[
    Property::new("color"),
    Property::new("opacity"),
    Property::new("pattern_from"),
    Property::new("pattern_to"),
    Property::new("pattern_pixel_ratio"),
];

pub static FILL: Program = Program {
    name: "FillShader",
    buffers: FILL_BUFFERS,
    paint_params: Some(Stages::Fragment),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[POS, FEATURE, FILL_ARC],
    instance_attributes: &[],
    textures: &[ROW_TEXTURE],
    properties: FILL_PROPERTIES,
    defines: DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::FILL)
        .msl(&msl::FILL)
        .hlsl(&hlsl::FILL)
        .glsl(&glsl::FILL)
        .spirv(mln_gfx::include_spirv!("../../spirv/FillShader.br"))
        .glsl_es(&glsl::FILL_ES),
};

pub static FILL_BUFFER: Program = Program {
    name: "FillBufferShader",
    buffers: &[FILL_BUFFERS[0], FILL_BUFFERS[1], ROW_BUFFER],
    textures: &[],
    sources: FILL
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/FillBufferShader.br")),
    ..FILL
};

pub static FILL_OUTLINE: Program = Program {
    name: "FillOutlineShader",
    buffers: FILL_OUTLINE_BUFFERS,
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[POS, FEATURE, FILL_ARC],
    instance_attributes: &[],
    textures: &[ROW_TEXTURE],
    properties: FILL_OUTLINE_PROPERTIES,
    defines: DEFINES,
    // No MSL: Metal draws no lines wider than 1 px, so it draws every
    // outline as quads.
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::FILL_OUTLINE)
        .hlsl(&hlsl::FILL_OUTLINE)
        .glsl(&glsl::FILL_OUTLINE)
        .spirv(mln_gfx::include_spirv!("../../spirv/FillOutlineShader.br"))
        .glsl_es(&glsl::FILL_OUTLINE_ES),
};

pub static FILL_OUTLINE_BUFFER: Program = Program {
    name: "FillOutlineBufferShader",
    buffers: &[FILL_OUTLINE_BUFFERS[0], FILL_OUTLINE_BUFFERS[1], ROW_BUFFER],
    textures: &[],
    sources: FILL_OUTLINE
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/FillOutlineBufferShader.br")),
    ..FILL_OUTLINE
};

pub static FILL_PATTERN: Program = Program {
    name: "FillPatternShader",
    buffers: FILL_PATTERN_BUFFERS,
    paint_params: Some(Stages::Fragment),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[POS, FEATURE, FILL_ARC],
    instance_attributes: &[],
    textures: &[ROW_TEXTURE, IMAGE],
    properties: FILL_PATTERN_PROPERTIES,
    defines: DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::FILL_PATTERN)
        .msl(&msl::FILL_PATTERN)
        .hlsl(&hlsl::FILL_PATTERN)
        .glsl(&glsl::FILL_PATTERN)
        .spirv(mln_gfx::include_spirv!("../../spirv/FillPatternShader.br"))
        .glsl_es(&glsl::FILL_PATTERN_ES),
};

pub static FILL_PATTERN_BUFFER: Program = Program {
    name: "FillPatternBufferShader",
    buffers: &[FILL_PATTERN_BUFFERS[0], FILL_PATTERN_BUFFERS[1], FILL_PATTERN_BUFFERS[2], ROW_BUFFER],
    textures: &[ProgramTexture::UNUSED, IMAGE],
    sources: FILL_PATTERN
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/FillPatternBufferShader.br")),
    ..FILL_PATTERN
};

pub static FILL_OUTLINE_PATTERN: Program = Program {
    name: "FillOutlinePatternShader",
    buffers: FILL_PATTERN_BUFFERS,
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[POS, FEATURE, FILL_ARC],
    instance_attributes: &[],
    textures: &[ROW_TEXTURE, IMAGE],
    properties: FILL_PATTERN_PROPERTIES,
    defines: DEFINES,
    // No MSL, as for `FILL_OUTLINE`.
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::FILL_OUTLINE_PATTERN)
        .hlsl(&hlsl::FILL_OUTLINE_PATTERN)
        .glsl(&glsl::FILL_OUTLINE_PATTERN)
        .spirv(mln_gfx::include_spirv!("../../spirv/FillOutlinePatternShader.br"))
        .glsl_es(&glsl::FILL_OUTLINE_PATTERN_ES),
};

pub static FILL_OUTLINE_PATTERN_BUFFER: Program = Program {
    name: "FillOutlinePatternBufferShader",
    buffers: &[FILL_PATTERN_BUFFERS[0], FILL_PATTERN_BUFFERS[1], FILL_PATTERN_BUFFERS[2], ROW_BUFFER],
    textures: &[ProgramTexture::UNUSED, IMAGE],
    sources: FILL_OUTLINE_PATTERN
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/FillOutlinePatternBufferShader.br")),
    ..FILL_OUTLINE_PATTERN
};

pub static FILL_OUTLINE_INSTANCED: Program = Program {
    name: "FillOutlineInstancedShader",
    buffers: FILL_OUTLINE_BUFFERS,
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[POS],
    instance_attributes: &[FEATURE, FILL_OUTLINE_POS, FILL_OUTLINE_END, FILL_OUTLINE_POS_ARC, FILL_OUTLINE_END_ARC],
    textures: &[ROW_TEXTURE],
    properties: FILL_OUTLINE_PROPERTIES,
    defines: DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::FILL_OUTLINE_INSTANCED)
        .msl(&msl::FILL_OUTLINE_INSTANCED)
        .hlsl(&hlsl::FILL_OUTLINE_INSTANCED)
        .glsl(&glsl::FILL_OUTLINE_INSTANCED)
        .spirv(mln_gfx::include_spirv!("../../spirv/FillOutlineInstancedShader.br"))
        .glsl_es(&glsl::FILL_OUTLINE_INSTANCED_ES),
};

pub static FILL_OUTLINE_INSTANCED_BUFFER: Program = Program {
    name: "FillOutlineInstancedBufferShader",
    buffers: &[FILL_OUTLINE_BUFFERS[0], FILL_OUTLINE_BUFFERS[1], ROW_BUFFER],
    textures: &[],
    sources: FILL_OUTLINE_INSTANCED
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/FillOutlineInstancedBufferShader.br")),
    ..FILL_OUTLINE_INSTANCED
};

/// The outlines of [`FILL_OUTLINE_INSTANCED`] as quads without vertex
/// attributes: a vertex reads its segment's ends and paint values from
/// storage buffers, by its index.
pub static FILL_OUTLINE_PULLED: Program = Program {
    name: "FillOutlinePulledShader",
    buffers: &[
        FILL_OUTLINE_BUFFERS[0],
        FILL_OUTLINE_BUFFERS[1],
        ProgramBuffer::vertices("outlineVertices", 0, VertexWord::Uint),
        ProgramBuffer::vertices("outlineEnds", 1, VertexWord::Uint),
        ProgramBuffer::vertices("featureRows", 2, VertexWord::Float4).only_in(Variants::PerVertex),
    ],
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[],
    instance_attributes: &[],
    textures: &[],
    properties: FILL_OUTLINE_PROPERTIES,
    defines: &["TILE_CLIP", "SOURCE_ROWS"],
    // No GL ES, whose vertex stages read no storage buffers.
    sources: Sources::NONE
        .vertex_prelude(&rows::BUFFER)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::FILL_OUTLINE_PULLED)
        .msl(&msl::FILL_OUTLINE_PULLED)
        .hlsl(&hlsl::FILL_OUTLINE_PULLED)
        .glsl(&glsl::FILL_OUTLINE_PULLED)
        .spirv(mln_gfx::include_spirv!("../../spirv/FillOutlinePulledShader.br")),
};

pub static FILL_OUTLINE_PATTERN_INSTANCED: Program = Program {
    name: "FillOutlinePatternInstancedShader",
    buffers: FILL_PATTERN_BUFFERS,
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[POS],
    instance_attributes: &[FEATURE, FILL_OUTLINE_POS, FILL_OUTLINE_END, FILL_OUTLINE_POS_ARC, FILL_OUTLINE_END_ARC],
    textures: &[ROW_TEXTURE, IMAGE],
    properties: FILL_PATTERN_PROPERTIES,
    defines: DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::FILL_OUTLINE_PATTERN_INSTANCED)
        .msl(&msl::FILL_OUTLINE_PATTERN_INSTANCED)
        .hlsl(&hlsl::FILL_OUTLINE_PATTERN_INSTANCED)
        .glsl(&glsl::FILL_OUTLINE_PATTERN_INSTANCED)
        .spirv(mln_gfx::include_spirv!("../../spirv/FillOutlinePatternInstancedShader.br"))
        .glsl_es(&glsl::FILL_OUTLINE_PATTERN_INSTANCED_ES),
};

pub static FILL_OUTLINE_PATTERN_INSTANCED_BUFFER: Program = Program {
    name: "FillOutlinePatternInstancedBufferShader",
    buffers: &[FILL_PATTERN_BUFFERS[0], FILL_PATTERN_BUFFERS[1], FILL_PATTERN_BUFFERS[2], ROW_BUFFER],
    textures: &[ProgramTexture::UNUSED, IMAGE],
    sources: FILL_OUTLINE_PATTERN_INSTANCED
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/FillOutlinePatternInstancedBufferShader.br")),
    ..FILL_OUTLINE_PATTERN_INSTANCED
};
