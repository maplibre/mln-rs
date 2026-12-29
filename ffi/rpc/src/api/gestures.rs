//! Gesture inputs, partial options and resolved settings. Times are in
//! milliseconds on a monotonic host clock. Positions use logical pixels.

use mln_wire::Wire;

use super::ScreenBox;
use crate::types::WireScreenPoint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum GestureAnchor {
    FocalPoint,
    CameraCenter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureAxesOptions {
    pub pan: Option<bool>,
    pub zoom: Option<bool>,
    pub bearing: Option<bool>,
    pub pitch: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct DragOptions {
    pub pan: Option<bool>,
    pub rotate_bearing_per_px: Option<f64>,
    pub rotate_pitch_per_px: Option<f64>,
    pub rotate_anchor: Option<GestureAnchor>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct PinchOptions {
    pub pan: Option<bool>,
    pub zoom: Option<bool>,
    pub rotate: Option<bool>,
    pub pitch: Option<bool>,
    pub rotate_during_zoom: Option<bool>,
    pub zoom_anchor: Option<GestureAnchor>,
    pub rotate_anchor: Option<GestureAnchor>,
    pub pitch_per_px: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TapDragOptions {
    pub enabled: Option<bool>,
    pub zoom_per_px: Option<f64>,
    pub anchor: Option<GestureAnchor>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TapZoomOptions {
    pub enabled: Option<bool>,
    pub zoom_levels: Option<f64>,
    pub anchor: Option<GestureAnchor>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct BoxZoomOptions {
    pub enabled: Option<bool>,
    pub duration_ms: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct DeltaOptions {
    pub step_duration_ms: Option<f64>,
    pub max_step_zoom: Option<f64>,
    pub idle_ms: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureMetricsOptions {
    pub touch_slop: Option<f64>,
    pub pointer_slop: Option<f64>,
    pub double_tap_slop: Option<f64>,
    pub double_tap_interval_ms: Option<f64>,
    pub long_press_ms: Option<f64>,
    pub pinch_zoom_threshold: Option<f64>,
    pub pinch_rotate_threshold: Option<f64>,
    pub pinch_pitch_slop: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureOptions {
    pub axes: Option<GestureAxesOptions>,
    pub drag: Option<DragOptions>,
    pub pinch: Option<PinchOptions>,
    pub tap_drag: Option<TapDragOptions>,
    pub double_tap: Option<TapZoomOptions>,
    pub two_finger_tap: Option<TapZoomOptions>,
    pub box_zoom: Option<BoxZoomOptions>,
    pub deltas: Option<DeltaOptions>,
    pub metrics: Option<GestureMetricsOptions>,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureAxesSettings {
    pub pan: bool,
    pub zoom: bool,
    pub bearing: bool,
    pub pitch: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct DragSettings {
    pub pan: bool,
    pub rotate_bearing_per_px: f64,
    pub rotate_pitch_per_px: f64,
    pub rotate_anchor: GestureAnchor,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct PinchSettings {
    pub pan: bool,
    pub zoom: bool,
    pub rotate: bool,
    pub pitch: bool,
    pub rotate_during_zoom: bool,
    pub zoom_anchor: GestureAnchor,
    pub rotate_anchor: GestureAnchor,
    pub pitch_per_px: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TapDragSettings {
    pub enabled: bool,
    pub zoom_per_px: f64,
    pub anchor: GestureAnchor,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct TapZoomSettings {
    pub enabled: bool,
    pub zoom_levels: f64,
    pub anchor: GestureAnchor,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct BoxZoomSettings {
    pub enabled: bool,
    pub duration_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct DeltaSettings {
    pub step_duration_ms: f64,
    pub max_step_zoom: f64,
    pub idle_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureMetricsSettings {
    pub touch_slop: f64,
    pub pointer_slop: f64,
    pub double_tap_slop: f64,
    pub double_tap_interval_ms: f64,
    pub long_press_ms: f64,
    pub pinch_zoom_threshold: f64,
    pub pinch_rotate_threshold: f64,
    pub pinch_pitch_slop: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureSettings {
    pub axes: GestureAxesSettings,
    pub drag: DragSettings,
    pub pinch: PinchSettings,
    pub tap_drag: TapDragSettings,
    pub double_tap: TapZoomSettings,
    pub two_finger_tap: TapZoomSettings,
    pub box_zoom: BoxZoomSettings,
    pub deltas: DeltaSettings,
    pub metrics: GestureMetricsSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum PointerKind {
    Mouse,
    Touch,
    Pen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum DragAction {
    Pan,
    None,
    Rotate,
    BoxZoom,
    Defer,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct PointerDown {
    pub id: u32,
    pub kind: PointerKind,
    pub position: WireScreenPoint,
    pub drag_action: DragAction,
    pub allow_pinch: bool,
    pub allow_tap_drag: bool,
    pub zoom_out: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Pointer {
    pub id: u32,
    pub position: WireScreenPoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct DragDecision {
    pub id: u32,
    pub drag_action: DragAction,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureModes {
    pub rotate: bool,
    pub box_zoom: bool,
    pub zoom_out: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureMotion {
    pub anchor: Option<WireScreenPoint>,
    pub pan: WireScreenPoint,
    pub zoom: f64,
    pub bearing: f64,
    pub pitch: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureDelta {
    pub motion: GestureMotion,
    pub discrete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum GestureInput {
    PointerDown(PointerDown),
    PointerMove(Pointer),
    PointerUp(Pointer),
    PointerCancel(u32),
    Modes(GestureModes),
    Delta(GestureDelta),
    DeltaEnd(Option<GestureMotion>),
    DeltaCancel,
    DragDecision(DragDecision),
    ConfirmTap(u32),
    Tick,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct HandleGesture {
    pub input: GestureInput,
    pub time_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct PendingDrag {
    pub id: u32,
    pub origin: WireScreenPoint,
    pub position: WireScreenPoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum GestureEvent {
    Tap(Pointer),
    SingleTap(Pointer),
    LongPress(Pointer),
    DoubleTap(Pointer),
    TwoFingerTap(WireScreenPoint),
    DragPending(PendingDrag),
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub enum NextTick {
    None,
    Frame,
    At(f64),
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct GestureResult {
    pub handled: bool,
    pub pointer_gesture_active: bool,
    pub box_zoom: Option<ScreenBox>,
    pub next_tick: NextTick,
    pub events: Vec<GestureEvent>,
}
