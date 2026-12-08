//! Compact borrowed-DOM JSON decoding for the cold-path descriptor schemas in
//! [`crate::json`].
//!
//! Parsing through `mln_wire::json::Value` with a sticky-error cursor (`Jp`)
//! avoids both serde deserializer state machines and per-field `Result` / drop
//! glue across descriptor parsers.

use mln_wire::json::{Object as Map, Value};

use crate::AbiError;
use crate::json::{
    AttributeDescJson, AttributeFormatJson, BlockDescJson, BlockMemberJson, BlockMemberTypeJson, BufferDescJson,
    BufferKindJson, CrsBoundsJson, CrsPointJson, DistanceMetricJson, ExprCapabilityJson, ExprFunctionDescJson,
    ExprOverloadDescJson, ExprParamsJson, ExprTypeJson, GlslEsAttributePrecisionJson, GlslEsMemberPrecisionJson,
    GlslEsSourceJson, GlslPrecisionJson, LayerDescJson, LayerInputJson, MEAN_EARTH_RADIUS_M, MemberDescJson,
    MemberPlaceJson, ProgramDescJson, ProjectionDescJson, ProjectionModeJson, PropertyDefaultJson, PropertyDescJson,
    PropertyScopeJson, ResourceUseFlagJson, RouterDescJson, ShaderStagesJson, TerrainModeJson, TextureDescJson,
    TextureReadJson, TileMatrixSetJson, TileOrderJson, VariantsJson, WgslSourceJson,
};
#[cfg(not(target_family = "wasm"))]
use crate::json::{GlslSourceJson, MslSourceJson};

/// Decodes a JSON descriptor from a borrowed JSON value.
pub trait FromJson: Sized {
    fn from_json(v: &Value<'_>) -> Result<Self, AbiError>;
}

/// Sticky-error JSON parser cursor: records the first failure and lets callers
/// populate structs in straight-line code without per-field `Result` branches.
struct Jp {
    #[cfg(not(target_family = "wasm"))]
    err: Option<AbiError>,
    #[cfg(target_family = "wasm")]
    err: bool,
}

impl Jp {
    const fn new() -> Self {
        #[cfg(not(target_family = "wasm"))]
        {
            Self { err: None }
        }
        #[cfg(target_family = "wasm")]
        {
            Self { err: false }
        }
    }

    fn failed(&self) -> bool {
        #[cfg(not(target_family = "wasm"))]
        {
            self.err.is_some()
        }
        #[cfg(target_family = "wasm")]
        {
            self.err
        }
    }

    #[cfg_attr(not(target_family = "wasm"), cold, inline(never))]
    #[cfg_attr(target_family = "wasm", inline)]
    fn fail(&mut self, msg: &'static str) {
        #[cfg(not(target_family = "wasm"))]
        if self.err.is_none() {
            self.err = Some(AbiError::Json(msg.to_owned()));
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = msg;
            self.err = true;
        }
    }

    #[cfg_attr(not(target_family = "wasm"), cold, inline(never))]
    #[cfg_attr(target_family = "wasm", inline)]
    fn missing(&mut self, key: &str) {
        #[cfg(not(target_family = "wasm"))]
        if self.err.is_none() {
            self.err = Some(AbiError::Json(format!("missing field `{key}`")));
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = key;
            self.err = true;
        }
    }

    #[cfg_attr(not(target_family = "wasm"), cold, inline(never))]
    #[cfg_attr(target_family = "wasm", inline)]
    fn unknown(&mut self, what: &str, s: &str) {
        #[cfg(not(target_family = "wasm"))]
        if self.err.is_none() {
            self.err = Some(AbiError::Json(format!("unknown {what} `{s}`")));
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (what, s);
            self.err = true;
        }
    }

    fn finish<T>(self, value: T) -> Result<T, AbiError> {
        #[cfg(not(target_family = "wasm"))]
        match self.err {
            Some(err) => Err(err),
            None => Ok(value),
        }
        #[cfg(target_family = "wasm")]
        if self.err { Err(AbiError::Json) } else { Ok(value) }
    }

    fn run<T>(v: &Value<'_>, parse: fn(&mut Self, &Value<'_>) -> T) -> Result<T, AbiError> {
        let mut jp = Self::new();
        let value = parse(&mut jp, v);
        jp.finish(value)
    }

    #[inline(never)]
    fn as_obj<'a, 's>(&mut self, v: &'a Value<'s>) -> Option<&'a Map<'s>> {
        if let Some(o) = v.as_object() {
            Some(o)
        } else {
            self.fail("expected JSON object");
            None
        }
    }

