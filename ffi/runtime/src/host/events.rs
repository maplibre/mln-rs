//! Translate engine events into owned mailbox batches.

use ::mln_engine::map::{CameraChange, CameraChangeMode, CameraChangeSource, CameraMotionState, CameraParts, MapEvent};
use ::mln_engine::{RenderMode, TileOperation};
use mln_engine::camera::{CameraAxis, NotchSource};
use mln_engine::storage::offline::{OfflineRegionDownloadState, OfflineRegionStatus};
use mln_engine::storage::response::Reason;
use mln_engine::text::glyph::{GlyphFont, GlyphRange};
use mln_rpc::api::events::{self as wire, EventKind};
use mln_style::StyleLoadError;
use mln_style::sprite::Sprite;

use crate::{EventSource, MapId, RuntimeEvent, RuntimeEventKind};

pub(crate) fn batch(events: &[RuntimeEvent], runtime: u64, map_handle: impl Fn(MapId) -> u64) -> wire::Notice {
    let events = events
        .iter()
        .map(|event| {
            let (source, generation) = match event.source {
                EventSource::Runtime => (runtime, 0),
                EventSource::Map { id, generation } => (map_handle(id), generation),
            };
            let mut message = String::new();
            let payload = match &event.kind {
                RuntimeEventKind::Map(event) => map_payload(event, &mut message),
                RuntimeEventKind::OfflineRegionStatusChanged { region_id, status } => {
                    EventKind::OfflineRegionStatusChanged(wire::RegionProgress {
                        region_id: *region_id,
                        status: offline_status(status),
                    })
                }
                RuntimeEventKind::OfflineRegionResponseError { region_id, error } => {
                    message.clone_from(&error.message);
                    EventKind::OfflineRegionResponseError(wire::RegionError {
                        region_id: *region_id,
                        reason: match error.reason {
                            Reason::NotFound => wire::ResourceFailure::NotFound,
                            Reason::Server => wire::ResourceFailure::Server,
                            Reason::Connection => wire::ResourceFailure::Connection,
                            Reason::RateLimit => wire::ResourceFailure::RateLimit,
                            Reason::Other => wire::ResourceFailure::Other,
                        },
                    })
                }
            };
            wire::RuntimeEvent { source, generation, message, payload }
        })
        .collect();
    wire::Notice::RuntimeEvents(wire::RuntimeEvents { runtime: mln_rpc::api::RuntimeHandle(runtime), events })
}

pub(crate) fn frame_mode(mode: RenderMode) -> wire::FrameMode {
    match mode {
        RenderMode::Partial => wire::FrameMode::Partial,
        RenderMode::Full => wire::FrameMode::Full,
    }
}

