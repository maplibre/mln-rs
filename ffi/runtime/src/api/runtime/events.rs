//! The events of a runtime and its maps.

use mln_engine::map::{CameraChange, MapEvent, RenderFrameStatus};
use mln_engine::text::glyph::{GlyphFont, GlyphRange};
use mln_engine::tile::OverscaledTileID;
use mln_runtime::{EventSource, RuntimeEventKind};
use mln_style::StyleLoadError;
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;
use mln_style::sprite::Sprite;

#[cfg(doc)]
use super::RuntimeEvents;
use super::{OfflineRegionId, OfflineRegionStatus, RenderMode, Runtime, RuntimeEventType, RuntimeMaps};
use crate::api::map::Map;
use crate::api::runtime::ResourceErrorReason;
use crate::ffi;
use crate::vocab::Completion;

/// Whether a camera change jumps or animates.
#[ffi::remote(mln_engine::map::CameraChangeMode)]
#[repr(u32)]
pub enum CameraChangeMode {
    Immediate = 0,
    Animated = 1,
}

/// What moved the camera.
#[ffi::remote(mln_engine::map::CameraChangeSource)]
#[repr(u32)]
pub enum CameraChangeSource {
    /// A camera command outside a gesture, or the map itself, as when a resize
    /// keeps the camera within its bounds.
    Command = 0,
    /// A gesture that a gesture recognizer recognized.
    Gesture = 1,
    /// The glide and snap after a gesture recognizer's gesture.
    Momentum = 2,
}

/// The parts of the camera that a gesture moves.
///
/// A part that a limit holds, such as the zoom at its maximum, still reports
/// that the gesture moves it. A zoom, a rotation, or a tilt about a screen
/// point also moves the center to keep the point in place, but reports only
/// its own part.
#[ffi::flags(bits(
    /// The center moves with the map's content, as a drag moves it.
    PAN = 0,
    ZOOM = 1,
    BEARING = 2,
    PITCH = 3,
), c_bit_prefix = "camera_change_part")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CameraChangeParts(u32);

impl From<mln_engine::map::CameraParts> for CameraChangeParts {
    fn from(parts: mln_engine::map::CameraParts) -> Self {
        let mut set = Self::default();
        for (moved, part) in [
            (parts.pan, Self::PAN),
            (parts.zoom, Self::ZOOM),
            (parts.bearing, Self::BEARING),
            (parts.pitch, Self::PITCH),
        ] {
            if moved {
                set.insert(part);
            }
        }
        set
    }
}

/// Why a map failed to load a style.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum MapLoadError {
    #[default]
    Unknown = 0,
    /// The style document isn't a valid style.
    StyleParse = 1,
    /// The style's request failed, such as with a 404 or a missing file.
    StyleLoad = 2,
}

/// A step in loading a tile.
#[ffi::remote(mln_engine::TileOperation)]
#[repr(u32)]
pub enum TileOperation {
    RequestedFromCache = 0,
    RequestedFromNetwork = 1,
    LoadFromNetwork = 2,
    LoadFromCache = 3,
    StartParse = 4,
    EndParse = 5,
    Error = 6,
    Cancelled = 7,
    NullOp = 8,
}

/// Statistics about the frames that a map renders.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderingStats {
    /// The time that the frame took to encode, in milliseconds.
    pub encoding_time_ms: f64,
    /// The time that the frame took to render, in milliseconds.
    pub rendering_time_ms: f64,
    /// The frames rendered so far.
    pub frame_count: i64,
    /// The draw calls in the frame.
    pub draw_call_count: i64,
    /// The draw calls in every frame so far.
    pub total_draw_call_count: i64,
}

/// The details of [`RuntimeEventType::MapRenderFrameFinished`].
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RuntimeEventRenderFrame {
    pub mode: RenderMode,
    pub needs_repaint: bool,
    pub placement_changed: bool,
    pub stats: RenderingStats,
}

