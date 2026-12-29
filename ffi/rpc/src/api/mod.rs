//! The application protocol. Operation numbers are scoped to the API epoch.
//! Handles are borrowed unless an operation explicitly creates or consumes one.

pub const ABI_VERSION: u32 = 0;

use crate::schema::{Message, Platform, Type};

macro_rules! handles {
    ($($name:ident: $role:ident($kind:ident)),* $(,)?) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
        pub struct $name(pub u64);
        impl Message for $name {
            const TYPE: Type = Type::$role(stringify!($kind));
        }
    )*};
}

handles! {
    RegistryHandle: Handle(Registry),
    GpuDeviceHandle: Handle(GpuDevice),
    FramePacerHandle: Handle(FramePacer),
    GpuImageTransfer: Transfer(GpuImage),
    AcquiredFrameHandle: Owned(AcquiredFrame),
    ResourceTransformRequestHandle: Request(ResourceTransformRequest),
    ResourceRequestHandle: Request(ResourceRequest),
    TileRequestHandle: Request(TileRequest),
    MapHandle: Handle(Map),
    RuntimeHandle: Handle(Runtime),
}

/// Only these handles enter the application from a platform adapter.
pub const PLATFORM_HANDLES: &[(&str, Platform)] =
    &[("GpuDevice", Platform::All), ("GpuImage", Platform::All), ("FramePacer", Platform::Apple)];

pub mod camera;
pub mod events;
pub mod gestures;
pub mod render;
pub mod resources;
pub mod settings;
pub mod tiles;
pub mod view;

use std::sync::Arc;

use mln_wire::Wire;

use self::camera::{CameraDelta, CameraFit, CameraOptions, CameraState, CameraUpdate, FitCamera, FreeCameraOptions};
use self::events::{DownloadState, LogOptions, RegionStatus};
use self::gestures::{GestureOptions, GestureResult, GestureSettings, HandleGesture};
use self::render::{
    AbandonMode, ConsumerCompletion, CreateGpuTexture, FrameDemand, FrameInfo, FrameLease, FramePacing, FrameResult,
    GpuDeviceCapabilities, GpuSync, RenderCapabilities, RenderSnapshot,
};
use self::resources::{ResourceAnswer, ResourceProvider, TransformAnswer};
use self::settings::{MapSettings, MapSnapshot};
use self::tiles::{TileAnswer, TileSource};
use self::view::{
    HeadingQuery, LocationInfo, LocationQuery, MapView, ProjectCoordinates, ProjectedPoint, UnprojectPixels,
    UnprojectWorld, WorldPoint,
};
pub use crate::types::{ExpressionCamera, ExpressionKind, ExpressionType};
use crate::types::{WireCanonicalTileId, WireFeatureId, WireLatLng, WireMapMode, WireScreenPoint};
use crate::{AbiError, Call};

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct LogicalExtent {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum SkirtLength {
    Auto,
    None,
}

/// A JSON value or document carried as UTF-8 text or `mln_wire::json` wire bytes.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub enum JsonInput {
    Text(String),
    Wire(Vec<u8>),
}

