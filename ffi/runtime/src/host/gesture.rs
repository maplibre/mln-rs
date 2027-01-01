//! Gesture recognition is synchronous. The camera changes it produces
//! enter the map's ordered command stream.

use std::sync::Arc;

use mln_engine::geo::ScreenCoordinate;
use mln_engine::gestures::{
    DragAction, Fling, GestureAnchor, GestureEvent, GestureOptions, GestureRecognizer, Input, Modes, NextTick,
    PointerFlags, PointerKind,
};
use mln_rpc::api::ScreenBox;
use mln_rpc::api::gestures::{self as wire, GestureInput};
use mln_rpc::types::WireScreenPoint;
use parking_lot::Mutex;

use crate::host::error::Error;
use crate::host::geo::wire_screen_point as point;
use crate::host::handles::{HandleKind, HandleTable};
use crate::host::{abi, map};

type Recognizer = GestureRecognizer<crate::Map>;
static RECOGNIZERS: HandleTable<Mutex<Recognizer>> = HandleTable::new(HandleKind::GestureRecognizer);

fn anchor(value: wire::GestureAnchor) -> GestureAnchor {
    match value {
        wire::GestureAnchor::FocalPoint => GestureAnchor::FocalPoint,
        wire::GestureAnchor::CameraCenter => GestureAnchor::CameraCenter,
    }
}

fn wire_anchor(value: GestureAnchor) -> wire::GestureAnchor {
    match value {
        GestureAnchor::FocalPoint => wire::GestureAnchor::FocalPoint,
        GestureAnchor::CameraCenter => wire::GestureAnchor::CameraCenter,
    }
}

