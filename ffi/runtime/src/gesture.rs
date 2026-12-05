//! Gesture recognizers bound to a map ([`crate::api::gesture`]): the options
//! that callers give over the recognizer's current ones, the inputs they
//! forward, and the results that tell them what to do next.

use std::collections::VecDeque;
use std::time::Duration;

use mln_engine::camera::{
    MomentumDecay as Decay, MomentumDecayModel as DecayModel, MomentumEasing, MomentumSnap as Snap,
};
use mln_engine::geo::ScreenCoordinate;
use mln_engine::gestures::{
    Axis, AxisOptions, BoxZoomOptions, DeltaOptions, DragAction, DragOptions, Fling, GestureAnchor as Anchor,
    GestureBehavior, GestureEvent as Event, GestureMetrics as Metrics, GestureOptions as EngineOptions,
    GestureRecognizer as Engine, Input, Modes, NextTick, Notch, PinchOptions, PointerFlags, PointerKind as Kind,
    TapDragOptions, TapZoomOptions,
};
use mln_style::error::Error;

use crate::api::gesture::{
    GESTURE_RESULT_EVENT_CAPACITY, GestureAnchor, GestureAxis, GestureAxisOptions, GestureBehaviorOptions,
    GestureBoxZoomOptions, GestureDeltaOptions, GestureDragAction, GestureDragOptions, GestureDragPending,
    GestureEvent, GestureFling, GestureInput, GestureMetrics, GestureModes, GestureNextTick, GestureNotchEvent,
    GestureOptions, GesturePanOptions, GesturePinchOptions, GesturePointerFlags, GestureResult, GestureTap,
    GestureTapDragOptions, GestureTapZoomOptions, MomentumDecay, MomentumDecayModel, MomentumSnap, PointerKind,
};
use crate::api::map::{ScreenBox, ScreenPoint};

/// A recognizer that moves a map's camera, and the events that a call
/// couldn't fit in its result, which the next one reports first.
#[derive(Debug)]
pub struct RecognizerState {
    engine: Engine<mln_runtime::Map>,
    events: VecDeque<Event>,
}

impl RecognizerState {
    /// A recognizer that moves `map` with `options` over the defaults.
    ///
    /// # Errors
    ///
    /// Fails with `ErrorKind::InvalidArgument` when an option is out of
    /// range.
    pub fn new(map: mln_runtime::Map, options: GestureOptions) -> Result<Self, Error> {
        let options = merged(options, &EngineOptions::default())?;
        let engine = Engine::with_options(map, options).map_err(invalid)?;
        Ok(Self { engine, events: VecDeque::new() })
    }

    /// The engine's options.
    #[must_use]
    pub fn options(&self) -> &EngineOptions {
        self.engine.options()
    }

    /// Changes the settings that `options` give.
    ///
    /// # Errors
    ///
    /// Fails with `ErrorKind::InvalidArgument` when an option is out of
    /// range, leaving the options as they were.
    pub fn set_options(&mut self, options: GestureOptions) -> Result<(), Error> {
        let options = merged(options, self.engine.options())?;
        self.engine.set_options(options).map_err(invalid)
    }

    /// Handles `input` at `time_ms`.
    ///
    /// # Errors
    ///
    /// Fails with `ErrorKind::InvalidArgument` for an input that isn't finite
    /// or a decision that defers, or a time that isn't finite.
    pub fn handle(&mut self, input: GestureInput, time_ms: f64) -> Result<GestureResult, Error> {
        let input = Input::try_from(input)?;
        let time = finite(time_ms, "the time")?;
        let handled = self.engine.handle(input, time);
        let next_tick = self.engine.next_tick();
        Ok(self.result(handled, next_tick))
    }

    /// Times long presses, taps and eases at `time_ms`.
    ///
    /// # Errors
    ///
    /// Fails with `ErrorKind::InvalidArgument` for a time that isn't finite.
    pub fn tick(&mut self, time_ms: f64) -> Result<GestureResult, Error> {
        let time = finite(time_ms, "the time")?;
        let next_tick = self.engine.tick(time);
        Ok(self.result(false, next_tick))
    }