    #[inline(never)]
    fn as_array<'a, 's>(&mut self, v: &'a Value<'s>) -> &'a [Value<'s>] {
        if let Some(a) = v.as_array() {
            a
        } else {
            self.fail("expected array");
            &[]
        }
    }

    #[inline(never)]
    fn req_field<'a, 's>(&mut self, o: &'a Map<'s>, key: &str) -> Option<&'a Value<'s>> {
        if let Some(v) = o.get(key) {
            Some(v)
        } else {
            self.missing(key);
            None
        }
    }

    #[inline(never)]
    fn req_obj<'a, 's>(&mut self, o: &'a Map<'s>, key: &str) -> Option<&'a Map<'s>> {
        let v = self.req_field(o, key)?;
        self.as_obj(v)
    }

    fn opt_obj<'a, 's>(&mut self, o: &'a Map<'s>, key: &str) -> Option<&'a Map<'s>> {
        let v = Self::opt_non_null(o, key)?;
        self.as_obj(v)
    }

    fn opt_non_null<'a, 's>(o: &'a Map<'s>, key: &str) -> Option<&'a Value<'s>> {
        match o.get(key) {
            None | Some(Value::Null) => None,
            Some(v) => Some(v),
        }
    }

    #[inline(never)]
    fn as_str<'a>(&mut self, v: &'a Value<'a>) -> &'a str {
        if let Some(s) = v.as_str() {
            s
        } else {
            self.fail("expected string");
            ""
        }
    }

    #[inline(never)]
    fn as_string(&mut self, v: &Value<'_>) -> String {
        if let Some(s) = v.as_str() {
            s.to_owned()
        } else {
            self.fail("expected string");
            String::new()
        }
    }

    #[inline(never)]
    fn req_string(&mut self, o: &Map<'_>, key: &str) -> String {
        match self.req_field(o, key) {
            Some(v) => self.as_string(v),
            None => String::new(),
        }
    }

    #[inline(never)]
    fn opt_string(&mut self, o: &Map<'_>, key: &str) -> String {
        match o.get(key) {
            None => String::new(),
            Some(v) => self.as_string(v),
        }
    }

    #[inline(never)]
    fn as_bool(&mut self, v: &Value<'_>) -> bool {
        if let Some(b) = v.as_bool() {
            b
        } else {
            self.fail("expected bool");
            false
        }
    }

    #[inline(never)]
    fn opt_bool(&mut self, o: &Map<'_>, key: &str, default: bool) -> bool {
        match o.get(key) {
            None => default,
            Some(v) => self.as_bool(v),
        }
    }

    fn opt_bool_opt(&mut self, o: &Map<'_>, key: &str) -> Option<bool> {
        Self::opt_non_null(o, key).map(|v| self.as_bool(v))
    }

    #[inline(never)]
    fn as_f64(&mut self, v: &Value<'_>) -> f64 {
        if let Some(n) = v.as_f64() {
            n
        } else {
            self.fail("expected number");
            0.0
        }
    }

    #[inline(never)]
    fn req_f64(&mut self, o: &Map<'_>, key: &str) -> f64 {
        match self.req_field(o, key) {
            Some(v) => self.as_f64(v),
            None => 0.0,
        }
    }

    #[inline(never)]
    fn opt_f64(&mut self, o: &Map<'_>, key: &str, default: f64) -> f64 {
        match o.get(key) {
            None => default,
            Some(v) => self.as_f64(v),
        }
    }

    #[inline(never)]
    fn opt_f32(&mut self, o: &Map<'_>, key: &str, default: f32) -> f32 {
        match o.get(key) {
            None => default,
            Some(v) => self.as_f64(v) as f32,
        }
    }

    #[inline(never)]
    fn as_u32(&mut self, v: &Value<'_>) -> u32 {
        if let Some(n) = v.as_u64().and_then(|n| u32::try_from(n).ok()) {
            n
        } else {
            self.fail("expected u32");
            0
        }
    }

    #[inline(never)]
    fn req_u32(&mut self, o: &Map<'_>, key: &str) -> u32 {
        match self.req_field(o, key) {
            Some(v) => self.as_u32(v),
            None => 0,
        }
    }

    #[inline(never)]
    fn opt_u32(&mut self, o: &Map<'_>, key: &str, default: u32) -> u32 {
        match o.get(key) {
            None => default,
            Some(v) => self.as_u32(v),
        }
    }

    #[inline(never)]
    fn opt_array<'a, 's>(&mut self, o: &'a Map<'s>, key: &str) -> &'a [Value<'s>] {
        match o.get(key) {
            None => &[],
            Some(v) => self.as_array(v),
        }
    }

    #[inline(never)]
    fn req_array<'a, 's>(&mut self, o: &'a Map<'s>, key: &str) -> &'a [Value<'s>] {
        match self.req_field(o, key) {
            None => &[],
            Some(v) => self.as_array(v),
        }
    }

    #[inline(never)]
    fn strings_from_slice(&mut self, arr: &[Value<'_>]) -> Vec<String> {
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            out.push(self.as_string(item));
            if self.failed() {
                break;
            }
        }
        out
    }

    #[inline(never)]
    fn opt_strings(&mut self, o: &Map<'_>, key: &str) -> Vec<String> {
        let arr = self.opt_array(o, key);
        self.strings_from_slice(arr)
    }

    #[inline]
    fn pipe_idx(&mut self, s: &str, names: &str, what: &str) -> usize {
        #[cfg(target_family = "wasm")]
        let _ = what;
        self.pipe_idx_inner(
            s,
            names,
            #[cfg(not(target_family = "wasm"))]
            what,
        )
    }

    #[inline(never)]
    fn pipe_idx_inner(&mut self, s: &str, names: &str, #[cfg(not(target_family = "wasm"))] what: &str) -> usize {
        #[cfg(target_family = "wasm")]
        let what = "";
        let target = s.as_bytes();
        let bytes = names.as_bytes();
        let mut idx = 0usize;
        let mut start = 0usize;
        let mut i = 0usize;
        while i <= bytes.len() {
            if i == bytes.len() || bytes[i] == b'|' {
                if &bytes[start..i] == target {
                    return idx;
                }
                idx += 1;
                start = i + 1;
            }
            i += 1;
        }
        self.unknown(what, s);
        0
    }

    #[inline(never)]
    fn enum_idx(&mut self, v: &Value<'_>, names: &str) -> usize {
        let s = self.as_str(v);
        if self.failed() { 0 } else { self.pipe_idx(s, names, "variant") }
    }

    #[inline(never)]
    fn req_enum_idx(&mut self, o: &Map<'_>, key: &str, names: &str) -> usize {
        match self.req_field(o, key) {
            Some(v) => self.enum_idx(v, names),
            None => 0,
        }
    }

    #[inline(never)]
    fn opt_enum_idx(&mut self, o: &Map<'_>, key: &str, names: &str, default: usize) -> usize {
        match o.get(key) {
            None => default,
            Some(v) => self.enum_idx(v, names),
        }
    }
}

