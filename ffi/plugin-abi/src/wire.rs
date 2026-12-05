//! Hot- and warm-path `mln_wire` binary request/reply messages covering 100%
//! of `crates/plugin-sdk/src/backend.rs` with zero cross-memory raw pointers.
//!
//! Bulk byte buffers (vertices, `u16` indices, RGBA pixels, `PointI16` rings,
//! raw resource bytes, uniform block bytes, GeoJSON feature strings) travel in
//! the separate `payload` slice rather than inside wire structs.

use mln_wire::Wire;

// ---------------------------------------------------------------------------
// Shared value types
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct WireColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct WireVec2 {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct WireLatLng {
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct WireScreenPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
pub struct WirePointI16 {
    pub x: i16,
    pub y: i16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Wire)]
pub struct WireCanonicalTileId {
    pub z: u32,
    pub x: u32,
    pub y: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Wire)]
pub struct WireTileId {
    pub overscaled_z: u32,
    pub wrap: i32,
    pub canonical_z: u32,
    pub canonical_x: u32,
    pub canonical_y: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
pub struct WireDrawRange {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
    pub instance_count: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct WireProjectionUbo {
    pub matrix: [f32; 16],
    pub fallback_matrix: [f32; 16],
    pub tile_mercator_coords: [f32; 4],
    pub clipping_plane: [f32; 4],
    pub projection_transition: f32,
    pub depth_offset: f32,
    pub translate: [f32; 2],
    pub anchor: [f32; 4],
    pub anchor_angles: [f32; 4],
}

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
pub enum WireMapMode {
    Continuous,
    Static,
    Tile,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireFeatureType {
    Unknown,
    Point,
    LineString,
    Polygon,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Wire)]
pub enum WireFeatureId {
    U64(u64),
    I64(i64),
    String(String),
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

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireTileTransform {
    pub translate: [f32; 2],
    pub translate_anchor: WireAlignment,
    pub near_clipped: bool,
    pub pixel_aligned: bool,
    pub volume_depth: bool,
    pub depth_setback: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireLightAnchor {
    Map,
    Viewport,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireLightInfo {
    pub anchor: WireLightAnchor,
    pub position: [f32; 3],
    pub color: WireColor,
    pub intensity: f32,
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
pub enum WireDepthMode {
    Layer { sub_layer: u8, write: bool },
    Off,
    Volume { write: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct WireDrawOptions {
    pub order: i64,
    pub opaque: bool,
    pub depth: WireDepthMode,
    pub clip: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub enum WireTextureFormat {
    Rgba8Unorm,
    R8Unorm,
    A8Unorm,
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
pub enum WireLayerBlend {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    PlusLighter,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct WireComposite {
    pub opacity: f32,
    pub blend: WireLayerBlend,
    pub frame_depth: bool,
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

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct WireLoadedFeatureInfo {
    pub feature_index: u32,
    pub feature_type: WireFeatureType,
    pub ring_count: u32,
    pub id: Option<WireFeatureId>,
}

// ---------------------------------------------------------------------------
// Generic small request / reply envelopes
// ---------------------------------------------------------------------------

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

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct StringReply {
    pub value: String,
}

/// Guest-owned style extension member value reference returned by host lookups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct MemberValueRef {
    pub registration_id: u64,
    pub value_handle: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct OptionalMemberValueReply {
    pub value: Option<MemberValueRef>,
}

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

// ---------------------------------------------------------------------------
// GroundHeights
// ---------------------------------------------------------------------------

/// `HOST_OP_GROUND_HEIGHTS_APPLY` (`payload` holds packed `PointI16` centers).
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct GroundHeightsApplyReq {
    pub mesh_handle: u64,
    pub resources_handle: u64,
    pub frame_handle: u64,
    pub tile_id: WireTileId,
    pub attribute_name: String,
}

// ---------------------------------------------------------------------------
// EvaluatedLayer & EvaluateCx
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub enum EvaluatedPaintQuery {
    IsConstant,
    F32,
    F32ConstantOr(f32),
    Bool,
    Color,
    ColorConstantOr(WireColor),
    Vec2,
    LatLng,
    RotationDegrees,
    String,
    Enum,
}

/// `HOST_OP_EVALUATED_LAYER_PAINT`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct EvaluatedPaintReq {
    pub slot: u32,
    pub query: EvaluatedPaintQuery,
}

/// Unified typed property reply for `EvaluatedLayer`, `TileBuildCx`, and `HitCx`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub enum PropertyValueReply {
    Bool(bool),
    F32(f32),
    Color(WireColor),
    Vec2(WireVec2),
    LatLng(WireLatLng),
    String(String),
    Enum(u32),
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

// ---------------------------------------------------------------------------
// View & Frame
// ---------------------------------------------------------------------------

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

/// `HOST_OP_FRAME_INFO`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct FrameMetaReply {
    pub info: WireFrameInfo,
    pub view_handle: u64,
    pub light: WireLightInfo,
}

/// `HOST_OP_FRAME_TILE_PROJECTION`.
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

// ---------------------------------------------------------------------------
// Tile & TileGeometry
// ---------------------------------------------------------------------------

/// `HOST_OP_TILE_INFO`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct TileInfoReply {
    pub id: WireTileId,
    pub draw_id: WireTileId,
    pub render_passes: u32,
    pub data_passes: u32,
    /// Borrowed `TileGeometry` handle, or `0` if this tile has no geometry.
    pub geometry_handle: u64,
    pub placement_version: u64,
}

/// `HOST_OP_TILE_PAINT_ATTRIBUTES`.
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

/// `HOST_OP_TILE_GEOMETRY_BINDER_INTERPOLATION_FACTOR`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct BinderInterpReq {
    pub layer_id: String,
    pub paint_slot: u32,
    pub zoom: f32,
}

/// `HOST_OP_TILE_GEOMETRY_BINDER_STATISTICS_MAX_F32`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct BinderStatsReq {
    pub layer_id: String,
    pub paint_slot: u32,
}

// ---------------------------------------------------------------------------
// UpdateCx & PrepareCx
// ---------------------------------------------------------------------------

/// `HOST_OP_UPDATE_CX_INFO`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct UpdateCxInfoReply {
    pub source_max_zoom: Option<u8>,
    pub tile_handles: Vec<u64>,
}

/// `HOST_OP_PREPARE_CX_INFO`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct PrepareCxInfoReply {
    pub resources_handle: u64,
    pub tile_handles: Vec<u64>,
    pub picked_tiles: Vec<WireTileId>,
    pub destination_size: (u32, u32),
    pub style_image_version: u64,
}

/// `HOST_OP_PREPARE_CX_STYLE_IMAGE`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct StyleImageReq {
    pub name: String,
    pub include_pixels: bool,
}

// ---------------------------------------------------------------------------
// TileBuildCx & TileGeometryBuilder
// ---------------------------------------------------------------------------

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

/// `HOST_OP_TILE_BUILD_CX_EVAL_LAYOUT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct TileBuildEvalLayoutReq {
    pub layer_index: u32,
    pub layout_slot: u32,
    pub for_current_feature: bool,
    pub kind: LayoutValueKind,
}

/// `HOST_OP_TILE_BUILD_CX_EVAL_DRAW_RESOURCE` and `EVAL_LAYOUT_RESOURCE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct TileBuildResourceReq {
    pub layer_index: u32,
    pub layout_slot: u32,
    pub for_current_feature: bool,
}

/// `HOST_OP_TILE_GEOM_BUILDER_ADD_VERTICES` (`payload` carries raw vertex bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct AddVerticesReq {
    pub vertex_count: u32,
    pub stride: u32,
}

// ---------------------------------------------------------------------------
// Resources & Draws
// ---------------------------------------------------------------------------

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

/// `HOST_OP_RESOURCES_MESH_SET_TEXTURE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct MeshSetTextureReq {
    pub mesh_handle: u64,
    pub slot: u32,
    pub texture_handle: Option<u64>,
}

