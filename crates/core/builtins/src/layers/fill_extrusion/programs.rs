//! The fill extrusions' programs.
//!
//! A draw reads each paint value from the layer's block, or, where it varies
//! by feature, from the row of its extrusion's feature
//! ([`mln_engine::draw::rows`]), at the offset its key's row layout gives.
//! Each program reads the rows from a texture, of a
//! texel per four words, and has a twin, `*_ROW_BUFFER`, that reads them from
//! a storage buffer, on a device that binds vertex buffers. Each bucket
//! vertex holds its feature's row, which the roofs read per vertex, the
//! instanced walls per instance, the walls' own quads per corner and the
//! pulled walls by index: in a word of its own (`feature`) in the variants
//! of [`FEATURE_WORD_DEFINE`], and else in place of the edge distance
//! (`decimals_ed.y`), which only the patterns read.

use mln_engine::draw::POS;
use mln_engine::draw::ground::GROUND_HEIGHT;
use mln_engine::draw::rows::{FEATURE_ROWS_TEXTURE, feature_rows_buffer};
use mln_gfx::gfx_types::AttributeDataType::{Short2, UInt, UShort2};
use mln_gfx::shaders::program::{
    Attribute, Program, ProgramBuffer, ProgramTexture, Projection, Stages, Variants, VertexWord,
};
use mln_gfx::shaders::source::Sources;

use super::elevation::ELEVATION_COLOR_DEFINE;
use super::ubo::{FillExtrusionDrawableUBO, FillExtrusionPropsUBO, FillExtrusionTilePropsUBO};
use super::{glsl, msl, wgsl};
use crate::shaders::IMAGE;

/// The define of the variants whose bucket's vertices hold their features'
/// rows in a word of their own (`FillExtrusionRowVertex`): the pulled walls'
/// are three words long rather than two.
pub const FEATURE_WORD_DEFINE: &str = "FEATURE_WORD";

/// The fill extrusions' buffers. The uniform block is at slot 1, which
/// leaves slot 0 for the pattern's tiles. The fragment stages read the
/// uniform block too: the patterns', and those of the variants that color by
/// elevation, which light each fragment.
const FILL_EXTRUSION_DRAWABLE: ProgramBuffer =
    ProgramBuffer::storage::<FillExtrusionDrawableUBO>("drawableVector", Stages::Vertex);

const FILL_EXTRUSION_PROPS: ProgramBuffer = ProgramBuffer::uniform::<FillExtrusionPropsUBO>("props", 1, Stages::Both);

const FILL_EXTRUSION_TILE_PROPS: ProgramBuffer =
    ProgramBuffer::storage::<FillExtrusionTilePropsUBO>("tilePropsVector", Stages::Both);

const FILL_EXTRUSION_BUFFERS: &[ProgramBuffer] = &[FILL_EXTRUSION_DRAWABLE, FILL_EXTRUSION_PROPS];

const FILL_EXTRUSION_ROW_BUFFERS: &[ProgramBuffer] =
    &[FILL_EXTRUSION_DRAWABLE, FILL_EXTRUSION_PROPS, feature_rows_buffer(0)];

const FILL_EXTRUSION_PATTERN_BUFFERS: &[ProgramBuffer] =
    &[FILL_EXTRUSION_DRAWABLE, FILL_EXTRUSION_TILE_PROPS, FILL_EXTRUSION_PROPS];

const FILL_EXTRUSION_PATTERN_ROW_BUFFERS: &[ProgramBuffer] =
    &[FILL_EXTRUSION_DRAWABLE, FILL_EXTRUSION_TILE_PROPS, FILL_EXTRUSION_PROPS, feature_rows_buffer(0)];

/// The runs of colors by elevation ([`super::elevation`]), which the variants
/// that color by elevation read.
pub(crate) const ELEVATION_COLORS: ProgramTexture =
    ProgramTexture::texels("elevation_colors", Stages::Fragment).only_in(Variants::Defined(ELEVATION_COLOR_DEFINE));

/// The plain programs' textures: the runs of colors by elevation, then the
/// rows, which the twins that read them from a buffer leave out.
const FILL_EXTRUSION_TEXTURES: &[ProgramTexture] = &[ELEVATION_COLORS, FEATURE_ROWS_TEXTURE];