/// The details of [`RuntimeEventType::MapCameraWillChange`] and
/// [`RuntimeEventType::MapCameraDidChange`].
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeEventCameraChange {
    pub mode: CameraChangeMode,
    pub source: CameraChangeSource,
    /// The parts of the camera that a gesture or its momentum moves. Empty for
    /// [`CameraChangeSource::Command`].
    pub parts: CameraChangeParts,
}

/// The details of [`RuntimeEventType::MapLoadingFailed`].
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeEventLoadingFailed {
    pub error: MapLoadError,
}

/// The details of [`RuntimeEventType::MapStyleImageMissing`].
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeEventStyleImage {
    pub image_id: String,
}

/// The details of [`RuntimeEventType::MapSourceChanged`].
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeEventSourceChanged {
    pub source_id: String,
}

/// The ID of a tile.
///
/// [`canonical_x`](Self::canonical_x) and
/// [`canonical_y`](Self::canonical_y) place the tile in the source's grid at
/// zoom [`canonical_z`](Self::canonical_z).
/// [`overscaled_z`](Self::overscaled_z) is the zoom that the map draws the
/// tile at, and is greater when the source has no tiles that deep.
/// [`wrap`](Self::wrap) says which copy of the world holds the tile: zero for
/// the main one, negative to the west, and positive to the east.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TileId {
    pub overscaled_z: u32,
    pub wrap: i32,
    pub canonical_z: u32,
    pub canonical_x: u32,
    pub canonical_y: u32,
}

impl From<OverscaledTileID> for TileId {
    fn from(id: OverscaledTileID) -> Self {
        Self {
            overscaled_z: u32::from(id.overscaled_z),
            wrap: i32::from(id.wrap),
            canonical_z: u32::from(id.canonical.z),
            canonical_x: id.canonical.x,
            canonical_y: id.canonical.y,
        }
    }
}

/// The details of [`RuntimeEventType::MapTileAction`].
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeEventTileAction {
    /// The source that the tile belongs to.
    pub source_id: String,
    pub operation: TileOperation,
    pub tile_id: TileId,
}

/// The details of a glyph event.
///
/// The event covers the glyphs from [`first`](Self::first) to
/// [`last`](Self::last), both included.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeEventGlyphs {
    /// The fonts that the glyphs come from, in order of preference.
    #[ffi(c_count = "font_count")]
    pub font_stack: Vec<String>,
    pub first: u32,
    pub last: u32,
    pub font_face: bool,
}

/// The details of a sprite event.
///
/// [`id`](Self::id) and [`url`](Self::url) are both empty when the style has
/// no sprite.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeEventSprite {
    pub id: String,
    pub url: String,
}

/// The details of [`RuntimeEventType::OfflineRegionStatusChanged`].
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeEventOfflineRegionStatus {
    pub region_id: OfflineRegionId,
    pub status: OfflineRegionStatus,
}

/// The details of [`RuntimeEventType::OfflineRegionResponseError`].
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeEventOfflineRegionResponseError {
    pub region_id: OfflineRegionId,
    pub reason: ResourceErrorReason,
}

/// The details of an event, which its type selects.
#[ffi::union]
#[derive(Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum RuntimeEventPayload {
    /// An event without details.
    None = 0,
    CameraChange(RuntimeEventCameraChange) = 1,
    LoadingFailed(RuntimeEventLoadingFailed) = 2,
    RenderFrame(RuntimeEventRenderFrame) = 3,
    StyleImage(RuntimeEventStyleImage) = 4,
    TileAction(RuntimeEventTileAction) = 5,
    SourceChanged(RuntimeEventSourceChanged) = 6,
    OfflineRegionStatus(RuntimeEventOfflineRegionStatus) = 7,
    OfflineRegionResponseError(RuntimeEventOfflineRegionResponseError) = 8,
    Glyphs(RuntimeEventGlyphs) = 9,
    Sprite(RuntimeEventSprite) = 10,
}

