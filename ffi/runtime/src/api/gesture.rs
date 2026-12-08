//! Recognize gestures from a host's input, and move a map's camera with them.
//!
//! The host translates each platform event on its own, with no memory: which
//! buttons and held keys map to a pointer's drag action, flags, and modes, and
//! how far a wheel, a dial, or a key moves the camera. The recognizer
//! interprets the inputs over time: drags, pinches, twists, tilts, taps,
//! releases that glide, and snaps.
//!
//! Each recognizer belongs to one map and moves its camera directly, so the
//! host never relays camera changes.

use std::sync::Arc;

use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;
use parking_lot::Mutex;

use crate::api::map::{Map, ScreenBox, ScreenPoint, UnitBezier};
use crate::ffi;
use crate::gesture::RecognizerState;

/// How a part's glide unfolds from its release speed.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum MomentumDecayModel {
    /// The speed halves every [half-life](MomentumDecay::half_life_ms), until
    /// it drops to the [stop speed](MomentumDecay::stop_speed).
    /// `UIScrollView`'s normal deceleration is a half-life of 346 ms, and its
    /// fast deceleration 69 ms.
    Friction = 0,
    /// The glide lasts the [duration](MomentumDecay::duration_ms) × (speed /
    /// [reference speed](MomentumDecay::reference_speed)) to the power of the
    /// [exponent](MomentumDecay::duration_exponent), and follows the
    /// [easing](MomentumDecay::easing), starting at the release speed. Its
    /// defaults are Android's `OverScroller` fling, in its density-independent
    /// pixels: a reference speed of 1000, 555.182 ms, an exponent of
    /// 0.7362676, the curve (0.175, 0.5, 0.35, 1), a minimum speed of 50 and a
    /// maximum of 8000.
    Curve = 1,
}

/// How one part of a gesture glides after release.
///
/// Speeds and distances are in the part's unit: logical pixels for pan, zoom
/// levels for zoom, and degrees for bearing and pitch, with speeds per second.
/// A setting that isn't given keeps its current value. A new
/// [model](Self::model) starts from its defaults: friction from the part's,
/// which [`GestureOptions`] lists, and a curve from Android's fling. Settings
/// of the other model are an error. The minimum speed is finite and not
/// negative, the duration exponent finite and above -1, and every other
/// number positive; the maximums may be infinite.
#[ffi::options(unsized, c_mask = "momentum_decay")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MomentumDecay {
    #[ffi(bit = 0)]
    pub model: Option<MomentumDecayModel>,
    /// For [`MomentumDecayModel::Friction`], in milliseconds.
    #[ffi(bit = 1)]
    pub half_life_ms: Option<f64>,
    /// For [`MomentumDecayModel::Friction`], the speed at which it ends.
    #[ffi(bit = 2)]
    pub stop_speed: Option<f64>,
    /// For [`MomentumDecayModel::Curve`], the speed that lasts the duration.
    #[ffi(bit = 3)]
    pub reference_speed: Option<f64>,
    /// For [`MomentumDecayModel::Curve`], in milliseconds.
    #[ffi(bit = 4)]
    pub duration_ms: Option<f64>,
    /// For [`MomentumDecayModel::Curve`], how the duration grows with the
    /// speed.
    #[ffi(bit = 5)]
    pub duration_exponent: Option<f64>,
    /// For [`MomentumDecayModel::Curve`], the share of the glide covered over
    /// the share of its duration. Its control points are between 0 and 1, and
    /// `x1` and `y1` above 0, so the glide starts moving and never passes its
    /// end.
    #[ffi(bit = 6)]
    pub easing: Option<UnitBezier>,
    /// A slower release doesn't glide.
    #[ffi(bit = 7)]
    pub min_speed: Option<f64>,
    /// A faster release counts as this.
    #[ffi(bit = 8)]
    pub max_speed: Option<f64>,
    /// The farthest the part glides. A release that would glide farther counts
    /// as the speed that glides this far.
    #[ffi(bit = 9)]
    pub max_distance: Option<f64>,
}