// ---------------------------------------------------------------------------
// Layer registration
// ---------------------------------------------------------------------------

const LAYER_INPUTS: [LayerInputJson; 6] = [
    LayerInputJson::Frame,
    LayerInputJson::ViewportTiles,
    LayerInputJson::GeometryTiles,
    LayerInputJson::RasterTiles,
    LayerInputJson::RasterDemTiles,
    LayerInputJson::SourceTiles,
];

const TILE_ORDERS: [TileOrderJson; 2] = [TileOrderJson::ById, TileOrderJson::ByY];

const TERRAIN_MODES: [TerrainModeJson; 4] = [
    TerrainModeJson::Flat,
    TerrainModeJson::Stands,
    TerrainModeJson::StandsHidingBehindGround,
    TerrainModeJson::Drapes,
];

const PROPERTY_SCOPES: [PropertyScopeJson; 2] = [PropertyScopeJson::Paint, PropertyScopeJson::Layout];

const RESOURCE_USE_FLAGS: [ResourceUseFlagJson; 2] = [ResourceUseFlagJson::Draw, ResourceUseFlagJson::Layout];

fn parse_property_default(jp: &mut Jp, v: &Value<'_>) -> PropertyDefaultJson {
    let Some(o) = jp.as_obj(v) else {
        return PropertyDefaultJson::Float { value: 0.0 };
    };
    let Some(kind_v) = jp.req_field(o, "type") else {
        return PropertyDefaultJson::Float { value: 0.0 };
    };
    let kind = jp.as_str(kind_v);
    if jp.failed() {
        return PropertyDefaultJson::Float { value: 0.0 };
    }
    match jp.pipe_idx(
        kind,
        "float|bool|color|vec2|lat_lng|rotation_degrees|string|enum|resource",
        "property default type",
    ) {
        0 => PropertyDefaultJson::Float { value: jp.opt_f32(o, "value", 0.0) },
        1 => PropertyDefaultJson::Bool { value: jp.opt_bool(o, "value", false) },
        2 => PropertyDefaultJson::Color {
            r: jp.opt_f32(o, "r", 0.0),
            g: jp.opt_f32(o, "g", 0.0),
            b: jp.opt_f32(o, "b", 0.0),
            a: jp.opt_f32(o, "a", 1.0),
        },
        3 => PropertyDefaultJson::Vec2 { x: jp.opt_f32(o, "x", 0.0), y: jp.opt_f32(o, "y", 0.0) },
        4 => PropertyDefaultJson::LatLng {
            latitude: jp.opt_f64(o, "latitude", 0.0),
            longitude: jp.opt_f64(o, "longitude", 0.0),
        },
        5 => PropertyDefaultJson::RotationDegrees { value: jp.opt_f32(o, "value", 0.0) },
        6 => PropertyDefaultJson::String { value: jp.opt_string(o, "value") },
        7 => {
            let arr = jp.req_array(o, "variants");
            let variants = jp.strings_from_slice(arr);
            PropertyDefaultJson::Enum { variants, default_index: jp.opt_u32(o, "default_index", 0) }
        }
        8 => {
            let arr = jp.opt_array(o, "usage");
            let mut usage = Vec::with_capacity(arr.len());
            for item in arr {
                let idx = jp.enum_idx(item, "draw|layout");
                usage.push(RESOURCE_USE_FLAGS.get(idx).copied().unwrap_or(ResourceUseFlagJson::Draw));
            }
            PropertyDefaultJson::Resource {
                default_url: jp.opt_string(o, "default_url"),
                usage,
                kind: jp.opt_u32(o, "kind", 0),
            }
        }
        _ => PropertyDefaultJson::Float { value: 0.0 },
    }
}