/// An event that a runtime or one of its maps raised.
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeEvent {
    pub event_type: RuntimeEventType,
    /// The map that raised the event, or none for an event of the runtime's
    /// own, one of [`RuntimeEvents::ALL_RUNTIME_EVENTS`]. A map that nothing
    /// holds any more, such as one whose release completed, is none too.
    pub source: Option<Map>,
    /// For a map event, a snapshot of the map with this generation or a later
    /// one includes what the event reports. Zero for a runtime event.
    pub generation: u64,
    /// The error's text for an event that reports a failure, or none.
    pub message: Option<String>,
    /// The event's details.
    pub payload: RuntimeEventPayload,
}

impl RuntimeEvent {
    /// The event that `event` reports, whose source map `maps` finds.
    fn new(event: &mln_runtime::RuntimeEvent, maps: &RuntimeMaps) -> Self {
        let (source, generation) = match event.source {
            EventSource::Runtime => (None, 0),
            EventSource::Map { id, generation } => (maps.get(id), generation),
        };
        let (payload, message) = payload(&event.kind);
        Self {
            event_type: event.kind.event_type().into(),
            source,
            generation,
            message: message.filter(|message| !message.is_empty()).map(str::to_owned),
            payload,
        }
    }
}

/// An event's payload, and its message.
fn payload(kind: &RuntimeEventKind) -> (RuntimeEventPayload, Option<&str>) {
    match kind {
        RuntimeEventKind::Map(event) => map_payload(event),
        RuntimeEventKind::OfflineRegionStatusChanged { region_id, status } => (
            RuntimeEventPayload::OfflineRegionStatus(RuntimeEventOfflineRegionStatus {
                region_id: OfflineRegionId(*region_id),
                status: status.into(),
            }),
            None,
        ),
        RuntimeEventKind::OfflineRegionResponseError { region_id, error } => (
            RuntimeEventPayload::OfflineRegionResponseError(RuntimeEventOfflineRegionResponseError {
                region_id: OfflineRegionId(*region_id),
                reason: error.reason.into(),
            }),
            Some(error.message.as_str()),
        ),
    }
}

fn map_payload(event: &MapEvent) -> (RuntimeEventPayload, Option<&str>) {
    match event {
        MapEvent::CameraWillChange(change) | MapEvent::CameraDidChange(change) => {
            (RuntimeEventPayload::CameraChange(camera_change(*change)), None)
        }
        MapEvent::LoadingFailed(error) => {
            let kind = match error {
                StyleLoadError::Parse(_) => MapLoadError::StyleParse,
                StyleLoadError::Load(_) => MapLoadError::StyleLoad,
            };
            (RuntimeEventPayload::LoadingFailed(RuntimeEventLoadingFailed { error: kind }), Some(error.message()))
        }
        MapEvent::RenderError(error) => (RuntimeEventPayload::None, Some(error.message.as_str())),
        MapEvent::RenderFrameFinished(status) => (RuntimeEventPayload::RenderFrame(render_frame(status)), None),
        MapEvent::StyleImageMissing { id } => {
            (RuntimeEventPayload::StyleImage(RuntimeEventStyleImage { image_id: id.clone() }), None)
        }
        MapEvent::TileAction { op, id, source_id } => (
            RuntimeEventPayload::TileAction(RuntimeEventTileAction {
                source_id: source_id.clone(),
                operation: *op,
                tile_id: (*id).into(),
            }),
            None,
        ),
        MapEvent::SourceChanged { source_id } => {
            (RuntimeEventPayload::SourceChanged(RuntimeEventSourceChanged { source_id: source_id.clone() }), None)
        }
        MapEvent::GlyphsRequested { font_stack, range } | MapEvent::GlyphsLoaded { font_stack, range } => {
            (RuntimeEventPayload::Glyphs(glyphs(font_stack, *range)), None)
        }
        MapEvent::GlyphsError { font_stack, range, error } => {
            (RuntimeEventPayload::Glyphs(glyphs(font_stack, *range)), Some(error.message.as_str()))
        }
        MapEvent::SpriteRequested(sprite) | MapEvent::SpriteLoaded(sprite) => {
            (RuntimeEventPayload::Sprite(self::sprite(sprite.as_ref())), None)
        }
        MapEvent::SpriteError(sprite, error) => {
            (RuntimeEventPayload::Sprite(self::sprite(sprite.as_ref())), Some(error.message.as_str()))
        }
        MapEvent::CameraIsChanging
        | MapEvent::StyleLoaded
        | MapEvent::LoadingStarted
        | MapEvent::LoadingFinished
        | MapEvent::Idle
        | MapEvent::RenderFrameStarted
        | MapEvent::RenderMapStarted
        | MapEvent::RenderMapFinished(_) => (RuntimeEventPayload::None, None),
    }
}