    /// What the call just made did, with as many of the events as fit.
    fn result(&mut self, handled: bool, next_tick: Option<NextTick>) -> GestureResult {
        self.events.extend(self.engine.take_events());
        let (next_tick, next_tick_ms) = match next_tick {
            None => (GestureNextTick::None, 0.0),
            Some(NextTick::Frame) => (GestureNextTick::Frame, 0.0),
            Some(NextTick::At(ms)) => (GestureNextTick::At, ms),
        };
        let count = self.events.len().min(GESTURE_RESULT_EVENT_CAPACITY as usize);
        GestureResult {
            handled,
            next_tick,
            next_tick_ms,
            box_zoom: self.engine.box_zoom().map(|[min, max]| ScreenBox { min: point(min), max: point(max) }),
            events: self.events.drain(..count).map(GestureEvent::from).collect(),
            pointer_gesture_active: self.engine.pointer_gesture_active(),
        }
    }
}

fn invalid(error: impl std::fmt::Display) -> Error {
    Error::invalid_argument(error.to_string())
}

fn finite(value: f64, name: &str) -> Result<f64, Error> {
    if value.is_finite() { Ok(value) } else { Err(Error::invalid_argument(format!("{name} must be finite"))) }
}

/// `milliseconds` as a duration: finite, not negative, and in range.
fn duration_ms(milliseconds: f64, name: &str) -> Result<Duration, Error> {
    let nanos = milliseconds * 1e6;
    if milliseconds.is_finite() && milliseconds >= 0.0 && nanos < u64::MAX as f64 {
        Ok(Duration::from_nanos(nanos.round() as u64))
    } else {
        Err(Error::invalid_argument(format!("{name} must be finite, not negative, and fit the native duration range")))
    }
}

/// As [`duration_ms`], rejecting zero as well.
fn positive_duration_ms(milliseconds: f64, name: &str) -> Result<Duration, Error> {
    if milliseconds > 0.0 {
        duration_ms(milliseconds, name)
    } else {
        Err(Error::invalid_argument(format!("{name} must be positive and fit the native duration range")))
    }
}

fn point(point: ScreenCoordinate) -> ScreenPoint {
    ScreenPoint { x: point.x, y: point.y }
}

fn coordinate(point: ScreenPoint, name: &str) -> Result<ScreenCoordinate, Error> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return Err(Error::invalid_argument(format!("{name} must be finite")));
    }
    Ok(ScreenCoordinate::new(point.x, point.y))
}

// MARK: - Options

impl From<GestureAnchor> for Anchor {
    fn from(anchor: GestureAnchor) -> Self {
        match anchor {
            GestureAnchor::FocalPoint => Self::FocalPoint,
            GestureAnchor::CameraCenter => Self::CameraCenter,
        }
    }
}

/// `options` over `current`, checked.
fn merged(options: GestureOptions, current: &EngineOptions) -> Result<EngineOptions, Error> {
    let mut next = current.clone();
    let GestureOptions { axes, gestures, metrics: metric_options } = options;
    pan(&axes.pan, &mut next)?;
    axis(axes.zoom, &mut next.axes.zoom, Decay::ZOOM, Snap::ZOOM, "zoom")?;
    axis(axes.bearing, &mut next.axes.bearing, Decay::BEARING, Snap::BEARING, "bearing")?;
    axis(axes.pitch, &mut next.axes.pitch, Decay::PITCH, Snap::PITCH, "pitch")?;
    behavior(&gestures, &mut next.gestures)?;
    metrics(&metric_options, &mut next.metrics)?;
    next.validate().map_err(invalid)?;
    Ok(next)
}

fn pan(options: &GesturePanOptions, next: &mut EngineOptions) -> Result<(), Error> {
    let pan = &mut next.axes.pan;
    if let Some(enabled) = options.enabled {
        pan.enabled = enabled;
    }
    pan.momentum = glide(pan.momentum, options.glides, options.momentum.as_ref(), Decay::PAN, "pan")?;
    Ok(())
}

fn axis(
    options: GestureAxisOptions,
    part: &mut AxisOptions,
    default_decay: Decay,
    default_snap: Snap,
    name: &str,
) -> Result<(), Error> {
    if let Some(enabled) = options.enabled {
        part.enabled = enabled;
    }
    part.momentum = glide(part.momentum, options.glides, options.momentum.as_ref(), default_decay, name)?;
    let snap = options.snap.as_ref().map(|settings| snap(settings, part.snap.unwrap_or(default_snap)));
    part.snap = match (options.snaps, snap) {
        (Some(false), _) => None,
        (_, Some(snap)) => Some(snap?),
        (Some(true), None) => Some(part.snap.unwrap_or(default_snap)),
        (None, None) => part.snap,
    };
    if let Some(notches) = options.notches {
        part.notches = notches
            .into_iter()
            .map(|notch| Notch { spacing: notch.spacing, offset: notch.offset, kind: notch.kind })
            .collect();
    }
    Ok(())
}