fn parse_property_desc(jp: &mut Jp, v: &Value<'_>) -> PropertyDescJson {
    let Some(o) = jp.as_obj(v) else {
        return PropertyDescJson {
            name: String::new(),
            scope: PropertyScopeJson::Paint,
            data_driven: false,
            paint_lays_out: false,
            attribute_name: String::new(),
            default: PropertyDefaultJson::Float { value: 0.0 },
            transitions: None,
        };
    };
    let scope_idx = jp.req_enum_idx(o, "scope", "paint|layout");
    let default = match jp.req_field(o, "default") {
        Some(dv) => parse_property_default(jp, dv),
        None => PropertyDefaultJson::Float { value: 0.0 },
    };
    PropertyDescJson {
        name: jp.req_string(o, "name"),
        scope: PROPERTY_SCOPES.get(scope_idx).copied().unwrap_or(PropertyScopeJson::Paint),
        data_driven: jp.opt_bool(o, "data_driven", false),
        paint_lays_out: jp.opt_bool(o, "paint_lays_out", false),
        attribute_name: jp.opt_string(o, "attribute_name"),
        default,
        transitions: jp.opt_bool_opt(o, "transitions"),
    }
}

#[inline(never)]
fn parse_layer_desc(jp: &mut Jp, v: &Value<'_>) -> LayerDescJson {
    let Some(o) = jp.as_obj(v) else {
        return LayerDescJson::default();
    };
    let input_idx = jp.opt_enum_idx(
        o,
        "input",
        "frame|viewport_tiles|geometry_tiles|raster_tiles|raster_dem_tiles|source_tiles",
        0,
    );
    let tile_order_idx = jp.opt_enum_idx(o, "tile_order", "by_id|by_y", 0);
    let terrain_idx = jp.opt_enum_idx(o, "terrain_mode", "flat|stands|stands_hiding_behind_ground|drapes", 0);
    let prop_arr = jp.opt_array(o, "properties");
    let mut properties = Vec::with_capacity(prop_arr.len());
    for item in prop_arr {
        properties.push(parse_property_desc(jp, item));
        if jp.failed() {
            break;
        }
    }
    LayerDescJson {
        name: jp.req_string(o, "name"),
        input: LAYER_INPUTS.get(input_idx).copied().unwrap_or_default(),
        tile_order: TILE_ORDERS.get(tile_order_idx).copied().unwrap_or_default(),
        terrain_mode: TERRAIN_MODES.get(terrain_idx).copied().unwrap_or_default(),
        is_volume: jp.opt_bool(o, "is_volume", false),
        properties,
        reports_content_elevation: jp.opt_bool(o, "reports_content_elevation", false),
        reads_style_images: jp.opt_bool(o, "reads_style_images", false),
        participates_in_placement: jp.opt_bool(o, "participates_in_placement", false),
    }
}

impl FromJson for LayerDescJson {
    fn from_json(v: &Value<'_>) -> Result<Self, AbiError> {
        Jp::run(v, parse_layer_desc)
    }
}

// ---------------------------------------------------------------------------
// Shader program creation
// ---------------------------------------------------------------------------

const SHADER_STAGES: [ShaderStagesJson; 3] =
    [ShaderStagesJson::Vertex, ShaderStagesJson::Fragment, ShaderStagesJson::Both];
const PROJECTION_MODES: [ProjectionModeJson; 3] =
    [ProjectionModeJson::None, ProjectionModeJson::PerDraw, ProjectionModeJson::Own];
const BUFFER_KINDS: [BufferKindJson; 5] = [
    BufferKindJson::Uniform,
    BufferKindJson::DrawUniform,
    BufferKindJson::Storage,
    BufferKindJson::VerticesUint,
    BufferKindJson::VerticesFloat,
];
const TEXTURE_READS: [TextureReadJson; 3] =
    [TextureReadJson::Filtered, TextureReadJson::Unfiltered, TextureReadJson::Texels];
const GLSL_PRECISIONS: [GlslPrecisionJson; 3] =
    [GlslPrecisionJson::Low, GlslPrecisionJson::Medium, GlslPrecisionJson::High];
