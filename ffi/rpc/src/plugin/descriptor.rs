//! Registration and shader descriptors shared by native and Wasm plugins.

use mln_wire::Wire;

pub use crate::plugin::wire::{WireAttributeFormat as AttributeFormat, WirePropertyScope as PropertyScope};
pub use crate::types::{ExpressionKind, ExpressionType};

/// Earth's mean radius in meters (IUGG), default for [`DistanceMetric`].
pub const MEAN_EARTH_RADIUS_M: f64 = 6_371_008.8;

// Layer registration (`HOST_OP_REGISTER_LAYER`)

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
pub enum LayerInput {
    #[default]
    Frame,
    ViewportTiles,
    GeometryTiles,
    GeometryData,
    RasterTiles,
    RasterDemTiles,
    SourceTiles,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
pub enum TileOrder {
    #[default]
    ById,
    ByY,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
pub enum TerrainMode {
    #[default]
    Flat,
    Stands,
    StandsHidingBehindGround,
    Drapes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Wire)]
pub enum ResourceUseFlag {
    Draw,
    Layout,
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub enum PropertyDefault {
    Float {
        value: f32,
    },
    Bool {
        value: bool,
    },
    Color {
        r: f32,
        g: f32,
        b: f32,
        a: f32,
        /// When `true`, encodes `Color::NONE` (absent color sentinel).
        none: bool,
    },
    Vec2 {
        x: f32,
        y: f32,
    },
    LatLng {
        latitude: f64,
        longitude: f64,
    },
    RotationDegrees {
        value: f32,
    },
    String {
        value: String,
    },
    Enum {
        variants: Vec<String>,
        default_index: u32,
    },
    Resource {
        default_url: String,
        usage: Vec<ResourceUseFlag>,
        kind: u32,
    },
}

impl PropertyDefault {
    /// Whether paint properties with this default transition by default.
    #[must_use]
    pub fn default_transitions(&self) -> bool {
        match self {
            Self::Float { .. }
            | Self::Color { .. }
            | Self::Vec2 { .. }
            | Self::LatLng { .. }
            | Self::RotationDegrees { .. } => true,
            Self::Bool { .. } | Self::String { .. } | Self::Enum { .. } | Self::Resource { .. } => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub struct PropertyDesc {
    pub name: String,
    pub scope: PropertyScope,
    pub data_driven: bool,
    pub paint_lays_out: bool,
    pub attribute_name: String,
    /// A map uses this scalar default for each key.
    pub map: bool,
    pub default: PropertyDefault,
    /// When `None`, defaults to `default.default_transitions()` for paint
    /// properties and `false` for layout properties.
    pub transitions: Option<bool>,
}

impl PropertyDesc {
    #[must_use]
    pub fn effective_transitions(&self) -> bool {
        match self.transitions {
            Some(v) => v,
            None => matches!(self.scope, PropertyScope::Paint) && self.default.default_transitions(),
        }
    }
}

/// Static descriptor for `HOST_OP_REGISTER_LAYER`.
#[derive(Clone, Debug, Default, PartialEq, Wire)]
pub struct LayerDesc {
    pub name: String,
    pub input: LayerInput,
    pub tile_order: TileOrder,
    pub terrain_mode: TerrainMode,
    pub is_volume: bool,
    pub properties: Vec<PropertyDesc>,
    pub reports_content_elevation: bool,
    pub reads_style_images: bool,
    pub participates_in_placement: bool,
}

// Shader program creation (`HOST_OP_PROGRAM_CREATE`)

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum ShaderStages {
    Vertex,
    Fragment,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
pub enum ProjectionMode {
    #[default]
    None,
    PerDraw,
    Own,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
pub enum Variants {
    #[default]
    All,
    Standing,
    PerVertex,
    Defined(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum BlockMemberType {
    Float,
    Int,
    Uint,
    Vec2,
    Vec3,
    Vec4,
    Mat4,
    Vec4Array(u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct BlockMember {
    pub name: String,
    pub ty: BlockMemberType,
    pub offset: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct BlockDesc {
    pub name: String,
    pub byte_size: u32,
    pub members: Vec<BlockMember>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum BufferKind {
    Uniform,
    DrawUniform,
    Storage,
    VerticesUint,
    VerticesFloat,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct BufferDesc {
    pub name: String,
    pub kind: BufferKind,
    pub slot: u32,
    pub stages: ShaderStages,
    pub variants: Variants,
    pub block: Option<BlockDesc>,
    pub storage_stride: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct AttributeDesc {
    pub name: String,
    pub format: AttributeFormat,
    pub variants: Variants,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
pub enum TextureRead {
    #[default]
    Filtered,
    Unfiltered,
    Texels,
    DepthCompare,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct TextureDesc {
    pub name: String,
    pub read: TextureRead,
    pub stages: ShaderStages,
    pub variants: Variants,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum GlslPrecision {
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
pub struct WgslSource {
    pub vertex: String,
    pub fragment: String,
    pub prelude: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
pub struct MslSource {
    pub vertex_main_function: String,
    pub fragment_main_function: String,
    pub source: String,
    pub fast_math: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
pub struct HlslSource {
    pub shared: String,
    pub vertex: String,
    pub fragment: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct GlslEsMemberPrecision {
    pub block_name: String,
    pub precision: GlslPrecision,
    pub member_names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct GlslEsAttributePrecision {
    pub precision: GlslPrecision,
    pub attribute_names: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
pub struct GlslEsSource {
    pub vertex: String,
    pub fragment: String,
    pub member_precisions: Vec<GlslEsMemberPrecision>,
    pub attribute_precisions: Vec<GlslEsAttributePrecision>,
    pub highp_samplers: Vec<String>,
}

/// Complete multi-backend shader program descriptor for `HOST_OP_PROGRAM_CREATE`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
pub struct ProgramDesc {
    pub name: String,
    pub buffers: Vec<BufferDesc>,
    pub paint_params: Option<ShaderStages>,
    pub projection: ProjectionMode,
    pub clip_layer_depth: bool,
    pub attributes: Vec<AttributeDesc>,
    pub instance_attributes: Vec<AttributeDesc>,
    pub textures: Vec<TextureDesc>,
    pub properties: Vec<String>,
    pub wgsl: Option<WgslSource>,
    pub msl: Option<MslSource>,
    pub hlsl: Option<HlslSource>,
    pub spirv: Option<Vec<u8>>,
    pub glsl_es: Option<GlslEsSource>,
}

// Expression function registration (`HOST_OP_REGISTER_EXPRESSION`)

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Wire)]
pub enum ExprCapability {
    Camera,
    Host,
    Tile,
    Feature,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub enum ExprParams {
    Fixed(Vec<ExpressionType>),
    Varargs(ExpressionType),
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct ExprOverloadDesc {
    pub params: ExprParams,
    pub result: ExpressionType,
    pub capabilities: Vec<ExprCapability>,
}

/// Descriptor for `HOST_OP_REGISTER_EXPRESSION`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct ExprFunctionDesc {
    pub name: String,
    pub overloads: Vec<ExprOverloadDesc>,
}

// Projection registration (`HOST_OP_REGISTER_PROJECTION`)

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct CrsPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct CrsBounds {
    pub min: CrsPoint,
    pub max: CrsPoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct TileMatrixSet {
    pub origin: CrsPoint,
    pub extent_at_zoom0: f64,
}

impl TileMatrixSet {
    #[must_use]
    pub fn full_bounds(self) -> CrsBounds {
        CrsBounds {
            min: CrsPoint { x: self.origin.x, y: self.origin.y - self.extent_at_zoom0 },
            max: CrsPoint { x: self.origin.x + self.extent_at_zoom0, y: self.origin.y },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub enum DistanceMetric {
    Spherical { radius_m: f64 },
    Planar,
}

impl Default for DistanceMetric {
    fn default() -> Self {
        Self::Spherical { radius_m: MEAN_EARTH_RADIUS_M }
    }
}

/// Descriptor for `HOST_OP_REGISTER_PROJECTION`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct ProjectionDesc {
    pub name: String,
    pub tile_matrix_set: TileMatrixSet,
    /// When `None`, defaults to `tile_matrix_set.full_bounds()`.
    pub valid_bounds: Option<CrsBounds>,
    pub latitude_range: [f64; 2],
    pub meters_per_unit: f64,
    pub wraps: bool,
    pub distance_metric: DistanceMetric,
}

// Style extension member registration

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum MemberPlace {
    Root,
    Layer,
}

/// Descriptor for `HOST_OP_REGISTER_MEMBER`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct MemberDesc {
    pub name: String,
    pub place: MemberPlace,
}

/// Descriptor for `HOST_OP_REGISTER_FEATURE_TRANSFORM`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct FeatureTransformDesc {
    pub name: String,
}