impl Default for JsonInput {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

impl From<String> for JsonInput {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for JsonInput {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl Message for JsonInput {
    const TYPE: Type = Type::JsonInput;
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CreateMap {
    pub initial_extent: LogicalExtent,
    pub map_mode: WireMapMode,
    pub event_mask: Option<u64>,
    pub tile_cache_enabled: Option<bool>,
    pub system_fonts_enabled: Option<bool>,
    pub local_ideographs_enabled: Option<bool>,
    pub terrain_skirt_length: Option<SkirtLength>,
    pub terrain_drape_memory_limit: Option<u64>,
    pub antialiasing_sample_count: Option<u32>,
    pub fallback_font_faces: Option<JsonInput>,
    pub text_language: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct PluginLibrary {
    pub path: String,
    pub symbol: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum PluginModule {
    /// Load a shared library on a native host.
    #[wire(requires = Platform::Native)]
    Library(PluginLibrary),
    /// Borrow the browser module for registration.
    #[wire(requires = Platform::Browser)]
    Web(u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct LoadPlugin {
    pub module: PluginModule,
    pub config: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct CreateRuntime {
    #[wire(requires = Platform::Native)]
    pub asset_path: Option<String>,
    #[wire(requires = Platform::Native)]
    pub cache_path: Option<String>,
    pub registry: Option<RegistryHandle>,
    #[wire(requires = Platform::Native)]
    pub user_agent: Option<String>,
    #[wire(requires = Platform::Native)]
    pub worker_thread_count: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum CacheOperation {
    Clear,
    Invalidate,
    Pack,
    /// Delete the entire cache database, including offline regions.
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GeoBounds {
    pub southwest: WireLatLng,
    pub northeast: WireLatLng,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum RegionShape {
    TilePyramid(GeoBounds),
    /// One GeoJSON geometry.
    Geometry(#[wire(describe = crate::schema::Json)] String),
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct RegionDefinition {
    pub style_url: String,
    pub min_zoom: f64,
    pub max_zoom: f64,
    pub pixel_ratio: f32,
    pub include_ideographs: bool,
    pub shape: RegionShape,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CreateRegion {
    pub definition: RegionDefinition,
    pub metadata: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Region {
    pub id: i64,
    pub definition: RegionDefinition,
    pub metadata: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct RegionUpdate {
    pub id: i64,
    pub metadata: Option<Vec<u8>>,
    pub download_state: Option<DownloadState>,
    pub observed_events: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct RegionExpiry {
    pub stale_after_unix_ms: Option<i64>,
    pub usable_offline_until_unix_ms: Option<i64>,
    pub stale_resource_count: u64,
    pub unusable_resource_count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct Capabilities {
    #[wire(describe = crate::schema::RenderBackendFlag)]
    pub render_backends: u32,
    #[wire(describe = crate::schema::OpenGlContextProviderFlag)]
    pub open_gl_context_providers: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum NetworkMode {
    /// Follow OS reachability while a runtime is alive, assuming online otherwise.
    Automatic,
    Online,
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum NetworkStatus {
    Online,
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct NetworkState {
    pub mode: NetworkMode,
    pub status: NetworkStatus,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct CreateExpression {
    pub json: JsonInput,
    pub expected: Option<ExpressionType>,
    pub registry: Option<RegistryHandle>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ExpressionInfo {
    pub is_feature_constant: bool,
    pub is_zoom_constant: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ExpressionInputs {
    pub zoom: Option<f64>,
    pub color_ramp_parameter: Option<f64>,
    pub feature: Option<JsonInput>,
    pub feature_state: Option<JsonInput>,
    pub global_state: Option<JsonInput>,
    pub canonical_tile_id: Option<WireCanonicalTileId>,
    #[wire(describe = crate::schema::DefaultEmpty)]
    pub available_images: Vec<String>,
    pub camera: Option<ExpressionCamera>,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct SetProperty {
    pub name: String,
    pub json: JsonInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct LayerProperty {
    pub layer_id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct SetLayerProperty {
    pub layer_id: String,
    pub name: String,
    pub json: JsonInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct AddSource {
    pub source_id: String,
    pub json: JsonInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct AddLayer {
    pub json: JsonInput,
    pub before: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct MoveLayer {
    pub layer_id: String,
    pub before: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum TileSelection {
    /// Every live and cached tile.
    All,
    /// A tile in the source's configured scheme.
    Tile(WireCanonicalTileId),
    /// All tiles intersecting these bounds.
    Region(GeoBounds),
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct InvalidateSourceTiles {
    pub source_id: String,
    pub tiles: TileSelection,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct SourceUrl {
    pub source_id: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct StyleLayer {
    pub id: String,
    pub layer_type: String,
    pub source_id: Option<String>,
    pub source_layer: Option<String>,
    pub min_zoom: Option<f64>,
    pub max_zoom: Option<f64>,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ImageStretch {
    pub from: f32,
    pub to: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ImageContent {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ImageTextFit {
    StretchOrShrink,
    StretchOnly,
    Proportional,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ImageOptions {
    pub pixel_ratio: Option<f32>,
    pub sdf: bool,
    pub keep_unused: bool,
    #[wire(describe = crate::schema::DefaultEmpty)]
    pub stretch_x: Vec<ImageStretch>,
    #[wire(describe = crate::schema::DefaultEmpty)]
    pub stretch_y: Vec<ImageStretch>,
    pub content: Option<ImageContent>,
    pub text_fit_width: Option<ImageTextFit>,
    pub text_fit_height: Option<ImageTextFit>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ImageFrame {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct SetStyleImage {
    pub frame: ImageFrame,
    pub options: ImageOptions,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct DynamicStyleImage {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub options: ImageOptions,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum DynamicImageTarget {
    StyleImage(String),
    ImageSource(String),
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct DynamicImageRegion {
    pub target: DynamicImageTarget,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct DynamicImages {
    /// One frame from `mln_gpu_image_import`. Each publication needs a fresh handle.
    pub image: GpuImageTransfer,
    pub regions: Vec<DynamicImageRegion>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct StyleImageInfo {
    pub width: u32,
    pub height: u32,
    pub dynamic: bool,
    pub options: ImageOptions,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct SourceOptions {
    pub source_id: String,
    pub is_volatile: Option<bool>,
    pub synchronous_tiling: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ImageCorners {
    pub top_left: WireLatLng,
    pub top_right: WireLatLng,
    pub bottom_right: WireLatLng,
    pub bottom_left: WireLatLng,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct PixelLayout {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ImageSourceUpdate {
    pub source_id: String,
    pub coordinates: Option<ImageCorners>,
    pub url: Option<String>,
    pub image: Option<PixelLayout>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum VideoPlayback {
    Playing,
    Paused,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct VideoSourceUpdate {
    pub source_id: String,
    pub coordinates: Option<ImageCorners>,
    pub playback: Option<VideoPlayback>,
    pub position_ms: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct FeatureSelector {
    pub source_id: String,
    pub source_layer_id: Option<String>,
    pub feature_id: Option<WireFeatureId>,
    pub state_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct SetFeatureState {
    pub selector: FeatureSelector,
    pub json: JsonInput,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ScreenBox {
    pub min: WireScreenPoint,
    pub max: WireScreenPoint,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum QueryGeometry {
    Point(WireScreenPoint),
    Box(ScreenBox),
    LineString(Vec<WireScreenPoint>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct QueryOptions {
    pub layer_ids: Option<Vec<String>>,
    pub filter: Option<JsonInput>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct RenderedQuery {
    pub geometry: QueryGeometry,
    pub options: QueryOptions,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct SourceQuery {
    pub source_id: String,
    pub options: QueryOptions,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct RenderedFeature {
    #[wire(describe = crate::schema::Json)]
    pub feature_json: String,
    pub layer_id: String,
    pub source_id: String,
    pub source_layer_id: String,
    #[wire(describe = crate::schema::Json)]
    pub state: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct SourceFeature {
    #[wire(describe = crate::schema::Json)]
    pub feature_json: String,
    pub source_layer_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct Cluster {
    pub source_id: String,
    pub cluster_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ClusterPage {
    pub limit: u32,
    pub offset: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ClusterQuery {
    pub cluster: Cluster,
    pub leaves: Option<ClusterPage>,
}

/// A drain returns a sequence of these in publication order. The opcode
/// selects the type of message on success. Payloads follow in the same order
/// in the separate bulk buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct Envelope {
    pub correlation: u64,
    pub opcode: u32,
    pub status: i32,
    pub generation: u64,
    pub render_update_generation: u64,
    pub diagnostic: String,
    pub message: Vec<u8>,
    pub payload_size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "bindings", derive(serde::Serialize), serde(rename_all = "camelCase"))]
pub enum Execution {
    Sync,
    Command,
    Query,
    Operation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "bindings", derive(serde::Serialize), serde(rename_all = "camelCase"))]
pub enum Consumption {
    OnDecode,
    OnSuccess,
    ReleaseOnAcceptance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "bindings", derive(serde::Serialize), serde(rename_all = "camelCase"))]
pub enum PlatformInput {
    RenderAttach,
    RenderTarget,
}

/// Features required in the target runtime. The browser manages its own cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "bindings", derive(serde::Serialize), serde(rename_all = "camelCase"))]
pub enum Requirement {
    AmbientCache,
    CacheDatabase,
    DisplayPacing,
}

impl Requirement {
    #[must_use]
    pub const fn browser(self) -> bool {
        match self {
            Self::AmbientCache | Self::CacheDatabase | Self::DisplayPacing => false,
        }
    }
}

/// Operation metadata shared by dispatch and binding generation.
pub struct Method {
    pub requires: Option<Requirement>,
    /// Domain failures in addition to common transport and execution errors.
    pub errors: &'static [crate::raw::Status],
    pub opcode: u32,
    pub name: &'static str,
    /// Public name relative to the receiver. The wire operation stays globally unique.
    pub member: Option<&'static str>,
    /// The platform can still service this borrowed receiver during teardown.
    pub detached: bool,
    pub receiver: &'static str,
    /// When the call consumes the receiver. Otherwise the host keeps ownership.
    pub consumes: Option<Consumption>,
    pub input: Type,
    pub output: Type,
    /// Handle returned at submission, before the asynchronous reply.
    pub immediate: Option<&'static str>,
    pub execution: Execution,
    pub positional: bool,
    pub json_payload: bool,
    pub payload: Option<&'static str>,
    /// A borrowed platform descriptor supplied separately from wire bytes.
    pub native: Option<PlatformInput>,
    pub reply_payload: Option<&'static str>,
    pub docs: &'static str,
}

// Keep the error paths shared on Wasm. Native builds can fold each
// operation's constant requirements into its dispatch arm.
#[cfg_attr(target_family = "wasm", inline(never))]
fn validate(call: Call<'_>, global: bool, bulk: bool, unexpected_graphics: bool) -> Result<(), AbiError> {
    if call.handle == 0 && !global {
        return Err(AbiError::InvalidValue("null receiver handle"));
    }
    if call.handle != 0 && global {
        return Err(AbiError::InvalidValue("global operation takes no receiver"));
    }
    if !bulk && !call.payload.is_empty() {
        return Err(AbiError::InvalidValue("unexpected bulk input"));
    }
    if unexpected_graphics {
        return Err(AbiError::InvalidValue("unexpected graphics input"));
    }
    Ok(())
}

/// An immutable encoding that a service can share across calls. Each caller
/// still receives its own copy in its reply buffer.
#[derive(Clone, Debug)]
pub struct Encoded<T> {
    bytes: Arc<Vec<u8>>,
    marker: core::marker::PhantomData<T>,
}

impl<T: Wire> Encoded<T> {
    pub fn encode(value: &T, previous: Option<Self>) -> Result<Self, AbiError> {
        if let Some(mut old) = previous
            && let Some(bytes) = Arc::get_mut(&mut old.bytes)
        {
            crate::encode_wire_into(value, bytes)?;
            return Ok(old);
        }
        Ok(Self { bytes: Arc::new(crate::encode_wire(value)?), marker: core::marker::PhantomData })
    }

    pub fn decode(&self) -> Result<T, AbiError> {
        crate::decode_wire(&self.bytes)
    }

    fn write(&self, writer: &mut mln_wire::Writer<'_>) {
        writer.extend_from_slice(&self.bytes);
    }
}

macro_rules! arguments {
    (@borrow) => { false };
    (@borrow through_teardown) => { true };
    (@payload) => { false };
    (@payload json) => { true };
    (@output $ty:ty, json) => { <crate::schema::Json as crate::schema::Describe<$ty>>::TYPE };
    (@output $ty:ty) => { <$ty as Message>::TYPE };
    (@output $ty:ty, $kind:ident) => {{
        const _: () = assert!(matches!(<$ty as Message>::TYPE, Type::U64));
        Type::Owned(stringify!($kind))
    }};
    (@native) => { None };
    (@native render_attach) => { Some(PlatformInput::RenderAttach) };
    (@native render_target) => { Some(PlatformInput::RenderTarget) };
    (@consumes) => { None };
    (@consumes on_success) => { Some(Consumption::OnSuccess) };
    (@consumes on_decode) => { Some(Consumption::OnDecode) };
    (@consumes on_acceptance) => { Some(Consumption::ReleaseOnAcceptance) };
    (@result $ty:ty) => { $ty };
    (@result $ty:ty, $wrapper:ident) => { $wrapper<$ty> };
    (@present) => { false };
    (@requirement) => { None };
    (@requirement $feature:ident) => { Some(Requirement::$feature) };
    (@present $name:ident) => { true };
    (@name) => {
        None
    };
    (@name $name:ident) => {
        Some(stringify!($name))
    };
    (@bytes $call:ident $payload:ident) => {
        $call.payload
    };
}

macro_rules! service {
    ($(#[doc = $docs:literal] $(#[member($member:ident)])? $(#[borrow($lifetime:ident)])? $(#[requires($requirement:ident)])? $(#[errors($($error:ident),+)])? $opcode:literal $name:ident($receiver:ident $(: $consumes:ident)?, $input:ty $([$params:ident])? $(, $payload:ident)?) -> $output:ty $([$semantic:ident])? $(as $wrapper:ident)? $(=> $owned:ident)?;)*) => {
        pub const METHODS: &[Method] = &[$(Method {
            requires: arguments!(@requirement $($requirement)?),
            errors: &[$($(crate::raw::$error),+)?],
            opcode: $opcode,
            name: stringify!($name),
            member: arguments!(@name $($member)?),
            detached: arguments!(@borrow $($lifetime)?),
            receiver: stringify!($receiver),
            consumes: arguments!(@consumes $($consumes)?),
            input: <$input as Message>::TYPE,
            output: arguments!(@output $output $(, $owned)? $(, $semantic)?),
            immediate: None,
            execution: Execution::Sync,
            payload: arguments!(@name $($payload)?),
            positional: arguments!(@present $($params)?),
            json_payload: false,
            native: None,
            reply_payload: None,
            docs: $docs,
        },)*];

        pub trait Service {
            type Error: From<AbiError>;
            $(
                #[doc = $docs]
                fn $name(handle: u64, input: $input $(, $payload: &[u8])?) -> Result<arguments!(@result $output $(, $wrapper)?), Self::Error>;
            )*
        }

        pub fn dispatch<S: Service>(call: Call<'_>, mut out: Vec<u8>) -> Result<Vec<u8>, S::Error> {
            out.clear();
            let mut writer = mln_wire::Writer::from_vec(out);
            match call.opcode {
                $($opcode => {
                    $(if cfg!(target_family = "wasm") && !Requirement::$requirement.browser() {
                        return Err(AbiError::Unsupported(stringify!($requirement)).into());
                    })?
                    validate(call, stringify!($receiver) == "Global", arguments!(@present $($payload)?), false)?;
                    let result = S::$name(call.handle, crate::decode_wire(call.request)?, $(arguments!(@bytes call $payload),)?)?;
                    result.write(&mut writer);
                })*
                _ => return Err(AbiError::InvalidValue("unknown operation").into()),
            }
            writer.finish().map_err(|error| AbiError::WireEncode(error).into())
        }
    };
}

service! {
    /// Read the render backends and OpenGL context providers supported by this build.
    0x0101 capabilities(Global, ()) -> Capabilities;
    /// Read the process-wide network policy and effective connectivity.
    0x0102 network_state(Global, ()) -> NetworkState;
    /// Change the network policy for all runtimes.
    0x0103 set_network_mode(Global, NetworkMode) -> ();
    /// Cancel a pending reply. This does not roll back changes to the receiver.
    0x0104 cancel(Mailbox, u64) -> ();
    /// Consume a decoded transform answer. Invalid changes fail the request without sending it.
    0x0c01 answer_transform(ResourceTransformRequest: on_decode, TransformAnswer) -> ();
    /// Consume a tile request. A late answer after invalidation has no effect.
    0x0d02 answer_tile(TileRequest: on_decode, TileAnswer, bytes) -> ();
    /// Consume a resource request. Only Data accepts a nonempty payload. A cancelled request rejects the answer.
    #[errors(STATUS_CANCELLED)]
    0x0c03 answer_resource(ResourceRequest: on_decode, ResourceAnswer, bytes) -> ();
    /// Read whether the engine still needs this request before answering or disposing of it.
    0x0c04 resource_cancelled(ResourceRequest, ()) -> bool;
    /// Create a runtime that shares resources among its maps. The optional registry is borrowed.
    0x0105 create_runtime(Global, CreateRuntime) -> u64 => Runtime;
    /// Start an empty registry builder, optionally including the built-in style types and functions.
    0x0106 create_registry_builder(Global, bool) -> u64 => RegistryBuilder;
    /// Opt this registry into experimental style features. Plugin registration is independent.
    0x0107 enable_experimental_style(RegistryBuilder, ()) -> ();
    /// Move registrations into an immutable registry. Dispose the spent builder separately.
    0x0108 build_registry(RegistryBuilder, ()) -> u64 => Registry;
    /// Load a trusted shared library or a borrowed WebAssembly.Module handle. Config bytes go to the entry point.
    0x0109 load_plugin(RegistryBuilder, LoadPlugin) -> ();
    /// Read render state, target extent, frame generations and any failure together.
    0x0b01 render_snapshot(Map, ()) -> RenderSnapshot;
    /// Request a frame. A non-forced demand supersedes pending demands of the same mode. Each accepted demand produces one result.
    0x0b02 demand_frame(Map, FrameDemand) -> ();
    /// Run ready graphics work on the same caller thread for the life of the attachment, including teardown after map release.
    #[borrow(through_teardown)]
    #[errors(STATUS_WRONG_THREAD)]
    0x0b03 service_driver_work(Map, ()) -> ();
    /// Read the attached target's driver, acquisition, presentation and GPU synchronization support.
    0x0b04 render_capabilities(Map, ()) -> RenderCapabilities;
    /// Take all queued frame results in order. An empty sequence means there are no results.
    0x0b08 drain_frame_results(Map, ()) -> Vec<FrameResult>;
    /// Read the result until the frame is released or disposed, even after its target is lost.
    0x0b09 acquired_frame_result(AcquiredFrame, ()) -> FrameResult;
    /// Acquire the newest frame, dropping older ones. Absent if none is ready. Release it with GPU synchronization after reading.
    0x0b0a acquire_frame(Map, ()) -> Option<FrameLease>;
    /// Return a frame after reading. A failed release leaves the frame with the caller.
    #[errors(STATUS_BUSY)]
    0x0b16 release_frame(AcquiredFrame: on_success, ConsumerCompletion) -> ();
    /// Read texture metadata by frame handle, even after the map loses its target.
    0x0b0b acquired_frame_info(AcquiredFrame, ()) -> FrameInfo;
    /// Stop rendering immediately. Return the number of graphics objects kept until process exit.
    #[errors(STATUS_BUSY)]
    0x0b0d abandon_target(Map, AbandonMode) -> u32;
    /// Read the frame's producer sync while its target is live. A borrowed frame view holds the sync in place.
    #[errors(STATUS_TARGET_LOST)]
    0x0b0f producer_sync(AcquiredFrame, ()) -> GpuSync;
    /// Read the device's supported targets, export modes, sync kinds and depth formats.
    0x0b12 gpu_device_capabilities(GpuDevice, ()) -> GpuDeviceCapabilities;
    /// Allocate a writable premultiplied RGBA8 texture, top row first, for dynamic images.
    0x0b13 create_gpu_texture(GpuDevice, CreateGpuTexture) -> u64 => GpuTexture;
    /// Replace or stop display pacing on an attached map without a redraw wake.
    #[requires(DisplayPacing)]
    0x0b11 set_frame_pacing(Map, FramePacing) -> ();
    /// Read the latest published map state without waiting for queued commands. Requires a ready map.
    0x030c map_snapshot(Map, ()) -> MapSnapshot as Encoded;
    /// Capture the published camera, extent, viewport and projection for later conversions.
    0x0901 map_view(Map, ()) -> MapView;
    /// Project coordinates to logical pixels. Visible points have positive camera distance and are not occluded.
    0x0902 pixels_for_lat_lngs(Map, ProjectCoordinates) -> Vec<ProjectedPoint>;
    /// Convert logical pixels to coordinates on the drawn ground. Set wrapped to normalize longitudes.
    0x0903 lat_lngs_for_pixels(Map, UnprojectPixels) -> Vec<WireLatLng>;
    /// Project coordinates into the world square, with (0, 0) at top left and (1, 1) at bottom right.
    0x0904 world_points_for_lat_lngs(Map, ProjectCoordinates) -> Vec<WorldPoint>;
    /// Convert world points to coordinates. Set wrapped to normalize longitudes.
    0x0905 lat_lngs_for_world_points(Map, UnprojectWorld) -> Vec<WireLatLng>;
    /// Read the selected properties at a location or the camera center. Elevation requires drawn terrain.
    0x0906 location_info(Map, LocationQuery) -> LocationInfo;
    /// Return the camera bearing in degrees that makes the heading point up at the location, when defined.
    0x0907 bearing_for_heading(Map, HeadingQuery) -> Option<f64>;
    /// Create a recognizer that sends camera commands to the map. Dispose it when finished.
    0x0801 create_gesture_recognizer(Map, GestureOptions) -> u64 => GestureRecognizer;
    /// Change only the supplied fields. Invalid options leave all settings unchanged.
    0x0802 set_gesture_options(GestureRecognizer, GestureOptions) -> ();
    /// Resolve the supplied options over the default settings.
    0x0803 resolve_gesture_options(Global, GestureOptions) -> GestureSettings;
    /// Deliver an input at a monotonic time in milliseconds. Send a tick on the requested frame or deadline.
    0x0804 handle_gesture(GestureRecognizer, HandleGesture) -> GestureResult;
    /// Parse an expression using built-in functions or a borrowed registry. Dispose the returned handle.
    0x0201 create_expression(Global, CreateExpression [args]) -> u64 => Expression;
    /// Read which inputs a parsed expression depends on.
    #[member(info)]
    0x0202 expression_info(Expression, ()) -> ExpressionInfo;
    /// Evaluate a parsed expression and return the result as style JSON.
    #[member(evaluate)]
    0x0203 evaluate_expression(Expression, ExpressionInputs) -> String [json];
}

macro_rules! asynchronous {
    (@arg $value:ident $descriptor:ident) => { $value.ok_or(AbiError::InvalidValue("missing graphics input"))? };
    (@created $name:ident) => { &mut u64 };
    (@out $name:ident $out:ident) => { $out.ok_or(AbiError::InvalidValue("missing handle output"))? };
    ($(#[doc = $docs:literal] $(#[member($member:ident)])? $(#[borrow($lifetime:ident)])? $(#[requires($requirement:ident)])? $(#[errors($($error:ident),+)])? $opcode:literal $kind:ident $name:ident($receiver:ident $(: $consumes:ident)?, $input:ty $([$params:ident])? $(, $payload:ident $(: $format:ident)?)? $(; $native:ident)?) -> $output:ty $([$semantic:ident])? $(, $bulk:ident)? $(=> $created:ident)?;)*) => {
        pub const ASYNC_METHODS: &[Method] = &[$(Method {
            requires: arguments!(@requirement $($requirement)?),
            errors: &[$($(crate::raw::$error),+)?],
            opcode: $opcode,
            name: stringify!($name),
            member: arguments!(@name $($member)?),
            detached: arguments!(@borrow $($lifetime)?),
            receiver: stringify!($receiver),
            consumes: arguments!(@consumes $($consumes)?),
            input: <$input as Message>::TYPE,
            output: arguments!(@output $output $(, $semantic)?),
            immediate: arguments!(@name $($created)?),
            execution: Execution::$kind,
            payload: arguments!(@name $($payload)?),
            positional: arguments!(@present $($params)?),
            json_payload: arguments!(@payload $($($format)?)?),
            native: arguments!(@native $($native)?),
            reply_payload: arguments!(@name $($bulk)?),
            docs: $docs,
        },)*];

        pub trait AsyncService: Sized {
            type Error: From<AbiError>;
            type Reply<T: Wire>;
            type Graphics;
            fn has_reply(&self) -> bool;
            fn bind<T: Wire>(self) -> Self::Reply<T>;
            $(
                #[doc = $docs]
                fn $name(handle: u64, input: $input, $($payload: &[u8],)? $($native: Self::Graphics,)? reply: Self::Reply<$output> $(, created: asynchronous!(@created $created))?) -> Result<(), Self::Error>;
            )*
        }

        pub fn submit<S: AsyncService>(call: Call<'_>, service: S, graphics: Option<S::Graphics>, out: Option<&mut u64>) -> Result<(), S::Error> {
            match call.opcode {
                $($opcode => {
                    $(if cfg!(target_family = "wasm") && !Requirement::$requirement.browser() {
                        return Err(AbiError::Unsupported(stringify!($requirement)).into());
                    })?
                    validate(
                        call,
                        stringify!($receiver) == "Global",
                        arguments!(@present $($payload)?),
                        graphics.is_some() && !arguments!(@present $($native)?),
                    )?;
                    if !matches!(Execution::$kind, Execution::Command) && !service.has_reply() {
                        return Err(AbiError::InvalidValue("operation requires a mailbox").into());
                    }
                    if out.is_some() && !arguments!(@present $($created)?) {
                        return Err(AbiError::InvalidValue("unexpected handle output").into());
                    }
                    S::$name(
                        call.handle,
                        crate::decode_wire(call.request)?,
                        $(arguments!(@bytes call $payload),)?
                        $(asynchronous!(@arg graphics $native),)?
                        service.bind(),
                        $(asynchronous!(@out $created out),)?
                    )
                })*
                _ => Err(AbiError::InvalidValue("unknown asynchronous operation").into()),
            }
        }
    };
}

asynchronous! {
    /// Replace the process log subscription. Omit options to restore the platform log.
    0x010a Operation set_logging(Global, Option<LogOptions>) -> ();
    /// Move to an absolute camera. An end token requests a separate notice on this mailbox even if the applied reply is cancelled.
    0x0a01 Command update_camera(Map, CameraUpdate) -> ();
    /// Move relative to the current camera. An end token requests a separate transition notice.
    0x0a02 Command apply_camera_delta(Map, CameraDelta) -> ();
    /// Cancel transitions with the supplied ID, or all transitions when omitted.
    0x0a03 Command cancel_camera_transitions(Map, Option<u64>) -> ();
    /// Read the camera and generation after preceding commands have applied.
    0x0a04 Query camera(Map, ()) -> CameraState;
    /// Compute the visible geographic bounds for a proposed camera.
    0x0a05 Query lat_lng_bounds_for_camera(Map, CameraOptions) -> GeoBounds;
    /// Compute the camera that fits a nonempty area in the viewport.
    0x0a06 Query camera_for_area(Map, CameraFit) -> CameraOptions;
    /// Move to the camera that fits the area. An end token requests a separate transition notice.
    0x0a07 Command fit_camera(Map, FitCamera) -> ();
    /// Set the free camera's Mercator position or orientation.
    0x0a08 Command set_free_camera_options(Map, FreeCameraOptions) -> ();
    /// Read the last rendered frame as top-to-bottom, premultiplied RGBA8 pixels. Requires a frame since the last target change.
    0x0b0c Query read_texture(Map, ()) -> PixelLayout, pixels;
    /// Attach a native target and its wakes. Pass zero to create a default device. Service caller-driven work until detach completes.
    0x0b14 Operation attach_target(Map, GpuDeviceHandle; render_attach) -> ();
    /// Replace an attached surface or ring. Wait on the returned sync before reusing borrowed textures.
    0x0b15 Operation set_target(Map, (); render_target) -> Option<GpuSync>;
    /// Detach after releasing every acquired frame. Wait for success before destroying graphics objects or reattaching.
    0x0b0e Operation detach_target(Map, ()) -> ();
    /// Release the surface or textures while keeping the renderer. Wait on a borrowed ring's returned sync before reusing its textures.
    0x0b10 Operation release_target(Map, ()) -> Option<GpuSync>;
    /// End pending frame demands with no update and wait for earlier render work.
    0x0b05 Operation render_barrier(Map, ()) -> ();
    /// Free renderer memory that can be rebuilt, including caches.
    0x0b06 Operation reduce_memory_use(Map, ()) -> ();
    /// Clear the renderer's data, including loaded tiles, and draw the map again.
    0x0b07 Operation clear_data(Map, ()) -> ();
    /// Send runtime and map events to this mailbox in order with replies. Enabling replaces the previous destination. Disable to stop.
    0x0601 Operation set_runtime_events(Runtime, bool) -> ();
    /// Register a custom style source type. Its tile requests and release notices arrive on this mailbox.
    0x0d01 Operation register_tile_source(RegistryBuilder, TileSource) -> ();
    /// Serve matching network requests through this mailbox. Clear with None. Prior requests remain answerable.
    0x0c05 Operation set_resource_provider(Runtime, Option<ResourceProvider>) -> ();
    /// Send a request to this mailbox before each network attempt. Disabling leaves prior requests answerable.
    0x0c02 Operation set_resource_transform(Runtime, bool) -> ();
    /// Release a runtime after its maps. Acceptance consumes the handle even if the reply is cancelled.
    0x0604 Operation release_runtime(Runtime: on_acceptance, ()) -> ();
    /// Maintain the cache database. Reset also removes offline regions.
    #[requires(AmbientCache)]
    0x0602 Operation maintain_cache(Runtime, CacheOperation) -> ();
    /// Limit the space in bytes for resources outside offline regions.
    #[requires(AmbientCache)]
    0x0603 Operation set_maximum_ambient_cache_size(Runtime, u64) -> ();
    /// Create an inactive region with application-defined metadata.
    #[requires(CacheDatabase)]
    0x0610 Operation create_offline_region(Runtime, CreateRegion) -> Region;
    /// Read the regions in the runtime's database.
    #[requires(CacheDatabase)]
    0x0611 Query offline_regions(Runtime, ()) -> Vec<Region>;
    /// Copy regions from a database file without modifying that file.
    #[requires(CacheDatabase)]
    0x0612 Operation merge_offline_regions(Runtime, String) -> Vec<Region>;
    /// Change only the supplied fields. An empty metadata buffer clears the metadata.
    #[requires(CacheDatabase)]
    #[errors(STATUS_NOT_FOUND)]
    0x0613 Operation update_offline_region(Runtime, RegionUpdate) -> Region;
    /// Read download progress.
    #[requires(CacheDatabase)]
    #[errors(STATUS_NOT_FOUND)]
    0x0614 Query offline_region_status(Runtime, i64) -> RegionStatus;
    /// Read resource freshness and offline availability.
    #[requires(CacheDatabase)]
    #[errors(STATUS_NOT_FOUND)]
    0x0615 Query offline_region_expiry(Runtime, i64) -> RegionExpiry;
    /// Mark the region's resources for revalidation.
    #[requires(CacheDatabase)]
    #[errors(STATUS_NOT_FOUND)]
    0x0616 Operation invalidate_offline_region(Runtime, i64) -> ();
    /// Delete a region from the runtime's database.
    #[requires(CacheDatabase)]
    #[errors(STATUS_NOT_FOUND)]
    0x0617 Operation delete_offline_region(Runtime, i64) -> ();
    /// Return a map handle immediately. Commands wait for creation. Release the handle even if the readiness reply is cancelled.
    0x0307 Operation create_map(Runtime, CreateMap) -> () => Map;
    /// Release the map and its target. Keep servicing caller-driven graphics until completion.
    0x0308 Operation release_map(Map: on_acceptance, ()) -> ();
    /// Apply the supplied settings together. Unspecified settings retain their values.
    0x030d Command set_map_settings(Map, MapSettings) -> ();
    /// Resize the map and its target. Already acquired frames retain their textures. Replace borrowed rings through the host.
    0x0309 Command resize(Map, LogicalExtent) -> ();
    /// Redraw a continuous map even when nothing has changed.
    0x030a Command request_repaint(Map, ()) -> ();
    /// Render a static or tile map once its resources load. Completes after the still frame result is queued.
    0x030b Operation request_still_image(Map, ()) -> ();
    /// Defer rendering changes until the outermost command group ends. Groups nest.
    0x0301 Command begin_command_group(Map, ()) -> ();
    /// End the innermost command group and publish any outstanding changes.
    0x0302 Command end_command_group(Map, ()) -> ();
    /// Load a style from UTF-8 JSON. A newer load supersedes any unfinished load.
    0x0303 Command set_style_json(Map, (), json: json) -> ();
    /// Load a style from `mln_wire::json` wire bytes. A newer load supersedes any unfinished load.
    0x030e Command set_style_wire(Map, (), wire) -> ();
    /// Load a style from a URL.
    0x0304 Command set_style_url(Map, String) -> ();
    /// Read the original JSON of the loaded style.
    0x0305 Query loaded_style_json(Map, ()) -> String [json];
    /// Read the current style URL, absent for inline JSON.
    0x0306 Query style_url(Map, ()) -> Option<String>;
    /// Set a global-state expression input to a JSON value.
    0x0401 Command set_global_state_property(Map, SetProperty [args]) -> ();
    /// Read the global state as a JSON object.
    0x0402 Query global_state(Map, ()) -> String [json];
    /// Set a root style property to a JSON value. JSON null restores its default.
    0x0403 Command set_style_root_property(Map, SetProperty [args]) -> ();
    /// Read a root style property as JSON, or none when unset.
    0x0404 Query style_root_property(Map, String) -> Option<String> [json];
    /// Set a layer property or filter to a JSON value.
    #[errors(STATUS_NOT_FOUND)]
    0x0405 Command set_style_layer_property(Map, SetLayerProperty [args]) -> ();
    /// Read a layer property or filter as JSON. A missing layer reports not found.
    #[errors(STATUS_NOT_FOUND)]
    0x0406 Query style_layer_property(Map, LayerProperty [args]) -> Option<String> [json];
    /// Read a layer as JSON, or none if it does not exist.
    0x0407 Query style_layer_json(Map, String) -> Option<String> [json];
    /// Read a source as style JSON, omitting in-memory data, or none if it does not exist.
    0x0408 Query style_source_json(Map, String) -> Option<String> [json];
    /// Read all sources in style order as a JSON object keyed by source ID.
    0x0409 Query style_sources_json(Map, ()) -> String [json];
    /// Add a source from its style JSON.
    #[errors(STATUS_ALREADY_EXISTS)]
    0x040a Command add_style_source(Map, AddSource [args]) -> ();
    /// Remove a source and its feature state. Layers must release the source first.
    #[errors(STATUS_NOT_FOUND)]
    0x040b Command remove_style_source(Map, String) -> ();
    /// Add a layer below the given layer or at the top when omitted.
    #[errors(STATUS_ALREADY_EXISTS, STATUS_NOT_FOUND)]
    0x040c Command add_style_layer(Map, AddLayer [args]) -> ();
    /// Move a layer below the given layer or to the top when omitted.
    #[errors(STATUS_NOT_FOUND)]
    0x040d Command move_style_layer(Map, MoveLayer [args]) -> ();
    /// Remove a layer. A missing layer reports not found.
    #[errors(STATUS_NOT_FOUND)]
    0x040e Command remove_style_layer(Map, String) -> ();
    /// Remove an image. A missing image reports not found.
    #[errors(STATUS_NOT_FOUND)]
    0x040f Command remove_style_image(Map, String) -> ();
    /// Re-evaluate uses of the named host functions. An empty list invalidates all functions.
    0x0410 Command invalidate_expression_functions(Map, Vec<String>) -> ();
    /// Replace a source with UTF-8 GeoJSON bytes. Only the newest waiting update survives. Invalid data leaves the source unchanged.
    #[errors(STATUS_NOT_FOUND)]
    0x0411 Command set_geo_json_source_data(Map, String, geojson: json) -> ();
    /// Replace a source with `mln_wire::json` wire GeoJSON bytes. Only the newest waiting update survives. Invalid data leaves the source unchanged.
    #[errors(STATUS_NOT_FOUND)]
    0x0420 Command set_geo_json_source_wire(Map, String, geojson) -> ();
    /// Load a GeoJSON source from a URL and cancel any waiting data update.
    #[errors(STATUS_NOT_FOUND)]
    0x0412 Command set_geo_json_source_url(Map, SourceUrl) -> ();
    /// List the style layers from bottom to top. Omitted zoom limits are unbounded.
    0x0413 Query style_layers(Map, ()) -> Vec<StyleLayer>;
    /// Install or replace a premultiplied RGBA8 image. Rows are stride bytes apart. Pixel ratio defaults to one.
    0x0414 Command set_style_image(Map, SetStyleImage, pixels) -> ();
    /// Register an initially transparent image. Replacing it discards its previous frame.
    0x0415 Command set_dynamic_style_image(Map, DynamicStyleImage) -> ();
    /// Publish premultiplied RGBA8 pixels for a matching dynamic image. Only the latest frame is drawn.
    0x0416 Command update_style_image(Map, ImageFrame, pixels) -> ();
    /// Read image metadata and tightly packed premultiplied RGBA8 pixels. Dynamic and missing images return no pixels.
    0x0417 Query style_image(Map, String) -> Option<StyleImageInfo>, pixels;
    /// Update source settings atomically. Only GeoJSON supports synchronous tiling.
    #[errors(STATUS_NOT_FOUND)]
    0x0418 Command set_style_source_options(Map, SourceOptions) -> ();
    /// Update corners and optionally supply a URL or a premultiplied RGBA8 image. Pass empty pixels without an image.
    #[errors(STATUS_NOT_FOUND)]
    0x0419 Command update_image_source(Map, ImageSourceUpdate, pixels) -> ();
    /// Change video corners, playback or position. Omitted settings are preserved. Requires video support.
    #[errors(STATUS_NOT_FOUND)]
    0x041a Command update_video_source(Map, VideoSourceUpdate) -> ();
    /// Merge a JSON object into one feature's state. Removing its source or loading a style clears it.
    0x041b Command set_feature_state(Map, SetFeatureState [args]) -> ();
    /// Read one feature's state as a JSON object. Numeric IDs match their shortest decimal text.
    0x041c Query feature_state(Map, FeatureSelector) -> String [json];
    /// Remove one key, all keys when empty, or every feature in the source layer when the ID is omitted.
    0x041d Command remove_feature_state(Map, FeatureSelector) -> ();
    /// Invalidate selected plugin source tiles and reload those the map still needs.
    #[errors(STATUS_NOT_FOUND)]
    0x041e Command invalidate_source_tiles(Map, InvalidateSourceTiles) -> ();
    /// Publish all regions together. `GpuImageReleased` names the imported frame when all reads finish.
    0x041f Operation update_dynamic_images(Map, DynamicImages) -> ();
    /// Query the last rendered features in logical pixels, optionally limited to style layer IDs and a JSON filter.
    0x0501 Query query_rendered_features(Map, RenderedQuery) -> Vec<RenderedFeature>;
    /// Read loaded GeoJSON or tile features. Layer IDs name source layers. A JSON filter narrows the results.
    0x0502 Query query_source_features(Map, SourceQuery) -> Vec<SourceFeature>;
    /// Read a cluster's direct children or a page of its leaves as a GeoJSON `FeatureCollection`. IDs belong to the current data.
    0x0503 Query cluster_features(Map, ClusterQuery) -> String [json];
    /// Read the zoom where a cluster splits into multiple children.
    0x0504 Query cluster_expansion_zoom(Map, Cluster) -> u32;
}

pub fn methods() -> impl Iterator<Item = &'static Method> {
    METHODS.iter().chain(ASYNC_METHODS)
}