const ATTRIBUTE_FORMATS: [AttributeFormatJson; 29] = [
    AttributeFormatJson::Byte,
    AttributeFormatJson::Byte2,
    AttributeFormatJson::Byte3,
    AttributeFormatJson::Byte4,
    AttributeFormatJson::UByte,
    AttributeFormatJson::UByte2,
    AttributeFormatJson::UByte3,
    AttributeFormatJson::UByte4,
    AttributeFormatJson::Short,
    AttributeFormatJson::Short2,
    AttributeFormatJson::Short3,
    AttributeFormatJson::Short4,
    AttributeFormatJson::UShort,
    AttributeFormatJson::UShort2,
    AttributeFormatJson::UShort3,
    AttributeFormatJson::UShort4,
    AttributeFormatJson::Int,
    AttributeFormatJson::Int2,
    AttributeFormatJson::Int3,
    AttributeFormatJson::Int4,
    AttributeFormatJson::UInt,
    AttributeFormatJson::UInt2,
    AttributeFormatJson::UInt3,
    AttributeFormatJson::UInt4,
    AttributeFormatJson::Float,
    AttributeFormatJson::Float2,
    AttributeFormatJson::Float3,
    AttributeFormatJson::Float4,
    AttributeFormatJson::UByte4Normalized,
];

#[inline(never)]
fn opt_variants(jp: &mut Jp, o: &Map<'_>) -> VariantsJson {
    let Some(v) = o.get("variants") else {
        return VariantsJson::All;
    };
    if let Some(s) = v.as_str() {
        return match jp.pipe_idx(s, "all|standing|per_vertex", "variants") {
            1 => VariantsJson::Standing,
            2 => VariantsJson::PerVertex,
            _ => VariantsJson::All,
        };
    }
    let Some(vo) = jp.as_obj(v) else {
        return VariantsJson::All;
    };
    VariantsJson::Defined(jp.req_string(vo, "defined"))
}

fn parse_block_member_type(jp: &mut Jp, v: &Value<'_>) -> BlockMemberTypeJson {
    const TYPES: [BlockMemberTypeJson; 7] = [
        BlockMemberTypeJson::Float,
        BlockMemberTypeJson::Int,
        BlockMemberTypeJson::Uint,
        BlockMemberTypeJson::Vec2,
        BlockMemberTypeJson::Vec3,
        BlockMemberTypeJson::Vec4,
        BlockMemberTypeJson::Mat4,
    ];
    if let Some(s) = v.as_str() {
        let idx = jp.pipe_idx(s, "float|int|uint|vec2|vec3|vec4|mat4", "block member type");
        return TYPES.get(idx).copied().unwrap_or(BlockMemberTypeJson::Float);
    }
    let Some(o) = jp.as_obj(v) else {
        return BlockMemberTypeJson::Float;
    };
    BlockMemberTypeJson::Vec4Array(jp.req_u32(o, "vec4_array"))
}

fn parse_block_desc(jp: &mut Jp, v: &Value<'_>) -> BlockDescJson {
    let Some(o) = jp.as_obj(v) else {
        return BlockDescJson { name: String::new(), byte_size: 0, members: Vec::new() };
    };
    let arr = jp.opt_array(o, "members");
    let mut members = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(mo) = jp.as_obj(item) else { break };
        let ty = match jp.req_field(mo, "ty") {
            Some(tv) => parse_block_member_type(jp, tv),
            None => BlockMemberTypeJson::Float,
        };
        members.push(BlockMemberJson { name: jp.req_string(mo, "name"), ty, offset: jp.req_u32(mo, "offset") });
        if jp.failed() {
            break;
        }
    }
    BlockDescJson { name: jp.req_string(o, "name"), byte_size: jp.req_u32(o, "byte_size"), members }
}

fn parse_buffer_desc(jp: &mut Jp, v: &Value<'_>) -> BufferDescJson {
    let Some(o) = jp.as_obj(v) else {
        return BufferDescJson {
            name: String::new(),
            kind: BufferKindJson::Uniform,
            slot: 0,
            stages: ShaderStagesJson::Vertex,
            variants: VariantsJson::All,
            block: None,
            storage_stride: 0,
        };
    };
    let kind_idx = jp.req_enum_idx(o, "kind", "uniform|draw_uniform|storage|vertices_uint|vertices_float");
    let stages_idx = jp.req_enum_idx(o, "stages", "vertex|fragment|both");
    BufferDescJson {
        name: jp.req_string(o, "name"),
        kind: BUFFER_KINDS.get(kind_idx).copied().unwrap_or(BufferKindJson::Uniform),
        slot: jp.opt_u32(o, "slot", 0),
        stages: SHADER_STAGES.get(stages_idx).copied().unwrap_or(ShaderStagesJson::Vertex),
        variants: opt_variants(jp, o),
        block: Jp::opt_non_null(o, "block").map(|bv| parse_block_desc(jp, bv)),
        storage_stride: jp.opt_u32(o, "storage_stride", 0),
    }
}