/// A part's momentum: off when `glides` turns it off; otherwise `settings`
/// over the current decay, or the part's default when it had none.
fn glide(
    current: Option<Decay>,
    glides: Option<bool>,
    settings: Option<&MomentumDecay>,
    default: Decay,
    part: &str,
) -> Result<Option<Decay>, Error> {
    if glides == Some(false) {
        return Ok(None);
    }
    let base = current.unwrap_or(default);
    match settings {
        Some(settings) => decay(settings, base, default, part).map(Some),
        None if glides == Some(true) => Ok(Some(base)),
        None => Ok(current),
    }
}

/// `options` over `base`. A new model starts from its defaults: friction
/// from the part's, `default`, and a curve from Android's fling.
fn decay(options: &MomentumDecay, base: Decay, default: Decay, part: &str) -> Result<Decay, Error> {
    let fail = |problem: &str| Error::invalid_argument(format!("the momentum of {part} {problem}"));
    let mut decay = match options.model {
        None => base,
        Some(MomentumDecayModel::Friction) if matches!(base.model, DecayModel::Friction { .. }) => base,
        Some(MomentumDecayModel::Friction) => default,
        Some(MomentumDecayModel::Curve) if matches!(base.model, DecayModel::Curve { .. }) => base,
        Some(MomentumDecayModel::Curve) => Decay::ANDROID_FLING,
    };
    let friction = options.half_life_ms.is_some() || options.stop_speed.is_some();
    let curve = options.reference_speed.is_some()
        || options.duration_ms.is_some()
        || options.duration_exponent.is_some()
        || options.easing.is_some();
    match &mut decay.model {
        DecayModel::Friction { half_life, stop_speed } => {
            if curve {
                return Err(fail("sets a setting of a curve on friction"));
            }
            if let Some(ms) = options.half_life_ms {
                *half_life = positive_duration_ms(ms, &format!("the momentum of {part}'s half-life"))?;
            }
            *stop_speed = options.stop_speed.unwrap_or(*stop_speed);
        }
        DecayModel::Curve { reference_speed, duration, exponent, easing } => {
            if friction {
                return Err(fail("sets a setting of friction on a curve"));
            }
            *reference_speed = options.reference_speed.unwrap_or(*reference_speed);
            if let Some(ms) = options.duration_ms {
                *duration = positive_duration_ms(ms, &format!("the momentum of {part}'s duration"))?;
            }
            *exponent = options.duration_exponent.unwrap_or(*exponent);
            if let Some(curve) = options.easing {
                *easing = MomentumEasing { x1: curve.x1, y1: curve.y1, x2: curve.x2, y2: curve.y2 };
            }
        }
    }
    decay.min_speed = options.min_speed.unwrap_or(decay.min_speed);
    decay.max_speed = options.max_speed.unwrap_or(decay.max_speed);
    decay.max_distance = options.max_distance.unwrap_or(decay.max_distance);
    decay.validate().map_err(|error| fail(&error.to_string()))?;
    Ok(decay)
}

/// `options` over `snap`.
fn snap(options: &MomentumSnap, mut snap: Snap) -> Result<Snap, Error> {
    snap.spacing = options.spacing.unwrap_or(snap.spacing);
    snap.offset = options.offset.unwrap_or(snap.offset);
    snap.tolerance = options.tolerance.unwrap_or(snap.tolerance);
    if let Some(ms) = options.duration_ms {
        snap.duration = duration_ms(ms, "a snap's duration")?;
    }
    snap.validate().map_err(invalid)?;
    Ok(snap)
}

fn behavior(options: &GestureBehaviorOptions, next: &mut GestureBehavior) -> Result<(), Error> {
    drag(&options.drag, &mut next.drag);
    pinch(&options.pinch, &mut next.pinch);
    tap_drag(&options.tap_drag, &mut next.tap_drag);
    tap_zoom(&options.double_tap, &mut next.double_tap);
    tap_zoom(&options.two_finger_tap, &mut next.two_finger_tap);
    box_zoom(&options.box_zoom, &mut next.box_zoom)?;
    deltas(&options.deltas, &mut next.deltas)
}