/// Where a part settles after a gesture that changed it.
///
/// The targets are every [spacing](Self::spacing) from the
/// [offset](Self::offset), in the part's unit. Bearing targets lie within one
/// turn from the offset, and the bearing takes the shorter way around to the
/// nearest. Once the part's glide ends, or right away when it has none, the
/// part eases to the nearest target if it is within the
/// [tolerance](Self::tolerance) of it, and otherwise stays where it is. A
/// setting that isn't given keeps its current value.
#[ffi::options(unsized, c_mask = "momentum_snap")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MomentumSnap {
    /// Positive.
    #[ffi(bit = 0)]
    pub spacing: Option<f64>,
    /// Finite.
    #[ffi(bit = 1)]
    pub offset: Option<f64>,
    /// Not negative.
    #[ffi(bit = 2)]
    pub tolerance: Option<f64>,
    /// In milliseconds. Zero settles without easing.
    #[ffi(bit = 3)]
    pub duration_ms: Option<f64>,
}

/// Values every [spacing](Self::spacing) from the [offset](Self::offset), in
/// the part's unit, that report a [notch](GestureEvent::Notch) as a gesture
/// moves the part to or across one, for the host to play as haptic feedback.
/// Bearing notches lie within one turn from the offset.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureNotch {
    /// Positive.
    pub spacing: f64,
    /// Finite.
    pub offset: f64,
    /// The host's name for the feedback, which the notch's events carry.
    pub kind: u32,
}

/// The point that a gesture's zoom or rotation holds in place.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum GestureAnchor {
    /// The gesture's focal point: pointer position, pinch midpoint, or press.
    FocalPoint = 0,
    /// The camera's center, which the viewport's padding offsets.
    CameraCenter = 1,
}

/// How gestures move the map's content.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GesturePanOptions {
    /// Whether gestures pan: drags, two fingers moving together, and deltas.
    #[ffi(bit = 0)]
    pub enabled: Option<bool>,
    /// Whether a release glides on.
    #[ffi(bit = 1)]
    pub glides: Option<bool>,
    /// How a release glides, which turns gliding on.
    #[ffi(bit = 2)]
    pub momentum: Option<MomentumDecay>,
}

/// How gestures move the zoom, the bearing, or the pitch.
#[ffi::options(unsized)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GestureAxisOptions {
    /// Whether gestures move the part.
    #[ffi(bit = 0)]
    pub enabled: Option<bool>,
    /// Whether a release glides on.
    #[ffi(bit = 1)]
    pub glides: Option<bool>,
    /// How a release glides, which turns gliding on.
    #[ffi(bit = 2)]
    pub momentum: Option<MomentumDecay>,
    /// Whether the part settles once its glide ends.
    #[ffi(bit = 3)]
    pub snaps: Option<bool>,
    /// Where the part settles, which turns settling on unless the option of
    /// whether it snaps turns it off.
    #[ffi(bit = 4)]
    pub snap: Option<MomentumSnap>,
    /// Where the part reports notches while gestures, their glides, and their
    /// snaps move it, replacing the ones it had. Several notches at one value
    /// report one event, with the kind of the first in the list.
    #[ffi(bit = 5, c_count = "notch_count")]
    pub notches: Option<Vec<GestureNotch>>,
}

/// Camera-level rules for each part of the camera.
#[ffi::options(unsized)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GestureAxes {
    pub pan: GesturePanOptions,
    pub zoom: GestureAxisOptions,
    pub bearing: GestureAxisOptions,
    pub pitch: GestureAxisOptions,
}