#[inline(never)]
fn parse_attributes(jp: &mut Jp, o: &Map<'_>, key: &str) -> Vec<AttributeDescJson> {
    let arr = jp.opt_array(o, key);
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(ao) = jp.as_obj(item) else { break };
        let fmt_idx = jp.req_enum_idx(
            ao,
            "format",
            "byte|byte2|byte3|byte4|u_byte|u_byte2|u_byte3|u_byte4|short|short2|short3|short4|u_short|u_short2|u_short3|u_short4|int|int2|int3|int4|u_int|u_int2|u_int3|u_int4|float|float2|float3|float4|u_byte4_normalized",
        );
        out.push(AttributeDescJson {
            name: jp.req_string(ao, "name"),
            format: ATTRIBUTE_FORMATS.get(fmt_idx).copied().unwrap_or(AttributeFormatJson::Float),
            variants: opt_variants(jp, ao),
        });
        if jp.failed() {
            break;
        }
    }
    out
}

fn parse_textures(jp: &mut Jp, o: &Map<'_>) -> Vec<TextureDescJson> {
    let arr = jp.opt_array(o, "textures");
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(to) = jp.as_obj(item) else { break };
        let read_idx = jp.opt_enum_idx(to, "read", "filtered|unfiltered|texels", 0);
        let stages_idx = jp.opt_enum_idx(to, "stages", "vertex|fragment|both", 1);
        out.push(TextureDescJson {
            name: jp.opt_string(to, "name"),
            read: TEXTURE_READS.get(read_idx).copied().unwrap_or_default(),
            stages: SHADER_STAGES.get(stages_idx).copied().unwrap_or(ShaderStagesJson::Fragment),
            variants: opt_variants(jp, to),
        });
        if jp.failed() {
            break;
        }
    }
    out
}

fn parse_wgsl_source(jp: &mut Jp, v: &Value<'_>) -> WgslSourceJson {
    let Some(o) = jp.as_obj(v) else {
        return WgslSourceJson::default();
    };
    WgslSourceJson {
        vertex: jp.req_string(o, "vertex"),
        fragment: jp.req_string(o, "fragment"),
        prelude: jp.opt_string(o, "prelude"),
    }
}

#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn parse_msl_source(jp: &mut Jp, v: &Value<'_>) -> MslSourceJson {
    let Some(o) = jp.as_obj(v) else {
        return MslSourceJson::default();
    };
    MslSourceJson {
        vertex_main_function: jp.req_string(o, "vertex_main_function"),
        fragment_main_function: jp.req_string(o, "fragment_main_function"),
        source: jp.req_string(o, "source"),
        fast_math: jp.opt_bool(o, "fast_math", false),
    }
}

#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn parse_glsl_source(jp: &mut Jp, v: &Value<'_>) -> GlslSourceJson {
    let Some(o) = jp.as_obj(v) else {
        return GlslSourceJson::default();
    };
    GlslSourceJson { vertex: jp.req_string(o, "vertex"), fragment: jp.req_string(o, "fragment") }
}

fn parse_glsl_es_source(jp: &mut Jp, v: &Value<'_>) -> GlslEsSourceJson {
    let Some(o) = jp.as_obj(v) else {
        return GlslEsSourceJson::default();
    };
    let mp_arr = jp.opt_array(o, "member_precisions");
    let mut member_precisions = Vec::with_capacity(mp_arr.len());
    for item in mp_arr {
        let Some(mo) = jp.as_obj(item) else { break };
        let prec_idx = jp.req_enum_idx(mo, "precision", "low|medium|high");
        member_precisions.push(GlslEsMemberPrecisionJson {
            block_name: jp.req_string(mo, "block_name"),
            precision: GLSL_PRECISIONS.get(prec_idx).copied().unwrap_or(GlslPrecisionJson::Low),
            member_names: jp.opt_strings(mo, "member_names"),
        });
        if jp.failed() {
            break;
        }
    }
    let ap_arr = jp.opt_array(o, "attribute_precisions");
    let mut attribute_precisions = Vec::with_capacity(ap_arr.len());
    for item in ap_arr {
        let Some(ao) = jp.as_obj(item) else { break };
        let prec_idx = jp.req_enum_idx(ao, "precision", "low|medium|high");
        attribute_precisions.push(GlslEsAttributePrecisionJson {
            precision: GLSL_PRECISIONS.get(prec_idx).copied().unwrap_or(GlslPrecisionJson::Low),
            attribute_names: jp.opt_strings(ao, "attribute_names"),
        });
        if jp.failed() {
            break;
        }
    }
    GlslEsSourceJson {
        vertex: jp.req_string(o, "vertex"),
        fragment: jp.req_string(o, "fragment"),
        member_precisions,
        attribute_precisions,
        highp_samplers: jp.opt_strings(o, "highp_samplers"),
    }
}

