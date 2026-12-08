//! Registration and shader program descriptor schemas (`HOST_OP_REGISTER_*`,
//! `HOST_OP_PROGRAM_CREATE`).
//!
//! Rust plugins (`mln_plugin_c`) encode these in the compact binary `mln_wire`
//! format via [`crate::encode_descriptor`]. On native targets, hand-written C
//! plugins and tests may also pass UTF-8 JSON objects, so fields carry
//! `#[serde(default)]` values when compiled for non-Wasm targets.

use mln_wire::Wire;
#[cfg(not(target_family = "wasm"))]
use serde::{Deserialize, Serialize};

/// Earth's mean radius in meters (IUGG), default for [`DistanceMetricJson`].
pub const MEAN_EARTH_RADIUS_M: f64 = 6_371_008.8;

#[cfg(not(target_family = "wasm"))]
const fn default_meters_per_unit() -> f64 {
    1.0
}

// ---------------------------------------------------------------------------
// Layer registration (`HOST_OP_REGISTER_LAYER`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum LayerInputJson {
    #[default]
    Frame,
    ViewportTiles,
    GeometryTiles,
    RasterTiles,
    RasterDemTiles,
    SourceTiles,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum TileOrderJson {
    #[default]
    ById,
    ByY,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum TerrainModeJson {
    #[default]
    Flat,
    Stands,
    StandsHidingBehindGround,
    Drapes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum PropertyScopeJson {
    #[default]
    Paint,
    Layout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum ResourceUseFlagJson {
    Draw,
    Layout,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(tag = "type", rename_all = "snake_case"))]
pub enum PropertyDefaultJson {
    Float {
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        value: f32,
    },
    Bool {
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        value: bool,
    },
    Color {
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        r: f32,
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        g: f32,
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        b: f32,
        #[cfg_attr(not(target_family = "wasm"), serde(default = "default_alpha"))]
        a: f32,
    },
    Vec2 {
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        x: f32,
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        y: f32,
    },
    LatLng {
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        latitude: f64,
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        longitude: f64,
    },
    RotationDegrees {
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        value: f32,
    },
    String {
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        value: String,
    },
    Enum {
        variants: Vec<String>,
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        default_index: u32,
    },
    Resource {
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        default_url: String,
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        usage: Vec<ResourceUseFlagJson>,
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        kind: u32,
    },
}

impl Wire for PropertyDefaultJson {
    fn write(&self, w: &mut mln_wire::Writer<'_>) {
        let tag = match self {
            Self::Float { .. } => 0,
            Self::Bool { .. } => 1,
            Self::Color { .. } => 2,
            Self::Vec2 { .. } => 3,
            Self::LatLng { .. } => 4,
            Self::RotationDegrees { .. } => 5,
            Self::String { .. } => 6,
            Self::Enum { .. } => 7,
            Self::Resource { .. } => 8,
        };
        mln_wire::write_tag(w, tag);
        match self {
            Self::Float { value } | Self::RotationDegrees { value } => value.write(w),
            Self::Bool { value } => value.write(w),
            Self::Color { r, g, b, a } => [*r, *g, *b, *a].write(w),
            Self::Vec2 { x, y } => [*x, *y].write(w),
            Self::LatLng { latitude, longitude } => [*latitude, *longitude].write(w),
            Self::String { value } => value.write(w),
            Self::Enum { variants, default_index } => {
                variants.write(w);
                default_index.write(w);
            }
            Self::Resource { default_url, usage, kind } => {
                default_url.write(w);
                usage.write(w);
                kind.write(w);
            }
        }
    }

    fn read(r: &mut mln_wire::Reader<'_>) -> Option<Self> {
        let tag = r.tag()?;
        Some(match tag {
            0 => Self::Float { value: f32::read(r)? },
            1 => Self::Bool { value: bool::read(r)? },
            2 => {
                let [r, g, b, a] = <[f32; 4]>::read(r)?;
                Self::Color { r, g, b, a }
            }
            3 => {
                let [x, y] = <[f32; 2]>::read(r)?;
                Self::Vec2 { x, y }
            }
            4 => {
                let [latitude, longitude] = <[f64; 2]>::read(r)?;
                Self::LatLng { latitude, longitude }
            }
            5 => Self::RotationDegrees { value: f32::read(r)? },
            6 => Self::String { value: String::read(r)? },
            7 => Self::Enum { variants: Vec::<String>::read(r)?, default_index: u32::read(r)? },
            8 => Self::Resource {
                default_url: String::read(r)?,
                usage: Vec::<ResourceUseFlagJson>::read(r)?,
                kind: u32::read(r)?,
            },
            _ => return r.fail_tag(),
        })
    }
}

impl Default for PropertyDefaultJson {
    fn default() -> Self {
        Self::Float { value: 0.0 }
    }
}

#[cfg(not(target_family = "wasm"))]
const fn default_alpha() -> f32 {
    1.0
}

impl PropertyDefaultJson {
    /// Whether paint properties with this default transition by default.
    #[must_use]
    pub const fn default_transitions(&self) -> bool {
        matches!(
            self,
            Self::Float { .. }
                | Self::Color { .. }
                | Self::Vec2 { .. }
                | Self::LatLng { .. }
                | Self::RotationDegrees { .. }
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct PropertyDescJson {
    pub name: String,
    pub scope: PropertyScopeJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub data_driven: bool,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub paint_lays_out: bool,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub attribute_name: String,
    pub default: PropertyDefaultJson,
    /// When `None`, defaults to `default.default_transitions()` for paint
    /// properties and `false` for layout properties.
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub transitions: Option<bool>,
}

impl PropertyDescJson {
    #[must_use]
    pub const fn effective_transitions(&self) -> bool {
        match self.transitions {
            Some(v) => v,
            None => matches!(self.scope, PropertyScopeJson::Paint) && self.default.default_transitions(),
        }
    }
}

/// Static descriptor for `HOST_OP_REGISTER_LAYER`.
#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct LayerDescJson {
    pub name: String,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub input: LayerInputJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub tile_order: TileOrderJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub terrain_mode: TerrainModeJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub is_volume: bool,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub properties: Vec<PropertyDescJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub reports_content_elevation: bool,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub reads_style_images: bool,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub participates_in_placement: bool,
}

// ---------------------------------------------------------------------------
// Shader program creation (`HOST_OP_PROGRAM_CREATE`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum ShaderStagesJson {
    #[default]
    Vertex,
    Fragment,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum ProjectionModeJson {
    #[default]
    None,
    PerDraw,
    Own,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum VariantsJson {
    #[default]
    All,
    Standing,
    PerVertex,
    Defined(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum BlockMemberTypeJson {
    #[default]
    Float,
    Int,
    Uint,
    Vec2,
    Vec3,
    Vec4,
    Mat4,
    Vec4Array(u32),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct BlockMemberJson {
    pub name: String,
    pub ty: BlockMemberTypeJson,
    pub offset: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct BlockDescJson {
    pub name: String,
    pub byte_size: u32,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub members: Vec<BlockMemberJson>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum BufferKindJson {
    #[default]
    Uniform,
    DrawUniform,
    Storage,
    VerticesUint,
    VerticesFloat,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct BufferDescJson {
    pub name: String,
    pub kind: BufferKindJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub slot: u32,
    pub stages: ShaderStagesJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub variants: VariantsJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub block: Option<BlockDescJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub storage_stride: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum AttributeFormatJson {
    #[default]
    Byte,
    Byte2,
    Byte3,
    Byte4,
    UByte,
    UByte2,
    UByte3,
    UByte4,
    Short,
    Short2,
    Short3,
    Short4,
    UShort,
    UShort2,
    UShort3,
    UShort4,
    Int,
    Int2,
    Int3,
    Int4,
    UInt,
    UInt2,
    UInt3,
    UInt4,
    Float,
    Float2,
    Float3,
    Float4,
    UByte4Normalized,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct AttributeDescJson {
    pub name: String,
    pub format: AttributeFormatJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub variants: VariantsJson,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum TextureReadJson {
    #[default]
    Filtered,
    Unfiltered,
    Texels,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct TextureDescJson {
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub name: String,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub read: TextureReadJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default = "default_fragment_stage"))]
    pub stages: ShaderStagesJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub variants: VariantsJson,
}

#[cfg(not(target_family = "wasm"))]
const fn default_fragment_stage() -> ShaderStagesJson {
    ShaderStagesJson::Fragment
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum GlslPrecisionJson {
    #[default]
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct WgslSourceJson {
    pub vertex: String,
    pub fragment: String,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub prelude: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct MslSourceJson {
    pub vertex_main_function: String,
    pub fragment_main_function: String,
    pub source: String,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub fast_math: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct GlslSourceJson {
    pub vertex: String,
    pub fragment: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct GlslEsMemberPrecisionJson {
    pub block_name: String,
    pub precision: GlslPrecisionJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub member_names: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct GlslEsAttributePrecisionJson {
    pub precision: GlslPrecisionJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub attribute_names: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct GlslEsSourceJson {
    pub vertex: String,
    pub fragment: String,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub member_precisions: Vec<GlslEsMemberPrecisionJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub attribute_precisions: Vec<GlslEsAttributePrecisionJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub highp_samplers: Vec<String>,
}

/// Complete multi-backend shader program descriptor for `HOST_OP_PROGRAM_CREATE`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct ProgramDescJson {
    pub name: String,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub buffers: Vec<BufferDescJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub paint_params: Option<ShaderStagesJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub projection: ProjectionModeJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub attributes: Vec<AttributeDescJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub instance_attributes: Vec<AttributeDescJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub textures: Vec<TextureDescJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub properties: Vec<String>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub wgsl: Option<WgslSourceJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub msl: Option<MslSourceJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub glsl: Option<GlslSourceJson>,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub glsl_es: Option<GlslEsSourceJson>,
}

#[cfg(any(target_family = "wasm", test))]
fn skip_strs(r: &mut mln_wire::Reader<'_>, n: usize) -> Option<()> {
    for _ in 0..n {
        mln_wire::read_str(r)?;
    }
    Some(())
}

#[cfg(any(target_family = "wasm", test))]
fn skip_str_vec(r: &mut mln_wire::Reader<'_>) -> Option<()> {
    let len = r.length()?;
    skip_strs(r, len)
}

#[cfg(any(target_family = "wasm", test))]
fn read_program_desc<const KEEP_WGSL: bool, const KEEP_GLSL_ES: bool>(
    r: &mut mln_wire::Reader<'_>,
) -> Option<ProgramDescJson> {
    let mut v = ProgramDescJson {
        name: String::read(r)?,
        buffers: Vec::read(r)?,
        paint_params: Option::read(r)?,
        projection: ProjectionModeJson::read(r)?,
        attributes: Vec::read(r)?,
        instance_attributes: Vec::read(r)?,
        textures: Vec::read(r)?,
        properties: Vec::read(r)?,
        wgsl: None,
        msl: None,
        glsl: None,
        glsl_es: None,
    };
    if KEEP_WGSL {
        v.wgsl = Option::read(r)?;
    } else if bool::read(r)? {
        skip_strs(r, 3)?;
    }
    if bool::read(r)? {
        skip_strs(r, 3)?;
        bool::read(r)?;
    }
    if bool::read(r)? {
        skip_strs(r, 2)?;
    }
    if KEEP_GLSL_ES {
        v.glsl_es = Option::<GlslEsSourceJson>::read(r)?;
    } else if bool::read(r)? {
        skip_strs(r, 2)?;
        for _ in 0..r.length()? {
            mln_wire::read_str(r)?;
            GlslPrecisionJson::read(r)?;
            skip_str_vec(r)?;
        }
        for _ in 0..r.length()? {
            GlslPrecisionJson::read(r)?;
            skip_str_vec(r)?;
        }
        skip_str_vec(r)?;
    }
    Some(v)
}

/// Decodes a binary [`ProgramDescJson`] descriptor while skipping shader
/// sources for backends that are not active in this build.
#[cfg(any(target_family = "wasm", test))]
pub fn decode_program_desc<const KEEP_WGSL: bool, const KEEP_GLSL_ES: bool>(
    bytes: &[u8],
) -> Result<ProgramDescJson, crate::AbiError> {
    let rest = crate::strip_descriptor_magic(bytes)?;
    let mut r = mln_wire::Reader::new(rest);
    match read_program_desc::<KEEP_WGSL, KEEP_GLSL_ES>(&mut r) {
        Some(value) if r.rest().is_empty() => Ok(value),
        value => Err(crate::decode_wire_err(&r, value.is_some())),
    }
}

// ---------------------------------------------------------------------------
// Expression function registration (`HOST_OP_REGISTER_EXPRESSION`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum ExprCapabilityJson {
    Camera,
    Host,
    Tile,
    Feature,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum ExprTypeJson {
    #[default]
    Null,
    Boolean,
    Number,
    String,
    Color,
    Object,
    Value,
    Array {
        item: Box<ExprTypeJson>,
        #[cfg_attr(not(target_family = "wasm"), serde(default))]
        len: Option<u32>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum ExprParamsJson {
    Fixed(Vec<ExprTypeJson>),
    Varargs(ExprTypeJson),
}

impl Default for ExprParamsJson {
    fn default() -> Self {
        Self::Fixed(Vec::new())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct ExprOverloadDescJson {
    pub params: ExprParamsJson,
    pub result: ExprTypeJson,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub capabilities: Vec<ExprCapabilityJson>,
}

/// Descriptor for `HOST_OP_REGISTER_EXPRESSION`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct ExprFunctionDescJson {
    pub name: String,
    pub overloads: Vec<ExprOverloadDescJson>,
}

// ---------------------------------------------------------------------------
// Projection registration (`HOST_OP_REGISTER_PROJECTION`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct CrsPointJson {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct CrsBoundsJson {
    pub min: CrsPointJson,
    pub max: CrsPointJson,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct TileMatrixSetJson {
    pub origin: CrsPointJson,
    pub extent_at_zoom0: f64,
}

impl TileMatrixSetJson {
    #[must_use]
    pub fn full_bounds(self) -> CrsBoundsJson {
        CrsBoundsJson {
            min: CrsPointJson { x: self.origin.x, y: self.origin.y - self.extent_at_zoom0 },
            max: CrsPointJson { x: self.origin.x + self.extent_at_zoom0, y: self.origin.y },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum DistanceMetricJson {
    Spherical {
        #[cfg_attr(not(target_family = "wasm"), serde(default = "default_earth_radius"))]
        radius_m: f64,
    },
    Planar,
}

#[cfg(not(target_family = "wasm"))]
const fn default_earth_radius() -> f64 {
    MEAN_EARTH_RADIUS_M
}

impl Default for DistanceMetricJson {
    fn default() -> Self {
        Self::Spherical { radius_m: MEAN_EARTH_RADIUS_M }
    }
}

/// Descriptor for `HOST_OP_REGISTER_PROJECTION`.
#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct ProjectionDescJson {
    pub name: String,
    pub tile_matrix_set: TileMatrixSetJson,
    /// When `None`, defaults to `tile_matrix_set.full_bounds()`.
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub valid_bounds: Option<CrsBoundsJson>,
    pub latitude_range: [f64; 2],
    #[cfg_attr(not(target_family = "wasm"), serde(default = "default_meters_per_unit"))]
    pub meters_per_unit: f64,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub wraps: bool,
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub distance_metric: DistanceMetricJson,
}

// ---------------------------------------------------------------------------
// Style extension member & router registration
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum MemberPlaceJson {
    #[default]
    Root,
    Layer,
}

/// Descriptor for `HOST_OP_REGISTER_MEMBER`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct MemberDescJson {
    pub name: String,
    pub place: MemberPlaceJson,
}

/// Descriptor for `HOST_OP_REGISTER_ROUTER`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(default)]
#[cfg_attr(not(target_family = "wasm"), derive(Serialize, Deserialize))]
pub struct RouterDescJson {
    #[cfg_attr(not(target_family = "wasm"), serde(default))]
    pub name: String,
}