fn camera_change(change: CameraChange) -> RuntimeEventCameraChange {
    RuntimeEventCameraChange { mode: change.mode, source: change.source, parts: change.parts.into() }
}

fn render_frame(status: &RenderFrameStatus) -> RuntimeEventRenderFrame {
    let stats = &status.rendering_stats;
    RuntimeEventRenderFrame {
        mode: status.mode,
        needs_repaint: status.needs_repaint,
        placement_changed: status.placement_changed,
        stats: RenderingStats {
            // The renderer measures these in seconds.
            encoding_time_ms: stats.encoding_time * 1000.0,
            rendering_time_ms: stats.rendering_time * 1000.0,
            frame_count: i64::from(stats.num_frames),
            draw_call_count: i64::from(stats.num_draw_calls),
            total_draw_call_count: i64::from(stats.total_draw_calls),
        },
    }
}

fn glyphs(font_stack: &[String], range: GlyphRange) -> RuntimeEventGlyphs {
    RuntimeEventGlyphs {
        font_stack: font_stack.to_vec(),
        first: u32::from(range.first),
        last: u32::from(range.second),
        font_face: range.font != GlyphFont::FontPBF,
    }
}

fn sprite(sprite: Option<&Sprite>) -> RuntimeEventSprite {
    let (id, url) = sprite.map_or(("", ""), |sprite| (sprite.id.as_str(), sprite.sprite_url.as_str()));
    RuntimeEventSprite { id: id.to_owned(), url: url.to_owned() }
}

/// Receives a runtime's events, in the order that they happened.
///
/// # Threads
///
/// Runs on the runtime's thread unless its registration names a delivery
/// queue.
#[ffi::callback(stream(capacity = 1024, overflow = fail, item = RuntimeEvent, batch))]
pub trait RuntimeEventCallback: Send + Sync {
    /// A batch of events, oldest first.
    fn events(&self, events: &[RuntimeEvent]);
}

/// An event callback, for [`Runtime::set_event_handler`].
#[ffi::registration(revoke = Runtime::clear_event_handler)]
pub struct RuntimeEventHandler {
    pub callback: Box<dyn RuntimeEventCallback>,
}