fn options(input: &wire::GestureOptions, mut next: GestureOptions) -> Result<GestureOptions, Error> {
    if let Some(values) = input.axes {
        let group = &mut next.axes;
        if let Some(value) = values.pan {
            group.pan = value;
        }
        if let Some(value) = values.zoom {
            group.zoom = value;
        }
        if let Some(value) = values.bearing {
            group.bearing = value;
        }
        if let Some(value) = values.pitch {
            group.pitch = value;
        }
    }
    if let Some(values) = input.drag {
        let group = &mut next.gestures.drag;
        if let Some(value) = values.pan {
            group.pan = value;
        }
        if let Some(value) = values.rotate_bearing_per_px {
            group.rotate_bearing_per_px = value;
        }
        if let Some(value) = values.rotate_pitch_per_px {
            group.rotate_pitch_per_px = value;
        }
        if let Some(value) = values.rotate_anchor {
            group.rotate_anchor = anchor(value);
        }
    }
    if let Some(values) = input.pinch {
        let group = &mut next.gestures.pinch;
        if let Some(value) = values.pan {
            group.pan = value;
        }
        if let Some(value) = values.zoom {
            group.zoom = value;
        }
        if let Some(value) = values.rotate {
            group.rotate = value;
        }
        if let Some(value) = values.pitch {
            group.pitch = value;
        }
        if let Some(value) = values.rotate_during_zoom {
            group.rotate_during_zoom = value;
        }
        if let Some(value) = values.zoom_anchor {
            group.zoom_anchor = anchor(value);
        }
        if let Some(value) = values.rotate_anchor {
            group.rotate_anchor = anchor(value);
        }
        if let Some(value) = values.pitch_per_px {
            group.pitch_per_px = value;
        }
    }
    if let Some(values) = input.tap_drag {
        let group = &mut next.gestures.tap_drag;
        if let Some(value) = values.enabled {
            group.enabled = value;
        }
        if let Some(value) = values.zoom_per_px {
            group.zoom_per_px = value;
        }
        if let Some(value) = values.anchor {
            group.anchor = anchor(value);
        }
    }
    if let Some(values) = input.double_tap {
        let group = &mut next.gestures.double_tap;
        if let Some(value) = values.enabled {
            group.enabled = value;
        }
        if let Some(value) = values.zoom_levels {
            group.zoom_levels = value;
        }
        if let Some(value) = values.anchor {
            group.anchor = anchor(value);
        }
    }
    if let Some(values) = input.two_finger_tap {
        let group = &mut next.gestures.two_finger_tap;
        if let Some(value) = values.enabled {
            group.enabled = value;
        }
        if let Some(value) = values.zoom_levels {
            group.zoom_levels = value;
        }
        if let Some(value) = values.anchor {
            group.anchor = anchor(value);
        }
    }
    if let Some(values) = input.box_zoom {
        let group = &mut next.gestures.box_zoom;
        if let Some(value) = values.enabled {
            group.enabled = value;
        }
        if let Some(value) = values.duration_ms {
            group.duration = abi::duration_ms(value, "box_zoom.duration_ms")?;
        }
    }
    if let Some(values) = input.deltas {
        let group = &mut next.gestures.deltas;
        if let Some(value) = values.step_duration_ms {
            group.step_duration = abi::duration_ms(value, "deltas.step_duration_ms")?;
        }
        if let Some(value) = values.max_step_zoom {
            group.max_step_zoom = value;
        }
        if let Some(value) = values.idle_ms {
            group.idle = abi::duration_ms(value, "deltas.idle_ms")?;
        }
    }
    if let Some(values) = input.metrics {
        let group = &mut next.metrics;
        if let Some(value) = values.touch_slop {
            group.touch_slop = value;
        }
        if let Some(value) = values.pointer_slop {
            group.pointer_slop = value;
        }
        if let Some(value) = values.double_tap_slop {
            group.double_tap_slop = value;
        }
        if let Some(value) = values.double_tap_interval_ms {
            group.double_tap_interval = abi::duration_ms(value, "metrics.double_tap_interval_ms")?;
        }
        if let Some(value) = values.long_press_ms {
            group.long_press = abi::positive_duration_ms(value, "metrics.long_press_ms")?;
        }
        if let Some(value) = values.pinch_zoom_threshold {
            group.pinch_zoom_threshold = value;
        }
        if let Some(value) = values.pinch_rotate_threshold {
            group.pinch_rotate_threshold = value;
        }
        if let Some(value) = values.pinch_pitch_slop {
            group.pinch_pitch_slop = value;
        }
    }
    next.validate().map_err(|error| Error::invalid_argument(error.to_string()))?;
    Ok(next)
}