#[inline(never)]
fn parse_program_desc(jp: &mut Jp, v: &Value<'_>) -> ProgramDescJson {
    let Some(o) = jp.as_obj(v) else {
        return ProgramDescJson::default();
    };
    let paint_params = Jp::opt_non_null(o, "paint_params").map(|pv| {
        let idx = jp.enum_idx(pv, "vertex|fragment|both");
        SHADER_STAGES.get(idx).copied().unwrap_or(ShaderStagesJson::Vertex)
    });
    let proj_idx = jp.opt_enum_idx(o, "projection", "none|per_draw|own", 0);
    let buf_arr = jp.opt_array(o, "buffers");
    let mut buffers = Vec::with_capacity(buf_arr.len());
    for item in buf_arr {
        buffers.push(parse_buffer_desc(jp, item));
        if jp.failed() {
            break;
        }
    }
    ProgramDescJson {
        name: jp.req_string(o, "name"),
        buffers,
        paint_params,
        projection: PROJECTION_MODES.get(proj_idx).copied().unwrap_or_default(),
        attributes: parse_attributes(jp, o, "attributes"),
        instance_attributes: parse_attributes(jp, o, "instance_attributes"),
        textures: parse_textures(jp, o),
        properties: jp.opt_strings(o, "properties"),
        wgsl: Jp::opt_non_null(o, "wgsl").map(|wv| parse_wgsl_source(jp, wv)),
        #[cfg(not(target_family = "wasm"))]
        msl: Jp::opt_non_null(o, "msl").map(|mv| parse_msl_source(jp, mv)),
        #[cfg(target_family = "wasm")]
        msl: None,
        #[cfg(not(target_family = "wasm"))]
        glsl: Jp::opt_non_null(o, "glsl").map(|gv| parse_glsl_source(jp, gv)),
        #[cfg(target_family = "wasm")]
        glsl: None,
        glsl_es: Jp::opt_non_null(o, "glsl_es").map(|gv| parse_glsl_es_source(jp, gv)),
    }
}

impl FromJson for ProgramDescJson {
    fn from_json(v: &Value<'_>) -> Result<Self, AbiError> {
        Jp::run(v, parse_program_desc)
    }
}

// ---------------------------------------------------------------------------
// Expression function registration
// ---------------------------------------------------------------------------

const EXPR_CAPABILITIES: [ExprCapabilityJson; 4] =
    [ExprCapabilityJson::Camera, ExprCapabilityJson::Host, ExprCapabilityJson::Tile, ExprCapabilityJson::Feature];

#[inline(never)]
fn parse_expr_type(jp: &mut Jp, v: &Value<'_>) -> ExprTypeJson {
    if let Some(s) = v.as_str() {
        return match jp.pipe_idx(s, "null|boolean|number|string|color|object|value", "expr type") {
            1 => ExprTypeJson::Boolean,
            2 => ExprTypeJson::Number,
            3 => ExprTypeJson::String,
            4 => ExprTypeJson::Color,
            5 => ExprTypeJson::Object,
            6 => ExprTypeJson::Value,
            _ => ExprTypeJson::Null,
        };
    }
    let Some(o) = jp.as_obj(v) else {
        return ExprTypeJson::Null;
    };
    let Some(arr) = jp.req_obj(o, "array") else {
        return ExprTypeJson::Null;
    };
    let item = match jp.req_field(arr, "item") {
        Some(iv) => parse_expr_type(jp, iv),
        None => ExprTypeJson::Null,
    };
    let len = Jp::opt_non_null(arr, "len").map(|lv| jp.as_u32(lv));
    ExprTypeJson::Array { item: Box::new(item), len }
}

#[inline(never)]
fn parse_expr_function_desc(jp: &mut Jp, v: &Value<'_>) -> ExprFunctionDescJson {
    let Some(o) = jp.as_obj(v) else {
        return ExprFunctionDescJson { name: String::new(), overloads: Vec::new() };
    };
    let ov_arr = jp.req_array(o, "overloads");
    let mut overloads = Vec::with_capacity(ov_arr.len());
    for item in ov_arr {
        let Some(oo) = jp.as_obj(item) else { break };
        let params = match jp.req_obj(oo, "params") {
            Some(po) => {
                if let Some(fixed) = po.get("fixed") {
                    let farr = jp.as_array(fixed);
                    let mut types = Vec::with_capacity(farr.len());
                    for t in farr {
                        types.push(parse_expr_type(jp, t));
                        if jp.failed() {
                            break;
                        }
                    }
                    ExprParamsJson::Fixed(types)
                } else if let Some(varargs) = po.get("varargs") {
                    ExprParamsJson::Varargs(parse_expr_type(jp, varargs))
                } else {
                    jp.fail("expected `fixed` or `varargs`");
                    ExprParamsJson::Fixed(Vec::new())
                }
            }
            None => ExprParamsJson::Fixed(Vec::new()),
        };
        let result = match jp.req_field(oo, "result") {
            Some(rv) => parse_expr_type(jp, rv),
            None => ExprTypeJson::Null,
        };
        let cap_arr = jp.opt_array(oo, "capabilities");
        let mut capabilities = Vec::with_capacity(cap_arr.len());
        for c in cap_arr {
            let idx = jp.enum_idx(c, "camera|host|tile|feature");
            capabilities.push(EXPR_CAPABILITIES.get(idx).copied().unwrap_or(ExprCapabilityJson::Camera));
        }
        overloads.push(ExprOverloadDescJson { params, result, capabilities });
        if jp.failed() {
            break;
        }
    }
    ExprFunctionDescJson { name: jp.req_string(o, "name"), overloads }
}