fn map_payload(event: &MapEvent, message: &mut String) -> EventKind {
    match event {
        MapEvent::CameraWillChange(change) => EventKind::MapCameraWillChange(camera_change(*change)),
        MapEvent::CameraDidChange(change) => EventKind::MapCameraDidChange(camera_change(*change)),
        MapEvent::CameraIsChanging(motion) => EventKind::MapCameraIsChanging(camera_motion(*motion)),
        MapEvent::CameraMotionChanged(motion) => EventKind::MapCameraMotionChanged(camera_motion(*motion)),
        MapEvent::CameraNotch(n) => EventKind::MapCameraNotch(wire::CameraNotch {
            axis: match n.axis {
                CameraAxis::Zoom => wire::CameraAxis::Zoom,
                CameraAxis::Bearing => wire::CameraAxis::Bearing,
                CameraAxis::Pitch => wire::CameraAxis::Pitch,
            },
            source: match n.source {
                NotchSource::Active => wire::CameraNotchSource::Active,
                NotchSource::Momentum => wire::CameraNotchSource::Momentum,
            },
            value: n.value,
            kind: n.kind,
        }),
        MapEvent::LoadingFailed(error) => {
            message.push_str(error.message());
            EventKind::MapLoadingFailed(match error {
                StyleLoadError::Parse(_) => wire::MapLoadError::StyleParse,
                StyleLoadError::Load(_) => wire::MapLoadError::StyleLoad,
            })
        }
        MapEvent::RenderError(error) => {
            message.push_str(error.message());
            EventKind::MapRenderError
        }
        MapEvent::RenderFrameFinished(status) => {
            let stats = &status.rendering_stats;
            EventKind::MapRenderFrameFinished(wire::RenderFrame {
                mode: frame_mode(status.mode),
                needs_repaint: status.needs_repaint,
                placement_changed: status.placement_changed,
                stats: wire::FrameStats {
                    encoding_time_ms: stats.encoding_time * 1000.0,
                    rendering_time_ms: stats.rendering_time * 1000.0,
                    frame_count: stats.num_frames,
                    draw_call_count: stats.num_draw_calls,
                    total_draw_call_count: stats.total_draw_calls,
                },
            })
        }
        MapEvent::StyleImageMissing { id } => EventKind::MapStyleImageMissing(id.clone()),
        MapEvent::SourceChanged { source_id } => EventKind::MapSourceChanged(source_id.clone()),
        MapEvent::TileAction { op, id, source_id } => EventKind::MapTileAction(wire::TileAction {
            source_id: source_id.clone(),
            operation: match op {
                TileOperation::RequestedFromCache => wire::TileOperation::RequestedFromCache,
                TileOperation::RequestedFromNetwork => wire::TileOperation::RequestedFromNetwork,
                TileOperation::LoadFromNetwork => wire::TileOperation::LoadFromNetwork,
                TileOperation::LoadFromCache => wire::TileOperation::LoadFromCache,
                TileOperation::StartParse => wire::TileOperation::StartParse,
                TileOperation::EndParse => wire::TileOperation::EndParse,
                TileOperation::Error => wire::TileOperation::Error,
                TileOperation::Cancelled => wire::TileOperation::Cancelled,
            },
            tile_id: mln_rpc::types::WireTileId {
                overscaled_z: u32::from(id.overscaled_z),
                wrap: 0,
                canonical_z: u32::from(id.canonical.z),
                canonical_x: id.canonical.x,
                canonical_y: id.canonical.y,
            },
        }),
        MapEvent::GlyphsRequested { font_stack, range } => EventKind::MapGlyphsRequested(glyphs(font_stack, *range)),
        MapEvent::GlyphsLoaded { font_stack, range } => EventKind::MapGlyphsLoaded(glyphs(font_stack, *range)),
        MapEvent::GlyphsError { font_stack, range, error } => {
            message.push_str(error.message());
            EventKind::MapGlyphsError(glyphs(font_stack, *range))
        }
        MapEvent::SpriteRequested(s) => EventKind::MapSpriteRequested(sprite(s.as_ref())),
        MapEvent::SpriteLoaded(s) => EventKind::MapSpriteLoaded(sprite(s.as_ref())),
        MapEvent::SpriteError(s, error) => {
            message.push_str(error.message());
            EventKind::MapSpriteError(sprite(s.as_ref()))
        }
        MapEvent::StyleLoaded => EventKind::MapStyleLoaded,
        MapEvent::LoadingStarted => EventKind::MapLoadingStarted,
        MapEvent::LoadingFinished => EventKind::MapLoadingFinished,
        MapEvent::Idle => EventKind::MapIdle,
        MapEvent::RenderFrameStarted => EventKind::MapRenderFrameStarted,
        MapEvent::RenderMapStarted => EventKind::MapRenderMapStarted,
        MapEvent::RenderMapFinished(mode) => EventKind::MapRenderMapFinished(frame_mode(*mode)),
    }
}