/// The pattern programs' textures, as [`FILL_EXTRUSION_TEXTURES`].
const FILL_EXTRUSION_PATTERN_TEXTURES: &[ProgramTexture] = &[IMAGE, FEATURE_ROWS_TEXTURE];

const FILL_EXTRUSION_DECIMALS_ED: Attribute = Attribute::new("decimals_ed", UShort2);

/// The row of a vertex's feature, where it has a word of its own.
const FEATURE: Attribute = Attribute::new("feature", UInt).only_in(Variants::Defined(FEATURE_WORD_DEFINE));

/// A wall instance's outline vertex, and the outline vertex after it.
const FILL_EXTRUSION_OUTLINE_POS: Attribute = Attribute::new("outline_pos", Short2);

const FILL_EXTRUSION_NEXT_OUTLINE_POS: Attribute = Attribute::new("next_outline_pos", Short2);

const FILL_EXTRUSION_NEXT_DECIMALS_ED: Attribute = Attribute::new("next_decimals_ed", UShort2);

/// The roofs' attributes: a bucket vertex, its feature's row, and over
/// terrain, the height of the ground under it.
const ROOF_ATTRIBUTES: &[Attribute] = &[POS, FILL_EXTRUSION_DECIMALS_ED, FEATURE, GROUND_HEIGHT];

/// The instanced walls' instance attributes: the outline vertex, its
/// feature's row, and the next outline vertex.
const WALL_INSTANCE_ATTRIBUTES: &[Attribute] = &[
    FILL_EXTRUSION_OUTLINE_POS,
    FILL_EXTRUSION_DECIMALS_ED,
    FEATURE,
    FILL_EXTRUSION_NEXT_OUTLINE_POS,
    FILL_EXTRUSION_NEXT_DECIMALS_ED,
    GROUND_HEIGHT,
];

/// The attributes of the walls whose quads are in the vertex buffer: the
/// corner, then those of [`WALL_INSTANCE_ATTRIBUTES`] per vertex.
const WALL_QUAD_ATTRIBUTES: &[Attribute] = &[
    POS,
    FILL_EXTRUSION_OUTLINE_POS,
    FILL_EXTRUSION_DECIMALS_ED,
    FEATURE,
    FILL_EXTRUSION_NEXT_OUTLINE_POS,
    FILL_EXTRUSION_NEXT_DECIMALS_ED,
    GROUND_HEIGHT,
];

const ROOFS: Program = Program {
    name: "FillExtrusionShader",
    buffers: FILL_EXTRUSION_BUFFERS,
    paint_params: None,
    projection: Projection::PerDraw,
    clip_layer_depth: false,
    attributes: ROOF_ATTRIBUTES,
    instance_attributes: &[],
    textures: FILL_EXTRUSION_TEXTURES,
    properties: &[],
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION)
        .msl(&msl::FILL_EXTRUSION)
        .glsl(&glsl::FILL_EXTRUSION)
        .glsl_es(&glsl::FILL_EXTRUSION_ES),
};

/// The roofs.
pub static FILL_EXTRUSION: Program = ROOFS;

/// [`FILL_EXTRUSION`], reading the rows from a storage buffer.
pub static FILL_EXTRUSION_ROW_BUFFER: Program = Program {
    name: "FillExtrusionRowBufferShader",
    buffers: FILL_EXTRUSION_ROW_BUFFERS,
    textures: &[ELEVATION_COLORS],
    // No GL ES, whose vertex stages read no storage buffers.
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_ROW_BUFFER)
        .msl(&msl::FILL_EXTRUSION_ROW_BUFFER)
        .glsl(&glsl::FILL_EXTRUSION_ROW_BUFFER),
    ..ROOFS
};

const WALLS: Program = Program {
    name: "FillExtrusionInstancedShader",
    buffers: FILL_EXTRUSION_BUFFERS,
    paint_params: None,
    projection: Projection::PerDraw,
    clip_layer_depth: false,
    attributes: &[POS],
    instance_attributes: WALL_INSTANCE_ATTRIBUTES,
    textures: FILL_EXTRUSION_TEXTURES,
    properties: &[],
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_INSTANCED)
        .msl(&msl::FILL_EXTRUSION_INSTANCED)
        .glsl(&glsl::FILL_EXTRUSION_INSTANCED)
        .glsl_es(&glsl::FILL_EXTRUSION_INSTANCED_ES),
};

