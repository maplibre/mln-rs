//! The lines' programs.

use mln_gfx::gfx_types::AttributeDataType::{Byte2, Float2, Short2, UByte4, UInt};
use mln_gfx::shaders::block::UniformBlock;
use mln_gfx::shaders::program::{
    Attribute, Define, Program, ProgramBuffer, ProgramTexture, Projection, Property, Stages, Variants, VertexWord,
};
use mln_gfx::shaders::source::Sources;

use super::ubo::{
    LineDrawableUBO, LineDrawableUnionUBO, LineEvaluatedPropsUBO, LineGradientDrawableUBO, LinePatternDrawableUBO,
    LinePatternTilePropsUBO, LineSDFDrawableUBO, LineSDFTilePropsUBO, LineTilePropsUnionUBO,
};
use super::{glsl, hlsl, msl, wgsl};
use crate::layers::rows;
use crate::shaders::IMAGE;

/// The define of the line programs' variants that clip to their tile.
pub(crate) const TILE_CLIP: Define = LINE.define("TILE_CLIP");

/// A line program's buffer of draws, of `T`s: the draws of a layer's line
/// programs write one buffer of draws and one of tiles.
const fn line_drawable<T: UniformBlock>() -> ProgramBuffer {
    ProgramBuffer::union_storage::<T, LineDrawableUnionUBO>("drawableVector", Stages::Vertex)
}

/// A line program's buffer of tiles, of `T`s.
const fn line_tile_props<T: UniformBlock>() -> ProgramBuffer {
    ProgramBuffer::union_storage::<T, LineTilePropsUnionUBO>("tilePropsVector", Stages::Fragment)
}

const LINE_PROPS: ProgramBuffer = ProgramBuffer::uniform::<LineEvaluatedPropsUBO>("props", 0, Stages::Both);

/// A vertex's doubled position with its round and up flags in the low bits.
const LINE_POS_NORMAL: Attribute = Attribute::new("pos_normal", Short2);

/// A vertex's extrusion and distance along the line.
const LINE_DATA: Attribute = Attribute::new("data", UByte4);

/// The direction `line-offset` moves a vertex in.
const LINE_OFFSET_NORMAL: Attribute = Attribute::new("offset_normal", Byte2);

/// A vertex's progress along its clipped line, and the row of the tile's
/// color ramp that covers the clipped line.
const LINE_PROGRESS: Attribute = Attribute::new("progress", Float2);

const FEATURE: Attribute = Attribute::new("feature", UInt).only_in(Variants::PerVertex);
const ROW_TEXTURE: ProgramTexture = ProgramTexture::texels("feature_rows", Stages::Vertex).only_in(Variants::PerVertex);
const ROW_BUFFER: ProgramBuffer =
    ProgramBuffer::vertices("featureRows", 0, VertexWord::Float).only_in(Variants::PerVertex);
const DEFINES: &[&str] = &["TILE_CLIP", "SOURCE_ROWS"];
pub(crate) const SOURCE_ROWS: Define = LINE.define("SOURCE_ROWS");

pub static LINE: Program = Program {
    name: "LineShader",
    buffers: &[line_drawable::<LineDrawableUBO>(), LINE_PROPS],
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[LINE_POS_NORMAL, LINE_DATA, LINE_OFFSET_NORMAL, FEATURE],
    instance_attributes: &[],
    textures: &[ProgramTexture::UNUSED, ProgramTexture::UNUSED, ROW_TEXTURE],
    properties: &[
        Property::new("color"),
        Property::new("blur"),
        Property::new("opacity"),
        Property::new("gapwidth"),
        Property::new("offset"),
        Property::new("width"),
    ],
    defines: DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::LINE)
        .msl(&msl::LINE)
        .hlsl(&hlsl::LINE)
        .glsl(&glsl::LINE)
        .spirv(mln_gfx::include_spirv!("../../spirv/LineShader.br"))
        .glsl_es(&glsl::LINE_ES),
};

pub static LINE_BUFFER: Program = Program {
    name: "LineBufferShader",
    buffers: &[line_drawable::<LineDrawableUBO>(), LINE_PROPS, ROW_BUFFER],
    textures: &[],
    sources: LINE
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/LineBufferShader.br")),
    ..LINE
};

pub static LINE_GRADIENT: Program = Program {
    name: "LineGradientShader",
    buffers: &[line_drawable::<LineGradientDrawableUBO>(), LINE_PROPS],
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[LINE_POS_NORMAL, LINE_DATA, LINE_OFFSET_NORMAL, LINE_PROGRESS, FEATURE],
    instance_attributes: &[],
    textures: &[IMAGE, ProgramTexture::UNUSED, ROW_TEXTURE],
    properties: &[
        Property::new("blur"),
        Property::new("opacity"),
        Property::new("gapwidth"),
        Property::new("offset"),
        Property::new("width"),
    ],
    defines: DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::LINE_GRADIENT)
        .msl(&msl::LINE_GRADIENT)
        .hlsl(&hlsl::LINE_GRADIENT)
        .glsl(&glsl::LINE_GRADIENT)
        .spirv(mln_gfx::include_spirv!("../../spirv/LineGradientShader.br"))
        .glsl_es(&glsl::LINE_GRADIENT_ES),
};