#[ffi::export]
impl Runtime {
    /// Sends the events of the runtime and its maps to a callback.
    ///
    /// The callback replaces the one set before.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    #[ffi(stream = "events", execution = command)]
    pub fn set_event_handler(&self, handler: RuntimeEventHandler) -> Result<Completion<()>, Error> {
        let maps = self.maps();
        let callback = handler.callback;
        self.inner().set_event_handler(move |events: &[mln_runtime::RuntimeEvent]| {
            let events: Vec<RuntimeEvent> = events.iter().map(|event| RuntimeEvent::new(event, &maps)).collect();
            callback.events(&events);
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mln_engine::map::CameraParts;
    use mln_engine::storage::ResourceError;
    use mln_engine::storage::response::Reason;
    use mln_runtime::MapId;
    use mln_style::tile_id::CanonicalTileID;

    use super::*;

    fn event(source: EventSource, kind: RuntimeEventKind) -> RuntimeEvent {
        RuntimeEvent::new(&mln_runtime::RuntimeEvent { source, kind }, &RuntimeMaps::default())
    }

    fn map_event(event: MapEvent) -> RuntimeEvent {
        self::event(EventSource::Map { id: MapId(3), generation: 9 }, RuntimeEventKind::Map(event))
    }

    #[test]
    fn a_map_event_carries_its_generation_details_and_message() {
        let camera = map_event(MapEvent::CameraWillChange(CameraChange {
            mode: CameraChangeMode::Animated,
            source: CameraChangeSource::Gesture,
            parts: CameraParts { pan: true, bearing: true, ..CameraParts::default() },
        }));
        // No map holds the ID, so the event names none.
        assert_eq!(
            (camera.event_type, camera.source, camera.generation),
            (RuntimeEventType::MapCameraWillChange, None, 9)
        );
        assert_eq!(camera.message, None);
        assert_eq!(
            camera.payload,
            RuntimeEventPayload::CameraChange(RuntimeEventCameraChange {
                mode: CameraChangeMode::Animated,
                source: CameraChangeSource::Gesture,
                parts: CameraChangeParts::PAN.union(CameraChangeParts::BEARING),
            })
        );

        let tile = map_event(MapEvent::TileAction {
            op: TileOperation::EndParse,
            id: OverscaledTileID::new(4, -1, CanonicalTileID::new(3, 1, 2)),
            source_id: "tiles".into(),
        });
        assert_eq!(
            tile.payload,
            RuntimeEventPayload::TileAction(RuntimeEventTileAction {
                source_id: "tiles".into(),
                operation: TileOperation::EndParse,
                tile_id: TileId { overscaled_z: 4, wrap: -1, canonical_z: 3, canonical_x: 1, canonical_y: 2 },
            })
        );

        let glyphs = map_event(MapEvent::GlyphsError {
            font_stack: vec!["Open Sans".into(), "Noto".into()],
            range: GlyphRange::new(256, 511, GlyphFont::FontPBF),
            error: Error::failed("no glyphs"),
        });
        assert_eq!(glyphs.message.as_deref(), Some("no glyphs"));
        assert_eq!(
            glyphs.payload,
            RuntimeEventPayload::Glyphs(RuntimeEventGlyphs {
                font_stack: vec!["Open Sans".into(), "Noto".into()],
                first: 256,
                last: 511,
                font_face: false,
            })
        );
    }

    #[test]
    fn a_runtime_event_names_no_map() {
        let offline = event(
            EventSource::Runtime,
            RuntimeEventKind::OfflineRegionResponseError {
                region_id: 5,
                error: ResourceError::new(Reason::NotFound, "no tile"),
            },
        );
        assert_eq!(
            (offline.event_type, offline.source, offline.generation),
            (RuntimeEventType::OfflineRegionResponseError, None, 0)
        );
        assert_eq!(offline.message.as_deref(), Some("no tile"));
        assert_eq!(
            offline.payload,
            RuntimeEventPayload::OfflineRegionResponseError(RuntimeEventOfflineRegionResponseError {
                region_id: OfflineRegionId(5),
                reason: ResourceErrorReason::NotFound,
            })
        );
    }

    #[test]
    fn frame_stats_arrive_in_milliseconds() {
        let stats = mln_engine::RenderingStats { encoding_time: 0.5, num_frames: 3, ..Default::default() };
        let frame = map_event(MapEvent::RenderFrameFinished(RenderFrameStatus {
            mode: RenderMode::Full,
            needs_repaint: true,
            placement_changed: false,
            rendering_stats: Arc::new(stats),
        }));
        let RuntimeEventPayload::RenderFrame(frame) = frame.payload else { panic!("{:?}", frame.payload) };
        assert_eq!((frame.mode, frame.needs_repaint, frame.stats.frame_count), (RenderMode::Full, true, 3));
        assert_eq!(frame.stats.encoding_time_ms, 500.0);
    }
}