/// The walls, as instances of one quad, an outline vertex each.
pub static FILL_EXTRUSION_INSTANCED: Program = WALLS;

/// [`FILL_EXTRUSION_INSTANCED`], reading the rows from a storage buffer.
pub static FILL_EXTRUSION_INSTANCED_ROW_BUFFER: Program = Program {
    name: "FillExtrusionInstancedRowBufferShader",
    buffers: FILL_EXTRUSION_ROW_BUFFERS,
    textures: &[ELEVATION_COLORS],
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_INSTANCED_ROW_BUFFER)
        .msl(&msl::FILL_EXTRUSION_INSTANCED_ROW_BUFFER)
        .glsl(&glsl::FILL_EXTRUSION_INSTANCED_ROW_BUFFER),
    ..WALLS
};

const WALL_QUADS: Program = Program {
    name: "FillExtrusionWallShader",
    buffers: FILL_EXTRUSION_BUFFERS,
    paint_params: None,
    projection: Projection::PerDraw,
    clip_layer_depth: false,
    attributes: WALL_QUAD_ATTRIBUTES,
    instance_attributes: &[],
    textures: FILL_EXTRUSION_TEXTURES,
    properties: &[],
    // The instanced walls' text with every attribute per vertex. No MSL:
    // Metal leaves out the walls of devices that rasterize on the CPU.
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_INSTANCED)
        .glsl(&glsl::FILL_EXTRUSION_INSTANCED)
        .glsl_es(&glsl::FILL_EXTRUSION_INSTANCED_ES),
};

/// The walls of [`FILL_EXTRUSION_INSTANCED`] with every attribute per
/// vertex, for walls whose quads are in the vertex buffer.
pub static FILL_EXTRUSION_WALL: Program = WALL_QUADS;

/// [`FILL_EXTRUSION_WALL`], reading the rows from a storage buffer.
pub static FILL_EXTRUSION_WALL_ROW_BUFFER: Program = Program {
    name: "FillExtrusionWallRowBufferShader",
    buffers: FILL_EXTRUSION_ROW_BUFFERS,
    textures: &[ELEVATION_COLORS],
    // The MSL, which reads the same inputs per vertex as per instance,
    // stands in for GL ES, which has no storage buffers: Metal leaves the
    // walls out too.
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_INSTANCED_ROW_BUFFER)
        .msl(&msl::FILL_EXTRUSION_INSTANCED_ROW_BUFFER)
        .glsl(&glsl::FILL_EXTRUSION_INSTANCED_ROW_BUFFER),
    ..WALL_QUADS
};

/// The walls of [`FILL_EXTRUSION_INSTANCED`] as quads without vertex
/// attributes: a vertex reads its wall's outline vertices, with their
/// feature's row, from the bucket's vertices, and the row from the rows, as
/// storage buffers, by its index. It exists only where a device binds
/// vertex buffers, so it reads the rows from a buffer alone.
pub static FILL_EXTRUSION_PULLED: Program = Program {
    name: "FillExtrusionPulledShader",
    buffers: &[
        FILL_EXTRUSION_DRAWABLE,
        FILL_EXTRUSION_PROPS,
        ProgramBuffer::vertices("wallVertices", 0, VertexWord::Uint),
        feature_rows_buffer(1),
        ProgramBuffer::vertices("wallHeights", 2, VertexWord::Float).only_in(Variants::Standing),
    ],
    paint_params: None,
    projection: Projection::PerDraw,
    clip_layer_depth: false,
    attributes: &[],
    instance_attributes: &[],
    textures: &[ELEVATION_COLORS],
    properties: &[],
    // No GL ES, whose vertex stages read no storage buffers.
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_PULLED)
        .msl(&msl::FILL_EXTRUSION_PULLED)
        .glsl(&glsl::FILL_EXTRUSION_PULLED),
};

const PATTERN_ROOFS: Program = Program {
    name: "FillExtrusionPatternShader",
    buffers: FILL_EXTRUSION_PATTERN_BUFFERS,
    paint_params: None,
    projection: Projection::PerDraw,
    clip_layer_depth: false,
    attributes: ROOF_ATTRIBUTES,
    instance_attributes: &[],
    textures: FILL_EXTRUSION_PATTERN_TEXTURES,
    properties: &[],
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_PATTERN)
        .msl(&msl::FILL_EXTRUSION_PATTERN)
        .glsl(&glsl::FILL_EXTRUSION_PATTERN)
        .glsl_es(&glsl::FILL_EXTRUSION_PATTERN_ES),
};