/// `HOST_OP_RESOURCES_MESH_SET_SAMPLER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct MeshSetSamplerReq {
    pub mesh_handle: u64,
    pub slot: u32,
    pub sampler: WireSamplerState,
}

/// `HOST_OP_RESOURCES_MESH_SET_PAINT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct MeshSetPaintReq {
    pub mesh_handle: u64,
    pub paint_handle: u64,
}

/// `HOST_OP_RESOURCES_MESH_BIND_VERTICES`.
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

/// `HOST_OP_DRAWS_PUSH` (`payload` carries concatenated block bytes described by
/// `block_lengths`).
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct DrawsPushReq {
    pub target_handle: Option<u64>,
    pub mesh_handle: u64,
    pub tile: Option<TileDrawAt>,
    pub options: WireDrawOptions,
    pub block_lengths: Vec<u32>,
}

/// `HOST_OP_DRAWS_SET_BLOCK` (`payload` carries raw uniform block bytes).
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct DrawsSetBlockReq {
    pub target_handle: Option<u64>,
    pub program_handle: u64,
    pub buffer_name: String,
}

/// `HOST_OP_DRAWS_SET_COMPOSITE`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct DrawsSetCompositeReq {
    pub target_handle: Option<u64>,
    pub composite: Option<WireComposite>,
}