fn camera_change(change: CameraChange) -> wire::CameraChange {
    let CameraParts { pan, zoom, bearing, pitch } = change.parts;
    wire::CameraChange {
        mode: match change.mode {
            CameraChangeMode::Immediate => wire::CameraChangeMode::Immediate,
            CameraChangeMode::Animated => wire::CameraChangeMode::Animated,
        },
        source: match change.source {
            CameraChangeSource::Command => wire::CameraChangeSource::Command,
            CameraChangeSource::Gesture => wire::CameraChangeSource::Gesture,
            CameraChangeSource::Momentum => wire::CameraChangeSource::Momentum,
        },
        pan,
        zoom,
        bearing,
        pitch,
        gesture_in_progress: change.gesture_in_progress,
        transition_in_progress: change.transition_in_progress,
    }
}

fn camera_motion(motion: CameraMotionState) -> wire::CameraMotion {
    wire::CameraMotion {
        gesture_in_progress: motion.gesture_in_progress,
        transition_in_progress: motion.transition_in_progress,
    }
}

fn glyphs(fonts: &[String], range: GlyphRange) -> wire::Glyphs {
    wire::Glyphs {
        font_stack: fonts.to_vec(),
        first: u32::from(range.first),
        last: u32::from(range.second),
        font_face: range.font != GlyphFont::FontPBF,
    }
}

fn sprite(sprite: Option<&Sprite>) -> wire::Sprite {
    sprite.map_or_else(wire::Sprite::default, |s| wire::Sprite {
        id: s.id.clone(),
        url: s.sheet_url().unwrap_or("").to_owned(),
    })
}

