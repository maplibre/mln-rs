//! The symbols' programs.

use std::borrow::Cow;

use mln_engine::draw::ground::GROUND_DEPTH;
use mln_gfx::gfx_types::AttributeDataType::{Float, Float4, Short4, UShort2, UShort4};
use mln_gfx::shaders::program::{Attribute, Program, ProgramBuffer, ProgramTexture, Projection, Property, Stages};
use mln_gfx::shaders::source::Sources;

use super::ubo::{SymbolDrawableUBO, SymbolEvaluatedPropsUBO};
use super::{glsl, hlsl, msl, wgsl};

const SYMBOL_DRAWABLE: ProgramBuffer = ProgramBuffer::storage::<SymbolDrawableUBO>("drawableVector", Stages::Both);

const SYMBOL_BUFFERS: &[ProgramBuffer] =
    &[SYMBOL_DRAWABLE, ProgramBuffer::uniform::<SymbolEvaluatedPropsUBO>("props", 1, Stages::Both)];

const SYMBOL_POS_OFFSET: Attribute = Attribute::new("pos_offset", Short4);

const SYMBOL_DATA: Attribute = Attribute::new("data", UShort4);

const SYMBOL_PIXEL_OFFSET: Attribute = Attribute::new("pixeloffset", Short4);

const SYMBOL_PROJECTED_POS: Attribute = Attribute::new("projected_pos", Float4);

const SYMBOL_FADE_OPACITY: Attribute = Attribute::new("fade_opacity", Float);

const SYMBOL_OPACITY: Attribute = Attribute::new("opacity", Float);

const SYMBOL_FILL_COLOR: Attribute = Attribute::new("fill_color", Float4);

const SYMBOL_HALO_COLOR: Attribute = Attribute::new("halo_color", Float4);

const SYMBOL_HALO_WIDTH: Attribute = Attribute::new("halo_width", Float);

const SYMBOL_HALO_BLUR: Attribute = Attribute::new("halo_blur", Float);

/// The quad's origin in its atlas (`SymbolLayoutVertex::a4`).
const SYMBOL_TEX_ORIGIN: Attribute = Attribute::new("tex_origin", UShort2);

/// The symbol's `symbol-height-offset` (`SymbolLayoutVertex::a5`).
const SYMBOL_HEIGHT_OFFSET: Attribute = Attribute::new("height_offset", Float);

const SYMBOL_SDF_PROPERTIES: &[Property] = &[
    Property::new("opacity"),
    Property::new("fill_color"),
    Property::new("halo_color"),
    Property::new("halo_width"),
    Property::new("halo_blur"),
];

/// The glyphs' or icons' atlas.
const SYMBOL_TEXTURE: ProgramTexture = ProgramTexture::new("texture", Stages::Fragment);

pub static SYMBOL_ICON: Program = Program {
    name: Cow::Borrowed("SymbolIconShader"),
    // Only the icons' fragment stage reads the uniform block.
    buffers: Cow::Borrowed(&[
        SYMBOL_DRAWABLE,
        ProgramBuffer::uniform::<SymbolEvaluatedPropsUBO>("props", 1, Stages::Fragment),
    ]),
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: Cow::Borrowed(&[
        SYMBOL_POS_OFFSET,
        SYMBOL_DATA,
        SYMBOL_PIXEL_OFFSET,
        SYMBOL_PROJECTED_POS,
        SYMBOL_FADE_OPACITY,
        SYMBOL_OPACITY,
        SYMBOL_TEX_ORIGIN,
        SYMBOL_HEIGHT_OFFSET,
    ]),
    instance_attributes: Cow::Borrowed(&[]),
    textures: Cow::Borrowed(&[SYMBOL_TEXTURE, ProgramTexture::UNUSED, GROUND_DEPTH]),
    properties: Cow::Borrowed(&[Property::new("opacity")]),
    defines: &[],
    sources: Sources::builder()
        .wgsl(&wgsl::SYMBOL_ICON)
        .msl(&msl::SYMBOL_ICON)
        .hlsl(&hlsl::SYMBOL_ICON)
        .glsl(&glsl::SYMBOL_ICON)
        .spirv(mln_gfx::include_spirv!("../../spirv/SymbolIconShader.br"))
        .glsl_es(&glsl::SYMBOL_ICON_ES)
        .build(),
};

pub static SYMBOL_SDF: Program = Program {
    name: Cow::Borrowed("SymbolSDFShader"),
    buffers: Cow::Borrowed(SYMBOL_BUFFERS),
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: Cow::Borrowed(&[
        SYMBOL_POS_OFFSET,
        SYMBOL_DATA,
        SYMBOL_PIXEL_OFFSET,
        SYMBOL_PROJECTED_POS,
        SYMBOL_FADE_OPACITY,
        SYMBOL_FILL_COLOR,
        SYMBOL_HALO_COLOR,
        SYMBOL_OPACITY,
        SYMBOL_HALO_WIDTH,
        SYMBOL_HALO_BLUR,
        SYMBOL_TEX_ORIGIN,
        SYMBOL_HEIGHT_OFFSET,
    ]),
    instance_attributes: Cow::Borrowed(&[]),
    textures: Cow::Borrowed(&[SYMBOL_TEXTURE, ProgramTexture::UNUSED, GROUND_DEPTH]),
    properties: Cow::Borrowed(SYMBOL_SDF_PROPERTIES),
    defines: &[],
    sources: Sources::builder()
        .wgsl(&wgsl::SYMBOL_SDF)
        .msl(&msl::SYMBOL_SDF)
        .hlsl(&hlsl::SYMBOL_SDF)
        .glsl(&glsl::SYMBOL_SDF)
        .spirv(mln_gfx::include_spirv!("../../spirv/SymbolSDFShader.br"))
        .glsl_es(&glsl::SYMBOL_SDF_ES)
        .build(),
};

pub static SYMBOL_TEXT_AND_ICON: Program = Program {
    name: Cow::Borrowed("SymbolTextAndIconShader"),
    buffers: Cow::Borrowed(SYMBOL_BUFFERS),
    paint_params: Some(Stages::Both),
    projection: Projection::PerDraw,
    clip_layer_depth: true,
    attributes: Cow::Borrowed(&[
        SYMBOL_POS_OFFSET,
        SYMBOL_DATA,
        SYMBOL_PROJECTED_POS,
        SYMBOL_FADE_OPACITY,
        SYMBOL_FILL_COLOR,
        SYMBOL_HALO_COLOR,
        SYMBOL_OPACITY,
        SYMBOL_HALO_WIDTH,
        SYMBOL_HALO_BLUR,
        SYMBOL_TEX_ORIGIN,
        SYMBOL_HEIGHT_OFFSET,
    ]),
    instance_attributes: Cow::Borrowed(&[]),
    textures: Cow::Borrowed(&[SYMBOL_TEXTURE, ProgramTexture::new("texture_icon", Stages::Fragment), GROUND_DEPTH]),
    properties: Cow::Borrowed(SYMBOL_SDF_PROPERTIES),
    defines: &[],
    sources: Sources::builder()
        .wgsl(&wgsl::SYMBOL_TEXT_AND_ICON)
        .msl(&msl::SYMBOL_TEXT_AND_ICON)
        .hlsl(&hlsl::SYMBOL_TEXT_AND_ICON)
        .glsl(&glsl::SYMBOL_TEXT_AND_ICON)
        .spirv(mln_gfx::include_spirv!("../../spirv/SymbolTextAndIconShader.br"))
        .glsl_es(&glsl::SYMBOL_TEXT_AND_ICON_ES)
        .build(),
};