// ---------------------------------------------------------------------------
// Queries (HitCx & FrameQueryCx)
// ---------------------------------------------------------------------------

/// `HOST_OP_HIT_CX_INFO`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct HitCxInfoReply {
    pub evaluated_handle: u64,
    pub view_handle: u64,
    pub tile_id: WireTileId,
    pub pixels_to_tile_units: f32,
    pub has_ground: bool,
    pub query_geometry: Vec<WirePointI16>,
    pub screen_geometry: Vec<WireScreenPoint>,
    pub feature_ring_count: u32,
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

/// `HOST_OP_FRAME_QUERY_CX_INFO`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct FrameQueryCxInfoReply {
    pub evaluated_handle: u64,
    pub view_handle: u64,
    pub has_ground: bool,
    pub geometry: Vec<WireScreenPoint>,
}

/// `HOST_OP_FRAME_QUERY_CX_GROUND_VISIBILITY`.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct GroundVisibilityReq {
    pub tile_id: WireTileId,
    pub x: f64,
    pub y: f64,
    pub elevation_m: f64,
}

// ---------------------------------------------------------------------------
// Style extensions (ExprCompileCx, StyleView & Routes)
// ---------------------------------------------------------------------------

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

/// `HOST_OP_STYLE_VIEW_LAYER_MEMBER`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct StyleViewLayerMemberReq {
    pub layer_index: u32,
    pub name: String,
}

/// `HOST_OP_ROUTES_TARGET`.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct RoutesTargetReq {
    pub name: String,
    pub channel_type: WireTextureChannelType,
    pub max_scale: Option<f32>,
}

/// `HOST_OP_ROUTES_ROUTE`.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct RoutesRouteReq {
    pub layer_id: String,
    pub target_name: String,
}

// ---------------------------------------------------------------------------
// Guest callback wire messages
// ---------------------------------------------------------------------------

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

/// Camera context inside `GUEST_OP_EXPR_EVAL`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
pub struct WireExprCamera {
    pub zoom: f64,
    pub bearing: f64,
    pub pitch: f64,
    pub roll: f64,
    pub field_of_view: f64,
    pub center: WireLatLng,
    pub center_altitude: f64,
    pub viewport_width: f64,
    pub viewport_height: f64,
    pub meters_per_pixel: f64,
    pub is_globe: bool,
}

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
