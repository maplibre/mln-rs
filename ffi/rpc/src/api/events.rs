//! Notifications share the reply stream. Their envelope has no request ID.

use mln_wire::Wire;

use super::camera::TransitionEnd;
use super::resources::{ResourceRequest, TransformRequest};
use super::tiles::{TileFetch, TileRelease};
use crate::types::WireTileId;

/// Draining transfers the request to the host. Answer or dispose of it once.
#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TransformTask {
    pub request: super::ResourceTransformRequestHandle,
    pub input: TransformRequest,
}

/// Draining transfers the request to the host. Answer or dispose of it once.
#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct ResourceTask {
    pub request: super::ResourceRequestHandle,
    pub input: ResourceRequest,
}

/// Draining transfers the request to the host. Answer or dispose of it once.
#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TileTask {
    pub request: super::TileRequestHandle,
    pub input: TileFetch,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum Notice {
    RuntimeEvents(RuntimeEvents),
    TransitionEnd(TransitionEnd),
    TransformRequest(TransformTask),
    ResourceRequest(ResourceTask),
    TileRequest(TileTask),
    /// Stop work on this request. The host still owns the handle until it answers or disposes of it.
    RequestCancelled(u64),
    /// The renderer dropped this tile, even if the host already delivered it.
    TileReleased(TileRelease),
    /// The subscription has no more users or outstanding tiles.
    TileSourceReleased(u64),
    /// No renderer can read this imported image again, including after asynchronous rejection.
    GpuImageReleased(u64),
    Log(LogRecord),
    /// All records for this subscription have been published.
    LogsReleased(u64),
    /// Reports lost telemetry at the first dropped notice's position in this drain.
    Overflow(NoticeOverflow),
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct NoticeOverflow {
    pub logs: u64,
    pub events: u64,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct RuntimeEvents {
    pub runtime: super::RuntimeHandle,
    pub events: Vec<RuntimeEvent>,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct RuntimeEvent {
    pub source: u64,
    pub generation: u64,
    pub message: String,
    pub payload: EventKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventSource {
    Map,
    Runtime,
}

macro_rules! events {
    ($($source:ident $tag:ident $(($payload:ty))?,)*) => {
        #[derive(Clone, Debug, PartialEq, Wire)]
        #[wire(schema = crate::schema)]
        pub enum EventKind { $($tag $(($payload))?,)* }
        pub const EVENT_SOURCES: &[EventSource] = &[$(EventSource::$source,)*];
    };
}

events! {
    Map MapCameraWillChange(CameraChange),
    Map MapCameraIsChanging(CameraMotion),
    Map MapCameraDidChange(CameraChange),
    Map MapStyleLoaded,
    Map MapLoadingStarted,
    Map MapLoadingFinished,
    Map MapLoadingFailed(MapLoadError),
    Map MapIdle,
    Map MapRenderError,
    Map MapRenderFrameStarted,
    Map MapRenderFrameFinished(RenderFrame),
    Map MapRenderMapStarted,
    Map MapRenderMapFinished(FrameMode),
    Map MapStyleImageMissing(String),
    Map MapTileAction(TileAction),
    Map MapSourceChanged(String),
    Runtime OfflineRegionStatusChanged(RegionProgress),
    Runtime OfflineRegionResponseError(RegionError),
    Map MapGlyphsRequested(Glyphs),
    Map MapGlyphsLoaded(Glyphs),
    Map MapGlyphsError(Glyphs),
    Map MapSpriteRequested(Sprite),
    Map MapSpriteLoaded(Sprite),
    Map MapSpriteError(Sprite),
    Map MapCameraNotch(CameraNotch),
    Map MapCameraMotionChanged(CameraMotion),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum CameraChangeMode {
    Immediate,
    Animated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum CameraChangeSource {
    Command,
    Gesture,
    Momentum,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraChange {
    pub mode: CameraChangeMode,
    pub source: CameraChangeSource,
    pub pan: bool,
    pub zoom: bool,
    pub bearing: bool,
    pub pitch: bool,
    pub gesture_in_progress: bool,
    pub transition_in_progress: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraMotion {
    pub gesture_in_progress: bool,
    pub transition_in_progress: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum CameraAxis {
    Zoom,
    Bearing,
    Pitch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum CameraNotchSource {
    Active,
    Momentum,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct CameraNotch {
    pub axis: CameraAxis,
    pub value: f64,
    pub kind: u32,
    pub source: CameraNotchSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum MapLoadError {
    StyleParse,
    StyleLoad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum FrameMode {
    Partial,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct FrameStats {
    pub encoding_time_ms: f64,
    pub rendering_time_ms: f64,
    pub frame_count: u64,
    pub draw_call_count: i32,
    pub total_draw_call_count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct RenderFrame {
    pub mode: FrameMode,
    pub needs_repaint: bool,
    pub placement_changed: bool,
    pub stats: FrameStats,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum TileOperation {
    RequestedFromCache,
    RequestedFromNetwork,
    LoadFromNetwork,
    LoadFromCache,
    StartParse,
    EndParse,
    Error,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct TileAction {
    pub source_id: String,
    pub operation: TileOperation,
    pub tile_id: WireTileId,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct Glyphs {
    pub font_stack: Vec<String>,
    pub first: u32,
    pub last: u32,
    pub font_face: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct Sprite {
    pub id: String,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum DownloadState {
    Inactive,
    Active,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct RegionStatus {
    pub download_state: DownloadState,
    pub completed_resource_count: u64,
    pub completed_resource_size: u64,
    pub completed_tile_count: u64,
    pub required_tile_count: u64,
    pub completed_tile_size: u64,
    pub required_resource_count: u64,
    pub required_resource_count_is_precise: bool,
    pub complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct RegionProgress {
    pub region_id: i64,
    pub status: RegionStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ResourceFailure {
    NotFound,
    Server,
    Connection,
    RateLimit,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct RegionError {
    pub region_id: i64,
    pub reason: ResourceFailure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum LogSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum LogEvent {
    General,
    Setup,
    ParseStyle,
    ParseTile,
    Render,
    Style,
    Database,
    HttpRequest,
    Sprite,
    Image,
    GraphicsBackend,
    Crash,
    Glyph,
    Timing,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct LogRecord {
    pub subscription: u64,
    pub severity: LogSeverity,
    pub event: LogEvent,
    pub code: Option<i64>,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct LogSeverities {
    pub info: bool,
    pub warning: bool,
    pub error: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct LogOptions {
    pub subscription: u64,
    /// Also write these levels to the platform log.
    pub platform: LogSeverities,
    /// Levels to publish on the native log thread. Defaults to info and warning.
    pub asynchronous: Option<LogSeverities>,
}