/// How single-pointer drags move the camera.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureDragOptions {
    /// Whether single-pointer pan drags pan the map.
    #[ffi(bit = 0)]
    pub pan: Option<bool>,
    /// Degrees of bearing per logical pixel of rightward rotate drag. Finite.
    #[ffi(bit = 1)]
    pub rotate_bearing_per_px: Option<f64>,
    /// Degrees of pitch per logical pixel of downward rotate drag; negative
    /// tilts up as the pointer drags up. Finite.
    #[ffi(bit = 2)]
    pub rotate_pitch_per_px: Option<f64>,
    /// The point held fixed while a rotate drag turns or tilts the map.
    #[ffi(bit = 3)]
    pub rotate_anchor: Option<GestureAnchor>,
}

/// How two-pointer pinch, twist, and tilt gestures move the camera.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GesturePinchOptions {
    /// Whether two fingers moving together pan the map.
    #[ffi(bit = 0)]
    pub pan: Option<bool>,
    /// Whether spreading or closing two fingers zooms the map.
    #[ffi(bit = 1)]
    pub zoom: Option<bool>,
    /// Whether twisting two fingers rotates the map.
    #[ffi(bit = 2)]
    pub rotate: Option<bool>,
    /// Whether dragging two fingers vertically tilts the map.
    #[ffi(bit = 3)]
    pub pitch: Option<bool>,
    /// Whether a pinch still rotates once it starts zooming.
    #[ffi(bit = 4)]
    pub rotate_during_zoom: Option<bool>,
    /// The point held fixed while a pinch zooms.
    #[ffi(bit = 5)]
    pub zoom_anchor: Option<GestureAnchor>,
    /// The point held fixed while a pinch rotates.
    #[ffi(bit = 6)]
    pub rotate_anchor: Option<GestureAnchor>,
    /// Degrees of pitch per logical pixel of downward two-finger drag;
    /// negative tilts up as fingers move up. Finite.
    #[ffi(bit = 7)]
    pub pitch_per_px: Option<f64>,
}

/// How a double-tap drag (quick zoom) zooms the camera.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureTapDragOptions {
    /// Whether a held second press after a tap zooms instead of panning.
    #[ffi(bit = 0)]
    pub enabled: Option<bool>,
    /// Zoom levels per logical pixel downward; negative zooms in as the
    /// pointer moves up. Finite.
    #[ffi(bit = 1)]
    pub zoom_per_px: Option<f64>,
    /// The point held fixed while zooming.
    #[ffi(bit = 2)]
    pub anchor: Option<GestureAnchor>,
}

/// How a double tap or two-finger tap zooms the camera.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureTapZoomOptions {
    /// Whether the tap zooms the camera. A tap that doesn't still reports its
    /// event for the host to handle.
    #[ffi(bit = 0)]
    pub enabled: Option<bool>,
    /// Zoom levels added on tap; negative zooms out. Finite.
    #[ffi(bit = 1)]
    pub zoom_levels: Option<f64>,
    /// The point held fixed while zooming.
    #[ffi(bit = 2)]
    pub anchor: Option<GestureAnchor>,
}

/// How a box-zoom drag zooms the camera.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureBoxZoomOptions {
    /// Whether box-zoom drags draw a box and zoom to it on release.
    #[ffi(bit = 0)]
    pub enabled: Option<bool>,
    /// How long the zoom eases, in milliseconds; zero jumps immediately. Not
    /// negative.
    #[ffi(bit = 1)]
    pub duration_ms: Option<f64>,
}

/// How discrete and continuous deltas ease and idle.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureDeltaOptions {
    /// How long a discrete delta eases, in milliseconds; zero applies the full
    /// delta immediately within the zoom range without stepping across
    /// frames.
    #[ffi(bit = 0)]
    pub step_duration_ms: Option<f64>,
    /// The most zoom levels applied in one step for continuous deltas and
    /// eased discrete steps; not applied to immediate discrete deltas, when
    /// the step duration is zero. Finite and at
    /// least 1e-6.
    #[ffi(bit = 1)]
    pub max_step_zoom: Option<f64>,
    /// Milliseconds after the last delta input and ease before the delta
    /// gesture ends. Not negative.
    #[ffi(bit = 2)]
    pub idle_ms: Option<f64>,
}