fn drag(options: &GestureDragOptions, next: &mut DragOptions) {
    next.pan = options.pan.unwrap_or(next.pan);
    next.rotate_bearing_per_px = options.rotate_bearing_per_px.unwrap_or(next.rotate_bearing_per_px);
    next.rotate_pitch_per_px = options.rotate_pitch_per_px.unwrap_or(next.rotate_pitch_per_px);
    next.rotate_anchor = options.rotate_anchor.map_or(next.rotate_anchor, Anchor::from);
}

fn pinch(options: &GesturePinchOptions, next: &mut PinchOptions) {
    next.pan = options.pan.unwrap_or(next.pan);
    next.zoom = options.zoom.unwrap_or(next.zoom);
    next.rotate = options.rotate.unwrap_or(next.rotate);
    next.pitch = options.pitch.unwrap_or(next.pitch);
    next.rotate_during_zoom = options.rotate_during_zoom.unwrap_or(next.rotate_during_zoom);
    next.zoom_anchor = options.zoom_anchor.map_or(next.zoom_anchor, Anchor::from);
    next.rotate_anchor = options.rotate_anchor.map_or(next.rotate_anchor, Anchor::from);
    next.pitch_per_px = options.pitch_per_px.unwrap_or(next.pitch_per_px);
}

fn tap_drag(options: &GestureTapDragOptions, next: &mut TapDragOptions) {
    next.enabled = options.enabled.unwrap_or(next.enabled);
    next.zoom_per_px = options.zoom_per_px.unwrap_or(next.zoom_per_px);
    next.anchor = options.anchor.map_or(next.anchor, Anchor::from);
}

fn tap_zoom(options: &GestureTapZoomOptions, next: &mut TapZoomOptions) {
    next.enabled = options.enabled.unwrap_or(next.enabled);
    next.zoom_levels = options.zoom_levels.unwrap_or(next.zoom_levels);
    next.anchor = options.anchor.map_or(next.anchor, Anchor::from);
}

fn box_zoom(options: &GestureBoxZoomOptions, next: &mut BoxZoomOptions) -> Result<(), Error> {
    next.enabled = options.enabled.unwrap_or(next.enabled);
    if let Some(ms) = options.duration_ms {
        next.duration = duration_ms(ms, "the box zoom's duration")?;
    }
    Ok(())
}

fn deltas(options: &GestureDeltaOptions, next: &mut DeltaOptions) -> Result<(), Error> {
    if let Some(ms) = options.step_duration_ms {
        next.step_duration = duration_ms(ms, "the deltas' step duration")?;
    }
    next.max_step_zoom = options.max_step_zoom.unwrap_or(next.max_step_zoom);
    if let Some(ms) = options.idle_ms {
        next.idle = duration_ms(ms, "the deltas' idle time")?;
    }
    Ok(())
}

fn metrics(options: &GestureMetrics, next: &mut Metrics) -> Result<(), Error> {
    next.touch_slop = options.touch_slop.unwrap_or(next.touch_slop);
    next.pointer_slop = options.pointer_slop.unwrap_or(next.pointer_slop);
    next.double_tap_slop = options.double_tap_slop.unwrap_or(next.double_tap_slop);
    if let Some(ms) = options.double_tap_interval_ms {
        next.double_tap_interval = duration_ms(ms, "the metrics' double-tap interval")?;
    }
    if let Some(ms) = options.long_press_ms {
        next.long_press = positive_duration_ms(ms, "the metrics' long-press time")?;
    }
    next.pinch_zoom_threshold = options.pinch_zoom_threshold.unwrap_or(next.pinch_zoom_threshold);
    next.pinch_rotate_threshold = options.pinch_rotate_threshold.unwrap_or(next.pinch_rotate_threshold);
    next.pinch_pitch_slop = options.pinch_pitch_slop.unwrap_or(next.pinch_pitch_slop);
    Ok(())
}

// MARK: - Inputs and events

impl From<PointerKind> for Kind {
    fn from(kind: PointerKind) -> Self {
        match kind {
            PointerKind::Mouse => Self::Mouse,
            PointerKind::Touch => Self::Touch,
            PointerKind::Pen => Self::Pen,
        }
    }
}

impl From<GestureDragAction> for DragAction {
    fn from(action: GestureDragAction) -> Self {
        match action {
            GestureDragAction::Pan => Self::Pan,
            GestureDragAction::None => Self::None,
            GestureDragAction::Rotate => Self::Rotate,
            GestureDragAction::BoxZoom => Self::BoxZoom,
            GestureDragAction::Defer => Self::Defer,
        }
    }
}