/// The pattern roofs.
pub static FILL_EXTRUSION_PATTERN: Program = PATTERN_ROOFS;

/// [`FILL_EXTRUSION_PATTERN`], reading the rows from a storage buffer.
pub static FILL_EXTRUSION_PATTERN_ROW_BUFFER: Program = Program {
    name: "FillExtrusionPatternRowBufferShader",
    buffers: FILL_EXTRUSION_PATTERN_ROW_BUFFERS,
    textures: &[IMAGE],
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_PATTERN_ROW_BUFFER)
        .msl(&msl::FILL_EXTRUSION_PATTERN_ROW_BUFFER)
        .glsl(&glsl::FILL_EXTRUSION_PATTERN_ROW_BUFFER),
    ..PATTERN_ROOFS
};

const PATTERN_WALLS: Program = Program {
    name: "FillExtrusionPatternInstancedShader",
    buffers: FILL_EXTRUSION_PATTERN_BUFFERS,
    paint_params: None,
    projection: Projection::PerDraw,
    clip_layer_depth: false,
    attributes: &[POS],
    instance_attributes: WALL_INSTANCE_ATTRIBUTES,
    textures: FILL_EXTRUSION_PATTERN_TEXTURES,
    properties: &[],
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_PATTERN_INSTANCED)
        .msl(&msl::FILL_EXTRUSION_PATTERN_INSTANCED)
        .glsl(&glsl::FILL_EXTRUSION_PATTERN_INSTANCED)
        .glsl_es(&glsl::FILL_EXTRUSION_PATTERN_INSTANCED_ES),
};

/// The pattern walls, as [`FILL_EXTRUSION_INSTANCED`].
pub static FILL_EXTRUSION_PATTERN_INSTANCED: Program = PATTERN_WALLS;

/// [`FILL_EXTRUSION_PATTERN_INSTANCED`], reading the rows from a storage
/// buffer.
pub static FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER: Program = Program {
    name: "FillExtrusionPatternInstancedRowBufferShader",
    buffers: FILL_EXTRUSION_PATTERN_ROW_BUFFERS,
    textures: &[IMAGE],
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER)
        .msl(&msl::FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER)
        .glsl(&glsl::FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER),
    ..PATTERN_WALLS
};

const PATTERN_WALL_QUADS: Program = Program {
    name: "FillExtrusionPatternWallShader",
    buffers: FILL_EXTRUSION_PATTERN_BUFFERS,
    paint_params: None,
    projection: Projection::PerDraw,
    clip_layer_depth: false,
    attributes: WALL_QUAD_ATTRIBUTES,
    instance_attributes: &[],
    textures: FILL_EXTRUSION_PATTERN_TEXTURES,
    properties: &[],
    // As `FILL_EXTRUSION_WALL`.
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_PATTERN_INSTANCED)
        .glsl(&glsl::FILL_EXTRUSION_PATTERN_INSTANCED)
        .glsl_es(&glsl::FILL_EXTRUSION_PATTERN_INSTANCED_ES),
};

/// [`FILL_EXTRUSION_WALL`] of the pattern walls.
pub static FILL_EXTRUSION_PATTERN_WALL: Program = PATTERN_WALL_QUADS;

/// [`FILL_EXTRUSION_PATTERN_WALL`], reading the rows from a storage buffer.
pub static FILL_EXTRUSION_PATTERN_WALL_ROW_BUFFER: Program = Program {
    name: "FillExtrusionPatternWallRowBufferShader",
    buffers: FILL_EXTRUSION_PATTERN_ROW_BUFFERS,
    textures: &[IMAGE],
    // As `FILL_EXTRUSION_WALL_ROW_BUFFER`.
    sources: Sources::NONE
        .wgsl(&wgsl::FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER)
        .msl(&msl::FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER)
        .glsl(&glsl::FILL_EXTRUSION_PATTERN_INSTANCED_ROW_BUFFER),
    ..PATTERN_WALL_QUADS
};