/// Per-gesture recognition and mapping rules.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureBehaviorOptions {
    pub drag: GestureDragOptions,
    pub pinch: GesturePinchOptions,
    pub tap_drag: GestureTapDragOptions,
    pub double_tap: GestureTapZoomOptions,
    pub two_finger_tap: GestureTapZoomOptions,
    pub box_zoom: GestureBoxZoomOptions,
    pub deltas: GestureDeltaOptions,
}

/// Platform and accessibility metrics: slops, timeouts, and multi-touch
/// recognition thresholds. Distances are in logical pixels and times in
/// milliseconds.
#[ffi::options(unsized)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureMetrics {
    /// How far a touch or pen gesture may move before a drag, tap-drag, or
    /// two-finger transform starts. Not negative.
    #[ffi(bit = 0)]
    pub touch_slop: Option<f64>,
    /// How far a mouse press may move before a drag starts. Not negative.
    #[ffi(bit = 1)]
    pub pointer_slop: Option<f64>,
    /// The farthest apart the taps of a double tap are, or the farthest the
    /// fingers of a two-finger tap travel.
    #[ffi(bit = 2)]
    pub double_tap_slop: Option<f64>,
    /// The longest time between the two taps of a double tap, or the fingers
    /// of a two-finger tap.
    #[ffi(bit = 3)]
    pub double_tap_interval_ms: Option<f64>,
    /// How long a press stays still to become a long press. Positive.
    #[ffi(bit = 4)]
    pub long_press_ms: Option<f64>,
    /// Zoom levels a pinch spreads or closes before zooming starts. Not
    /// negative.
    #[ffi(bit = 5)]
    pub pinch_zoom_threshold: Option<f64>,
    /// Arc pixels a twist travels before rotating starts. Not negative.
    #[ffi(bit = 6)]
    pub pinch_rotate_threshold: Option<f64>,
    /// Pixels both fingers move before a two-finger pitch is told from a
    /// pinch. Not negative.
    #[ffi(bit = 7)]
    pub pinch_pitch_slop: Option<f64>,
}

/// How a gesture recognizer moves each part of the camera, interprets
/// gestures, and applies platform metrics.
///
/// Settings that aren't given keep their values. A new recognizer moves every
/// axis and glides each by friction with a half-life of 140 ms, a minimum
/// speed of 0, and no maximum speed or distance, with these exceptions:
///
/// - Pan stops at 10 logical pixels per second, needs a release of at least
///   200, and counts a release faster than 10000 as 10000.
/// - Zoom stops at 0.01 levels per second and glides at most 2.5 levels. Its
///   snap, when on, settles on the nearest whole level within half a level.
/// - Bearing stops at 1 degree per second and needs a release of at least 60.
///   It snaps to north within 7 degrees, and has a notch of kind 0 at north.
/// - Pitch stops at 1 degree per second and needs a release of at least 5.
///   Its snap, when on, settles flat within 7 degrees.
///
/// Snaps take 300 ms. Single-pointer drags pan, rotate at 0.5 degrees per
/// pixel right and tilt at -0.5 degrees per pixel down around the camera
/// center, and box-zoom over 500 ms. Two-finger pinches pan, zoom, rotate
/// (including during zoom), and tilt at -0.5 degrees per pixel down, anchoring
/// zoom and rotation at the midpoint. A double tap zooms in 1 level and a
/// two-finger tap out 1 level around the focal point; a double-tap drag zooms
/// in 1/128 level per logical pixel down around the camera center. Discrete
/// deltas ease over 200 ms (at most 1 level per step) and idle after 200 ms.
/// Default metrics are 8 px touch slop, 3 px pointer slop, 40 px double-tap
/// slop, 300 ms double-tap interval, 500 ms long press, 0.1 level pinch zoom
/// threshold, 25 px pinch rotate threshold, and 2 px pinch pitch slop.
#[ffi::options]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GestureOptions {
    pub axes: GestureAxes,
    pub gestures: GestureBehaviorOptions,
    pub metrics: GestureMetrics,
}