pub(crate) fn resolve_options(input: &wire::GestureOptions) -> Result<wire::GestureSettings, Error> {
    let next = options(input, GestureOptions::default())?;
    Ok(wire::GestureSettings {
        axes: wire::GestureAxesSettings {
            pan: next.axes.pan,
            zoom: next.axes.zoom,
            bearing: next.axes.bearing,
            pitch: next.axes.pitch,
        },
        drag: wire::DragSettings {
            pan: next.gestures.drag.pan,
            rotate_bearing_per_px: next.gestures.drag.rotate_bearing_per_px,
            rotate_pitch_per_px: next.gestures.drag.rotate_pitch_per_px,
            rotate_anchor: wire_anchor(next.gestures.drag.rotate_anchor),
        },
        pinch: wire::PinchSettings {
            pan: next.gestures.pinch.pan,
            zoom: next.gestures.pinch.zoom,
            rotate: next.gestures.pinch.rotate,
            pitch: next.gestures.pinch.pitch,
            rotate_during_zoom: next.gestures.pinch.rotate_during_zoom,
            zoom_anchor: wire_anchor(next.gestures.pinch.zoom_anchor),
            rotate_anchor: wire_anchor(next.gestures.pinch.rotate_anchor),
            pitch_per_px: next.gestures.pinch.pitch_per_px,
        },
        tap_drag: wire::TapDragSettings {
            enabled: next.gestures.tap_drag.enabled,
            zoom_per_px: next.gestures.tap_drag.zoom_per_px,
            anchor: wire_anchor(next.gestures.tap_drag.anchor),
        },
        double_tap: wire::TapZoomSettings {
            enabled: next.gestures.double_tap.enabled,
            zoom_levels: next.gestures.double_tap.zoom_levels,
            anchor: wire_anchor(next.gestures.double_tap.anchor),
        },
        two_finger_tap: wire::TapZoomSettings {
            enabled: next.gestures.two_finger_tap.enabled,
            zoom_levels: next.gestures.two_finger_tap.zoom_levels,
            anchor: wire_anchor(next.gestures.two_finger_tap.anchor),
        },
        box_zoom: wire::BoxZoomSettings {
            enabled: next.gestures.box_zoom.enabled,
            duration_ms: next.gestures.box_zoom.duration.as_secs_f64() * 1000.0,
        },
        deltas: wire::DeltaSettings {
            step_duration_ms: next.gestures.deltas.step_duration.as_secs_f64() * 1000.0,
            max_step_zoom: next.gestures.deltas.max_step_zoom,
            idle_ms: next.gestures.deltas.idle.as_secs_f64() * 1000.0,
        },
        metrics: wire::GestureMetricsSettings {
            touch_slop: next.metrics.touch_slop,
            pointer_slop: next.metrics.pointer_slop,
            double_tap_slop: next.metrics.double_tap_slop,
            double_tap_interval_ms: next.metrics.double_tap_interval.as_secs_f64() * 1000.0,
            long_press_ms: next.metrics.long_press.as_secs_f64() * 1000.0,
            pinch_zoom_threshold: next.metrics.pinch_zoom_threshold,
            pinch_rotate_threshold: next.metrics.pinch_rotate_threshold,
            pinch_pitch_slop: next.metrics.pinch_pitch_slop,
        },
    })
}

fn finite(value: f64, name: &str) -> Result<f64, Error> {
    if value.is_finite() { Ok(value) } else { Err(Error::invalid_argument(format!("{name} must be finite"))) }
}

fn wire_point(p: ScreenCoordinate) -> WireScreenPoint {
    WireScreenPoint { x: p.x, y: p.y }
}

fn motion(value: wire::GestureMotion) -> Result<Fling, Error> {
    Ok(Fling {
        anchor: value.anchor.map(point).transpose()?,
        pan: point(value.pan)?,
        zoom: finite(value.zoom, "zoom")?,
        bearing: finite(value.bearing, "bearing")?,
        pitch: finite(value.pitch, "pitch")?,
    })
}

fn drag_action(value: wire::DragAction) -> DragAction {
    match value {
        wire::DragAction::None => DragAction::None,
        wire::DragAction::Pan => DragAction::Pan,
        wire::DragAction::Rotate => DragAction::Rotate,
        wire::DragAction::BoxZoom => DragAction::BoxZoom,
        wire::DragAction::Defer => DragAction::Defer,
    }
}

fn input(value: GestureInput) -> Result<Option<Input>, Error> {
    Ok(Some(match value {
        GestureInput::PointerDown(down) => Input::PointerDown {
            id: down.id,
            position: point(down.position)?,
            kind: match down.kind {
                wire::PointerKind::Mouse => PointerKind::Mouse,
                wire::PointerKind::Touch => PointerKind::Touch,
                wire::PointerKind::Pen => PointerKind::Pen,
            },
            drag_action: drag_action(down.drag_action),
            flags: PointerFlags {
                allow_pinch: down.allow_pinch,
                allow_tap_drag: down.allow_tap_drag,
                zoom_out: down.zoom_out,
            },
        },
        GestureInput::PointerMove(p) => Input::PointerMove { id: p.id, position: point(p.position)? },
        GestureInput::PointerUp(p) => Input::PointerUp { id: p.id, position: point(p.position)? },
        GestureInput::PointerCancel(id) => Input::PointerCancel { id },
        GestureInput::Modes(m) => Input::Modes(Modes { rotate: m.rotate, box_zoom: m.box_zoom, zoom_out: m.zoom_out }),
        GestureInput::Delta(delta) => {
            let Fling { anchor, pan, zoom, bearing, pitch } = motion(delta.motion)?;
            Input::Delta { anchor, pan, zoom, bearing, pitch, discrete: delta.discrete }
        }
        GestureInput::DeltaEnd(value) => Input::DeltaEnd { fling: value.map(motion).transpose()? },
        GestureInput::DeltaCancel => Input::DeltaCancel,
        GestureInput::DragDecision(decision) => {
            if decision.drag_action == wire::DragAction::Defer {
                return Err(Error::invalid_argument("a drag decision cannot defer again"));
            }
            Input::DragDecision { id: decision.id, drag_action: drag_action(decision.drag_action) }
        }
        GestureInput::ConfirmTap(id) => Input::ConfirmTap { id },
        GestureInput::Tick => return Ok(None),
    }))
}