impl From<GesturePointerFlags> for PointerFlags {
    fn from(flags: GesturePointerFlags) -> Self {
        Self {
            allow_pinch: flags.contains(GesturePointerFlags::ALLOW_PINCH),
            allow_tap_drag: flags.contains(GesturePointerFlags::ALLOW_TAP_DRAG),
            zoom_out: flags.contains(GesturePointerFlags::ZOOM_OUT),
        }
    }
}

impl From<GestureModes> for Modes {
    fn from(modes: GestureModes) -> Self {
        Self {
            rotate: modes.contains(GestureModes::ROTATE),
            box_zoom: modes.contains(GestureModes::BOX_ZOOM),
            zoom_out: modes.contains(GestureModes::ZOOM_OUT),
        }
    }
}

impl TryFrom<GestureFling> for Fling {
    type Error = Error;

    fn try_from(fling: GestureFling) -> Result<Self, Error> {
        Ok(Fling {
            anchor: fling.anchor.map(|anchor| coordinate(anchor, "a fling's anchor")).transpose()?,
            pan: coordinate(fling.pan, "a fling's pan")?,
            zoom: finite(fling.zoom, "a fling's zoom")?,
            bearing: finite(fling.bearing, "a fling's bearing")?,
            pitch: finite(fling.pitch, "a fling's pitch")?,
        })
    }
}

/// The input, checked: finite numbers, and a decision that doesn't defer.
impl TryFrom<GestureInput> for Input {
    type Error = Error;

    fn try_from(input: GestureInput) -> Result<Self, Error> {
        Ok(match input {
            GestureInput::PointerDown(down) => Input::PointerDown {
                id: down.id,
                kind: down.kind.into(),
                position: coordinate(down.position, "a pointer's position")?,
                drag_action: down.drag_action.into(),
                flags: down.flags.into(),
            },
            GestureInput::PointerMove(pointer) => {
                Input::PointerMove { id: pointer.id, position: coordinate(pointer.position, "a pointer's position")? }
            }
            GestureInput::PointerUp(pointer) => {
                Input::PointerUp { id: pointer.id, position: coordinate(pointer.position, "a pointer's position")? }
            }
            GestureInput::PointerCancel(pointer) => Input::PointerCancel { id: pointer.id },
            GestureInput::Modes(modes) => Input::Modes(modes.into()),
            GestureInput::Delta(delta) => Input::Delta {
                anchor: delta.anchor.map(|anchor| coordinate(anchor, "a delta's anchor")).transpose()?,
                discrete: delta.discrete,
                pan: coordinate(delta.pan, "a delta's pan")?,
                zoom: finite(delta.zoom, "a delta's zoom")?,
                bearing: finite(delta.bearing, "a delta's bearing")?,
                pitch: finite(delta.pitch, "a delta's pitch")?,
            },
            GestureInput::DeltaEnd(end) => Input::DeltaEnd { fling: end.fling.map(Fling::try_from).transpose()? },
            GestureInput::DeltaCancel => Input::DeltaCancel,
            GestureInput::DragDecision(decision) => {
                if decision.drag_action == GestureDragAction::Defer {
                    return Err(Error::invalid_argument("a drag decision must not defer"));
                }
                Input::DragDecision { id: decision.id, drag_action: decision.drag_action.into() }
            }
        })
    }
}

impl From<Event> for GestureEvent {
    fn from(event: Event) -> Self {
        let tap = |id, position| GestureTap { id, position: point(position) };
        match event {
            Event::Tap { id, position } => Self::Tap(tap(id, position)),
            Event::SingleTap { id, position } => Self::SingleTap(tap(id, position)),
            Event::LongPress { id, position } => Self::LongPress(tap(id, position)),
            Event::DoubleTap { id, position } => Self::DoubleTap(tap(id, position)),
            Event::TwoFingerTap { position } => Self::TwoFingerTap(tap(0, position)),
            Event::Notch { axis, value, kind } => {
                let axis = match axis {
                    Axis::Zoom => GestureAxis::Zoom,
                    Axis::Bearing => GestureAxis::Bearing,
                    Axis::Pitch => GestureAxis::Pitch,
                };
                Self::Notch(GestureNotchEvent { axis, kind, value })
            }
            Event::DragPending { id, origin, position } => {
                Self::DragPending(GestureDragPending { id, origin: point(origin), position: point(position) })
            }
        }
    }
}

#[cfg(test)]
#[path = "gesture_test.rs"]
mod gesture_test;