/// What kind of device a pointer is.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum PointerKind {
    Mouse = 0,
    /// Touches use the touch slop, and may track several pointers at once.
    Touch = 1,
    Pen = 2,
}

/// What a single-pointer drag does once the pointer crosses its slop.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum GestureDragAction {
    /// Pans the map, unless held modes override it.
    Pan = 0,
    /// Never starts a single-pointer drag; taps, long presses, and any
    /// gestures that the pointer's flags opt into (pinch, double-tap drag)
    /// still run.
    None = 1,
    /// Sideways turns the map and up and down tilts it.
    Rotate = 2,
    /// Draws a box that the map zooms to when the pointer lifts.
    BoxZoom = 3,
    /// Holds the drag when the pointer crosses its slop and reports
    /// [`GestureEvent::DragPending`] until the host sends a
    /// [`GestureInput::DragDecision`], which may also arrive before the
    /// pointer crosses its slop. A pointer's flag that allows a double-tap
    /// drag still takes precedence over the drag action. Give each deferred press
    /// a fresh pointer ID while an earlier press's decision may still arrive.
    Defer = 4,
}

/// What a pointer can do, from the moment it goes down.
#[ffi::flags(
    bits(
        /// May join a two-pointer pinch, twist, or tilt, whatever its drag
        /// action.
        ALLOW_PINCH = 0,
        /// May start a double-tap drag (quick zoom) when pressed right after
        /// a tap, which takes precedence over its drag action, even one that
        /// starts no drag.
        ALLOW_TAP_DRAG = 1,
        /// A double tap by this pointer zooms out instead of in.
        ZOOM_OUT = 2,
    ),
    c_bit_prefix = "gesture_pointer",
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GesturePointerFlags(u32);

/// What held keys select for panning drags and double taps. A drag reads the
/// modes when it crosses its slop, or when a [drag
/// decision](GestureInput::DragDecision) resolves a pending drag to a pan, and
/// keeps them until it ends, and a double tap when it lifts; rotating wins
/// over a box zoom.
#[ffi::flags(bits(
    /// Sideways turns the map and up and down tilts it.
    ROTATE = 0,
    /// Draws a box that the map zooms to when the pointer lifts.
    BOX_ZOOM = 1,
    /// A double tap zooms out instead of in.
    ZOOM_OUT = 2,
))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GestureModes(u32);

/// A pointer went down. The host sends no pointer whose buttons mean nothing,
/// such as a mouse's middle button.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GesturePointerDown {
    pub id: u32,
    pub kind: PointerKind,
    pub position: ScreenPoint,
    pub drag_action: GestureDragAction,
    pub flags: GesturePointerFlags,
}

/// A pointer moved, went up, or was taken away.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GesturePointer {
    pub id: u32,
    /// Unused for [`GestureInput::PointerCancel`].
    pub position: ScreenPoint,
}