pub static LINE_GRADIENT_BUFFER: Program = Program {
    name: "LineGradientBufferShader",
    buffers: &[line_drawable::<LineGradientDrawableUBO>(), LINE_PROPS, ROW_BUFFER],
    textures: &[IMAGE],
    sources: LINE_GRADIENT
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/LineGradientBufferShader.br")),
    ..LINE_GRADIENT
};

pub static LINE_PATTERN: Program = Program {
    name: "LinePatternShader",
    buffers: &[line_drawable::<LinePatternDrawableUBO>(), line_tile_props::<LinePatternTilePropsUBO>(), LINE_PROPS],
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[LINE_POS_NORMAL, LINE_DATA, LINE_OFFSET_NORMAL, FEATURE],
    instance_attributes: &[],
    textures: &[IMAGE, ProgramTexture::UNUSED, ROW_TEXTURE],
    properties: &[
        Property::new("blur"),
        Property::new("opacity"),
        Property::new("gapwidth"),
        Property::new("offset"),
        Property::new("width"),
        Property::new("pattern_from"),
        Property::new("pattern_to"),
    ],
    defines: DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::LINE_PATTERN)
        .msl(&msl::LINE_PATTERN)
        .hlsl(&hlsl::LINE_PATTERN)
        .glsl(&glsl::LINE_PATTERN)
        .spirv(mln_gfx::include_spirv!("../../spirv/LinePatternShader.br"))
        .glsl_es(&glsl::LINE_PATTERN_ES),
};

pub static LINE_PATTERN_BUFFER: Program = Program {
    name: "LinePatternBufferShader",
    buffers: &[
        line_drawable::<LinePatternDrawableUBO>(),
        line_tile_props::<LinePatternTilePropsUBO>(),
        LINE_PROPS,
        ROW_BUFFER,
    ],
    textures: &[IMAGE],
    sources: LINE_PATTERN
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/LinePatternBufferShader.br")),
    ..LINE_PATTERN
};

pub static LINE_SDF: Program = Program {
    name: "LineSDFShader",
    buffers: &[line_drawable::<LineSDFDrawableUBO>(), line_tile_props::<LineSDFTilePropsUBO>(), LINE_PROPS],
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[LINE_POS_NORMAL, LINE_DATA, LINE_OFFSET_NORMAL, FEATURE],
    instance_attributes: &[],
    textures: &[IMAGE, ProgramTexture::UNUSED, ROW_TEXTURE],
    properties: &[
        Property::new("color"),
        Property::new("blur"),
        Property::new("opacity"),
        Property::new("gapwidth"),
        Property::new("offset"),
        Property::new("width"),
        Property::new("floorwidth"),
        Property::new("dasharray"),
    ],
    defines: DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::LINE_SDF)
        .msl(&msl::LINE_SDF)
        .hlsl(&hlsl::LINE_SDF)
        .glsl(&glsl::LINE_SDF)
        .spirv(mln_gfx::include_spirv!("../../spirv/LineSDFShader.br"))
        .glsl_es(&glsl::LINE_SDF_ES),
};

pub static LINE_SDF_BUFFER: Program = Program {
    name: "LineSDFBufferShader",
    buffers: &[line_drawable::<LineSDFDrawableUBO>(), line_tile_props::<LineSDFTilePropsUBO>(), LINE_PROPS, ROW_BUFFER],
    textures: &[IMAGE],
    sources: LINE_SDF
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/LineSDFBufferShader.br")),
    ..LINE_SDF
};

pub static LINE_GRADIENT_SDF: Program = Program {
    name: "LineGradientSDFShader",
    buffers: &[line_drawable::<LineSDFDrawableUBO>(), line_tile_props::<LineSDFTilePropsUBO>(), LINE_PROPS],
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: &[LINE_POS_NORMAL, LINE_DATA, LINE_OFFSET_NORMAL, LINE_PROGRESS, FEATURE],
    instance_attributes: &[],
    textures: &[IMAGE, ProgramTexture::new("image_dash", Stages::Fragment), ROW_TEXTURE],
    properties: &[
        Property::new("blur"),
        Property::new("opacity"),
        Property::new("gapwidth"),
        Property::new("offset"),
        Property::new("width"),
        Property::new("floorwidth"),
        Property::new("dasharray"),
    ],
    defines: DEFINES,
    sources: Sources::NONE
        .vertex_prelude(&rows::TEXTURE)
        .defines(&["SOURCE_ROWS"])
        .wgsl(&wgsl::LINE_GRADIENT_SDF)
        .msl(&msl::LINE_GRADIENT_SDF)
        .hlsl(&hlsl::LINE_GRADIENT_SDF)
        .glsl(&glsl::LINE_GRADIENT_SDF)
        .spirv(mln_gfx::include_spirv!("../../spirv/LineGradientSDFShader.br"))
        .glsl_es(&glsl::LINE_GRADIENT_SDF_ES),
};

pub static LINE_GRADIENT_SDF_BUFFER: Program = Program {
    name: "LineGradientSDFBufferShader",
    buffers: &[line_drawable::<LineSDFDrawableUBO>(), line_tile_props::<LineSDFTilePropsUBO>(), LINE_PROPS, ROW_BUFFER],
    textures: &[IMAGE, ProgramTexture::new("image_dash", Stages::Fragment)],
    sources: LINE_GRADIENT_SDF
        .sources
        .vertex_prelude(&rows::BUFFER)
        .without_glsl_es()
        .spirv(mln_gfx::include_spirv!("../../spirv/LineGradientSDFBufferShader.br")),
    ..LINE_GRADIENT_SDF
};