pub(crate) fn offline_status(status: &OfflineRegionStatus) -> wire::RegionStatus {
    wire::RegionStatus {
        download_state: match status.download_state {
            OfflineRegionDownloadState::Inactive => wire::DownloadState::Inactive,
            OfflineRegionDownloadState::Active => wire::DownloadState::Active,
        },
        completed_resource_count: status.completed_resource_count,
        completed_resource_size: status.completed_resource_size,
        completed_tile_count: status.completed_tile_count,
        required_tile_count: status.required_tile_count,
        completed_tile_size: status.completed_tile_size,
        required_resource_count: status.required_resource_count,
        required_resource_count_is_precise: status.required_resource_count_is_precise,
        complete: status.complete(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ::mln_engine::RenderingStats;
    use ::mln_engine::map::RenderFrameStatus;
    use ::mln_engine::tile::DataTileID;
    use ::mln_style::tile_id::CanonicalTileID;
    use mln_engine::storage::ResourceError;

    use super::*;
    fn event(source: EventSource, kind: RuntimeEventKind) -> RuntimeEvent {
        RuntimeEvent { source, kind }
    }

    #[test]
    fn a_batch_owns_its_text_and_names_its_sources() {
        let events = [
            event(
                EventSource::Map { id: MapId(3), generation: 9 },
                RuntimeEventKind::Map(MapEvent::CameraWillChange(CameraChange {
                    mode: CameraChangeMode::Animated,
                    source: CameraChangeSource::Gesture,
                    parts: CameraParts { pan: true, bearing: true, ..CameraParts::default() },
                    gesture_in_progress: true,
                    transition_in_progress: true,
                })),
            ),
            event(
                EventSource::Map { id: MapId(3), generation: 9 },
                RuntimeEventKind::Map(MapEvent::TileAction {
                    op: TileOperation::EndParse,
                    id: DataTileID::try_new(4, CanonicalTileID::new(3, 1, 2)).unwrap(),
                    source_id: "tiles".into(),
                }),
            ),
            event(
                EventSource::Map { id: MapId(3), generation: 9 },
                RuntimeEventKind::Map(MapEvent::GlyphsError {
                    font_stack: vec!["Open Sans".into(), "Noto".into()],
                    range: GlyphRange::new(256, 511, GlyphFont::FontPBF),
                    error: mln_style::error::Error::failed("no glyphs"),
                }),
            ),
            event(
                EventSource::Runtime,
                RuntimeEventKind::OfflineRegionResponseError {
                    region_id: 5,
                    error: ResourceError::new(Reason::NotFound, "no tile"),
                },
            ),
        ];
        let notice = batch(&events, 100, |id| 200 + id.0);
        drop(events);
        let bytes = mln_rpc::encode_wire(&notice).unwrap();
        let wire::Notice::RuntimeEvents(batch) = mln_rpc::decode_wire(&bytes).unwrap() else { unreachable!() };
        let [camera, tile, glyphs, offline] = batch.events.as_slice() else { unreachable!() };
        assert_eq!((camera.source, camera.generation), (203, 9));
        let EventKind::MapCameraWillChange(change) = &camera.payload else { unreachable!() };
        assert_eq!((change.mode, change.source), (wire::CameraChangeMode::Animated, wire::CameraChangeSource::Gesture));
        assert!(change.pan && change.bearing && !change.zoom && !change.pitch);
        assert!(change.gesture_in_progress && change.transition_in_progress);
        let EventKind::MapTileAction(action) = &tile.payload else { unreachable!() };
        assert_eq!(action.source_id, "tiles");
        assert_eq!((action.tile_id.overscaled_z, action.tile_id.canonical_y), (4, 2));
        let EventKind::MapGlyphsError(range) = &glyphs.payload else { unreachable!() };
        assert_eq!(glyphs.message, "no glyphs");
        assert_eq!((range.first, range.last, range.font_face), (256, 511, false));
        assert_eq!(range.font_stack, ["Open Sans", "Noto"]);
        assert_eq!((offline.source, offline.generation), (100, 0));
        assert_eq!(offline.message, "no tile");
        let EventKind::OfflineRegionResponseError(error) = &offline.payload else { unreachable!() };
        assert_eq!(error.region_id, 5);
    }

    #[test]
    fn a_momentum_notch_carries_the_feedback_kind_and_axis_value() {
        let notch = mln_engine::camera::CameraNotch {
            axis: CameraAxis::Pitch,
            value: 30.0,
            kind: 4,
            source: NotchSource::Momentum,
        };
        let events = [event(
            EventSource::Map { id: MapId(3), generation: 9 },
            RuntimeEventKind::Map(MapEvent::CameraNotch(notch)),
        )];
        let wire::Notice::RuntimeEvents(batch) = batch(&events, 100, |id| id.0) else { unreachable!() };
        let EventKind::MapCameraNotch(n) = &batch.events[0].payload else { unreachable!() };
        assert_eq!(
            (n.axis, n.value, n.kind, n.source),
            (wire::CameraAxis::Pitch, 30.0, 4, wire::CameraNotchSource::Momentum)
        );
    }

    // The running counts arrive whole past what an `i32` holds.
    #[test]
    fn frame_stats_arrive_in_milliseconds() {
        let stats = RenderingStats {
            encoding_time: 0.5,
            num_frames: 3_000_000_000,
            total_draw_calls: 5_000_000_000,
            ..RenderingStats::default()
        };
        let status = RenderFrameStatus {
            mode: RenderMode::Full,
            needs_repaint: true,
            placement_changed: false,
            rendering_stats: Arc::new(stats),
        };
        let events = [event(
            EventSource::Map { id: MapId(1), generation: 9 },
            RuntimeEventKind::Map(MapEvent::RenderFrameFinished(status)),
        )];
        let wire::Notice::RuntimeEvents(batch) = batch(&events, 0, |_| 1) else { unreachable!() };
        let EventKind::MapRenderFrameFinished(frame) = &batch.events[0].payload else { unreachable!() };
        assert_eq!((frame.mode, frame.needs_repaint), (wire::FrameMode::Full, true));
        assert_eq!((frame.stats.frame_count, frame.stats.total_draw_call_count), (3_000_000_000, 5_000_000_000));
        assert_eq!(frame.stats.encoding_time_ms, 500.0);
    }
}