/// Camera movement from anything but a pointer, such as a wheel, a trackpad
/// scroll, a dial, a crown, keys, buttons, or a pinch or a pan that the
/// platform recognized, which the host converts into camera units. Zooms and
/// turns hold the [anchor](Self::anchor) in place, or without one the padded
/// camera center. A platform pinch that scales by `s` and turns its fingers
/// `r` degrees clockwise is a zoom of log2(`s`) and a bearing of -`r` around
/// its center.
///
/// A continuous delta, such as a trackpad scroll or a platform pinch, applies
/// at once. A discrete one, such as a wheel detent or a key press, eases, and
/// a quick run of them merges into one ease that speeds up. Deltas are one
/// gesture until they idle, or until a [delta end](GestureInput::DeltaEnd) or
/// a [delta cancel](GestureInput::DeltaCancel) ends them. During a pointer
/// gesture they join it, and a pointer that goes down takes over from them.
/// The recommended amounts are a third of a level per wheel detent, 1/300 of a
/// level per pixel of trackpad scrolling, and, for keys, 100 logical pixels of
/// pan, a level of zoom, 15 degrees of bearing, and 10 of pitch.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureDelta {
    /// The screen point that zooms and turns hold in place, or none for the
    /// padded camera center.
    #[ffi(bit = 0)]
    pub anchor: Option<ScreenPoint>,
    pub discrete: bool,
    /// How far the map's content moves on the screen, in logical pixels.
    pub pan: ScreenPoint,
    /// Zoom levels to add.
    pub zoom: f64,
    /// Degrees to turn clockwise.
    pub bearing: f64,
    /// Degrees to tilt.
    pub pitch: f64,
}

/// The speeds of a release that the platform measured, per second in a
/// [delta](GestureDelta)'s units. Zooms and turns hold the
/// [anchor](Self::anchor) in place, or without one the padded camera center.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureFling {
    /// The screen point that zooms and turns hold in place, or none for the
    /// padded camera center.
    #[ffi(bit = 0)]
    pub anchor: Option<ScreenPoint>,
    /// Logical pixels per second that the map's content moves on the screen.
    pub pan: ScreenPoint,
    /// Zoom levels per second.
    pub zoom: f64,
    /// Degrees per second of bearing, clockwise.
    pub bearing: f64,
    /// Degrees per second of pitch.
    pub pitch: f64,
}

/// The platform ended the deltas under way, as when the fingers of a pinch or
/// a pan it recognized lift. They glide on at the [fling](Self::fling), or
/// without one at the speed their continuous deltas had over their last
/// 100 ms, by the options' momentum. With no deltas under way, a fling starts
/// and releases a gesture of its own, such as an Android Auto fling. Discrete
/// deltas still easing finish their ease. During a pointer gesture it does
/// nothing.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureDeltaEnd {
    /// The platform's speeds, if it measured them.
    #[ffi(bit = 0)]
    pub fling: Option<GestureFling>,
}

/// The host's decision for a pointer pressed with
/// [`GestureDragAction::Defer`].
///
/// The drag action isn't [`GestureDragAction::Defer`]. Decisions match by
/// pointer ID, so don't reuse an ID across deferred presses while an earlier
/// decision may still arrive. When it resolves a pending drag to pan or
/// rotate, the map catches up from where the pointer went down and keeps the
/// pointer's recent velocity for momentum.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureDragDecision {
    pub id: u32,
    pub drag_action: GestureDragAction,
}

/// Confirms the pending tap of pointer `id` as a [`GestureEvent::SingleTap`]
/// now, so that later presses don't pair with it into a double tap or a
/// double-tap drag. Confirmations match by pointer ID, so don't reuse an ID
/// across taps while an earlier tap's confirmation may still arrive.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GestureConfirmTap {
    pub id: u32,
}