impl FromJson for ExprFunctionDescJson {
    fn from_json(v: &Value<'_>) -> Result<Self, AbiError> {
        Jp::run(v, parse_expr_function_desc)
    }
}

// ---------------------------------------------------------------------------
// Projection registration
// ---------------------------------------------------------------------------

#[inline(never)]
fn req_crs_point(jp: &mut Jp, o: &Map<'_>, key: &str) -> CrsPointJson {
    let Some(po) = jp.req_obj(o, key) else {
        return CrsPointJson::default();
    };
    CrsPointJson { x: jp.req_f64(po, "x"), y: jp.req_f64(po, "y") }
}

#[inline(never)]
fn parse_projection_desc(jp: &mut Jp, v: &Value<'_>) -> ProjectionDescJson {
    let Some(o) = jp.as_obj(v) else {
        return ProjectionDescJson {
            name: String::new(),
            tile_matrix_set: TileMatrixSetJson { origin: CrsPointJson::default(), extent_at_zoom0: 0.0 },
            valid_bounds: None,
            latitude_range: [0.0, 0.0],
            meters_per_unit: 1.0,
            wraps: false,
            distance_metric: DistanceMetricJson::default(),
        };
    };
    let lat_arr = jp.req_array(o, "latitude_range");
    let latitude_range = if let [a, b] = lat_arr {
        [jp.as_f64(a), jp.as_f64(b)]
    } else {
        jp.fail("latitude_range must have 2 elements");
        [0.0, 0.0]
    };
    let tile_matrix_set = match jp.req_obj(o, "tile_matrix_set") {
        Some(to) => TileMatrixSetJson {
            origin: req_crs_point(jp, to, "origin"),
            extent_at_zoom0: jp.req_f64(to, "extent_at_zoom0"),
        },
        None => TileMatrixSetJson { origin: CrsPointJson::default(), extent_at_zoom0: 0.0 },
    };
    let valid_bounds = jp
        .opt_obj(o, "valid_bounds")
        .map(|bo| CrsBoundsJson { min: req_crs_point(jp, bo, "min"), max: req_crs_point(jp, bo, "max") });
    let distance_metric = match o.get("distance_metric") {
        None => DistanceMetricJson::default(),
        Some(dv) => {
            if let Some(s) = dv.as_str() {
                if s == "planar" {
                    DistanceMetricJson::Planar
                } else {
                    jp.unknown("distance metric", s);
                    DistanceMetricJson::default()
                }
            } else if let Some(dm_o) = jp.as_obj(dv)
                && let Some(sph) = jp.req_obj(dm_o, "spherical")
            {
                DistanceMetricJson::Spherical { radius_m: jp.opt_f64(sph, "radius_m", MEAN_EARTH_RADIUS_M) }
            } else {
                DistanceMetricJson::default()
            }
        }
    };
    ProjectionDescJson {
        name: jp.req_string(o, "name"),
        tile_matrix_set,
        valid_bounds,
        latitude_range,
        meters_per_unit: jp.opt_f64(o, "meters_per_unit", 1.0),
        wraps: jp.opt_bool(o, "wraps", false),
        distance_metric,
    }
}

impl FromJson for ProjectionDescJson {
    fn from_json(v: &Value<'_>) -> Result<Self, AbiError> {
        Jp::run(v, parse_projection_desc)
    }
}

// ---------------------------------------------------------------------------
// Style extension member & router registration
// ---------------------------------------------------------------------------

const MEMBER_PLACES: [MemberPlaceJson; 2] = [MemberPlaceJson::Root, MemberPlaceJson::Layer];

#[inline(never)]
fn parse_member_desc(jp: &mut Jp, v: &Value<'_>) -> MemberDescJson {
    let Some(o) = jp.as_obj(v) else {
        return MemberDescJson { name: String::new(), place: MemberPlaceJson::Root };
    };
    let place_idx = jp.req_enum_idx(o, "place", "root|layer");
    MemberDescJson {
        name: jp.req_string(o, "name"),
        place: MEMBER_PLACES.get(place_idx).copied().unwrap_or(MemberPlaceJson::Root),
    }
}

impl FromJson for MemberDescJson {
    fn from_json(v: &Value<'_>) -> Result<Self, AbiError> {
        Jp::run(v, parse_member_desc)
    }
}

#[inline(never)]
fn parse_router_desc(jp: &mut Jp, v: &Value<'_>) -> RouterDescJson {
    let Some(o) = jp.as_obj(v) else {
        return RouterDescJson::default();
    };
    RouterDescJson { name: jp.opt_string(o, "name") }
}

impl FromJson for RouterDescJson {
    fn from_json(v: &Value<'_>) -> Result<Self, AbiError> {
        Jp::run(v, parse_router_desc)
    }
}