fn event(value: GestureEvent) -> wire::GestureEvent {
    let tap = |id, position| wire::Pointer { id, position: wire_point(position) };
    match value {
        GestureEvent::Tap { id, position } => wire::GestureEvent::Tap(tap(id, position)),
        GestureEvent::SingleTap { id, position } => wire::GestureEvent::SingleTap(tap(id, position)),
        GestureEvent::LongPress { id, position } => wire::GestureEvent::LongPress(tap(id, position)),
        GestureEvent::DoubleTap { id, position } => wire::GestureEvent::DoubleTap(tap(id, position)),
        GestureEvent::TwoFingerTap { position } => wire::GestureEvent::TwoFingerTap(wire_point(position)),
        GestureEvent::DragPending { id, origin, position } => wire::GestureEvent::DragPending(wire::PendingDrag {
            id,
            origin: wire_point(origin),
            position: wire_point(position),
        }),
    }
}

pub(crate) fn create(handle: u64, input: &wire::GestureOptions) -> Result<u64, Error> {
    let map = map::resolve(handle)?.map.clone();
    let options = options(input, GestureOptions::default())?;
    let gestures =
        GestureRecognizer::with_options(map, options).map_err(|error| Error::invalid_argument(error.to_string()))?;
    RECOGNIZERS.insert(Arc::new(Mutex::new(gestures)))
}

pub(crate) fn dispose(handle: u64) -> Result<(), Error> {
    RECOGNIZERS.retire(handle).map(drop)
}

pub(crate) fn set_options(handle: u64, input: &wire::GestureOptions) -> Result<(), Error> {
    let recognizer = RECOGNIZERS.get(handle)?;
    let mut recognizer = recognizer.lock();
    let next = options(input, recognizer.options().clone())?;
    recognizer.set_options(next).map_err(|error| Error::invalid_argument(error.to_string()))
}

pub(crate) fn handle(handle: u64, request: wire::HandleGesture) -> Result<wire::GestureResult, Error> {
    let recognizer = RECOGNIZERS.get(handle)?;
    let input = input(request.input)?;
    let time = finite(request.time_ms, "time_ms")?;
    let mut recognizer = recognizer.lock();
    let (handled, next_tick) = match input {
        Some(input) => {
            let handled = recognizer.handle(input, time);
            (handled, recognizer.next_tick())
        }
        None => (false, recognizer.tick(time)),
    };
    Ok(wire::GestureResult {
        handled,
        pointer_gesture_active: recognizer.pointer_gesture_active(),
        next_tick: match next_tick {
            None => wire::NextTick::None,
            Some(NextTick::Frame) => wire::NextTick::Frame,
            Some(NextTick::At(ms)) => wire::NextTick::At(ms),
        },
        box_zoom: recognizer.box_zoom().map(|[a, b]| ScreenBox { min: wire_point(a), max: wire_point(b) }),
        events: recognizer.take_events().into_iter().map(event).collect(),
    })
}

#[cfg(test)]
#[path = "gesture_test.rs"]
mod gesture_test;