/// One input, in logical pixels from the map's top-left corner.
///
/// When the view loses focus, the host cancels the pointers it sent and sends
/// empty modes.
#[ffi::union(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u32)]
pub enum GestureInput {
    /// A pointer went down.
    PointerDown(GesturePointerDown) = 1,
    /// A pointer that is down moved.
    PointerMove(GesturePointer) = 2,
    /// A pointer went up.
    PointerUp(GesturePointer) = 3,
    /// The platform or the host took the pointer away, as on a system
    /// gesture, lost capture, or Escape during a box zoom: no tap and no
    /// glide.
    PointerCancel(GesturePointer) = 4,
    /// The modes that held keys select, for every pointer.
    Modes(GestureModes) = 5,
    /// A delta that moves the camera without a pointer.
    Delta(GestureDelta) = 6,
    /// The platform ended the deltas under way.
    DeltaEnd(GestureDeltaEnd) = 7,
    /// The platform took the deltas under way away: nothing continues, and
    /// the camera's animations stop. During a pointer gesture it does nothing.
    DeltaCancel = 8,
    /// Resolves a pointer's [`GestureDragAction::Defer`] with a concrete drag
    /// action, before its slop is crossed or in response to a
    /// [`GestureEvent::DragPending`]. Ignored when the pointer is no longer
    /// waiting on a decision.
    DragDecision(GestureDragDecision) = 9,
    /// Confirms a pending tap at once, reporting [`GestureEvent::SingleTap`]
    /// now instead of waiting for the double-tap interval, and keeping a later
    /// press from pairing with it. Ignored when that tap is no longer pending.
    ConfirmTap(GestureConfirmTap) = 10,
}

/// A tap, at a position, by a pointer.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureTap {
    /// Unused for [`GestureEvent::TwoFingerTap`].
    pub id: u32,
    pub position: ScreenPoint,
}

/// The part of the camera that a notch is on.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum GestureAxis {
    Zoom = 0,
    Bearing = 1,
    Pitch = 2,
}

/// A notch that a part reached.
#[ffi::record]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureNotchEvent {
    pub axis: GestureAxis,
    /// The notch's kind, from the options.
    pub kind: u32,
    /// In the part's unit; a bearing from 0 up to 360 degrees.
    pub value: f64,
}

/// A deferred drag that crossed its slop, waiting for a [drag
/// decision](GestureInput::DragDecision).
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GestureDragPending {
    pub id: u32,
    /// Where the pointer went down.
    pub origin: ScreenPoint,
    /// Where the pointer was when it crossed its slop.
    pub position: ScreenPoint,
}

/// What a gesture means beyond moving the camera. Double taps and two-finger
/// taps also zoom, as the options say.
#[ffi::union]
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u32)]
pub enum GestureEvent {
    /// A pointer pressed and lifted without moving the map, before a long
    /// press. Reported immediately on lift, including for each tap of a
    /// double tap.
    Tap(GestureTap) = 1,
    /// The second tap of a double tap.
    DoubleTap(GestureTap) = 2,
    /// Two fingers tapped together.
    TwoFingerTap(GestureTap) = 3,
    /// A gesture, its glide, or its snap moved a part to or across a notch. A
    /// gesture that starts at a notch reports it only once it leaves and comes
    /// back, a part reports at most one notch every 50 ms, and box zooms
    /// report none.
    Notch(GestureNotchEvent) = 4,
    /// A pointer stayed pressed and still for the long-press timeout. Its lift
    /// makes no tap. The recognizer reports it from a
    /// [tick](GestureRecognizer::tick) while the pointer is down, or on its
    /// lift without a tick in time.
    LongPress(GestureTap) = 5,
    /// A tap confirmed not to be the first tap of a double tap or double-tap
    /// drag, once the double-tap interval elapses, or immediately on lift when
    /// that interval is zero, when the host sends
    /// [`GestureInput::ConfirmTap`], or when a later press can't pair with it.
    SingleTap(GestureTap) = 6,
    /// A pointer pressed with [`GestureDragAction::Defer`] crossed its slop
    /// and waits for a [drag decision](GestureInput::DragDecision), even when
    /// panning is off.
    DragPending(GestureDragPending) = 7,
}

/// The most events that one input or tick reports.
#[ffi::constant]
pub const GESTURE_RESULT_EVENT_CAPACITY: u32 = 4;

/// When a gesture recognizer next needs a [tick](GestureRecognizer::tick).
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum GestureNextTick {
    /// Not until the next input.
    #[default]
    None = 0,
    /// Every display frame, while a delta eases or a gesture, its glide, or
    /// its snap may reach a notch.
    Frame = 1,
    /// At the [time](GestureResult::next_tick_ms), on the inputs' clock: when
    /// a press becomes a long press, a pending tap confirms as a single tap,
    /// or idle deltas end.
    At = 2,
}

