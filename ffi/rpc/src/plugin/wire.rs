//! Requests and replies for plugin callbacks and host services.
//!
//! Bulk byte buffers (vertices, `u16` indices, RGBA pixels, `PointI16` rings,
//! raw resource bytes, uniform block bytes, GeoJSON feature strings) travel in
//! the separate `payload` slice rather than inside wire structs.

pub use mln_plugin::{
    Color as WireColor, DrawRange as WireDrawRange, LatLng as WireLatLng, PointI16 as WirePointI16,
    ProjectionUbo as WireProjectionUbo, TileId as WireTileId, Vec2 as WireVec2,
};
use mln_plugin::{Composite, DrawOptions, RenderPasses};
use mln_wire::Wire;

pub use crate::types::{
    ExpressionCamera, ExpressionKind, ExpressionType, WireCanonicalTileId, WireFeatureId, WireFeatureType, WireMapMode,
    WireScreenPoint,
};

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub enum WireCollisionShapeKind {
    Box { min: WireVec2, max: WireVec2 },
    Circle { center: WireVec2, radius: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireCollisionShape {
    pub kind: WireCollisionShapeKind,
    pub placed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireProjectionVariant {
    Mercator,
    Globe,
    MercatorStanding,
    GlobeStanding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireAlignment {
    Map,
    Viewport,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireStyleImageInfo {
    pub width: u32,
    pub height: u32,
    pub pixel_ratio: f32,
    pub sdf: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireTextureChannelType {
    UnsignedByte,
    HalfFloat,
    Float,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct WireSharedTargetInfo {
    pub width: u32,
    pub height: u32,
    pub channel_type: WireTextureChannelType,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireTileMatrix {
    Main,
    NearClipped,
    PixelAligned,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireTileTransform {
    pub translate: [f32; 2],
    pub translate_anchor: WireAlignment,
    pub matrix: WireTileMatrix,
    pub volume_depth: bool,
    pub depth_setback: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireLightAnchor {
    Map,
    Viewport,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireAmbientLight {
    pub color: WireColor,
    pub intensity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireLightInfo {
    pub anchor: WireLightAnchor,
    pub position: [f32; 3],
    pub color: WireColor,
    pub intensity: f32,
    pub ambient: Option<WireAmbientLight>,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireCollisionItem {
    pub anchor: [f32; 2],
    pub elevation: f32,
    pub base_box_px: [f32; 4],
    pub sort_key: f32,
    pub cross_tile_key: u64,
    pub feature_index: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct WirePlacementItemState {
    pub opacity: f32,
    pub placed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireFrameInfo {
    pub width: u32,
    pub height: u32,
    pub pixel_ratio: f32,
    pub pixel_scale: f64,
    pub pixels_to_gl_units: [f32; 2],
    pub camera_moving: bool,
    pub terrain: bool,
    pub composites_with_frame_depth: bool,
    pub drape_lit: bool,
    pub has_ground: bool,
    pub time_point_ns: Option<i64>,
    pub placement_fade: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireViewInfo {
    pub width: u32,
    pub height: u32,
    pub zoom: f64,
    pub integer_zoom: u8,
    pub angle_rad: f64,
    pub pitch_rad: f64,
    pub camera_to_center_distance: f64,
    pub is_globe: bool,
    pub world_wraps: bool,
    pub center: WireLatLng,
    pub roll_rad: f64,
    pub fov_rad: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireGroundFrame {
    pub east: WireVec2,
    pub north: WireVec2,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireProjectedPoint {
    pub clip_x: f64,
    pub clip_y: f64,
    pub signed_distance_from_camera: f64,
    pub occluded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireColorMode {
    AlphaBlended,
    Unblended,
    Additive,
    Disabled,
    DestinationOver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireCullFaceSide {
    Back,
    Front,
    FrontAndBack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireCullFaceWinding {
    Ccw,
    Cw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct WireCullFaceMode {
    pub enabled: bool,
    pub side: WireCullFaceSide,
    pub winding: WireCullFaceWinding,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub enum WireDrawMode {
    Triangles,
    TriangleStrip,
    TriangleFan,
    Lines(f32),
    LineLoop(f32),
    LineStrip(f32),
    Points(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireTextureFormat {
    Rgba8Unorm,
    R8Unorm,
    R16Float,
    R32Float,
    Rgba16Float,
    Rgba32Float,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireTextureFilter {
    Nearest,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireTextureWrap {
    Clamp,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct WireSamplerState {
    pub filter: WireTextureFilter,
    pub wrap_u: WireTextureWrap,
    pub wrap_v: WireTextureWrap,
    pub max_anisotropy: u8,
    pub mipmapped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireLendAt {
    BeforePasses,
    Pass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireGpuEnd {
    Completed,
    ContextLost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct LayerEvaluate {
    pub evaluate_cx: u64,
    pub evaluated: u64,
    pub time_point_ns: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Wire)]
pub enum WireImageAlpha {
    Premultiplied,
    Straight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireAttributeFormat {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WirePropertyScope {
    Paint,
    Layout,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct WireVertexAttribute {
    pub name: String,
    pub format: WireAttributeFormat,
    pub offset: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct WireVertexBinding {
    pub buffer_handle: u64,
    pub stride: u32,
    pub first_vertex: u32,
    pub attributes: Vec<WireVertexAttribute>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub struct WireMeshDesc {
    pub program_handle: u64,
    pub projection_variant: WireProjectionVariant,
    pub extra_defines: Vec<String>,
    pub paint_attributes_handle: Option<u64>,
    pub color_mode: WireColorMode,
    pub cull_face_mode: WireCullFaceMode,
    pub draw_mode: WireDrawMode,
    pub vertex_bindings: Vec<WireVertexBinding>,
    pub vertex_count: u32,
    pub instance_bindings: Vec<WireVertexBinding>,
    pub indexes_handle: u64,
    pub ranges: Vec<WireDrawRange>,
    pub texture_handles: Vec<Option<u64>>,
}

/// Maximum number of consecutive selected features in one layout batch.
pub const FEATURE_BATCH_LIMIT: usize = 128;
pub const FEATURE_COMMAND_LIMIT: usize = FEATURE_BATCH_LIMIT * 2;

/// The payload holds little-endian (x, y) i16 pairs. End offsets are exclusive,
/// so empty rings and empty geometries keep their positions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeatureBatch {
    pub features: Vec<BatchFeature>,
    pub ring_ends: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub struct BatchFeature {
    pub feature_index: u32,
    pub feature_type: WireFeatureType,
    pub rings_end: u32,
    pub id: Option<WireFeatureId>,
}

fn read_list<T: Wire>(reader: &mut mln_wire::Reader<'_>, out: &mut Vec<T>, max: usize) -> Option<()> {
    let len = reader.length_of::<T>()?;
    if len > max {
        return reader.fail("batch limit exceeded");
    }
    out.clear();
    out.reserve(len);
    for _ in 0..len {
        out.push(T::read(reader)?);
    }
    Some(())
}

impl Wire for FeatureBatch {
    fn write(&self, writer: &mut mln_wire::Writer<'_>) {
        self.features.write(writer);
        self.ring_ends.write(writer);
    }

    fn read(reader: &mut mln_wire::Reader<'_>) -> Option<Self> {
        let mut batch = Self::default();
        batch.read_into(reader)?;
        Some(batch)
    }
}

impl FeatureBatch {
    fn read_into(&mut self, reader: &mut mln_wire::Reader<'_>) -> Option<()> {
        read_list(reader, &mut self.features, FEATURE_BATCH_LIMIT)?;
        read_list(reader, &mut self.ring_ends, usize::MAX)
    }

    /// Reuses the previous batch's storage. A rejected batch leaves no accessible features.
    pub fn decode(&mut self, bytes: &[u8], remaining: usize, payload_bytes: usize) -> Result<(), crate::AbiError> {
        let mut reader = mln_wire::Reader::new(bytes);
        if self.read_into(&mut reader).is_none()
            || !reader.rest().is_empty()
            || !self.valid_for(remaining, payload_bytes)
        {
            self.features.clear();
            self.ring_ends.clear();
            return Err(crate::AbiError::InvalidValue("invalid feature batch"));
        }
        Ok(())
    }

    fn valid_for(&self, remaining: usize, payload_bytes: usize) -> bool {
        !self.features.is_empty()
            && self.features.len() <= remaining.min(FEATURE_BATCH_LIMIT)
            && self.features.iter().map(|f| f.rings_end).is_sorted()
            && self.features.last().is_some_and(|f| f.rings_end as usize == self.ring_ends.len())
            && self.ring_ends.is_sorted()
            && payload_bytes.is_multiple_of(4)
            && self.ring_ends.last().copied().unwrap_or_default() as usize == payload_bytes / 4
    }
}

/// Checks all commands before the first can affect binders or the feature index.
pub fn decode_feature_commands(
    bytes: &[u8],
    loaded: usize,
    selected: usize,
    out: &mut Vec<FeatureCommand>,
) -> Result<(), crate::AbiError> {
    let mut reader = mln_wire::Reader::new(bytes);
    if read_list(&mut reader, out, FEATURE_COMMAND_LIMIT).is_none()
        || !reader.rest().is_empty()
        || out.iter().any(|cmd| match *cmd {
            FeatureCommand::Bind { selected_index, .. } => selected_index as usize >= selected,
            FeatureCommand::PopulateBinders { row, .. } | FeatureCommand::Index(row) => row as usize >= loaded,
        })
    {
        out.clear();
        return Err(crate::AbiError::InvalidValue("invalid feature commands"));
    }
    Ok(())
}

/// Rows refer to the current geometry batch. A bind in a later pass can
/// address any selected feature without fetching its geometry a second time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum FeatureCommand {
    PopulateBinders { row: u32, vertex_count: u32 },
    Index(u32),
    Bind { selected_index: u32, vertex_count: u32 },
}

// Generic small request / reply envelopes

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct NameReq {
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct U32Req {
    pub value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct U32Reply {
    pub value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct HandleReq {
    pub handle: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct BoolReply {
    pub value: bool,
}

/// Guest-owned style extension member value reference returned by host lookups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct MemberValueRef {
    pub registration_id: u64,
    pub value_handle: u64,
}

/// Only values created by this guest are visible to it.
pub type MemberValues = Vec<(String, MemberValueRef)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct TextureInfoReply {
    pub handle: u64,
    pub id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct MeshInfoReply {
    pub handle: u64,
    pub seq: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct LoadedResourceMeta {
    pub handle: u64,
    pub id: u64,
    pub buffer_count: u32,
    pub image_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct DecodedImageMeta {
    pub width: u32,
    pub height: u32,
    pub alpha: WireImageAlpha,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct RasterTileMeta {
    pub image_id: u64,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct VertexStreamInfo {
    pub count: u32,
    pub stride: u32,
}

// GroundHeights

/// [`RenderOp::GroundHeightsApply`](crate::plugin::render::RenderOp::GroundHeightsApply) (`payload` holds packed `PointI16` centers).
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct GroundHeightsApplyReq {
    pub mesh_handle: u64,
    pub resources_handle: u64,
    pub frame_handle: u64,
    pub tile_id: WireTileId,
    pub attribute_name: String,
}

// EvaluatedLayer & EvaluateCx

/// One read per evaluated layer and callback, regardless of how many
/// properties or map entries the plugin inspects. Slot order is declaration order.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct EvaluatedSnapshot {
    pub members: MemberValues,
    pub id: String,
    pub paint: Vec<PaintSlot>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub struct PaintSlot {
    pub constant: bool,
    pub value: PaintValue,
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub enum PaintValue {
    Uniform(PropertyValueReply),
    /// Entries in ascending key order, including data-driven entries.
    Map(LayoutValueKind, Vec<PaintEntry>),
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub struct PaintEntry {
    pub key: String,
    pub constant: bool,
    /// Absent for a data-driven entry or a color with no value.
    pub value: Option<PropertyValueReply>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub enum PropertyValueReply {
    Bool(bool),
    F32(f32),
    Color(WireColor),
    Vec2(WireVec2),
    LatLng(WireLatLng),
    String(String),
    Enum(u32),
    RotationDegrees(f32),
    NamedEnum(String, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub enum CompiledExprValue {
    F32(f32),
    Color(WireColor),
    Vec2(WireVec2),
}

/// `HOST_OP_EVALUATE_CX_EVAL_EXPR`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct EvalCompiledExprReq {
    pub expr_handle: u64,
    pub fallback: CompiledExprValue,
}

// View & Frame

/// `HOST_OP_VIEW_PROJECT_TILE_POINT`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct ProjectTilePointReq {
    pub tile_id: WireTileId,
    pub x: f64,
    pub y: f64,
    pub elevation_m: f64,
}

/// `HOST_OP_VIEW_MAP_ALIGNED_SCALE_AT`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct TilePointF64Req {
    pub tile_id: WireTileId,
    pub x: f64,
    pub y: f64,
}

/// `HOST_OP_VIEW_TILE_UNIT_TRANSLATION`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct TileUnitTranslationReq {
    pub tile_id: WireTileId,
    pub translate: WireVec2,
    pub anchor: WireAlignment,
}

/// Frame data and handles borrowed for one layer callback.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct FrameSnapshot {
    pub handle: u64,
    pub info: WireFrameInfo,
    pub view_handle: u64,
    pub light: WireLightInfo,
    pub shadow: Option<WireShadowFrame>,
}

/// Project all the requested tiles with the same transform, in order.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct TileProjections {
    pub transform: WireTileTransform,
    pub tiles: Vec<WireTileId>,
}

/// Projection into a shadow frame.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct TileProjectionReq {
    pub tile_id: WireTileId,
    pub transform: WireTileTransform,
}

/// `HOST_OP_FRAME_CAMERA_RELATIVE_PROJECTION`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct CameraRelativeProjectionReq {
    pub origin_world: [f64; 3],
    pub volume_depth: bool,
}

/// `HOST_OP_FRAME_GROUND_HEIGHT` and `HOST_OP_FRAME_QUERY_CX_GROUND_HEIGHT`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct GroundHeightF32Req {
    pub tile_id: WireTileId,
    pub x: f32,
    pub y: f32,
}

/// Wire representation of per-frame shadow parameters and affine receiver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct WireShadowFrame {
    pub intensity: f32,
    pub ground_darkening: f32,
    pub depth_bias: f32,
    pub penumbra: f32,
    pub texel_size: f32,
    pub flat_z: [f32; 4],
    pub globe_rows: [[f32; 4]; 3],
}

/// Wire representation of `mln_plugin::ShadowTileReceiver` (`HOST_OP_FRAME_SHADOW_TILE_RECEIVER`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct WireShadowTileReceiver {
    pub flat: [f32; 4],
    pub globe: [f32; 4],
}

// Tile & TileGeometry

/// Metadata for one tile in a layer callback. Geometry stays on the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct TileSnapshot {
    pub handle: u64,
    pub id: WireTileId,
    pub draw_id: WireTileId,
    pub shadow_only: bool,
    pub render_passes: RenderPasses,
    pub data_passes: RenderPasses,
    /// Borrowed `TileGeometry` handle, or `0` if this tile has no geometry.
    pub geometry_handle: u64,
    pub placement_version: u64,
}

/// `HOST_OP_TILE_PAINT_ATTRIBUTES`.
///
/// Optional RPC `payload` carries wire-encoded `Vec<(u32, String)>` map key
/// selections when non-empty; an empty payload selects scalar bindings only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct TilePaintAttributesReq {
    pub resources_handle: u64,
    pub evaluated_handle: u64,
}

/// `HOST_OP_TILE_GEOMETRY_INFO` (`payload` carries raw metadata bytes).
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct TileGeometryInfoReply {
    pub vertex_streams: Vec<VertexStreamInfo>,
    pub index_counts: Vec<u32>,
    pub draw_ranges: Vec<WireDrawRange>,
    pub max_elevation: f32,
}

/// Request all scalar and keyed paint binders for this tile, layer and zoom.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct BinderQuery {
    pub layer_id: String,
    pub zoom: f32,
}

/// Absent entries have no observed maximum and use interpolation factor zero.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct BinderValue {
    pub slot: u16,
    pub key: Option<String>,
    pub factor: f32,
    pub maximum: Option<f32>,
}

// UpdateCx & PrepareCx

/// Input to `GuestOp::LayerUpdate`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct LayerUpdate {
    pub update_cx: u64,
    pub evaluated: u64,
    pub source_max_zoom: Option<u8>,
}

/// Input to `GuestOp::LayerCreateTileResources`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct CreateTileResources {
    pub tile_cx: u64,
    pub evaluated: u64,
    pub frame: FrameSnapshot,
    pub tile: TileSnapshot,
    pub resources: u64,
    pub previous_tile_resources: u64,
    pub projection_variant: WireProjectionVariant,
}

/// Input to `GuestOp::LayerPrepare`. Native layers that only lend the GPU
/// read the first varint with `mln_plugin_prepare_draws`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct LayerPrepare {
    pub draws: u64,
    pub prepare_cx: u64,
    /// Indexed by tile identity, independent of the order and subset drawn.
    pub tile_states: Vec<PreparedTile>,
    pub binders: BinderQuery,
    pub evaluated: u64,
    pub frame: FrameSnapshot,
    pub projection_variant: WireProjectionVariant,
    pub resources: u64,
    pub tiles: Vec<(TileSnapshot, Vec<BinderValue>)>,
    pub picked_tiles: Vec<WireTileId>,
    pub destination: WireSharedTargetInfo,
    pub style_image_version: u64,
}

/// `HOST_OP_PREPARE_CX_STYLE_IMAGE`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct StyleImageReq {
    pub name: String,
    pub include_pixels: bool,
}

// TileBuildCx & TileGeometryBuilder

/// `HOST_OP_TILE_BUILD_CX_INFO`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct TileBuildCxInfoReply {
    pub tile_id: WireTileId,
    pub zoom: f64,
    pub mode: WireMapMode,
    pub pixel_ratio: f32,
    pub first_load: bool,
    pub feature_count: u32,
    pub layer_handles: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum LayoutValueKind {
    F32,
    Bool,
    Color,
    Vec2,
    LatLng,
    RotationDegrees,
    String,
    Enum,
}

/// Row numbers are relative to the current geometry batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum LayoutRows {
    Uniform,
    One(u32),
    Batch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum LayoutProperty {
    Value(LayoutValueKind),
    DrawResource(Option<WireFeatureType>),
    LayoutResource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct TileBuildEvalLayoutReq {
    pub layer_index: u32,
    pub layout_slot: u32,
    pub rows: LayoutRows,
    pub property: LayoutProperty,
}

/// Repeated resource IDs share one range of the bulk payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct LayoutFile {
    pub id: u64,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub enum LayoutColumn {
    Values(Vec<PropertyValueReply>),
    DrawResources(Vec<Option<u32>>),
    LayoutResources(Vec<Option<LayoutFile>>),
}

/// One completed tile. Stream bytes are consecutive in the bulk payload in
/// insertion order. Vertex and index stream IDs count their own kind only.
#[derive(Clone, Debug, Default, PartialEq, Wire)]
pub struct TileGeometryBatch {
    pub streams: Vec<GeometryStream>,
    pub ranges: Vec<WireDrawRange>,
    pub max_elevation: f32,
    pub collisions: Vec<WireCollisionItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum GeometryStream {
    Vertices { count: u32, stride: u32 },
    Indexes { count: u32 },
    Metadata { length: u32 },
}

impl GeometryStream {
    /// Consume this stream, rejecting lengths that overflow or escape the payload.
    pub fn take<'a>(self, payload: &mut &'a [u8]) -> Result<&'a [u8], crate::AbiError> {
        let (count, stride) = match self {
            Self::Vertices { count, stride } => (count, stride),
            Self::Indexes { count } => (count, 2),
            Self::Metadata { length } => (length, 1),
        };
        let length = (count as usize)
            .checked_mul(stride as usize)
            .filter(|_| stride != 0)
            .ok_or(crate::AbiError::InvalidValue("invalid geometry stride or size"))?;
        payload.split_off(..length).ok_or(crate::AbiError::InvalidValue("truncated tile geometry"))
    }
}

// Resources & Draws

/// `HOST_OP_RESOURCES_CREATE_VERTICES` (`payload` carries raw vertex bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct CreateVerticesReq {
    pub vertex_count: u32,
    pub stride: u32,
    pub dynamic: bool,
}

/// `HOST_OP_RESOURCES_CREATE_TEXTURE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct CreateTextureReq {
    pub format: WireTextureFormat,
    pub sampler: WireSamplerState,
}

/// `HOST_OP_RESOURCES_WRITE_TEXTURE` (`payload` carries raw texel bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct WriteTextureReq {
    pub texture_handle: u64,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub is_region: bool,
}

/// `HOST_OP_RESOURCES_CREATE_TARGET`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct CreateTargetReq {
    pub width: u32,
    pub height: u32,
    pub channel_type: WireTextureChannelType,
    pub clear_color: WireColor,
}

/// `HOST_OP_RESOURCES_TARGET_SET_SIZE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct TargetSetSizeReq {
    pub target_handle: u64,
    pub width: u32,
    pub height: u32,
}

/// [`RenderOp::MeshSetTexture`](crate::plugin::render::RenderOp::MeshSetTexture).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct MeshSetTextureReq {
    pub mesh_handle: u64,
    pub slot: u32,
    pub texture_handle: Option<u64>,
}

/// [`RenderOp::MeshSetSampler`](crate::plugin::render::RenderOp::MeshSetSampler).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct MeshSetSamplerReq {
    pub mesh_handle: u64,
    pub slot: u32,
    pub sampler: WireSamplerState,
}

/// [`RenderOp::MeshSetPaint`](crate::plugin::render::RenderOp::MeshSetPaint).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct MeshSetPaintReq {
    pub mesh_handle: u64,
    pub paint_handle: u64,
}

/// [`RenderOp::MeshBindVertices`](crate::plugin::render::RenderOp::MeshBindVertices).
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct MeshBindVerticesReq {
    pub mesh_handle: u64,
    pub binding: WireVertexBinding,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct TileDrawAt {
    pub tile_id: WireTileId,
    pub projection: WireProjectionUbo,
}

/// Sentinel `target_handle` (`Some(SHADOW_DRAW_GROUP)`) selecting the
/// depth-only shadow-caster draw group. Live offscreen target handles are
/// always non-zero.
pub const SHADOW_DRAW_GROUP: u64 = 0;

/// [`RenderOp::Push`](crate::plugin::render::RenderOp::Push) (`payload` carries concatenated block bytes described by
/// `block_lengths`).
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct DrawsPushReq {
    pub target_handle: Option<u64>,
    pub mesh_handle: u64,
    pub tile: Option<TileDrawAt>,
    pub options: DrawOptions,
    pub block_lengths: Vec<u32>,
}

/// [`RenderOp::SetBlock`](crate::plugin::render::RenderOp::SetBlock) (`payload` carries raw uniform block bytes).
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct DrawsSetBlockReq {
    pub target_handle: Option<u64>,
    pub program_handle: u64,
    pub buffer_name: String,
}

/// [`RenderOp::SetComposite`](crate::plugin::render::RenderOp::SetComposite).
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct DrawsSetCompositeReq {
    pub target_handle: Option<u64>,
    pub composite: Option<Composite>,
}

// Queries (HitCx & FrameQueryCx)

/// Geometry and borrowed services for one hit test.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct HitSnapshot {
    pub handle: u64,
    pub evaluated_handle: u64,
    pub view_handle: u64,
    pub tile_id: WireTileId,
    pub pixels_to_tile_units: f32,
    pub has_ground: bool,
    pub query_geometry: Vec<mln_plugin::PointI16>,
    pub screen_geometry: Vec<mln_plugin::ScreenPoint>,
    pub feature_rings: Vec<Vec<mln_plugin::PointI16>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum HitValueKind {
    F32,
    Bool,
    Color,
    Vec2,
    RotationDegrees,
    Enum,
    String,
}

/// `HOST_OP_HIT_CX_EVAL_PROPERTY`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct HitEvalPropertyReq {
    pub scope: WirePropertyScope,
    pub slot: u32,
    pub kind: HitValueKind,
}

/// `HOST_OP_HIT_CX_TRANSLATED_QUERY_GEOMETRY`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct HitTranslatedGeometryReq {
    pub translate: WireVec2,
    pub anchor: WireAlignment,
}

/// `HOST_OP_HIT_CX_PLANE_GEOMETRY`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct HitPlaneGeometryReq {
    pub elevation_m: f64,
    pub translate: WireVec2,
    pub anchor: WireAlignment,
}

/// `HOST_OP_HIT_CX_VIEWPORT_POINT` and `HOST_OP_HIT_CX_SHOWS`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct HitPoint3Req {
    pub x: f64,
    pub y: f64,
    pub elevation_m: f64,
}

/// `HOST_OP_HIT_CX_PITCH_SCALED_SIZE`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct HitPitchScaledSizeReq {
    pub size: f32,
    pub point: WirePointI16,
    pub elevation_m: f64,
    pub pitch_scale: WireAlignment,
    pub pitch_alignment: WireAlignment,
}

/// Screen geometry and borrowed services for a frame query.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct FrameQuerySnapshot {
    pub handle: u64,
    pub evaluated_handle: u64,
    pub view_handle: u64,
    pub has_ground: bool,
    pub geometry: Vec<mln_plugin::ScreenPoint>,
}

/// `HOST_OP_FRAME_QUERY_CX_GROUND_VISIBILITY`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct GroundVisibilityReq {
    pub tile_id: WireTileId,
    pub x: f64,
    pub y: f64,
    pub elevation_m: f64,
}

// Style extensions (ExprCompileCx, StyleView)

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum CompiledExprKind {
    F32,
    Color,
    Vec2,
}

/// `HOST_OP_EXPR_COMPILE` (`payload` carries UTF-8 JSON expression bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct ExprCompileReq {
    pub kind: CompiledExprKind,
}

/// Input to feature transform planning. Member values remain guest-owned.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct StyleSnapshot {
    pub members: MemberValues,
    pub layers: Vec<StyleViewLayerInfo>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
pub struct StyleViewLayerInfo {
    pub members: MemberValues,
    pub id: String,
    pub layer_type: String,
    pub source: Option<String>,
    pub source_layer: Option<String>,
    pub visible: bool,
    pub min_zoom: f32,
    pub max_zoom: f32,
}

/// How a feature transform behaves when its auxiliary source has zero features.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
pub enum WireEmptyAux {
    #[default]
    PassThrough,
    Run,
}

/// Auxiliary source attachment inside `HOST_OP_TRANSFORM_PLAN_ATTACH`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
pub enum WireTransformAux {
    #[default]
    None,
    Layer(String),
    Source {
        source: String,
        source_layer: String,
    },
}

/// `HOST_OP_TRANSFORM_PLAN_ATTACH` (`payload` carries raw `config` bytes).
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct TransformPlanAttachReq {
    pub target_layer: String,
    pub aux: WireTransformAux,
    pub empty_aux: WireEmptyAux,
}

/// `HOST_OP_TRANSFORM_CX_INFO` (`payload` carries raw `config` bytes).
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct TransformCxInfoReply {
    pub tile_id: WireTileId,
    pub zoom: f64,
    pub feature_count: u32,
    pub aux_feature_count: u32,
}

/// Reply for `HOST_OP_TRANSFORM_CX_LOAD_FEATURE` and
/// `HOST_OP_TRANSFORM_CX_LOAD_AUX_FEATURE`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct WireTransformFeatureInfo {
    pub feature_index: u32,
    pub feature_type: WireFeatureType,
    pub ring_count: u32,
    pub id: Option<WireFeatureId>,
    pub bounds: Option<[i16; 4]>,
}

/// `HOST_OP_TRANSFORM_BUILDER_REPLACE_GEOMETRY` (`payload` carries packed
/// little-endian `[i16; 2]` vertices across all rings in order).
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct TransformBuilderReplaceGeometryReq {
    pub feature_index: u32,
    pub feature_type: WireFeatureType,
    pub ring_lengths: Vec<u32>,
}

// Guest callback wire messages

/// `GUEST_OP_LAYER_DECODE_RESOURCE` (`payload` carries raw resource file bytes).
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct DecodeResourceReq {
    pub kind: u32,
    pub url: String,
    pub builder_handle: u64,
}

/// `GUEST_OP_LAYER_HIT` reply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub enum LayerHitReply {
    #[default]
    Miss,
    InPlace,
    AtDistance(f64),
}

pub use crate::types::ExpressionCamera as WireExprCamera;

/// Evaluated argument inside `GUEST_OP_EXPR_EVAL`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub enum WireExprArg {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Color(WireColor),
    ArrayJson(String),
    ObjectJson(String),
}

/// `GUEST_OP_EXPR_EVAL` request.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct ExprEvalReq {
    pub overload_index: u32,
    pub args: Vec<WireExprArg>,
    pub camera: Option<WireExprCamera>,
    pub tile: Option<WireCanonicalTileId>,
}

/// Value returned by `GUEST_OP_EXPR_EVAL`.
#[derive(Clone, Debug, Default, PartialEq, Wire)]
pub enum WireExprValue {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Color(WireColor),
    Json(String),
}

/// `GUEST_OP_EXPR_EVAL` reply.
#[derive(Clone, Debug, PartialEq, Wire)]
pub enum ExprEvalReply {
    Ok(WireExprValue),
    Err(String),
}

// SpritePlugin

/// `GUEST_OP_SPRITE_PREPARE` request (`payload` carries optional file bytes when `file` is true).
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct WireSpriteRequest {
    pub name: String,
    pub options: String,
    pub density: f32,
    pub file: bool,
}

/// `GUEST_OP_SPRITE_PREPARE` reply and `GUEST_OP_SPRITE_CREATE_INSTANCE` request.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireSpriteInfo {
    pub width: u32,
    pub height: u32,
    pub pixel_ratio: f32,
    pub sdf: bool,
    pub render: bool,
}

/// `GUEST_OP_SPRITE_RENDER` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct SpriteRenderReq {
    pub resources: u64,
    pub draws: u64,
    pub time_ns: Option<i64>,
}

// Zero-allocation borrowed wire codecs for hot-path messages
//
// Each encoder/decoder below uses the exact same `mln_wire` byte layout as the
// owned struct above, allowing callers to reuse scratch buffers and borrow
// strings directly from the request slice.

/// Borrowed view of [`WireExprArg`] with identical `mln_wire` encoding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WireExprArgRef<'a> {
    Null,
    Bool(bool),
    Number(f64),
    String(&'a str),
    Color(WireColor),
    ArrayJson(&'a str),
    ObjectJson(&'a str),
}

impl<'a> WireExprArgRef<'a> {
    /// Writes this argument in the exact wire format of [`WireExprArg`].
    pub fn write(&self, w: &mut mln_wire::Writer<'_>) {
        match *self {
            Self::Null => mln_wire::write_tag(w, 0),
            Self::Bool(b) => {
                mln_wire::write_tag(w, 1);
                b.write(w);
            }
            Self::Number(n) => {
                mln_wire::write_tag(w, 2);
                n.write(w);
            }
            Self::String(s) => {
                mln_wire::write_tag(w, 3);
                mln_wire::write_str(w, s);
            }
            Self::Color(c) => {
                mln_wire::write_tag(w, 4);
                c.write(w);
            }
            Self::ArrayJson(s) => {
                mln_wire::write_tag(w, 5);
                mln_wire::write_str(w, s);
            }
            Self::ObjectJson(s) => {
                mln_wire::write_tag(w, 6);
                mln_wire::write_str(w, s);
            }
        }
    }

    /// Reads an argument borrowing strings directly from `r`.
    pub fn read(r: &mut mln_wire::Reader<'a>) -> Option<Self> {
        match r.tag()? {
            0 => Some(Self::Null),
            1 => Some(Self::Bool(bool::read(r)?)),
            2 => Some(Self::Number(f64::read(r)?)),
            3 => Some(Self::String(mln_wire::read_str(r)?)),
            4 => Some(Self::Color(WireColor::read(r)?)),
            5 => Some(Self::ArrayJson(mln_wire::read_str(r)?)),
            6 => Some(Self::ObjectJson(mln_wire::read_str(r)?)),
            _ => r.fail_tag(),
        }
    }
}

/// Decoded header of [`ExprEvalReq`] with arguments delivered to a callback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExprEvalMeta {
    pub overload_index: u32,
    pub camera: Option<WireExprCamera>,
    pub tile: Option<WireCanonicalTileId>,
}

/// Encodes [`ExprEvalReq`] into `out` by streaming arguments from `write_args`
/// without allocating intermediate `Vec<WireExprArg>` or `String` values.
pub fn encode_expr_eval_req_into<E>(
    out: &mut Vec<u8>,
    overload_index: u32,
    arg_count: usize,
    write_args: impl FnOnce(&mut mln_wire::Writer<'_>) -> Result<(), E>,
    camera: Option<WireExprCamera>,
    tile: Option<WireCanonicalTileId>,
) -> Result<Result<(), E>, crate::AbiError> {
    out.clear();
    let mut writer = mln_wire::Writer::from_vec(core::mem::take(out));
    overload_index.write(&mut writer);
    mln_wire::write_varint(&mut writer, arg_count as u64);
    if let Err(err) = write_args(&mut writer) {
        if let Ok(bytes) = writer.finish() {
            *out = bytes;
        }
        return Ok(Err(err));
    }
    camera.write(&mut writer);
    tile.write(&mut writer);
    match writer.finish() {
        Ok(bytes) => {
            *out = bytes;
            Ok(Ok(()))
        }
        Err(err) => Err(crate::AbiError::WireEncode(err)),
    }
}

/// Decodes [`ExprEvalReq`] borrowing string arguments directly from `bytes`.
///
/// Up to 8 arguments are stored on the stack; calls with more than 8 arguments
/// fall back to a heap `Vec`.
pub fn decode_expr_eval_req_borrowed<'a, R>(
    bytes: &'a [u8],
    f: impl FnOnce(ExprEvalMeta, &[WireExprArgRef<'a>]) -> R,
) -> Result<R, crate::AbiError> {
    const STACK_ARGS: usize = 8;
    let mut r = mln_wire::Reader::new(bytes);
    let Some(overload_index) = u32::read(&mut r) else {
        return Err(crate::AbiError::WireDecode(r.error().message()));
    };
    let Some(arg_len) = r.length() else {
        return Err(crate::AbiError::WireDecode(r.error().message()));
    };
    if arg_len <= STACK_ARGS {
        let mut stack_args = [WireExprArgRef::Null; STACK_ARGS];
        for slot in &mut stack_args[..arg_len] {
            let Some(arg) = WireExprArgRef::read(&mut r) else {
                return Err(crate::AbiError::WireDecode(r.error().message()));
            };
            *slot = arg;
        }
        let Some(camera) = Option::<WireExprCamera>::read(&mut r) else {
            return Err(crate::AbiError::WireDecode(r.error().message()));
        };
        let Some(tile) = Option::<WireCanonicalTileId>::read(&mut r) else {
            return Err(crate::AbiError::WireDecode(r.error().message()));
        };
        if !r.rest().is_empty() {
            return Err(crate::AbiError::WireDecode("bytes after the end"));
        }
        Ok(f(ExprEvalMeta { overload_index, camera, tile }, &stack_args[..arg_len]))
    } else {
        let mut heap_args = Vec::with_capacity(arg_len);
        for _ in 0..arg_len {
            let Some(arg) = WireExprArgRef::read(&mut r) else {
                return Err(crate::AbiError::WireDecode(r.error().message()));
            };
            heap_args.push(arg);
        }
        let Some(camera) = Option::<WireExprCamera>::read(&mut r) else {
            return Err(crate::AbiError::WireDecode(r.error().message()));
        };
        let Some(tile) = Option::<WireCanonicalTileId>::read(&mut r) else {
            return Err(crate::AbiError::WireDecode(r.error().message()));
        };
        if !r.rest().is_empty() {
            return Err(crate::AbiError::WireDecode("bytes after the end"));
        }
        Ok(f(ExprEvalMeta { overload_index, camera, tile }, &heap_args))
    }
}

/// Encodes [`DrawsSetBlockReq`] into `out` without cloning `buffer_name`.
pub fn encode_draws_set_block_req_into(
    out: &mut Vec<u8>,
    target_handle: Option<u64>,
    program_handle: u64,
    buffer_name: &str,
) -> Result<(), crate::AbiError> {
    out.clear();
    let mut writer = mln_wire::Writer::from_vec(core::mem::take(out));
    target_handle.write(&mut writer);
    program_handle.write(&mut writer);
    mln_wire::write_str(&mut writer, buffer_name);
    match writer.finish() {
        Ok(bytes) => {
            *out = bytes;
            Ok(())
        }
        Err(err) => Err(crate::AbiError::WireEncode(err)),
    }
}

/// Decodes [`DrawsSetBlockReq`] borrowing `buffer_name` from `bytes`.
pub fn decode_draws_set_block_req_borrowed(bytes: &[u8]) -> Result<(Option<u64>, u64, &str), crate::AbiError> {
    let mut r = mln_wire::Reader::new(bytes);
    let result = (|| {
        let target_handle = Option::<u64>::read(&mut r)?;
        let program_handle = u64::read(&mut r)?;
        let buffer_name = mln_wire::read_str(&mut r)?;
        Some((target_handle, program_handle, buffer_name))
    })();
    match result {
        Some(_) if !r.rest().is_empty() => Err(crate::AbiError::WireDecode("bytes after the end")),
        Some(v) => Ok(v),
        None => Err(crate::AbiError::WireDecode(r.error().message())),
    }
}

/// Encodes [`DrawsPushReq`] into `out` without allocating `block_lengths: Vec<u32>`.
pub fn encode_draws_push_req_into(
    out: &mut Vec<u8>,
    target_handle: Option<u64>,
    mesh_handle: u64,
    tile: Option<TileDrawAt>,
    options: DrawOptions,
    blocks: &[&[u8]],
) -> Result<(), crate::AbiError> {
    out.clear();
    let mut writer = mln_wire::Writer::from_vec(core::mem::take(out));
    target_handle.write(&mut writer);
    mesh_handle.write(&mut writer);
    tile.write(&mut writer);
    options.write(&mut writer);
    mln_wire::write_varint(&mut writer, blocks.len() as u64);
    for block in blocks {
        let len = u32::try_from(block.len()).map_err(|_| crate::AbiError::InvalidValue("block exceeds u32::MAX"))?;
        len.write(&mut writer);
    }
    match writer.finish() {
        Ok(bytes) => {
            *out = bytes;
            Ok(())
        }
        Err(err) => Err(crate::AbiError::WireEncode(err)),
    }
}

/// Decoded fields of [`DrawsPushReq`] with block slices carved directly out of
/// `payload` without heap allocation for up to 8 uniform blocks.
pub fn decode_draws_push_borrowed<'p, R>(
    req: &[u8],
    payload: &'p [u8],
    f: impl FnOnce(Option<u64>, u64, Option<TileDrawAt>, DrawOptions, &[&'p [u8]]) -> R,
) -> Result<R, crate::AbiError> {
    const STACK_BLOCKS: usize = 8;
    let mut r = mln_wire::Reader::new(req);
    let header = (|| {
        let target_handle = Option::<u64>::read(&mut r)?;
        let mesh_handle = u64::read(&mut r)?;
        let tile = Option::<TileDrawAt>::read(&mut r)?;
        let options = DrawOptions::read(&mut r)?;
        let block_count = r.length()?;
        Some((target_handle, mesh_handle, tile, options, block_count))
    })();
    let Some((target_handle, mesh_handle, tile, options, block_count)) = header else {
        return Err(crate::AbiError::WireDecode(r.error().message()));
    };

    let mut offset = 0usize;
    if block_count <= STACK_BLOCKS {
        let mut stack_slices: [&'p [u8]; STACK_BLOCKS] = [&[]; STACK_BLOCKS];
        for slot in &mut stack_slices[..block_count] {
            let Some(len) = u32::read(&mut r) else {
                return Err(crate::AbiError::WireDecode(r.error().message()));
            };
            let end = offset
                .checked_add(len as usize)
                .ok_or(crate::AbiError::InvalidValue("draws_push block_lengths overflow"))?;
            if end > payload.len() {
                return Err(crate::AbiError::InvalidValue("draws_push block_lengths exceed payload size"));
            }
            *slot = &payload[offset..end];
            offset = end;
        }
        if !r.rest().is_empty() {
            return Err(crate::AbiError::WireDecode("bytes after the end"));
        }
        if offset != payload.len() {
            return Err(crate::AbiError::InvalidValue("draws_push payload size does not match sum of block_lengths"));
        }
        Ok(f(target_handle, mesh_handle, tile, options, &stack_slices[..block_count]))
    } else {
        let mut slices = Vec::with_capacity(block_count);
        for _ in 0..block_count {
            let Some(len) = u32::read(&mut r) else {
                return Err(crate::AbiError::WireDecode(r.error().message()));
            };
            let end = offset
                .checked_add(len as usize)
                .ok_or(crate::AbiError::InvalidValue("draws_push block_lengths overflow"))?;
            if end > payload.len() {
                return Err(crate::AbiError::InvalidValue("draws_push block_lengths exceed payload size"));
            }
            slices.push(&payload[offset..end]);
            offset = end;
        }
        if !r.rest().is_empty() {
            return Err(crate::AbiError::WireDecode("bytes after the end"));
        }
        if offset != payload.len() {
            return Err(crate::AbiError::InvalidValue("draws_push payload size does not match sum of block_lengths"));
        }
        Ok(f(target_handle, mesh_handle, tile, options, &slices))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct PreparedTile {
    pub id: WireTileId,
    pub resources: u64,
    pub changes: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_feature_commands_leave_no_prefix_to_apply() {
        let a = FeatureCommand::PopulateBinders { row: 0, vertex_count: 4 };
        let b = FeatureCommand::Index(1);
        let mut commands = Vec::new();
        let mut bytes = crate::encode_wire(&vec![a, b]).unwrap();
        decode_feature_commands(&bytes, 2, 2, &mut commands).unwrap();
        assert_eq!(commands, [a, b]);
        assert!(decode_feature_commands(&bytes, 1, 2, &mut commands).is_err());
        assert_eq!(commands, Vec::new());
        bytes.push(0);
        assert!(decode_feature_commands(&bytes, 2, 2, &mut commands).is_err());
        assert_eq!(commands, Vec::new());
        let oversized = crate::encode_wire(&vec![a; FEATURE_COMMAND_LIMIT + 1]).unwrap();
        assert!(decode_feature_commands(&oversized, 2, 2, &mut commands).is_err());
        assert_eq!(commands, Vec::new());
    }

    #[test]
    fn feature_offsets_partition_the_entire_point_payload() {
        let point = BatchFeature { feature_index: 3, feature_type: WireFeatureType::Point, rings_end: 2, id: None };
        let mut batch = FeatureBatch { features: vec![point.clone(), point], ring_ends: vec![0, 1] };
        let bytes = crate::encode_wire(&batch).unwrap();
        let mut decoded = FeatureBatch::default();
        decoded.decode(&bytes, 2, 4).unwrap();
        assert_eq!(decoded, batch);
        assert!(decoded.decode(&bytes[..bytes.len() - 1], 2, 4).is_err());
        assert_eq!(decoded.features, Vec::new());
        assert!(batch.valid_for(2, 4));
        assert!(!batch.valid_for(1, 4));
        assert!(!batch.valid_for(2, 3));
        assert!(!batch.valid_for(2, 5));
        assert!(!batch.valid_for(2, 8));
        batch.ring_ends[0] = 2;
        assert!(!batch.valid_for(2, 4));
        batch.ring_ends[0] = 0;
        batch.features[0].rings_end = 3;
        assert!(!batch.valid_for(2, 4));
        batch.features[0].rings_end = 0;
        batch.features[1].rings_end = 1;
        assert!(!batch.valid_for(2, 4));
        assert!(!FeatureBatch::default().valid_for(1, 0));
    }
}