/// What an input or a tick did.
#[ffi::record(sized)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GestureResult {
    /// Whether the recognizer used the input, so the host stops the
    /// platform's default for it. Ticks report false.
    pub handled: bool,
    pub next_tick: GestureNextTick,
    /// For [`GestureNextTick::At`].
    pub next_tick_ms: f64,
    /// The box that a box-zoom drag is drawing, which the host shows, in
    /// logical pixels corner to corner, or none.
    #[ffi(bit = 0)]
    pub box_zoom: Option<ScreenBox>,
    /// The events that this input or tick reported, in order. An input or
    /// tick that reports more holds the rest for the next one.
    #[ffi(capacity = GESTURE_RESULT_EVENT_CAPACITY)]
    pub events: Vec<GestureEvent>,
    /// Whether a pointer gesture has crossed its thresholds and is actively
    /// driving the camera or a box zoom. False while pointers remain within
    /// their slop, wait on a [drag decision](GestureInput::DragDecision), or
    /// have no enabled gesture, so hosts can wait until the map claims the
    /// gesture before consuming pointer moves or taking focus.
    pub pointer_gesture_active: bool,
}

/// A recognizer of gestures that moves a map's camera.
///
/// Its moves go to the map as camera commands, which apply asynchronously,
/// and the map's snapshot and camera events report them as gestures. After
/// the map is released, its moves do nothing. Calls run on the caller's
/// thread. Releasing the recognizer leaves a glide that it started going.
#[ffi::object]
#[derive(Clone)]
pub struct GestureRecognizer(Arc<Mutex<RecognizerState>>);

#[ffi::export]
impl Map {
    /// Creates a gesture recognizer that moves the map's camera.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when an option is out of range.
    #[ffi(c_name = "gesture_recognizer_create")]
    pub fn create_gesture_recognizer(&self, options: GestureOptions) -> Result<GestureRecognizer, Error> {
        let state = RecognizerState::new(self.inner().clone(), options)?;
        Ok(GestureRecognizer(Arc::new(Mutex::new(state))))
    }
}

#[ffi::export]
impl GestureRecognizer {
    /// Changes the settings that the options give, from the next input on.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when an option is out of range, which
    ///   leaves every setting as it was.
    pub fn set_options(&self, options: GestureOptions) -> Result<(), Error> {
        self.0.lock().set_options(options)
    }

    /// Handles one input at `time_ms`, in milliseconds on any clock that only
    /// goes forward, the same for every input and frame.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the input or the time isn't
    ///   finite, or a drag decision defers.
    #[ffi(c_name = "gesture_recognizer_handle_input")]
    pub fn handle_input(&self, gesture_input: GestureInput, time_ms: f64) -> Result<GestureResult, Error> {
        self.0.lock().handle(gesture_input, time_ms)
    }

    /// Times long presses and single-tap confirmations, steps the eases of
    /// discrete deltas, ends deltas once they idle, and samples the camera for
    /// notches, at `time_ms` on the inputs' clock. Call it when the last
    /// result's [next tick](GestureResult::next_tick) says: on the next
    /// display frame, or at its time with a frame or a timer. A tick at any
    /// other time does no harm.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the time isn't finite.
    pub fn tick(&self, time_ms: f64) -> Result<GestureResult, Error> {
        self.0.lock().tick(time_ms)
    }
}

impl GestureRecognizer {
    /// The options of the engine's recognizer, for tests.
    #[cfg(test)]
    pub(crate) fn engine_options(&self) -> mln_engine::gestures::GestureOptions {
        self.0.lock().options().clone()
    }
}

impl std::fmt::Debug for GestureRecognizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GestureRecognizer").finish_non_exhaustive()
    }
}
