# The public API of mln-rs's Python binding: the stubs of the `mln` package, which tools/binding-gen
# generates from ffi/runtime/api.json (`mise run generate:bindings`). Do not edit.

# ---- mln.__init__ ----

"""mln-rs's MapLibre map renderer, for Python.

Each module of the package is one module of mln-rs's binding surface.
"""

from collections.abc import Generator, Mapping, Sequence
from types import TracebackType
from typing import Any, Self, final

from mln import (
    camera,
    errors,
    gesture,
    gpu_device,
    log,
    maps,
    plugin_source,
    projection,
    query,
    registry,
    render_session,
    render_target,
    runtime,
    style,
    style_expression,
    texture,
)

type Json = None | bool | int | float | str | Sequence[Json] | Mapping[str, Json]
"""A JSON value, as :func:`json.dumps` writes it and :func:`json.loads` reads it."""

@final
class Started[T]:
    """An object that a call returns at once, with the work that makes it ready.

    Await it for the object once it's ready, which raises the work's error
    when the work fails. Take :attr:`object` before then when your own calls
    make the object ready, as a render session that you drive attaches only
    once you service its driver work. It can be awaited once.
    """

    def __await__(self) -> Generator[Any, Any, T]: ...
    @property
    def object(self) -> T:
        """The object, which may not be ready yet."""

@final
class Stream[T]:
    """The items that the library sends, in order, as an async iterator.

    A stream ends when the library stops sending, or once you close it with
    :meth:`aclose`, leave its ``async with`` block, or drop it, which revokes
    what sends to it. It holds a bounded number of items that wait: a full
    stream drops one and counts it in :attr:`dropped`, or raises
    :class:`~mln.errors.StreamOverflowError` once you have the items that
    wait, as the function that returns it says. One consumer waits for its
    next item at a time.
    """

    def __aiter__(self) -> Self: ...
    async def __anext__(self) -> T: ...
    async def aclose(self) -> None:
        """Ends the stream, and revokes what sends to it."""

    async def __aenter__(self) -> Self:
        """Returns the stream."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Ends the stream, as :meth:`aclose` does."""

    @property
    def dropped(self) -> int:
        """How many items the stream dropped because it was full."""

@final
class Signal:
    """The times that the library has work ready for you, as an async iterator.

    Pass a signal where a call takes a wake, and the library feeds it from
    any thread. Each item is ``None`` and stands for every wake since you
    took the last: wakes that come while one waits add none. A signal ends
    once you close it with :meth:`aclose` or leave its ``async with`` block,
    and wakes that come after are dropped. One consumer waits for its next
    item at a time.
    """

    def __init__(self) -> None:
        """A signal that no call feeds yet."""

    def __aiter__(self) -> Self: ...
    async def __anext__(self) -> None: ...
    async def aclose(self) -> None:
        """Ends the signal: later wakes are dropped."""

    async def __aenter__(self) -> Self:
        """Returns the signal."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Ends the signal, as :meth:`aclose` does."""

__all__ = [
    "Json",
    "Signal",
    "Started",
    "Stream",
    "camera",
    "errors",
    "gesture",
    "gpu_device",
    "log",
    "maps",
    "plugin_source",
    "projection",
    "query",
    "registry",
    "render_session",
    "render_target",
    "runtime",
    "style",
    "style_expression",
    "texture",
]

# ---- mln.camera ----

"""Move the camera, and set how the map shows and limits its view."""

import enum
from dataclasses import dataclass

from mln.maps import Camera, CameraOptions, LogicalSize
from mln.style import CanonicalTileId

__all__ = [
    "CameraQueryResult",
    "CameraTransitionEnd",
    "CameraTransitionOutcome",
    "CameraUpdateMode",
    "for_tile",
]

class CameraUpdateMode(enum.IntEnum):
    """How a camera command moves the camera."""

    JUMP = 0
    """Moves the camera at once, whatever the animation's duration."""
    EASE = 1
    """Animates the camera straight to the target."""
    FLY = 2
    """Zooms out, travels to the target, and zooms back in."""

class CameraTransitionOutcome(enum.IntEnum):
    """How a camera change ended.

    A change that ends in more than one way reports
    :attr:`~mln.camera.CameraTransitionOutcome.CANCELLED` if any of it was
    cancelled, and otherwise :attr:`~mln.camera.CameraTransitionOutcome.REPLACED`
    if any of it was replaced.
    """

    COMPLETED = 0
    """The camera finished the change."""
    CANCELLED = 1
    """:meth:`~mln.maps.Map.cancel_camera_transitions`,
    :meth:`~mln.maps.Map.cancel_camera_transitions_with_id`, a gesture that a
    gesture recognizer begins or cancels,
    :meth:`~mln.maps.Map.set_free_camera_options`, or a resize that moved the
    camera back inside its bounds stopped the change.
    """
    CLOSED = 2
    """The map was released before the change ended."""
    REPLACED = 3
    """A later camera change set every field that a part of the change was still
    animating, so that part stopped. Its other parts keep animating, and the
    change reports this outcome when they end, unless one was cancelled.

    A later change that sets only some of those fields leaves the change animating
    the rest. A fly's center and zoom count as one field, and so do an anchored
    change's center and the fields that the anchor holds in place.
    """

@dataclass(frozen=True, slots=True)
class CameraTransitionEnd:
    """The end of a camera change, which the change's command completes with."""

    outcome: CameraTransitionOutcome
    generation: int
    """The generation of the first map snapshot that shows where the change left the
    camera, or 0 when the map was released first.
    """

@dataclass(frozen=True, slots=True)
class CameraQueryResult:
    """A map's camera, with the snapshot generation that it matches."""

    generation: int
    camera: Camera

def for_tile(tile: CanonicalTileId, logical_size: LogicalSize) -> CameraOptions:
    """Computes the camera that shows exactly one tile on a square map.

    Jump a map in :attr:`~mln.maps.MapMode.TILE` to the camera to render the tile,
    where ``logical_size`` is the map's size. The camera centers the tile, zooms
    until the tile fills the map, and looks straight down with north up and no
    padding. The map keeps its camera within its zoom limits, so for a deep tile,
    raise the maximum zoom past the camera's with
    :meth:`~mln.maps.Map.set_bounds`.

    :raises ~mln.errors.InvalidArgumentError: when ``logical_size`` isn't square,
        or is wider than 512 pixels. For denser tiles, raise the map's scale
        factor instead.
    :raises ~mln.errors.InvalidArgumentError: when the tile's column or row isn't
        less than 2 to the power of its zoom level, or when the tile can't fill
        the map at a zoom from 0 to 25.5, as for tile 0/0/0 on a 256-pixel map.
    """

# ---- mln.errors ----

"""The exceptions that the library's calls raise, and their kinds."""

import enum

class Error(Exception):
    """A call of the library failed: an instance of a subclass for each kind of
    failure.
    """

class InvalidArgumentError(Error, ValueError):
    """An argument is invalid, such as malformed JSON or a value out of range."""

class StateError(Error, RuntimeError):
    """The call doesn't fit the current state, such as adding a layer to a style that
    hasn't loaded.
    """

class UnsupportedError(Error):
    """The platform, the build or the render target lacks the feature."""

class FailedError(Error):
    """The library or the platform hit an error, such as a malformed tile or a failed
    graphics driver call.
    """

class OperationCancelledError(Error):
    """The work stopped before it finished, such as when its owner went away."""

class BusyError(Error, RuntimeError):
    """Another call is still using the same object."""

class TargetLostError(Error):
    """The render target can't be drawn to anymore."""

class NotFoundError(Error, LookupError):
    """Nothing has the given ID."""

class AlreadyExistsError(Error, ValueError):
    """Something already has the given ID."""

class StreamOverflowError(FailedError):
    """A stream that can't drop items held as many as it can, because its consumer
    fell behind, which ended it.
    """

class WrongThreadError(Error, RuntimeError):
    """A call came from a thread other than the one that the object's thread-bound
    methods belong to.
    """

class ErrorKind(enum.Enum):
    """The kind of a failure, as a value: a member for each kind, whose value names
    the kind's exception class.
    """

    INVALID_ARGUMENT = "InvalidArgumentError"
    INVALID_STATE = "StateError"
    UNSUPPORTED = "UnsupportedError"
    FAILED = "FailedError"
    CANCELLED = "OperationCancelledError"
    BUSY = "BusyError"
    TARGET_LOST = "TargetLostError"
    NOT_FOUND = "NotFoundError"
    ALREADY_EXISTS = "AlreadyExistsError"

__all__ = [
    "Error",
    "InvalidArgumentError",
    "StateError",
    "UnsupportedError",
    "FailedError",
    "OperationCancelledError",
    "BusyError",
    "TargetLostError",
    "NotFoundError",
    "AlreadyExistsError",
    "StreamOverflowError",
    "WrongThreadError",
    "ErrorKind",
]

# ---- mln.gesture ----

"""Recognize gestures from a host's input, and move a map's camera with them.

The host translates each platform event on its own, with no memory: which buttons
and held keys map to a pointer's drag action, flags, and modes, and how far a
wheel, a dial, or a key moves the camera. The recognizer interprets the inputs
over time: drags, pinches, twists, tilts, taps, releases that glide, and snaps.

Each recognizer belongs to one map and moves its camera directly, so the host
never relays camera changes.
"""

import enum
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Final, final

from mln.maps import ScreenBox, ScreenPoint, UnitBezier

__all__ = [
    "DeltaCancelGestureInput",
    "DoubleTapGestureEvent",
    "GESTURE_RESULT_EVENT_CAPACITY",
    "GestureAnchor",
    "GestureAxes",
    "GestureAxis",
    "GestureAxisOptions",
    "GestureBehaviorOptions",
    "GestureBoxZoomOptions",
    "GestureConfirmTap",
    "GestureDelta",
    "GestureDeltaEnd",
    "GestureDeltaOptions",
    "GestureDragAction",
    "GestureDragDecision",
    "GestureDragOptions",
    "GestureDragPending",
    "GestureEvent",
    "GestureFling",
    "GestureInput",
    "GestureMetrics",
    "GestureModes",
    "GestureNextTick",
    "GestureNotch",
    "GestureNotchEvent",
    "GesturePanOptions",
    "GesturePinchOptions",
    "GesturePointer",
    "GesturePointerDown",
    "GesturePointerFlags",
    "GestureRecognizer",
    "GestureResult",
    "GestureTap",
    "GestureTapDragOptions",
    "GestureTapZoomOptions",
    "LongPressGestureEvent",
    "ModesGestureInput",
    "MomentumDecay",
    "MomentumDecayModel",
    "MomentumSnap",
    "PointerCancelGestureInput",
    "PointerKind",
    "PointerMoveGestureInput",
    "PointerUpGestureInput",
    "SingleTapGestureEvent",
    "TapGestureEvent",
    "TwoFingerTapGestureEvent",
]

class MomentumDecayModel(enum.IntEnum):
    """How a part's glide unfolds from its release speed."""

    FRICTION = 0
    """The speed halves every ``half-life``, until it drops to the ``stop speed``.
    ``UIScrollView``'s normal deceleration is a half-life of 346 ms, and its fast
    deceleration 69 ms.
    """
    CURVE = 1
    """The glide lasts the ``duration`` × (speed / ``reference speed``) to the power
    of the ``exponent``, and follows the ``easing``, starting at the release
    speed. Its defaults are Android's ``OverScroller`` fling, in its
    density-independent pixels: a reference speed of 1000, 555.182 ms, an exponent
    of 0.7362676, the curve (0.175, 0.5, 0.35, 1), a minimum speed of 50 and a
    maximum of 8000.
    """

@dataclass(frozen=True, slots=True, kw_only=True)
class MomentumDecay:
    """How one part of a gesture glides after release.

    Speeds and distances are in the part's unit: logical pixels for pan, zoom
    levels for zoom, and degrees for bearing and pitch, with speeds per second. A
    setting that isn't given keeps its current value. A new ``model`` starts from
    its defaults: friction from the part's, which the keyword arguments lists, and
    a curve from Android's fling. Settings of the other model are an error. The
    minimum speed is finite and not negative, the duration exponent finite and
    above -1, and every other number positive; the maximums may be infinite.
    """

    model: MomentumDecayModel | None = None
    half_life_ms: float | None = None
    """For :attr:`~mln.gesture.MomentumDecayModel.FRICTION`, in milliseconds."""
    stop_speed: float | None = None
    """For :attr:`~mln.gesture.MomentumDecayModel.FRICTION`, the speed at which it
    ends.
    """
    reference_speed: float | None = None
    """For :attr:`~mln.gesture.MomentumDecayModel.CURVE`, the speed that lasts the
    duration.
    """
    duration_ms: float | None = None
    """For :attr:`~mln.gesture.MomentumDecayModel.CURVE`, in milliseconds."""
    duration_exponent: float | None = None
    """For :attr:`~mln.gesture.MomentumDecayModel.CURVE`, how the duration grows with
    the speed.
    """
    easing: UnitBezier | None = None
    """For :attr:`~mln.gesture.MomentumDecayModel.CURVE`, the share of the glide
    covered over the share of its duration. Its control points are between 0 and
    1, and ``x1`` and ``y1`` above 0, so the glide starts moving and never passes
    its end.
    """
    min_speed: float | None = None
    """A slower release doesn't glide."""
    max_speed: float | None = None
    """A faster release counts as this."""
    max_distance: float | None = None
    """The farthest the part glides. A release that would glide farther counts as the
    speed that glides this far.
    """

@dataclass(frozen=True, slots=True, kw_only=True)
class MomentumSnap:
    """Where a part settles after a gesture that changed it.

    The targets are every ``spacing`` from the ``offset``, in the part's unit.
    Bearing targets lie within one turn from the offset, and the bearing takes the
    shorter way around to the nearest. Once the part's glide ends, or right away
    when it has none, the part eases to the nearest target if it is within the
    ``tolerance`` of it, and otherwise stays where it is. A setting that isn't
    given keeps its current value.
    """

    spacing: float | None = None
    """Positive."""
    offset: float | None = None
    """Finite."""
    tolerance: float | None = None
    """Not negative."""
    duration_ms: float | None = None
    """In milliseconds. Zero settles without easing."""

@dataclass(frozen=True, slots=True)
class GestureNotch:
    """Values every :attr:`spacing <mln.gesture.GestureNotch.spacing>` from the
    :attr:`offset <mln.gesture.GestureNotch.offset>`, in the part's unit, that
    report a :class:`notch <mln.gesture.GestureNotchEvent>` as a gesture moves the
    part to or across one, for the host to play as haptic feedback. Bearing
    notches lie within one turn from the offset.
    """

    spacing: float
    """Positive."""
    offset: float
    """Finite."""
    kind: int
    """The host's name for the feedback, which the notch's events carry."""

class GestureAnchor(enum.IntEnum):
    """The point that a gesture's zoom or rotation holds in place."""

    FOCAL_POINT = 0
    """The gesture's focal point: pointer position, pinch midpoint, or press."""
    CAMERA_CENTER = 1
    """The camera's center, which the viewport's padding offsets."""

@dataclass(frozen=True, slots=True, kw_only=True)
class GesturePanOptions:
    """How gestures move the map's content."""

    enabled: bool | None = None
    """Whether gestures pan: drags, two fingers moving together, and deltas."""
    glides: bool | None = None
    """Whether a release glides on."""
    momentum: MomentumDecay | None = None
    """How a release glides, which turns gliding on."""

@dataclass(frozen=True, slots=True, kw_only=True)
class GestureAxisOptions:
    """How gestures move the zoom, the bearing, or the pitch."""

    enabled: bool | None = None
    """Whether gestures move the part."""
    glides: bool | None = None
    """Whether a release glides on."""
    momentum: MomentumDecay | None = None
    """How a release glides, which turns gliding on."""
    snaps: bool | None = None
    """Whether the part settles once its glide ends."""
    snap: MomentumSnap | None = None
    """Where the part settles, which turns settling on unless the option of whether
    it snaps turns it off.
    """
    notches: Sequence[GestureNotch] | None = None
    """Where the part reports notches while gestures, their glides, and their snaps
    move it, replacing the ones it had. Several notches at one value report one
    event, with the kind of the first in the list.
    """

@dataclass(frozen=True, slots=True, kw_only=True)
class GestureAxes:
    """Camera-level rules for each part of the camera."""

    pan: GesturePanOptions | None = None
    zoom: GestureAxisOptions | None = None
    bearing: GestureAxisOptions | None = None
    pitch: GestureAxisOptions | None = None

@dataclass(frozen=True, slots=True, kw_only=True)
class GestureDragOptions:
    """How single-pointer drags move the camera."""

    pan: bool | None = None
    """Whether single-pointer pan drags pan the map."""
    rotate_bearing_per_px: float | None = None
    """Degrees of bearing per logical pixel of rightward rotate drag. Finite."""
    rotate_pitch_per_px: float | None = None
    """Degrees of pitch per logical pixel of downward rotate drag; negative tilts up
    as the pointer drags up. Finite.
    """
    rotate_anchor: GestureAnchor | None = None
    """The point held fixed while a rotate drag turns or tilts the map."""

@dataclass(frozen=True, slots=True, kw_only=True)
class GesturePinchOptions:
    """How two-pointer pinch, twist, and tilt gestures move the camera."""

    pan: bool | None = None
    """Whether two fingers moving together pan the map."""
    zoom: bool | None = None
    """Whether spreading or closing two fingers zooms the map."""
    rotate: bool | None = None
    """Whether twisting two fingers rotates the map."""
    pitch: bool | None = None
    """Whether dragging two fingers vertically tilts the map."""
    rotate_during_zoom: bool | None = None
    """Whether a pinch still rotates once it starts zooming."""
    zoom_anchor: GestureAnchor | None = None
    """The point held fixed while a pinch zooms."""
    rotate_anchor: GestureAnchor | None = None
    """The point held fixed while a pinch rotates."""
    pitch_per_px: float | None = None
    """Degrees of pitch per logical pixel of downward two-finger drag; negative tilts
    up as fingers move up. Finite.
    """

@dataclass(frozen=True, slots=True, kw_only=True)
class GestureTapDragOptions:
    """How a double-tap drag (quick zoom) zooms the camera."""

    enabled: bool | None = None
    """Whether a held second press after a tap zooms instead of panning."""
    zoom_per_px: float | None = None
    """Zoom levels per logical pixel downward; negative zooms in as the pointer moves
    up. Finite.
    """
    anchor: GestureAnchor | None = None
    """The point held fixed while zooming."""

@dataclass(frozen=True, slots=True, kw_only=True)
class GestureTapZoomOptions:
    """How a double tap or two-finger tap zooms the camera."""

    enabled: bool | None = None
    """Whether the tap zooms the camera. A tap that doesn't still reports its event
    for the host to handle.
    """
    zoom_levels: float | None = None
    """Zoom levels added on tap; negative zooms out. Finite."""
    anchor: GestureAnchor | None = None
    """The point held fixed while zooming."""

@dataclass(frozen=True, slots=True, kw_only=True)
class GestureBoxZoomOptions:
    """How a box-zoom drag zooms the camera."""

    enabled: bool | None = None
    """Whether box-zoom drags draw a box and zoom to it on release."""
    duration_ms: float | None = None
    """How long the zoom eases, in milliseconds; zero jumps immediately. Not
    negative.
    """

@dataclass(frozen=True, slots=True, kw_only=True)
class GestureDeltaOptions:
    """How discrete and continuous deltas ease and idle."""

    step_duration_ms: float | None = None
    """How long a discrete delta eases, in milliseconds; zero applies the full delta
    immediately within the zoom range without stepping across frames.
    """
    max_step_zoom: float | None = None
    """The most zoom levels applied in one step for continuous deltas and eased
    discrete steps; not applied to immediate discrete deltas, when the step
    duration is zero. Finite and at least 1e-6.
    """
    idle_ms: float | None = None
    """Milliseconds after the last delta input and ease before the delta gesture
    ends. Not negative.
    """

@dataclass(frozen=True, slots=True, kw_only=True)
class GestureBehaviorOptions:
    """Per-gesture recognition and mapping rules."""

    drag: GestureDragOptions | None = None
    pinch: GesturePinchOptions | None = None
    tap_drag: GestureTapDragOptions | None = None
    double_tap: GestureTapZoomOptions | None = None
    two_finger_tap: GestureTapZoomOptions | None = None
    box_zoom: GestureBoxZoomOptions | None = None
    deltas: GestureDeltaOptions | None = None

@dataclass(frozen=True, slots=True, kw_only=True)
class GestureMetrics:
    """Platform and accessibility metrics: slops, timeouts, and multi-touch
    recognition thresholds. Distances are in logical pixels and times in
    milliseconds.
    """

    touch_slop: float | None = None
    """How far a touch or pen gesture may move before a drag, tap-drag, or two-finger
    transform starts. Not negative.
    """
    pointer_slop: float | None = None
    """How far a mouse press may move before a drag starts. Not negative."""
    double_tap_slop: float | None = None
    """The farthest apart the taps of a double tap are, or the farthest the fingers
    of a two-finger tap travel.
    """
    double_tap_interval_ms: float | None = None
    """The longest time between the two taps of a double tap, or the fingers of a
    two-finger tap.
    """
    long_press_ms: float | None = None
    """How long a press stays still to become a long press. Positive."""
    pinch_zoom_threshold: float | None = None
    """Zoom levels a pinch spreads or closes before zooming starts. Not negative."""
    pinch_rotate_threshold: float | None = None
    """Arc pixels a twist travels before rotating starts. Not negative."""
    pinch_pitch_slop: float | None = None
    """Pixels both fingers move before a two-finger pitch is told from a pinch. Not
    negative.
    """

class PointerKind(enum.IntEnum):
    """What kind of device a pointer is."""

    MOUSE = 0
    TOUCH = 1
    """Touches use the touch slop, and may track several pointers at once."""
    PEN = 2

class GestureDragAction(enum.IntEnum):
    """What a single-pointer drag does once the pointer crosses its slop."""

    PAN = 0
    """Pans the map, unless held modes override it."""
    NONE = 1
    """Never starts a single-pointer drag; taps, long presses, and any gestures that
    the pointer's flags opt into (pinch, double-tap drag) still run.
    """
    ROTATE = 2
    """Sideways turns the map and up and down tilts it."""
    BOX_ZOOM = 3
    """Draws a box that the map zooms to when the pointer lifts."""
    DEFER = 4
    """Holds the drag when the pointer crosses its slop and reports
    :class:`~mln.gesture.GestureDragPending` until the host sends a
    :class:`~mln.gesture.GestureDragDecision`, which may also arrive before the
    pointer crosses its slop. A pointer's flag that allows a double-tap drag still
    takes precedence over the drag action. Give each deferred press a fresh
    pointer ID while an earlier press's decision may still arrive.
    """

class GesturePointerFlags(enum.IntFlag):
    """What a pointer can do, from the moment it goes down."""

    ALLOW_PINCH = 1
    """May join a two-pointer pinch, twist, or tilt, whatever its drag action."""
    ALLOW_TAP_DRAG = 2
    """May start a double-tap drag (quick zoom) when pressed right after a tap, which
    takes precedence over its drag action, even one that starts no drag.
    """
    ZOOM_OUT = 4
    """A double tap by this pointer zooms out instead of in."""

class GestureModes(enum.IntFlag):
    """What held keys select for panning drags and double taps. A drag reads the
    modes when it crosses its slop, or when a
    :class:`drag decision <mln.gesture.GestureDragDecision>` resolves a pending
    drag to a pan, and keeps them until it ends, and a double tap when it lifts;
    rotating wins over a box zoom.
    """

    ROTATE = 1
    """Sideways turns the map and up and down tilts it."""
    BOX_ZOOM = 2
    """Draws a box that the map zooms to when the pointer lifts."""
    ZOOM_OUT = 4
    """A double tap zooms out instead of in."""

@dataclass(frozen=True, slots=True)
class GesturePointerDown:
    """A pointer went down. The host sends no pointer whose buttons mean nothing,
    such as a mouse's middle button.
    """

    id: int
    kind: PointerKind
    position: ScreenPoint
    drag_action: GestureDragAction
    flags: GesturePointerFlags

@dataclass(frozen=True, slots=True)
class GesturePointer:
    """A pointer moved, went up, or was taken away."""

    id: int
    position: ScreenPoint
    """Unused for :class:`~mln.gesture.PointerCancelGestureInput`."""

@dataclass(frozen=True, slots=True)
class GestureDelta:
    """Camera movement from anything but a pointer, such as a wheel, a trackpad
    scroll, a dial, a crown, keys, buttons, or a pinch or a pan that the platform
    recognized, which the host converts into camera units. Zooms and turns hold
    the :attr:`anchor <mln.gesture.GestureDelta.anchor>` in place, or without one
    the padded camera center. A platform pinch that scales by ``s`` and turns its
    fingers ``r`` degrees clockwise is a zoom of log2(``s``) and a bearing of
    -``r`` around its center.

    A continuous delta, such as a trackpad scroll or a platform pinch, applies at
    once. A discrete one, such as a wheel detent or a key press, eases, and a
    quick run of them merges into one ease that speeds up. Deltas are one gesture
    until they idle, or until a :class:`delta end <mln.gesture.GestureDeltaEnd>`
    or a :class:`delta cancel <mln.gesture.DeltaCancelGestureInput>` ends them.
    During a pointer gesture they join it, and a pointer that goes down takes over
    from them. The recommended amounts are a third of a level per wheel detent,
    1/300 of a level per pixel of trackpad scrolling, and, for keys, 100 logical
    pixels of pan, a level of zoom, 15 degrees of bearing, and 10 of pitch.
    """

    anchor: ScreenPoint | None
    """The screen point that zooms and turns hold in place, or none for the padded
    camera center.
    """
    discrete: bool
    pan: ScreenPoint
    """How far the map's content moves on the screen, in logical pixels."""
    zoom: float
    """Zoom levels to add."""
    bearing: float
    """Degrees to turn clockwise."""
    pitch: float
    """Degrees to tilt."""

@dataclass(frozen=True, slots=True)
class GestureFling:
    """The speeds of a release that the platform measured, per second in a
    :class:`delta <mln.gesture.GestureDelta>`'s units. Zooms and turns hold the
    :attr:`anchor <mln.gesture.GestureFling.anchor>` in place, or without one the
    padded camera center.
    """

    anchor: ScreenPoint | None
    """The screen point that zooms and turns hold in place, or none for the padded
    camera center.
    """
    pan: ScreenPoint
    """Logical pixels per second that the map's content moves on the screen."""
    zoom: float
    """Zoom levels per second."""
    bearing: float
    """Degrees per second of bearing, clockwise."""
    pitch: float
    """Degrees per second of pitch."""

@dataclass(frozen=True, slots=True)
class GestureDeltaEnd:
    """The platform ended the deltas under way, as when the fingers of a pinch or a
    pan it recognized lift. They glide on at the
    :attr:`fling <mln.gesture.GestureDeltaEnd.fling>`, or without one at the speed
    their continuous deltas had over their last 100 ms, by the options' momentum.
    With no deltas under way, a fling starts and releases a gesture of its own,
    such as an Android Auto fling. Discrete deltas still easing finish their ease.
    During a pointer gesture it does nothing.
    """

    fling: GestureFling | None
    """The platform's speeds, if it measured them."""

@dataclass(frozen=True, slots=True)
class GestureDragDecision:
    """The host's decision for a pointer pressed with
    :attr:`~mln.gesture.GestureDragAction.DEFER`.

    The drag action isn't :attr:`~mln.gesture.GestureDragAction.DEFER`. Decisions
    match by pointer ID, so don't reuse an ID across deferred presses while an
    earlier decision may still arrive. When it resolves a pending drag to pan or
    rotate, the map catches up from where the pointer went down and keeps the
    pointer's recent velocity for momentum.
    """

    id: int
    drag_action: GestureDragAction

@dataclass(frozen=True, slots=True)
class GestureConfirmTap:
    """Confirms the pending tap of pointer ``id`` as a
    :class:`~mln.gesture.SingleTapGestureEvent` now, so that later presses don't
    pair with it into a double tap or a double-tap drag. Confirmations match by
    pointer ID, so don't reuse an ID across taps while an earlier tap's
    confirmation may still arrive.
    """

    id: int

@dataclass(frozen=True, slots=True)
class PointerMoveGestureInput:
    """A pointer that is down moved."""

    value: GesturePointer

@dataclass(frozen=True, slots=True)
class PointerUpGestureInput:
    """A pointer went up."""

    value: GesturePointer

@dataclass(frozen=True, slots=True)
class PointerCancelGestureInput:
    """The platform or the host took the pointer away, as on a system gesture, lost
    capture, or Escape during a box zoom: no tap and no glide.
    """

    value: GesturePointer

@dataclass(frozen=True, slots=True)
class ModesGestureInput:
    """The modes that held keys select, for every pointer."""

    value: GestureModes

@dataclass(frozen=True, slots=True)
class DeltaCancelGestureInput:
    """The platform took the deltas under way away: nothing continues, and the
    camera's animations stop. During a pointer gesture it does nothing.
    """

type GestureInput = (
    GesturePointerDown
    | PointerMoveGestureInput
    | PointerUpGestureInput
    | PointerCancelGestureInput
    | ModesGestureInput
    | GestureDelta
    | GestureDeltaEnd
    | DeltaCancelGestureInput
    | GestureDragDecision
    | GestureConfirmTap
)
"""One input, in logical pixels from the map's top-left corner.

When the view loses focus, the host cancels the pointers it sent and sends empty
modes.

- :class:`GesturePointerDown`: A pointer went down.
- :class:`PointerMoveGestureInput`: A pointer that is down moved.
- :class:`PointerUpGestureInput`: A pointer went up.
- :class:`PointerCancelGestureInput`: The platform or the host took the pointer
  away, as on a system gesture, lost capture, or Escape during a box zoom: no tap
  and no glide.
- :class:`ModesGestureInput`: The modes that held keys select, for every pointer.
- :class:`GestureDelta`: A delta that moves the camera without a pointer.
- :class:`GestureDeltaEnd`: The platform ended the deltas under way.
- :class:`DeltaCancelGestureInput`: The platform took the deltas under way away:
  nothing continues, and the camera's animations stop. During a pointer gesture it
  does nothing.
- :class:`GestureDragDecision`: Resolves a pointer's
  :attr:`~mln.gesture.GestureDragAction.DEFER` with a concrete drag action, before
  its slop is crossed or in response to a
  :class:`~mln.gesture.GestureDragPending`. Ignored when the pointer is no longer
  waiting on a decision.
- :class:`GestureConfirmTap`: Confirms a pending tap at once, reporting
  :class:`~mln.gesture.SingleTapGestureEvent` now instead of waiting for the
  double-tap interval, and keeping a later press from pairing with it. Ignored
  when that tap is no longer pending.
"""

@dataclass(frozen=True, slots=True)
class GestureTap:
    """A tap, at a position, by a pointer."""

    id: int
    """Unused for :class:`~mln.gesture.TwoFingerTapGestureEvent`."""
    position: ScreenPoint

class GestureAxis(enum.IntEnum):
    """The part of the camera that a notch is on."""

    ZOOM = 0
    BEARING = 1
    PITCH = 2

@dataclass(frozen=True, slots=True)
class GestureNotchEvent:
    """A notch that a part reached."""

    axis: GestureAxis
    kind: int
    """The notch's kind, from the options."""
    value: float
    """In the part's unit; a bearing from 0 up to 360 degrees."""

@dataclass(frozen=True, slots=True)
class GestureDragPending:
    """A deferred drag that crossed its slop, waiting for a
    :class:`drag decision <mln.gesture.GestureDragDecision>`.
    """

    id: int
    origin: ScreenPoint
    """Where the pointer went down."""
    position: ScreenPoint
    """Where the pointer was when it crossed its slop."""

@dataclass(frozen=True, slots=True)
class TapGestureEvent:
    """A pointer pressed and lifted without moving the map, before a long press.
    Reported immediately on lift, including for each tap of a double tap.
    """

    value: GestureTap

@dataclass(frozen=True, slots=True)
class DoubleTapGestureEvent:
    """The second tap of a double tap."""

    value: GestureTap

@dataclass(frozen=True, slots=True)
class TwoFingerTapGestureEvent:
    """Two fingers tapped together."""

    value: GestureTap

@dataclass(frozen=True, slots=True)
class LongPressGestureEvent:
    """A pointer stayed pressed and still for the long-press timeout. Its lift makes
    no tap. The recognizer reports it from a
    :meth:`tick <mln.gesture.GestureRecognizer.tick>` while the pointer is down,
    or on its lift without a tick in time.
    """

    value: GestureTap

@dataclass(frozen=True, slots=True)
class SingleTapGestureEvent:
    """A tap confirmed not to be the first tap of a double tap or double-tap drag,
    once the double-tap interval elapses, or immediately on lift when that
    interval is zero, when the host sends :class:`~mln.gesture.GestureConfirmTap`,
    or when a later press can't pair with it.
    """

    value: GestureTap

type GestureEvent = (
    TapGestureEvent
    | DoubleTapGestureEvent
    | TwoFingerTapGestureEvent
    | GestureNotchEvent
    | LongPressGestureEvent
    | SingleTapGestureEvent
    | GestureDragPending
)
"""What a gesture means beyond moving the camera. Double taps and two-finger taps
also zoom, as the options say.

- :class:`TapGestureEvent`: A pointer pressed and lifted without moving the map,
  before a long press. Reported immediately on lift, including for each tap of a
  double tap.
- :class:`DoubleTapGestureEvent`: The second tap of a double tap.
- :class:`TwoFingerTapGestureEvent`: Two fingers tapped together.
- :class:`GestureNotchEvent`: A gesture, its glide, or its snap moved a part to or
  across a notch. A gesture that starts at a notch reports it only once it leaves
  and comes back, a part reports at most one notch every 50 ms, and box zooms
  report none.
- :class:`LongPressGestureEvent`: A pointer stayed pressed and still for the
  long-press timeout. Its lift makes no tap. The recognizer reports it from a
  :meth:`tick <mln.gesture.GestureRecognizer.tick>` while the pointer is down, or
  on its lift without a tick in time.
- :class:`SingleTapGestureEvent`: A tap confirmed not to be the first tap of a
  double tap or double-tap drag, once the double-tap interval elapses, or
  immediately on lift when that interval is zero, when the host sends
  :class:`~mln.gesture.GestureConfirmTap`, or when a later press can't pair with
  it.
- :class:`GestureDragPending`: A pointer pressed with
  :attr:`~mln.gesture.GestureDragAction.DEFER` crossed its slop and waits for a
  :class:`drag decision <mln.gesture.GestureDragDecision>`, even when panning is
  off.
"""

class GestureNextTick(enum.IntEnum):
    """When a gesture recognizer next needs a
    :meth:`tick <mln.gesture.GestureRecognizer.tick>`.
    """

    NONE = 0
    """Not until the next input."""
    FRAME = 1
    """Every display frame, while a delta eases or a gesture, its glide, or its snap
    may reach a notch.
    """
    AT = 2
    """At the :attr:`time <mln.gesture.GestureResult.next_tick_ms>`, on the inputs'
    clock: when a press becomes a long press, a pending tap confirms as a single
    tap, or idle deltas end.
    """

@dataclass(frozen=True, slots=True)
class GestureResult:
    """What an input or a tick did."""

    handled: bool
    """Whether the recognizer used the input, so the host stops the platform's
    default for it. Ticks report false.
    """
    next_tick: GestureNextTick
    next_tick_ms: float
    """For :attr:`~mln.gesture.GestureNextTick.AT`."""
    box_zoom: ScreenBox | None
    """The box that a box-zoom drag is drawing, which the host shows, in logical
    pixels corner to corner, or none.
    """
    events: Sequence[GestureEvent]
    """The events that this input or tick reported, in order. An input or tick that
    reports more holds the rest for the next one.
    """
    pointer_gesture_active: bool
    """Whether a pointer gesture has crossed its thresholds and is actively driving
    the camera or a box zoom. False while pointers remain within their slop, wait
    on a :class:`drag decision <mln.gesture.GestureDragDecision>`, or have no
    enabled gesture, so hosts can wait until the map claims the gesture before
    consuming pointer moves or taking focus.
    """

@final
class GestureRecognizer:
    """A recognizer of gestures that moves a map's camera.

    Its moves go to the map as camera commands, which apply asynchronously, and
    the map's snapshot and camera events report them as gestures. After the map is
    released, its moves do nothing. Calls run on the caller's thread. Releasing
    the recognizer leaves a glide that it started going.
    """

    def set_options(
        self,
        *,
        axes: GestureAxes | None = None,
        gestures: GestureBehaviorOptions | None = None,
        metrics: GestureMetrics | None = None,
    ) -> None:
        """Changes the settings that the options give, from the next input on.

        :raises ~mln.errors.InvalidArgumentError: when an option is out of range,
            which leaves every setting as it was.
        """

    def handle_input(
        self,
        gesture_input: GestureInput,
        time_ms: float,
    ) -> GestureResult:
        """Handles one input at ``time_ms``, in milliseconds on any clock that only
        goes forward, the same for every input and frame.

        :raises ~mln.errors.InvalidArgumentError: when the input or the time isn't
            finite, or a drag decision defers.
        """

    def tick(self, time_ms: float) -> GestureResult:
        """Times long presses and single-tap confirmations, steps the eases of
        discrete deltas, ends deltas once they idle, and samples the camera for
        notches, at ``time_ms`` on the inputs' clock. Call it when the last
        result's :attr:`next tick <mln.gesture.GestureResult.next_tick>` says: on
        the next display frame, or at its time with a frame or a timer. A tick at
        any other time does no harm.

        :raises ~mln.errors.InvalidArgumentError: when the time isn't finite.
        """

GESTURE_RESULT_EVENT_CAPACITY: Final = 4
"""The most events that one input or tick reports."""

# ---- mln.gpu_device ----

"""The GPU devices that render sessions render on."""

from collections.abc import Sequence
from dataclasses import dataclass
from typing import final

from mln.render_target import (
    DepthStencilFormats,
    EglContextDescriptor,
    GpuExportKinds,
    GpuSyncKinds,
    OpenGlClientApi,
    RenderBackend,
    RenderTargetKinds,
    WebGlContextDescriptor,
    WglContextDescriptor,
)

__all__ = [
    "D3d12DeviceContext",
    "D3d12DeviceDescriptor",
    "GpuDevice",
    "GpuDeviceCapabilities",
    "GpuDeviceDescriptor",
    "MetalDeviceDescriptor",
    "VulkanContextDescriptor",
    "VulkanDeviceContext",
    "VulkanDeviceDescriptor",
    "WebGpuContextDescriptor",
]

@final
class GpuDevice:
    """A GPU, and the backend that render sessions render on it with.

    Render sessions on the device keep using it until they detach, or their
    release finishes. The library destroys a device of its own once every handle
    of it is released and no session uses it, so destroy the objects that you
    created with its context, such as Vulkan images, before then. A device that
    wraps yours lets go of its queue lock then.
    """

    @staticmethod
    def create(
        *,
        backend: RenderBackend | None = None,
        adapter_index: int | None = None,
        adapter_uuid: bytes = b"",
        adapter_luid: bytes = b"",
        open_gl_client_api: OpenGlClientApi | None = None,
        open_gl_single_context: bool | None = None,
    ) -> GpuDevice:
        """Creates a GPU device that the library owns, for render sessions to share.

        The sessions on a device share its GPU and queue: one ``VkDevice`` and
        queue, one ``MTLDevice`` and command queue, or one OpenGL share group. A
        map's attach creates a device of its own when it gets none. Create one to
        share it among the sessions of many maps, or to pick the backend or the
        GPU. A Vulkan device enables the presentation, timeline semaphore,
        external memory, and external semaphore extensions that its GPU offers.

        :param backend: The backend that the device renders with. By default, the
            platform's own: Metal on Apple platforms, Vulkan elsewhere, then D3D12
            on Windows, or OpenGL where the system has neither, and in a browser
            the build's one backend: WebGPU or OpenGL (WebGL2).
        :param adapter_index: The GPU to use, as an index into the backend's list
            of GPUs. OpenGL's list holds one GPU: the one that its display renders
            on.
        :param adapter_uuid: The 16-byte UUID of the GPU to use, or empty for
            none: Vulkan's ``VkPhysicalDeviceIDProperties.deviceUUID``. Only a
            Vulkan device takes one.
        :param adapter_luid: The 8-byte LUID of the GPU to use, or empty for none:
            on Windows, its DXGI adapter LUID, which Vulkan reports as
            ``VkPhysicalDeviceIDProperties.deviceLUID`` and D3D12 as
            ``ID3D12Device::GetAdapterLuid``. Only a Vulkan or D3D12 device takes
            one.
        :param open_gl_client_api: The OpenGL API that an OpenGL device renders
            with. An EGL device defaults to
            :attr:`~mln.render_target.OpenGlClientApi.GLES`, and takes
            :attr:`~mln.render_target.OpenGlClientApi.GL` too on Linux and
            FreeBSD. A WGL device takes only
            :attr:`~mln.render_target.OpenGlClientApi.GL`, its default, and a
            WebGL device only :attr:`~mln.render_target.OpenGlClientApi.GLES`, its
            default.
        :param open_gl_single_context: Whether the sessions of an EGL device take
            turns in one OpenGL context instead of having one each.
        :raises ~mln.errors.InvalidArgumentError: when the options name the GPU
            more than once, or an adapter UUID or LUID of the wrong length, or
            :attr:`~mln.render_target.OpenGlClientApi.UNSPECIFIED`.
        :raises ~mln.errors.UnsupportedError: when this build or platform lacks
            the backend, when the device can't render with the OpenGL client API,
            when the options name a GPU that the backend can't select (an OpenGL
            device takes no adapter index, UUID, or LUID, only a Vulkan device
            takes an adapter UUID, and only a Vulkan or D3D12 device an adapter
            LUID), when a device that doesn't render with OpenGL gets OpenGL
            options, when a device that doesn't render with Vulkan gets a queue
            lock, or in a browser for every backend: WebGPU makes devices
            asynchronously, and a WebGL2 context needs a canvas. Attach without a
            device, which the session makes itself, or wrap your WebGL2 context.
        :raises ~mln.errors.NotFoundError: when no GPU matches the adapter index,
            UUID, or LUID.
        :raises ~mln.errors.FailedError: when the platform can't create the
            device.
        """

    @staticmethod
    def wrap(descriptor: GpuDeviceDescriptor) -> GpuDevice:
        """Wraps your GPU device or graphics context, so that sessions render on it.

        For Vulkan, sessions render into your images, present to your surfaces,
        and submit to your queue, under your queue lock when you give one;
        sessions of several devices that wrap one queue never submit to it at
        once. For Metal and D3D12, sessions render into your textures and submit
        to your queue. For WGL and EGL, each session makes a context of its own
        that shares objects with yours, so that it can render into your textures
        and present to your surfaces. WebGL has no share groups: its sessions
        render in your context into a borrowed ring of your ``WebGLTexture``s, or
        present to a web canvas target whose canvas is the context's own, and take
        turns in the context; the library resets the context's state that it
        tracks at the start of each frame, and leaves it undefined after.

        A Metal or D3D12 device retains or references the objects that the
        descriptor names until every session on it ends and the device is
        released. For Vulkan, WGL, EGL, and WebGL, keep the objects that the
        descriptor names alive until every session on the device detaches or is
        released, or is abandoned, and the device is released.

        :raises ~mln.errors.InvalidArgumentError: when an extension's name holds a
            NUL, a D3D12 device or command queue isn't of its interface, or a
            WebGL context names no ``WebGL2RenderingContext``.
        :raises ~mln.errors.UnsupportedError: when this build or platform lacks
            the descriptor's backend or OpenGL context provider
            (:func:`~mln.render_target.supported_render_backends`,
            :func:`~mln.render_target.open_gl_supported_context_providers`), when
            a D3D12 device runs no shader model 6.0, when its command queue isn't
            a direct queue of the device, when the library can't load DXC
            (``dxcompiler.dll``) to compile D3D12 shaders, or for
            :class:`~mln.gpu_device.WebGpuContextDescriptor` in every build: the
            library's WebGPU can't wrap a ``GPUDevice`` yet
            (<https://github.com/maplibre/mln-rs/issues/263>). Attach a web canvas
            target without a device, and the session asks the browser for one; or
            when the options give a device other than a Vulkan device a queue
            lock.
        :raises ~mln.errors.FailedError: when the library can't load a Vulkan
            device's functions, or the platform rejects an OpenGL context.
        """

    def get_capabilities(self) -> GpuDeviceCapabilities:
        """Reads what the device can do.

        Check :attr:`~mln.gpu_device.GpuDeviceCapabilities.export_kinds` before
        you attach an exported ring, to choose between the ring and a way of your
        own to show the map.
        """

    def get_vulkan_context(self) -> VulkanDeviceContext:
        """Gets the Vulkan instance, device, and graphics queue of a Vulkan device.

        Use them to make the images of a borrowed ring, or a surface, that
        sessions on the device render to. The sessions on the device share its
        graphics queue. To submit to the queue yourself, create the device with a
        :meth:`queue lock <mln.gpu_device.GpuDevice.create>`. The objects stay
        valid until the device is released.

        Only on Android, FreeBSD, Linux, macOS, OpenHarmony and Windows.
        Elsewhere, it raises :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the device doesn't render with
            Vulkan.
        """

    def get_d3d12_context(self) -> D3d12DeviceContext:
        """Gets the D3D12 device and direct command queue of a D3D12 device.

        Use them to make the textures of a borrowed ring that sessions on the
        device render into, and to submit your reads of them, which the queue
        orders after the frames submitted before them. The objects stay valid
        until the device is released: add a reference of your own to keep one
        longer.

        Only on Windows. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the device doesn't render with
            D3D12.
        """

@dataclass(frozen=True, slots=True)
class VulkanContextDescriptor:
    """Your Vulkan instance, device, and graphics queue, as a
    :class:`Vulkan device descriptor <mln.gpu_device.VulkanDeviceDescriptor>`
    takes them and :meth:`~mln.gpu_device.GpuDevice.get_vulkan_context` reports
    them.
    """

    instance: int
    """A ``VkInstance``."""
    physical_device: int
    """A ``VkPhysicalDevice``."""
    device: int
    """A ``VkDevice``."""
    graphics_queue: int
    """A ``VkQueue`` from
    :attr:`~mln.gpu_device.VulkanContextDescriptor.graphics_queue_family_index`
    that supports graphics. If you submit to it too, give the device your
    ``QueueLock``.
    """
    graphics_queue_family_index: int
    get_instance_proc_addr: int | None
    """Your ``vkGetInstanceProcAddr``, or none to use the Vulkan loader's."""
    get_device_proc_addr: int | None
    """Your ``vkGetDeviceProcAddr``, or none to look it up from the instance."""

@dataclass(frozen=True, slots=True)
class VulkanDeviceDescriptor:
    """Your Vulkan device and queue, for :meth:`~mln.gpu_device.GpuDevice.wrap`.

    The device must have the extensions that its sessions use enabled:
    ``VK_KHR_swapchain`` for windows and Vulkan surfaces,
    ``VK_KHR_external_semaphore_fd`` for
    :attr:`~mln.render_target.GpuSyncKind.SYNC_FD`, ``VK_KHR_external_memory_fd``
    for :attr:`~mln.render_target.GpuExportKind.OPAQUE_FD`, and that with
    ``VK_EXT_external_memory_dma_buf`` and ``VK_EXT_image_drm_format_modifier``
    for :attr:`~mln.render_target.GpuExportKind.DMA_BUF`. List the ones you
    enabled in :attr:`~mln.gpu_device.VulkanDeviceDescriptor.enabled_extensions`.
    When the GPU supports timeline semaphores, also enable the
    ``timelineSemaphore`` feature, of Vulkan 1.2 or ``VK_KHR_timeline_semaphore``:
    the device offers
    :attr:`~mln.render_target.GpuSyncKind.VULKAN_TIMELINE_SEMAPHORE` wherever the
    GPU supports it.
    """

    context: VulkanContextDescriptor
    enabled_extensions: Sequence[str]
    """The names of the device extensions that you enabled on the context's device,
    such as ``VK_KHR_external_semaphore_fd``. Vulkan offers no way to ask a device
    which extensions it has, so the device offers the export kinds and
    :attr:`~mln.render_target.GpuSyncKind.SYNC_FD` only when the extensions that
    they need are listed here, and none of them when the list is empty.
    """

@dataclass(frozen=True, slots=True)
class MetalDeviceDescriptor:
    """Your Metal device and command queue, for
    :meth:`~mln.gpu_device.GpuDevice.wrap`.
    """

    device: int
    """Your ``MTLDevice``."""
    command_queue: int | None
    """Your ``MTLCommandQueue`` on ``device``, or none for a queue of the library's.
    With your queue, borrowed and exported rings can use
    :attr:`~mln.render_target.GpuSyncKind.QUEUE_ORDER`.
    """

@dataclass(frozen=True, slots=True)
class D3d12DeviceDescriptor:
    """Your D3D12 device and direct command queue, for
    :meth:`~mln.gpu_device.GpuDevice.wrap`.
    """

    device: int
    """Your ``ID3D12Device``."""
    command_queue: int
    """Your ``ID3D12CommandQueue`` of ``D3D12_COMMAND_LIST_TYPE_DIRECT`` on
    ``device``, which sessions on the device submit to. Submit your reads of a
    borrowed or exported ring's textures to it for
    :attr:`~mln.render_target.GpuSyncKind.QUEUE_ORDER`.
    """

@dataclass(frozen=True, slots=True)
class WebGpuContextDescriptor:
    """Your WebGPU device, for :meth:`~mln.gpu_device.GpuDevice.wrap`."""

    device: int
    """Your ``GPUDevice``. Sessions submit to its ``queue``."""

type GpuDeviceDescriptor = (
    VulkanDeviceDescriptor
    | MetalDeviceDescriptor
    | D3d12DeviceDescriptor
    | WglContextDescriptor
    | EglContextDescriptor
    | WebGlContextDescriptor
    | WebGpuContextDescriptor
)
"""Your GPU device or graphics context, for :meth:`~mln.gpu_device.GpuDevice.wrap`:
one kind of device, and its descriptor.

- :class:`VulkanDeviceDescriptor`: Your Vulkan device and graphics queue. Only on
  Android, FreeBSD, Linux, macOS, OpenHarmony and Windows.
- :class:`MetalDeviceDescriptor`: Your Metal device and optional command queue.
  Only on iOS, macOS, tvOS and visionOS.
- :class:`D3d12DeviceDescriptor`: Your D3D12 device and direct command queue. Only
  on Windows.
- :class:`WglContextDescriptor`: Your WGL context, which each session's context
  shares objects with. Only on Windows.
- :class:`EglContextDescriptor`: Your EGL context, which each session's context
  shares objects with. Only on Android, FreeBSD, Linux, macOS and OpenHarmony.
- :class:`WebGlContextDescriptor`: Your WebGL2 context. Only on the web.
- :class:`WebGpuContextDescriptor`: Your WebGPU device. Only on the web.
"""

@dataclass(frozen=True, slots=True)
class VulkanDeviceContext:
    """The Vulkan objects of a device, as
    :meth:`~mln.gpu_device.GpuDevice.get_vulkan_context` reports them.
    """

    context: VulkanContextDescriptor

@dataclass(frozen=True, slots=True)
class D3d12DeviceContext:
    """The D3D12 objects of a device, as
    :meth:`~mln.gpu_device.GpuDevice.get_d3d12_context` reports them.
    """

    device: int
    """The ``ID3D12Device``."""
    command_queue: int
    """The ``ID3D12CommandQueue`` of ``D3D12_COMMAND_LIST_TYPE_DIRECT``, which
    sessions on the device submit to.
    """

@dataclass(frozen=True, slots=True)
class GpuDeviceCapabilities:
    """What a GPU device can do."""

    backend: RenderBackend
    target_kinds: RenderTargetKinds
    """The kinds of render target that sessions on the device render to."""
    export_kinds: GpuExportKinds
    """The ways that the device can share the textures of an exported ring. A kind is
    here only once the device has exported a texture of it, so a driver that
    offers an extension but can't allocate the memory reports no kind of it.
    """
    sync_kinds: GpuSyncKinds
    """The kinds of GPU sync that the device can signal and wait on."""
    depth_stencil_formats: DepthStencilFormats
    """The formats of the depth textures that a borrowed ring takes."""
    depth_export_kinds: GpuExportKinds
    """The kinds of :attr:`~mln.gpu_device.GpuDeviceCapabilities.export_kinds` whose
    rings also share each frame's depth texture, when the session keeps it. An
    IOSurface or a dmabuf holds no depth format, so only
    :attr:`~mln.render_target.GpuExportKind.OPAQUE_FD` can be here.
    """

# ---- mln.log ----

"""Log messages from the library."""

import enum
from dataclasses import dataclass

from mln import Stream

__all__ = [
    "LogEvent",
    "LogMessage",
    "LogSeverities",
    "LogSeverity",
    "clear_callback",
    "messages",
    "set_async_severity_mask",
]

class LogSeverity(enum.IntEnum):
    """The severity of a log message."""

    INFO = 1
    WARNING = 2
    ERROR = 3

class LogSeverities(enum.IntFlag):
    """A set of log severities."""

    INFO = 2
    WARNING = 4
    ERROR = 8
    DEFAULT = 6
    """The severities logged on a background thread until
    :func:`~mln.log.set_async_severity_mask` changes them.
    """
    ALL = 14

class LogEvent(enum.IntEnum):
    """The part of the library that logged a message."""

    GENERAL = 0
    SETUP = 1
    PARSE_STYLE = 3
    PARSE_TILE = 4
    RENDER = 5
    STYLE = 6
    DATABASE = 7
    HTTP_REQUEST = 8
    SPRITE = 9
    IMAGE = 10
    GRAPHICS_BACKEND = 11
    CRASH = 14
    GLYPH = 15
    TIMING = 16

@dataclass(frozen=True, slots=True)
class LogMessage:
    """A log message, as a :func:`LogCallback <mln.log.messages>`'s stream yields it."""

    severity: LogSeverity
    """How severe the message is."""
    event: LogEvent
    """The event that the message reports."""
    code: int | None
    """The event's code, or none when the event has none."""
    message: str
    """The message's text."""

def messages(*, platform_severities: LogSeverities) -> Stream[LogMessage]:
    """Sends the log messages of every runtime in the process to a handler.

    The handler replaces the one set before.

    Returns a :class:`~mln.Stream` of :class:`~mln.log.LogMessage` items, which
    ends when the library stops sending them, as when another call takes its
    place.

    Closing the stream, or dropping it, ends it too, and calls
    :func:`~mln.log.clear_callback` unless it ended already.

    At most 1024 items wait: a full stream drops the oldest, and counts it in
    :attr:`~mln.Stream.dropped`.

    :param platform_severities: The severities whose messages also go to the
        platform's log, as every message does while no handler is set. They reach
        the platform's log even when the handler never receives them. An empty set
        sends the handler's messages nowhere else.
    """

def clear_callback() -> None:
    """Sends log messages to the platform's log again, instead of to a handler."""

def set_async_severity_mask(mask: LogSeverities) -> None:
    """Selects the severities that the library logs on a background thread.

    The library logs other severities on the thread that logged them. ``mask``
    applies to every runtime in the process.
    """

# ---- mln.maps ----

"""Maps, the types that describe their camera and view, and offline regions."""

import enum
from collections.abc import Awaitable, Sequence
from dataclasses import dataclass
from types import TracebackType
from typing import Self, final

from mln import Json, Signal, Started
from mln.camera import CameraQueryResult, CameraTransitionEnd, CameraUpdateMode
from mln.gesture import (
    GestureAxes,
    GestureBehaviorOptions,
    GestureMetrics,
    GestureRecognizer,
)
from mln.gpu_device import GpuDevice
from mln.render_session import RenderSession
from mln.render_target import GpuSyncKinds, RenderDriverKind, RenderTarget
from mln.runtime import OfflineRegionId, RuntimeEvents
from mln.style import (
    CanonicalTileId,
    ImageContent,
    ImageStretch,
    PremultipliedRgba8Image,
    StyleImageInfo,
    StyleImageTextFit,
    StyleLayerInfo,
    StyleSourceInfo,
    StyleTransitionOptions,
)

__all__ = [
    "Camera",
    "CameraBounds",
    "CameraOptions",
    "ClipDepthRange",
    "ConstrainMode",
    "EdgeInsets",
    "FeatureId",
    "FeatureStateSelector",
    "FrameProjection",
    "FreeCamera",
    "LatLng",
    "LatLngBounds",
    "LogicalExtent",
    "LogicalSize",
    "Map",
    "MapMode",
    "MapSnapshot",
    "MapTileSettings",
    "MapUpdate",
    "MapView",
    "MapViewport",
    "Mat4",
    "NorthOrientation",
    "NumberFeatureId",
    "OfflineGeometryRegionDefinition",
    "OfflineRegionDefinition",
    "OfflineRegionExpiry",
    "OfflineRegionInfo",
    "OfflineTilePyramidRegionDefinition",
    "ProjectionDefinition",
    "ProjectionMode",
    "ProjectionType",
    "Quaternion",
    "ScreenBox",
    "ScreenPoint",
    "SignedIntegerFeatureId",
    "StringFeatureId",
    "TerrainSkirtLength",
    "TileLodMode",
    "UnitBezier",
    "UnsignedIntegerFeatureId",
    "Vec3",
    "Vec4",
]

@dataclass(frozen=True, slots=True)
class OfflineTilePyramidRegionDefinition:
    """An offline region that covers a rectangle of the map."""

    style_url: str
    """The style whose resources the region holds. Maps use the region when they load
    the same style URL.
    """
    bounds: LatLngBounds
    min_zoom: float
    max_zoom: float
    """Infinity covers every zoom level that the style's sources have."""
    pixel_ratio: float
    """The pixel ratio of the images to download, such as 2 for dense screens."""
    include_ideographs: bool
    """Whether the region holds the glyphs of CJK ideographs."""

@dataclass(frozen=True, slots=True)
class OfflineGeometryRegionDefinition:
    """An offline region that covers a GeoJSON geometry.

    The fields other than
    :attr:`~mln.maps.OfflineGeometryRegionDefinition.geometry` mean the same as
    those of :class:`~mln.maps.OfflineTilePyramidRegionDefinition`.
    """

    style_url: str
    geometry: Json
    """A GeoJSON geometry with at least one coordinate."""
    min_zoom: float
    max_zoom: float
    pixel_ratio: float
    include_ideographs: bool

type OfflineRegionDefinition = (
    OfflineTilePyramidRegionDefinition | OfflineGeometryRegionDefinition
)
"""The area, zoom range, and style that an offline region covers.

- :class:`OfflineTilePyramidRegionDefinition`:
- :class:`OfflineGeometryRegionDefinition`:
"""

@dataclass(frozen=True, slots=True)
class OfflineRegionInfo:
    """An offline region in the runtime's cache database."""

    id: OfflineRegionId
    definition: OfflineRegionDefinition
    metadata: bytes
    """The bytes stored with the region, such as its name."""

@dataclass(frozen=True, slots=True)
class OfflineRegionExpiry:
    """How long the resources that an offline region holds stay usable."""

    stale_after_unix_ms: int | None
    """When the first of the region's resources goes stale, which may have passed.
    Maps show a stale resource while they check it with the server, unless it must
    be checked first, and the region's download refreshes it. Without it, no
    resource ever goes stale.
    """
    usable_offline_until_unix_ms: int | None
    """When the first of the region's resources that the server requires checking
    once stale stops being usable without the server, which may have passed.
    Refresh the region before then to keep all of it usable offline. Without it,
    every resource stays usable offline.
    """
    stale_resource_count: int
    """The resources that are stale now, tiles included."""
    unusable_resource_count: int
    """The stale resources that maps can't use now without the server."""

@dataclass(frozen=True, slots=True)
class LogicalSize:
    """A size in logical pixels, which the map's scale factor turns into pixels."""

    width: int
    height: int

@dataclass(frozen=True, slots=True)
class LatLng:
    """A geographic coordinate, in degrees."""

    latitude: float
    longitude: float

@dataclass(frozen=True, slots=True)
class LogicalExtent:
    """A size in logical pixels, and the physical pixels in each logical pixel."""

    width: int
    height: int
    scale_factor: float

@dataclass(frozen=True, slots=True)
class ScreenPoint:
    """A point on the screen, in logical pixels from the map's top-left corner."""

    x: float
    y: float

@dataclass(frozen=True, slots=True)
class ScreenBox:
    """A rectangle of the screen, from its ``min`` corner to its ``max`` corner."""

    min: ScreenPoint
    max: ScreenPoint

@dataclass(frozen=True, slots=True)
class EdgeInsets:
    """Distances in logical pixels from each edge of the map."""

    top: float
    left: float
    bottom: float
    right: float

@dataclass(frozen=True, slots=True)
class LatLngBounds:
    """A rectangle of coordinates, from its southwest to its northeast corner."""

    southwest: LatLng
    northeast: LatLng

@dataclass(frozen=True, slots=True)
class Vec3:
    """A vector in three dimensions."""

    x: float
    y: float
    z: float

@dataclass(frozen=True, slots=True)
class Vec4:
    """A vector in four dimensions, such as a point in homogeneous coordinates."""

    x: float
    y: float
    z: float
    w: float

@dataclass(frozen=True, slots=True)
class Mat4:
    """A 4×4 matrix, by its columns: it takes a vector to ``x`` times the vector's
    x, plus ``y`` times its y, ``z`` times its z, and ``w`` times its w. In memory
    it is 16 doubles in column-major order, as OpenGL, Metal, Vulkan, and WebGPU
    shaders take a matrix.
    """

    x: Vec4
    y: Vec4
    z: Vec4
    w: Vec4

@dataclass(frozen=True, slots=True)
class Quaternion:
    """A rotation, as a quaternion."""

    x: float
    y: float
    z: float
    w: float

@dataclass(frozen=True, slots=True)
class UnitBezier:
    """A timing curve from (0, 0) to (1, 1), with the control points (``x1``, ``y1``)
    and (``x2``, ``y2``).

    ``x1`` and ``x2`` are between 0 and 1.
    """

    x1: float
    y1: float
    x2: float
    y2: float

@dataclass(frozen=True, slots=True)
class Camera:
    """A map's whole camera."""

    center: LatLng
    center_altitude: float
    """The altitude of the center, in meters above sea level."""
    padding: EdgeInsets
    """Insets from the map's edges. The camera centers within the rest."""
    zoom: float
    bearing: float
    """The rotation from north, in degrees."""
    pitch: float
    """The tilt toward the horizon, in degrees. 0 looks straight down."""
    roll: float
    """The roll, in degrees."""
    field_of_view: float
    """The vertical field of view, in degrees."""

@dataclass(frozen=True, slots=True, kw_only=True)
class CameraOptions:
    """A camera, with only the parts that it sets."""

    center: LatLng | None = None
    center_altitude: float | None = None
    """The altitude of the center, in meters above sea level."""
    padding: EdgeInsets | None = None
    """Insets from the map's edges. The camera centers within the rest."""
    anchor: ScreenPoint | None = None
    """The screen point that a change to the zoom, bearing, or pitch keeps in place.
    A ``center`` overrides it.
    """
    zoom: float | None = None
    bearing: float | None = None
    """The rotation from north, in degrees."""
    pitch: float | None = None
    """The tilt toward the horizon, in degrees. 0 looks straight down."""
    roll: float | None = None
    """The roll, in degrees."""
    field_of_view: float | None = None
    """The vertical field of view, in degrees."""

class NorthOrientation(enum.IntEnum):
    """Which edge of the screen north points to."""

    UP = 0
    RIGHT = 1
    DOWN = 2
    LEFT = 3

class ConstrainMode(enum.IntEnum):
    """How the map keeps the camera within the world or within its bounds."""

    NONE = 0
    HEIGHT_ONLY = 1
    """Keeps the world filling the view from top to bottom."""
    WIDTH_AND_HEIGHT = 2
    """Keeps the world filling the view in both directions."""
    SCREEN = 3
    """Keeps the whole view inside the map's bounds."""

@dataclass(frozen=True, slots=True)
class MapViewport:
    """A map's whole viewport: how it orients and constrains its view."""

    north_orientation: NorthOrientation
    constrain_mode: ConstrainMode
    frustum_offset: EdgeInsets
    center_clamped_to_ground: bool
    """Whether the camera's center stands on the terrain, in place of the center
    altitude it's given, the style's included.
    """
    globe_free_bearing: bool
    """Whether drags and zooms on a globe turn the bearing to keep the planet's
    orientation, which lets a drag carry the camera over a pole.
    """

@dataclass(frozen=True, slots=True)
class ProjectionMode:
    """A map's whole projection mode: whether it skews the map or draws it without
    perspective.
    """

    axonometric: bool
    """Whether the map draws without perspective."""
    x_skew: float
    y_skew: float

class ProjectionType(enum.IntEnum):
    """A projection that a style's
    `projection <https://maplibre.org/maplibre-style-spec/projection/>`_ names.
    """

    MERCATOR = 0
    VERTICAL_PERSPECTIVE = 1
    """Draws the map as a globe."""
    GLOBE = 2
    """Draws the map as a globe at low zooms, and hands over to Mercator between zoom
    11 and 12.
    """

@dataclass(frozen=True, slots=True)
class ProjectionDefinition:
    """A style's projection at one zoom: ``from`` turning into ``to``."""

    from_: ProjectionType
    to: ProjectionType
    transition: float
    """How far ``from`` has turned into ``to``, from 0 to 1. Ignored when ``from``
    equals ``to``. A value outside that range holds at the nearer end.
    """

@dataclass(frozen=True, slots=True)
class MapView:
    """One view of a map: its camera, size, and projection."""

    camera: Camera
    extent: LogicalExtent
    projection_mode: ProjectionMode
    viewport: MapViewport
    projection: ProjectionDefinition
    """The style's projection at the camera's zoom."""

class ClipDepthRange(enum.IntEnum):
    """How a graphics API's clip space holds depth."""

    ZERO_TO_ONE = 1
    """Clip z runs from 0 to w, as in Metal, Vulkan, WebGPU, Direct3D, and OpenGL
    with ``glClipControl(GL_LOWER_LEFT, GL_ZERO_TO_ONE)``.
    """
    NEGATIVE_ONE_TO_ONE = 2
    """Clip z runs from -w to w, as in OpenGL by default."""

@dataclass(frozen=True, slots=True)
class FrameProjection:
    """Where a frame drew the map, and the depth that it wrote there.

    World coordinates are Web Mercator's. x runs from 0 at 180° west to 1 at
    180° east, and on past both into the copies of the world beside the first. y
    runs from 0 at the north edge of the Mercator world, about 85.05° north, to 1
    at its south edge. z is the altitude in meters above sea level, at the scale
    of the heights of the map's 3D layers, and the map draws its ground at 0.

    When the frame drew the map in a registered projection, such as ``identity``,
    x and y are that projection's instead, and the world has no copies: (0, 0) is
    the top-left corner of the projection's tile 0/0/0, and (1, 1) its
    bottom-right corner. For ``identity``, the tile spans -90° to 90° of
    longitude and of latitude.

    ``matrix`` takes a world point to the clip coordinates where the frame drew
    it, with the camera's padding, roll, field of view, and center altitude, and
    the map's viewport and projection mode. Clip y points up, as the map draws
    with OpenGL, Metal, and WebGPU. The map negates clip y with Vulkan, so negate
    it there too. At high zooms, single precision can't tell nearby world points
    apart: subtract an origin near your geometry from its coordinates in double
    precision, and fold the origin into the matrix, before you convert to float.

    Clip z follows :attr:`~mln.maps.FrameProjection.clip_depth_range`, the
    convention of the device's graphics API. With the API's default depth range of
    0 to 1, a fragment that you draw through ``matrix`` gets the depth that the
    map's 3D layers, such as fill extrusions, wrote at the same place: 0 at
    :attr:`~mln.maps.FrameProjection.near_distance` from the camera, up to
    :attr:`~mln.maps.FrameProjection.far_depth` at
    :attr:`~mln.maps.FrameProjection.far_distance`. Depth-tested against the
    frame's depth, your fragments hide behind the map's 3D layers where those
    stand in front of them.

    The frame's depth starts at 1. The map's 3D layers write the depth of each of
    their fragments. A 2D layer below every 3D layer of the style that draws
    opaque fragments, such as an opaque fill, writes one depth over all of them,
    wherever they are: the higher the layer, the lower its depth, and every one
    between :attr:`~mln.maps.FrameProjection.far_depth` and 1. Backgrounds,
    translucent fragments, and the 2D layers above a 3D layer, such as labels,
    write no depth. So what you draw through ``matrix``, even on the ground, lies
    in front of every 2D layer.

    While ``globe`` is true, the frame drew the map onto a globe, and its 2D
    layers wrote no depth. ``matrix`` then is the map's Mercator one, which
    doesn't place points on the globe.
    """

    matrix: Mat4
    clip_depth_range: ClipDepthRange
    near_distance: float
    """The distance from the camera to the plane where the depth that you get through
    ``matrix`` is 0, along the camera's view. Like
    :attr:`~mln.maps.FrameProjection.far_distance`, it is in pixels of the map at
    the camera's zoom, where the world is 512 × 2^zoom pixels wide.
    """
    far_distance: float
    """The distance to the plane where the depth is
    :attr:`~mln.maps.FrameProjection.far_depth`.
    """
    far_depth: float
    """The depth at :attr:`~mln.maps.FrameProjection.far_distance`, below 1."""
    globe: bool
    """Whether the frame drew the map as a globe, alone or blending into Mercator."""

class MapMode(enum.IntEnum):
    """How a map renders."""

    CONTINUOUS = 0
    """Renders continually as the map changes."""
    STATIC = 1
    """Renders still images of a view."""
    TILE = 2
    """Renders still images of single tiles."""

class TerrainSkirtLength(enum.IntEnum):
    """How far the terrain's skirts reach down from the edges of its tiles, which
    hide the gaps between tiles of different zooms.
    """

    AUTO = 0
    """A fifth of a tile's width at the map's zoom."""
    NONE = 1
    """No skirts."""

@dataclass(frozen=True, slots=True)
class MapUpdate:
    """What a command of a map or its render session changed, which its completion
    resolves with.
    """

    generation: int
    """The first generation of the map's snapshots that includes the change."""
    render_update_generation: int
    """The first generation of the map's render updates, as its frames report them,
    that includes the change.
    """

@final
class Map:
    """A map: a style, a camera, and the state that its render session draws."""

    async def release(self) -> None:
        """Releases a map.

        Detach the map's render session first.

        :raises ~mln.errors.StateError: while a render session that wasn't
            released is attached to the map, or when the map was released.
        """

    def dispose(self) -> None:
        """Releases a map in any state, and finishes in the background.

        Use it from destructors and finalizers, and :meth:`~mln.maps.Map.release`
        elsewhere. A map that was released or disposed already is left as it is.
        """

    def get_snapshot(self) -> MapSnapshot:
        """Copies the map's state.

        The copy doesn't wait for pending commands. To read the camera after they
        apply, use :meth:`~mln.maps.Map.get_camera`.

        :raises ~mln.errors.StateError: until the map is ready, or when it was
            released.
        """

    def resize(self, extent: LogicalExtent) -> Awaitable[MapUpdate]:
        """Sets the map's size and scale factor.

        The map keeps its loaded tiles. A map with a render session takes its size
        and scale factor from the session, so resize the session instead.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when the extent has no area, or
            a scale factor that isn't finite and positive.
        :raises ~mln.errors.StateError: when the map has a render session, or was
            released.
        :raises ~mln.errors.StateError: when a render session attached to the map
            before the resize applied.
        """

    def request_repaint(self) -> Awaitable[MapUpdate]:
        """Renders a new frame of a continuous map, even when nothing changed.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    def begin_command_group(self) -> Awaitable[MapUpdate]:
        """Holds back the map's changes from rendering until
        :meth:`~mln.maps.Map.end_command_group`, so they show in the same frame.

        Groups nest, and the changes render when the outermost group ends.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    def end_command_group(self) -> Awaitable[MapUpdate]:
        """Ends the group that :meth:`~mln.maps.Map.begin_command_group` began.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    def set_feature_state(
        self,
        selector: FeatureStateSelector,
        state: Json,
    ) -> Awaitable[MapUpdate]:
        """Merges ``state`` into the state of a feature.

        The state is a JSON object. Its keys replace the same keys in the
        feature's state, and the other keys stay.

        The map keeps the state until it is removed, its source leaves the style,
        or a style loads. Removing a source from the style removes the state of
        its features, and a style that loads removes the state of every source, so
        a later source with the same ID starts with no state. To set state for a
        new style's sources, wait until :meth:`~mln.maps.Map.set_style_url` or
        :meth:`~mln.maps.Map.set_style_json` completes. The style load removes
        state set before then.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when the selector has no source
            ID or feature ID, or the state isn't a JSON object.
        """

    async def get_feature_state(self, selector: FeatureStateSelector) -> Json:
        """Reads the state of a feature, as a JSON object.

        The object is empty when the feature has no state, including after its
        source leaves the style or a style loads, as
        :meth:`~mln.maps.Map.set_feature_state` describes.

        :raises ~mln.errors.InvalidArgumentError: when the selector has no source
            ID or feature ID.
        """

    def remove_feature_state(
        self,
        selector: FeatureStateSelector,
    ) -> Awaitable[MapUpdate]:
        """Removes the feature state that a selector selects.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when the selector has no source
            ID, or a :attr:`state key <mln.maps.FeatureStateSelector.state_key>`
            without a feature ID.
        """

    async def request_still_image(self) -> None:
        """Renders a still image of a static or tile map.

        The map's render session draws the image once every resource that the
        image needs has loaded. While the image waits, the session holds a frame
        demand of its own for it, whose frame result names the still image:

        - It waits for the map to load what the image needs, and while every
          texture of a borrowed ring holds a frame.
        - It finishes with the image's frame, and the image completes once that
          frame's result is queued. Frames of your own demands complete no image.
        - Your demands never replace it, nor it them.
        - A barrier ends it with no update, and a detach or a release of the
          session's target ends it as the target not being ready. The image gets a
          new demand once the barrier runs, the session has a target again, or the
          next session attaches.
        - An image that fails ends its demand with no update.

        :raises ~mln.errors.StateError: when the map is :attr:`continuous
            <mln.maps.MapMode.CONTINUOUS>`, or was released.
        :raises ~mln.errors.StateError: while another still image is on its way or
            a command group is open.
        :raises ~mln.errors.OperationCancelledError: when the map is released
            before the image is done.
        :raises ~mln.errors.FailedError: when the style or a resource that the
            image needs fails to load, or rendering the image fails on the GPU.
        """

    def set_style_url(self, url: str) -> Awaitable[MapUpdate]:
        """Loads the map's style from ``url``.

        The command completes once the style document has loaded and parsed. The
        style's sources, sprites, and glyphs then load in the background.

        The map's style is loaded from the time a style document parses until the
        next style load. While the style isn't loaded, the commands that change it
        fail as invalid state. To change a new map's style without a style
        document, first load an empty style, such as
        ``{"version":8,"sources":{},"layers":[]}``.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when the URL is empty.
        :raises ~mln.errors.FailedError: when the style document fails to load or
            isn't a valid style.
        :raises ~mln.errors.OperationCancelledError: when the map is released, or
            another style load begins, before the style document parses.
        """

    def set_style_json(self, json: Json) -> Awaitable[MapUpdate]:
        """Loads the map's style from ``json``.

        The command completes once the style has parsed, and the map's style is
        then loaded, as :meth:`~mln.maps.Map.set_style_url` describes. The style's
        sources, sprites, and glyphs load in the background.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when the JSON isn't a valid
            style. The map keeps its current style.
        """

    async def get_loaded_style_json(self) -> Json:
        """Reads the JSON of the style that the map loaded.

        The JSON doesn't include the changes made to the style since it loaded.
        """

    async def get_style_url(self) -> str:
        """Reads the URL of the map's style, which is empty when the style came from
        :meth:`~mln.maps.Map.set_style_json`.
        """

    def set_events(self, events: RuntimeEvents) -> Awaitable[MapUpdate]:
        """Selects the events that the map reports.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    def dump_debug_logs(self) -> Awaitable[MapUpdate]:
        """Logs debugging information about the map's style and sources.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    def set_viewport_options(
        self,
        *,
        north_orientation: NorthOrientation | None = None,
        constrain_mode: ConstrainMode | None = None,
        frustum_offset: EdgeInsets | None = None,
        center_clamped_to_ground: bool | None = None,
        globe_free_bearing: bool | None = None,
    ) -> Awaitable[MapUpdate]:
        """Sets how the map orients and constrains its view.

        Settings that the options leave out keep their values.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param center_clamped_to_ground: Whether the camera's center stands on the
            terrain, in place of the center altitude it's given, the style's
            included. On at first.
        :param globe_free_bearing: Whether drags and zooms on a globe turn the
            bearing to keep the planet's orientation, which lets a drag carry the
            camera over a pole. Off at first.
        :raises ~mln.errors.InvalidArgumentError: when the :meth:`frustum offset
            <mln.maps.Map.set_viewport_options>` isn't finite and at least 0.
        """

    def set_tile_options(
        self,
        *,
        prefetch_zoom_delta: int | None = None,
        lod_min_radius: float | None = None,
        lod_scale: float | None = None,
        lod_pitch_threshold: float | None = None,
        lod_zoom_shift: float | None = None,
        lod_mode: TileLodMode | None = None,
    ) -> Awaitable[MapUpdate]:
        """Sets how the map picks the tiles to load, and at what detail.

        Settings that the options leave out keep their values.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param prefetch_zoom_delta: How many zoom levels lower the map also loads
            tiles for, so it can show a coarse map while the current tiles load,
            up to 255. 0 loads only the current tiles.
        :param lod_min_radius: The radius around the view point, in tiles, that
            keeps full detail.
        :param lod_scale: Scales the distance to the view point. Above 1 lowers
            the detail.
        :param lod_pitch_threshold: The pitch, in degrees, above which the map
            lowers the detail.
        :param lod_zoom_shift: Zoom levels to add for picking the detail. Below 0
            loads fewer tiles.
        :param lod_mode: :attr:`~mln.maps.TileLodMode.DISTANCE` ignores the
            :meth:`minimum radius <mln.maps.Map.set_tile_options>`.
        :raises ~mln.errors.InvalidArgumentError: when the :meth:`prefetch zoom
            delta <mln.maps.Map.set_tile_options>` is above 255, or a number isn't
            finite.
        """

    def update_camera(
        self,
        mode: CameraUpdateMode,
        *,
        center: LatLng | None = None,
        center_altitude: float | None = None,
        padding: EdgeInsets | None = None,
        anchor: ScreenPoint | None = None,
        zoom: float | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        roll: float | None = None,
        field_of_view: float | None = None,
        duration_ms: float | None = None,
        velocity: float | None = None,
        min_zoom: float | None = None,
        max_duration_ms: float | None = None,
        easing: UnitBezier | None = None,
        transition_id: int | None = None,
    ) -> Awaitable[CameraTransitionEnd]:
        """Moves the camera, at once or with an animation, and completes once the
        change ends.

        Camera fields that the camera options leave out keep their values, and the
        change stops any running animation of the fields that it sets. A
        :attr:`jump <mln.camera.CameraUpdateMode.JUMP>` ends as soon as the camera
        moves.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param center_altitude: The altitude of the center, in meters above sea
            level.
        :param padding: Insets from the map's edges. The camera centers within the
            rest.
        :param anchor: The screen point that a change to the zoom, bearing, or
            pitch keeps in place. A ``center`` overrides it.
        :param bearing: The rotation from north, in degrees.
        :param pitch: The tilt toward the horizon, in degrees. 0 looks straight
            down.
        :param roll: The roll, in degrees.
        :param field_of_view: The vertical field of view, in degrees.
        :param duration_ms: How long the change takes, in milliseconds.
        :param velocity: The average speed of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`, in screens per second. A
            ``duration`` overrides it.
        :param min_zoom: The zoom level at the peak of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`.
        :param max_duration_ms: The longest a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>` may take, in milliseconds. A fly
            whose duration, set or derived from the ``velocity``, is longer moves
            the camera at once instead, and so does one too slow for the library
            to time, without it. Other changes ignore it.
        :param easing: The timing curve of the change.
        :param transition_id: An ID that
            :meth:`~mln.maps.Map.cancel_camera_transitions_with_id` cancels the
            change by. Several changes can share one.
        :raises ~mln.errors.InvalidArgumentError: when a part of the camera or the
            animation is out of range, such as a number that isn't finite.
        """

    def apply_camera_delta(
        self,
        *,
        offset: ScreenPoint | None = None,
        scale: float | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        anchor: ScreenPoint | None = None,
        duration_ms: float | None = None,
        velocity: float | None = None,
        min_zoom: float | None = None,
        max_duration_ms: float | None = None,
        easing: UnitBezier | None = None,
        transition_id: int | None = None,
    ) -> Awaitable[CameraTransitionEnd]:
        """Moves the camera relative to where it is, and completes once the change
        ends.

        The delta can pan the map's content by an offset on the screen, scale the
        zoom, and add to the bearing and pitch. An anchor keeps one screen point
        in place while the scale, bearing, or pitch changes.

        A delta that replaces an animated one starts from where that animation
        left the camera, so the rest of the replaced change never happens. To
        reach an exact camera, use :meth:`~mln.maps.Map.update_camera`.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param offset: Moves the map's content this far on the screen, as a drag
            does.
        :param scale: Multiplies the map's scale. 2 zooms in by one level.
        :param bearing: Degrees to add to the bearing.
        :param pitch: Degrees to add to the pitch.
        :param anchor: The screen point that the :meth:`scale
            <mln.maps.Map.apply_camera_delta>`, :meth:`bearing
            <mln.maps.Map.apply_camera_delta>`, and :meth:`pitch
            <mln.maps.Map.apply_camera_delta>` keep in place. It needs one of
            them, and it combines with an :meth:`offset
            <mln.maps.Map.apply_camera_delta>` only in a change without a
            duration.
        :param duration_ms: How long the change takes, in milliseconds.
        :param velocity: The average speed of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`, in screens per second. A
            ``duration`` overrides it.
        :param min_zoom: The zoom level at the peak of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`.
        :param max_duration_ms: The longest a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>` may take, in milliseconds. A fly
            whose duration, set or derived from the ``velocity``, is longer moves
            the camera at once instead, and so does one too slow for the library
            to time, without it. Other changes ignore it.
        :param easing: The timing curve of the change.
        :param transition_id: An ID that
            :meth:`~mln.maps.Map.cancel_camera_transitions_with_id` cancels the
            change by. Several changes can share one.
        :raises ~mln.errors.InvalidArgumentError: when a part of the delta or the
            animation is out of range, or an anchor has no :meth:`scale
            <mln.maps.Map.apply_camera_delta>`, :meth:`bearing
            <mln.maps.Map.apply_camera_delta>`, or :meth:`pitch
            <mln.maps.Map.apply_camera_delta>` to hold in place.
        """

    def cancel_camera_transitions(self) -> Awaitable[MapUpdate]:
        """Stops every running camera animation where it is.

        Each stopped change ends as
        :attr:`cancelled <mln.camera.CameraTransitionOutcome.CANCELLED>`.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    def cancel_camera_transitions_with_id(
        self,
        transition_id: int,
    ) -> Awaitable[MapUpdate]:
        """Stops the running camera animations whose ``transition ID`` is
        ``transition_id``.

        Other animations keep running. Each stopped change ends as
        :attr:`cancelled <mln.camera.CameraTransitionOutcome.CANCELLED>`.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    async def get_camera(self) -> CameraQueryResult:
        """Reads the map's camera, after the map applies the commands sent before."""

    async def camera_for_lat_lng_bounds(
        self,
        bounds: LatLngBounds,
        *,
        margin: EdgeInsets | None = None,
        padding: EdgeInsets | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        max_zoom: float | None = None,
    ) -> CameraOptions:
        """Computes a camera that fits ``bounds`` in the map's view.

        The camera sets the center, zoom, padding, bearing, and pitch, so moving
        to it shows the view that it fits. Its zoom stays within the map's zoom
        limits.

        :param margin: Space to leave between the area and each edge of the padded
            view. Without it, none. An uneven margin moves the area off the
            camera's center.
        :param padding: The camera's padding. Without it, the camera keeps the
            padding that the map's camera animations head for, or else the map's
            padding.
        :param bearing: The rotation from north, in degrees. Without it, the
            map's.
        :param pitch: The tilt toward the horizon, in degrees. Without it, the
            map's.
        :param max_zoom: The highest zoom that the fit may choose, as for an area
            too small to fill the view. Without it, the map's maximum zoom.
        :raises ~mln.errors.InvalidArgumentError: when the bounds aren't on the
            globe or their southwest isn't south and west of their northeast, or a
            part of the fit is out of range.
        :raises ~mln.errors.InvalidArgumentError: when the padding and margin
            leave no room for the area.
        """

    async def camera_for_lat_lngs(
        self,
        coordinates: Sequence[LatLng],
        *,
        margin: EdgeInsets | None = None,
        padding: EdgeInsets | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        max_zoom: float | None = None,
    ) -> CameraOptions:
        """Computes a camera that fits ``coordinates`` in the map's view, as
        :meth:`~mln.maps.Map.camera_for_lat_lng_bounds` does.

        :param margin: Space to leave between the area and each edge of the padded
            view. Without it, none. An uneven margin moves the area off the
            camera's center.
        :param padding: The camera's padding. Without it, the camera keeps the
            padding that the map's camera animations head for, or else the map's
            padding.
        :param bearing: The rotation from north, in degrees. Without it, the
            map's.
        :param pitch: The tilt toward the horizon, in degrees. Without it, the
            map's.
        :param max_zoom: The highest zoom that the fit may choose, as for an area
            too small to fill the view. Without it, the map's maximum zoom.
        :raises ~mln.errors.InvalidArgumentError: when there are no coordinates,
            one isn't on the globe, or a part of the fit is out of range.
        :raises ~mln.errors.InvalidArgumentError: when the padding and margin
            leave no room for the area.
        """

    async def camera_for_geometry(
        self,
        geometry: Json,
        *,
        margin: EdgeInsets | None = None,
        padding: EdgeInsets | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        max_zoom: float | None = None,
    ) -> CameraOptions:
        """Computes a camera that fits a GeoJSON geometry in the map's view, as
        :meth:`~mln.maps.Map.camera_for_lat_lng_bounds` does.

        The geometry is a GeoJSON geometry object with at least one coordinate,
        not a feature.

        :param margin: Space to leave between the area and each edge of the padded
            view. Without it, none. An uneven margin moves the area off the
            camera's center.
        :param padding: The camera's padding. Without it, the camera keeps the
            padding that the map's camera animations head for, or else the map's
            padding.
        :param bearing: The rotation from north, in degrees. Without it, the
            map's.
        :param pitch: The tilt toward the horizon, in degrees. Without it, the
            map's.
        :param max_zoom: The highest zoom that the fit may choose, as for an area
            too small to fill the view. Without it, the map's maximum zoom.
        :raises ~mln.errors.InvalidArgumentError: when the geometry isn't a
            GeoJSON geometry with a coordinate, or a part of the fit is out of
            range.
        :raises ~mln.errors.InvalidArgumentError: when the padding and margin
            leave no room for the area.
        """

    def fit_camera_to_lat_lng_bounds(
        self,
        bounds: LatLngBounds,
        mode: CameraUpdateMode,
        *,
        margin: EdgeInsets | None = None,
        padding: EdgeInsets | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        max_zoom: float | None = None,
        duration_ms: float | None = None,
        velocity: float | None = None,
        min_zoom: float | None = None,
        max_duration_ms: float | None = None,
        easing: UnitBezier | None = None,
        transition_id: int | None = None,
    ) -> Awaitable[CameraTransitionEnd]:
        """Moves the camera to fit ``bounds`` in the map's view, at once or with an
        animation, and completes once the change ends.

        The camera is the one that :meth:`~mln.maps.Map.camera_for_lat_lng_bounds`
        computes after the commands sent before this one apply. Animations of the
        padding, bearing, and pitch that the fit leaves out keep running, unless
        the change's center stops them, as
        :attr:`~mln.camera.CameraTransitionOutcome.REPLACED` describes.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param margin: Space to leave between the area and each edge of the padded
            view. Without it, none. An uneven margin moves the area off the
            camera's center.
        :param padding: The camera's padding. Without it, the camera keeps the
            padding that the map's camera animations head for, or else the map's
            padding.
        :param bearing: The rotation from north, in degrees. Without it, the
            map's.
        :param pitch: The tilt toward the horizon, in degrees. Without it, the
            map's.
        :param max_zoom: The highest zoom that the fit may choose, as for an area
            too small to fill the view. Without it, the map's maximum zoom.
        :param duration_ms: How long the change takes, in milliseconds.
        :param velocity: The average speed of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`, in screens per second. A
            ``duration`` overrides it.
        :param min_zoom: The zoom level at the peak of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`.
        :param max_duration_ms: The longest a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>` may take, in milliseconds. A fly
            whose duration, set or derived from the ``velocity``, is longer moves
            the camera at once instead, and so does one too slow for the library
            to time, without it. Other changes ignore it.
        :param easing: The timing curve of the change.
        :param transition_id: An ID that
            :meth:`~mln.maps.Map.cancel_camera_transitions_with_id` cancels the
            change by. Several changes can share one.
        :raises ~mln.errors.InvalidArgumentError: when the bounds aren't on the
            globe or their southwest isn't south and west of their northeast, or a
            part of the fit or the animation is out of range.
        :raises ~mln.errors.InvalidArgumentError: when the padding and margin
            leave no room for the area. The camera doesn't move.
        """

    def fit_camera_to_lat_lngs(
        self,
        coordinates: Sequence[LatLng],
        mode: CameraUpdateMode,
        *,
        margin: EdgeInsets | None = None,
        padding: EdgeInsets | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        max_zoom: float | None = None,
        duration_ms: float | None = None,
        velocity: float | None = None,
        min_zoom: float | None = None,
        max_duration_ms: float | None = None,
        easing: UnitBezier | None = None,
        transition_id: int | None = None,
    ) -> Awaitable[CameraTransitionEnd]:
        """Moves the camera to fit ``coordinates`` in the map's view, as
        :meth:`~mln.maps.Map.fit_camera_to_lat_lng_bounds` does.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param margin: Space to leave between the area and each edge of the padded
            view. Without it, none. An uneven margin moves the area off the
            camera's center.
        :param padding: The camera's padding. Without it, the camera keeps the
            padding that the map's camera animations head for, or else the map's
            padding.
        :param bearing: The rotation from north, in degrees. Without it, the
            map's.
        :param pitch: The tilt toward the horizon, in degrees. Without it, the
            map's.
        :param max_zoom: The highest zoom that the fit may choose, as for an area
            too small to fill the view. Without it, the map's maximum zoom.
        :param duration_ms: How long the change takes, in milliseconds.
        :param velocity: The average speed of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`, in screens per second. A
            ``duration`` overrides it.
        :param min_zoom: The zoom level at the peak of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`.
        :param max_duration_ms: The longest a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>` may take, in milliseconds. A fly
            whose duration, set or derived from the ``velocity``, is longer moves
            the camera at once instead, and so does one too slow for the library
            to time, without it. Other changes ignore it.
        :param easing: The timing curve of the change.
        :param transition_id: An ID that
            :meth:`~mln.maps.Map.cancel_camera_transitions_with_id` cancels the
            change by. Several changes can share one.
        :raises ~mln.errors.InvalidArgumentError: when there are no coordinates,
            one isn't on the globe, or a part of the fit or the animation is out
            of range.
        :raises ~mln.errors.InvalidArgumentError: when the padding and margin
            leave no room for the area. The camera doesn't move.
        """

    def fit_camera_to_geometry(
        self,
        geometry: Json,
        mode: CameraUpdateMode,
        *,
        margin: EdgeInsets | None = None,
        padding: EdgeInsets | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        max_zoom: float | None = None,
        duration_ms: float | None = None,
        velocity: float | None = None,
        min_zoom: float | None = None,
        max_duration_ms: float | None = None,
        easing: UnitBezier | None = None,
        transition_id: int | None = None,
    ) -> Awaitable[CameraTransitionEnd]:
        """Moves the camera to fit a GeoJSON geometry in the map's view, as
        :meth:`~mln.maps.Map.fit_camera_to_lat_lng_bounds` does.

        The geometry is a GeoJSON geometry object with at least one coordinate,
        not a feature.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param margin: Space to leave between the area and each edge of the padded
            view. Without it, none. An uneven margin moves the area off the
            camera's center.
        :param padding: The camera's padding. Without it, the camera keeps the
            padding that the map's camera animations head for, or else the map's
            padding.
        :param bearing: The rotation from north, in degrees. Without it, the
            map's.
        :param pitch: The tilt toward the horizon, in degrees. Without it, the
            map's.
        :param max_zoom: The highest zoom that the fit may choose, as for an area
            too small to fill the view. Without it, the map's maximum zoom.
        :param duration_ms: How long the change takes, in milliseconds.
        :param velocity: The average speed of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`, in screens per second. A
            ``duration`` overrides it.
        :param min_zoom: The zoom level at the peak of a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>`.
        :param max_duration_ms: The longest a :attr:`fly
            <mln.camera.CameraUpdateMode.FLY>` may take, in milliseconds. A fly
            whose duration, set or derived from the ``velocity``, is longer moves
            the camera at once instead, and so does one too slow for the library
            to time, without it. Other changes ignore it.
        :param easing: The timing curve of the change.
        :param transition_id: An ID that
            :meth:`~mln.maps.Map.cancel_camera_transitions_with_id` cancels the
            change by. Several changes can share one.
        :raises ~mln.errors.InvalidArgumentError: when the geometry isn't a
            GeoJSON geometry with a coordinate, or a part of the fit or the
            animation is out of range.
        :raises ~mln.errors.InvalidArgumentError: when the padding and margin
            leave no room for the area. The camera doesn't move.
        """

    async def lat_lng_bounds_for_camera(
        self,
        *,
        center: LatLng | None = None,
        center_altitude: float | None = None,
        padding: EdgeInsets | None = None,
        anchor: ScreenPoint | None = None,
        zoom: float | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        roll: float | None = None,
        field_of_view: float | None = None,
    ) -> LatLngBounds:
        """Computes the area that the map would show with a camera.

        Camera fields that the options leave out come from the map's camera. The
        longitudes can fall outside -180 to 180, so a view across the antimeridian
        gives one continuous range.

        :param center_altitude: The altitude of the center, in meters above sea
            level.
        :param padding: Insets from the map's edges. The camera centers within the
            rest.
        :param anchor: The screen point that a change to the zoom, bearing, or
            pitch keeps in place. A ``center`` overrides it.
        :param bearing: The rotation from north, in degrees.
        :param pitch: The tilt toward the horizon, in degrees. 0 looks straight
            down.
        :param roll: The roll, in degrees.
        :param field_of_view: The vertical field of view, in degrees.
        :raises ~mln.errors.InvalidArgumentError: when a part of the camera is out
            of range.
        """

    def set_bounds(
        self,
        *,
        bounds: LatLngBounds | None = None,
        min_zoom: float | None = None,
        max_zoom: float | None = None,
        min_pitch: float | None = None,
        max_pitch: float | None = None,
        unbounded: bool | None = None,
    ) -> Awaitable[MapUpdate]:
        """Limits the camera's center to an area, and its zoom and pitch to ranges.

        Limits that the options leave out keep their values. When the camera is
        outside the new limits, it moves inside them.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param bounds: The area that the camera's center stays within.
        :param min_pitch: The lowest pitch, in degrees.
        :param max_pitch: The highest pitch, in degrees.
        :param unbounded: Whether to remove the area that limits the camera's
            center, which can't be combined with :meth:`bounds
            <mln.maps.Map.set_bounds>`. False changes nothing.
        :raises ~mln.errors.InvalidArgumentError: when the options both set and
            remove the bounds, a number isn't finite, or a minimum is above its
            maximum.
        :raises ~mln.errors.InvalidArgumentError: , changing nothing, when the
            minimum zoom would be above the maximum zoom, the minimum pitch above
            the maximum pitch, or the maximum zoom below the lowest zoom that the
            map can show at its size.
        """

    def set_free_camera_options(
        self,
        *,
        position: Vec3 | None = None,
        orientation: Quaternion | None = None,
    ) -> Awaitable[MapUpdate]:
        """Places the camera at a position and orientation in space.

        The map adjusts them to a camera that it can show. It stops the running
        camera animations first, which end as
        :attr:`cancelled <mln.camera.CameraTransitionOutcome.CANCELLED>`.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param position: The camera's position in the map's world, which is 1
            wide: (0, 0) is its northwest corner and (1, 1) its southeast corner.
            ``z`` is the altitude in the same units. On a Mercator map these are
            Web Mercator units. When the map's style projection is a registered
            one, such as ``identity``, they are that projection's, as a frame's
            world coordinates are: (0, 0) is the top-left corner of its tile
            0/0/0, (1, 1) is its bottom-right corner, and ``z`` counts the
            projection's units as meters.
        :param orientation: The camera's rotation from looking straight down with
            north at the top of the screen.
        :raises ~mln.errors.InvalidArgumentError: when the position isn't finite,
            or the orientation isn't finite or has no length.
        """

    def set_projection_mode(
        self,
        *,
        axonometric: bool | None = None,
        x_skew: float | None = None,
        y_skew: float | None = None,
    ) -> Awaitable[MapUpdate]:
        """Sets whether the map draws in perspective or axonometric projection, and
        how much it skews the view.

        Settings that the options leave out keep their values.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param axonometric: Whether the map draws without perspective.
        :raises ~mln.errors.InvalidArgumentError: when a skew isn't finite.
        """

    def create_gesture_recognizer(
        self,
        *,
        axes: GestureAxes | None = None,
        gestures: GestureBehaviorOptions | None = None,
        metrics: GestureMetrics | None = None,
    ) -> GestureRecognizer:
        """Creates a gesture recognizer that moves the map's camera.

        :raises ~mln.errors.InvalidArgumentError: when an option is out of range.
        """

    def invalidate_source_tile(
        self,
        source_id: str,
        tile_id: CanonicalTileId,
    ) -> Awaitable[MapUpdate]:
        """Makes a plugin source ask for a tile again when the map needs it.

        ``tile_id`` uses the source's configured ``scheme``.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when ``tile_id`` is out of range
            or the source named ``source_id`` isn't a plugin source.
        """

    def invalidate_source_region(
        self,
        source_id: str,
        bounds: LatLngBounds,
    ) -> Awaitable[MapUpdate]:
        """Makes a plugin source ask again for the tiles intersecting ``bounds`` that
        the map still needs.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when ``bounds`` is invalid or
            the source named ``source_id`` isn't a plugin source.
        """

    def clear_source_tiles(self, source_id: str) -> Awaitable[MapUpdate]:
        """Clears all live and cached tiles of a plugin source so they load anew.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source named
            ``source_id`` isn't a plugin source.
        """

    def attach(
        self,
        target: RenderTarget,
        *,
        device: GpuDevice | None = None,
        driver: RenderDriverKind,
        producer_sync_kinds: GpuSyncKinds,
        frame_wake: Signal | None = None,
        redraw_wake: Signal | None = None,
        driver_work_wake: Signal | None = None,
        keep_depth: bool,
    ) -> Started[RenderSession]:
        """Attaches a render session that renders the map into ``target``.

        The session renders on ``device``. Without a device, the session creates a
        device with the default options, and releases it when the session ends.

        Returns a :class:`~mln.Started` at once: await it for the object once it's
        ready, or take its :attr:`~mln.Started.object` before then, when your own
        calls make it ready.

        :param driver: The thread that runs the session's graphics work, which
            depends on the target. A borrowed ring of WebGPU textures, and a XAML
            ``SwapChainPanel`` on the panel's UI thread, take
            :attr:`~mln.render_target.RenderDriverKind.CALLER_GRAPHICS_THREAD`. An
            offscreen target, a window, a DirectComposition visual, and an
            exported ring take
            :attr:`~mln.render_target.RenderDriverKind.CORE_WORKER`. A web canvas
            and a borrowed ring of WebGL2 textures take either one: in a browser
            both run on the thread that loaded the library,
            :attr:`~mln.render_target.RenderDriverKind.CORE_WORKER` in the
            library's own tasks, and
            :attr:`~mln.render_target.RenderDriverKind.CALLER_GRAPHICS_THREAD`
            when you service the session. A Metal layer, a Vulkan surface, an
            OpenGL surface, and a borrowed ring of Metal, Vulkan, D3D12, or OpenGL
            textures take either one too, but a build may drive these on
            :attr:`~mln.render_target.RenderDriverKind.CORE_WORKER` only, and
            fails an attach with
            :attr:`~mln.render_target.RenderDriverKind.CALLER_GRAPHICS_THREAD`
            then. An attach with another driver fails as unsupported.
        :param producer_sync_kinds: The kinds of
            :class:`~mln.render_target.GpuSync` that you can wait on before you
            read an acquired frame. The session uses one of them that its target
            supports. With none, the session picks a kind that names no object to
            wait on.
        :param frame_wake: Called when frame results are waiting for
            :meth:`~mln.render_session.RenderSession.drain_frame_results`. It
            isn't called again until a drain takes them. If the wake's call waits
            in a queue of yours, a drain that takes the results before the queue
            runs the call skips it. The library feeds the :class:`~mln.Signal`
            once it has work ready for you. ``None`` turns it off.
        :param redraw_wake: Called when the session has something new to draw.
            Demand a frame at your next display refresh. It isn't called again
            until you demand a frame, or while the session has no target. If the
            wake's call waits in a queue of yours, a demand before the queue runs
            the call skips it. The library feeds the :class:`~mln.Signal` once it
            has work ready for you. ``None`` turns it off.
        :param driver_work_wake: Called when a session driven by
            :attr:`~mln.render_target.RenderDriverKind.CALLER_GRAPHICS_THREAD` has
            work for
            :meth:`~mln.render_session.RenderSession.service_driver_work`. It
            isn't called again until a service runs. It's never called on your
            graphics thread during a service: the service runs the work that comes
            while it runs, so you can service the session from the wake. If the
            wake's call waits in a queue of yours, a service before the queue runs
            the call skips it. The library feeds the :class:`~mln.Signal` once it
            has work ready for you. ``None`` turns it off.
        :param keep_depth: Whether an exported ring keeps the depth and stencil of
            each frame for you, so that you can draw into the frame depth-tested
            against the map, as its :class:`~mln.maps.FrameProjection` says. An
            acquired frame's getter of the device's API, such as its Vulkan
            texture's, gets the frame's depth texture on the device, and its
            opaque file descriptor shares it across APIs when
            :attr:`~mln.gpu_device.GpuDeviceCapabilities.depth_export_kinds` has
            the ring's kind. Keeping depth costs memory bandwidth, most on
            tile-based GPUs. A borrowed ring keeps depth in the textures that you
            give it instead, a DXGI exported ring on OpenGL keeps none, and the
            other targets keep none, so an attach to them with :meth:`keep_depth
            <mln.maps.Map.attach>` fails as unsupported.
        :raises ~mln.errors.InvalidArgumentError: when the target breaks a rule of
            its kind, such as a borrowed ring with depth textures, but not one for
            each of its textures, or when its size at the map's scale factor is
            too large.
        :raises ~mln.errors.StateError: when the map already has a render session,
            or a window is minimized or has no client area.
        :raises ~mln.errors.UnsupportedError: when the device's
            :attr:`~mln.gpu_device.GpuDeviceCapabilities.target_kinds` lacks the
            target's kind, or, without a device, when no backend of this build
            renders to it, when :meth:`driver <mln.maps.Map.attach>` doesn't run
            sessions of the target's kind, when :meth:`keep_depth
            <mln.maps.Map.attach>` is set for a target other than an exported
            ring, or when a borrowed ring's depth format isn't one of the device's
            :attr:`~mln.gpu_device.GpuDeviceCapabilities.depth_stencil_formats`.
        :raises ~mln.errors.StateError: when a window was minimized or had no
            client area when the attach ran.
        :raises ~mln.errors.UnsupportedError: when the GPU or the graphics driver
            can't present to the window.
        :raises ~mln.errors.FailedError: when the session has no device and the
            platform can't create one, or when the library can't create its
            graphics context or present to the window.
        """

    def set_global_state_property(
        self,
        property_name: str,
        property_value: Json,
    ) -> Awaitable[MapUpdate]:
        """Sets a value that the style's ``global-state``
        `expressions <https://maplibre.org/maplibre-style-spec/expressions/>`_
        read.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    async def get_global_state(self) -> Json:
        """Reads the global state of the map's style as a JSON object."""

    def add_style_source_json(
        self,
        source_id: str,
        source_json: Json,
    ) -> Awaitable[MapUpdate]:
        """Adds a source to the map's style.

        ``source_json`` is a
        `source <https://maplibre.org/maplibre-style-spec/sources/>`_ object.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.AlreadyExistsError: when the style already has a
            source named ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when ``source_json`` isn't a
            valid source.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def remove_style_source(self, source_id: str) -> Awaitable[MapUpdate]:
        """Removes a source from the map's style.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.StateError: when a layer still uses the source, or
            while the map's style isn't loaded.
        """

    async def get_style_source(self, source_id: str) -> StyleSourceInfo | None:
        """Reads a source of the map's style, or none when the style has no source
        named ``source_id``.

        A tile source with a URL has no attribution until its TileJSON loads,
        which raises a :attr:`~mln.runtime.RuntimeEventType.MAP_SOURCE_CHANGED`
        event.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        """

    def set_style_source_volatile(
        self,
        source_id: str,
        is_volatile: bool,
    ) -> Awaitable[MapUpdate]:
        """Sets whether a source is volatile.

        The map doesn't store the tiles of a volatile source in the persistent
        cache.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    async def list_style_sources(self) -> Sequence[StyleSourceInfo]:
        """Lists the sources of the map's style."""

    def add_geo_json_source(
        self,
        source_id: str,
        *,
        min_zoom: float | None = None,
        max_zoom: float | None = None,
        tolerance: float | None = None,
        cluster_max_zoom: float | None = None,
        cluster_properties: Json | None = None,
        buffer: int | None = None,
        cluster_radius: int | None = None,
        cluster_min_points: int | None = None,
        line_metrics: bool | None = None,
        cluster: bool | None = None,
        attribution: str | None = None,
    ) -> Awaitable[MapUpdate]:
        """Adds a GeoJSON source with no data.

        Give it data with :meth:`~mln.maps.Map.set_geo_json_source_data` or
        :meth:`~mln.maps.Map.set_geo_json_source_url`. Its options stay fixed for
        as long as the style holds it.

        ``attribution`` is the source's
        `attribution <https://maplibre.org/maplibre-style-spec/sources/#attribution>`_,
        or none.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param max_zoom: The last zoom level that has tiles, at most 24.
        :param tolerance: How far geometry simplifies, in tile pixels: finite and
            not negative.
        :param cluster_max_zoom: The last zoom level that has clusters, at most
            30.
        :param cluster_properties: The ``clusterProperties`` object, or none.
        :param buffer: How far each tile reaches past its edges, in tile pixels,
            at most 512.
        :param cluster_radius: How far apart points cluster, in pixels, at most
            4095.
        :param cluster_min_points: The fewest points that make a cluster, at most
            4294967295 on a 32-bit platform.
        :param line_metrics: Whether line features carry their length, for
            ``line-progress``.
        :param cluster: Whether points gather into clusters.
        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty, or
            a GeoJSON source option is out of range.
        :raises ~mln.errors.AlreadyExistsError: when the style already has a
            source named ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when an option is out of range.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def set_geo_json_source_url(self, source_id: str, url: str) -> Awaitable[MapUpdate]:
        """Makes a GeoJSON source load its data from ``url``.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` or ``url`` is
            empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source named
            ``source_id`` isn't a GeoJSON source.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def set_geo_json_source_data(
        self,
        source_id: str,
        data: Json,
    ) -> Awaitable[MapUpdate]:
        """Replaces the data of a GeoJSON source.

        ``data`` is a GeoJSON feature collection, feature, or geometry. The
        library prepares it for the source with the source's options, off the
        threads that the caller and the runtime use, and the command completes
        once the source holds it. Later commands don't wait for it. While the
        source is still preparing earlier data, only the newest data waits to
        follow it.

        With
        :meth:`synchronous tiling <mln.maps.Map.set_geo_json_source_synchronous_tiling>`
        on, the command prepares ``data`` before later commands run, so the data
        shows in the next frame.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` or ``data``
            is empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source named
            ``source_id`` isn't a GeoJSON source, when ``data`` isn't valid
            GeoJSON, or when the source clusters and ``data`` isn't a feature
            collection of points. The source keeps its data.
        :raises ~mln.errors.OperationCancelledError: when newer data for the
            source replaces ``data`` while it waits, or when the source's URL, its
            removal, a style load, or the map's release replaces the source's data
            before ``data`` is ready.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def set_geo_json_source_synchronous_tiling(
        self,
        source_id: str,
        enabled: bool,
    ) -> Awaitable[MapUpdate]:
        """Sets whether a GeoJSON source builds its tiles while the map renders.

        Building tiles while the map renders, instead of in the background, makes
        new data show in the next frame. The setting replaces the
        ``synchronousUpdate`` member of the source's JSON, which defaults to
        false.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source named
            ``source_id`` isn't a GeoJSON source.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def set_style_image(
        self,
        image_id: str,
        image: PremultipliedRgba8Image,
        *,
        stretch_x: Sequence[ImageStretch] = (),
        stretch_y: Sequence[ImageStretch] = (),
        content: ImageContent | None = None,
        text_fit_width: StyleImageTextFit | None = None,
        text_fit_height: StyleImageTextFit | None = None,
        pixel_ratio: float | None = None,
        sdf: bool | None = None,
        keep_unused: bool | None = None,
    ) -> Awaitable[MapUpdate]:
        """Adds an image to the map's style, or replaces the image named
        ``image_id``.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param stretch_x: The ranges of columns that stretch, in increasing order
            without overlap.
        :param stretch_y: The ranges of rows that stretch, in increasing order
            without overlap.
        :param pixel_ratio: The image's pixels in each logical pixel. Without it,
            1.
        :param sdf: Whether the image is a signed distance field, which icons can
            color.
        :param keep_unused: Keeps the image after no layer uses it. Without it,
            the map can remove an image that it asked for with a
            :attr:`~mln.runtime.RuntimeEventType.MAP_STYLE_IMAGE_MISSING` event.
        :raises ~mln.errors.InvalidArgumentError: when ``image_id`` is empty, the
            image has no pixels, a stride shorter than its rows or fewer pixels
            than its rows need, or an option is invalid: a pixel ratio that isn't
            finite and positive, stretches that aren't finite, increasing and
            apart, or content insets that aren't finite or run backwards.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def remove_style_image(self, image_id: str) -> Awaitable[MapUpdate]:
        """Removes an image from the map's style.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``image_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no image named
            ``image_id``.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    async def get_style_image(self, image_id: str) -> StyleImageInfo | None:
        """Reads an image of the map's style, or none when the style has no image
        named ``image_id``.

        :raises ~mln.errors.InvalidArgumentError: when ``image_id`` is empty.
        """

    def add_image_source_image(
        self,
        source_id: str,
        coordinates: Sequence[LatLng],
        image: PremultipliedRgba8Image,
    ) -> Awaitable[MapUpdate]:
        """Adds an image source that shows ``image``.

        ``coordinates`` are the image's four corners, clockwise from the top left.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty,
            there aren't four coordinates, a coordinate is off the globe, they all
            match, or the image has no pixels, a stride shorter than its rows or
            fewer pixels than its rows need.
        :raises ~mln.errors.AlreadyExistsError: when the style already has a
            source named ``source_id``.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def set_image_source_url(self, source_id: str, url: str) -> Awaitable[MapUpdate]:
        """Makes an image source load its image from ``url``.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` or ``url`` is
            empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source named
            ``source_id`` isn't an image source.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def set_image_source_image(
        self,
        source_id: str,
        image: PremultipliedRgba8Image,
    ) -> Awaitable[MapUpdate]:
        """Replaces the image of an image source.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty, or
            the image has no pixels, a stride shorter than its rows or fewer
            pixels than its rows need.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source named
            ``source_id`` isn't an image source.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def set_image_source_coordinates(
        self,
        source_id: str,
        coordinates: Sequence[LatLng],
    ) -> Awaitable[MapUpdate]:
        """Moves the image of an image source.

        ``coordinates`` are the image's four corners, clockwise from the top left.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty,
            there aren't four coordinates, a coordinate is off the globe, or they
            all match.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source named
            ``source_id`` isn't an image source.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    async def get_image_source_coordinates(self, source_id: str) -> Sequence[LatLng]:
        """Reads the corners of an image source's image, clockwise from the top left.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no source named
            ``source_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source named
            ``source_id`` isn't an image source.
        """

    def add_style_layer_json(
        self,
        layer_json: Json,
        *,
        before_layer_id: str | None = None,
    ) -> Awaitable[MapUpdate]:
        """Adds a layer to the map's style.

        ``layer_json`` is a
        `layer <https://maplibre.org/maplibre-style-spec/layers/>`_ object. The
        layer goes below the layer named ``before_layer_id``, or above every layer
        without one.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.NotFoundError: when the style has no layer named
            ``before_layer_id``, or no source with the ID that the layer uses.
        :raises ~mln.errors.AlreadyExistsError: when the style already has a layer
            with the new layer's ID.
        :raises ~mln.errors.InvalidArgumentError: when ``layer_json`` isn't a
            valid layer.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    def remove_style_layer(self, layer_id: str) -> Awaitable[MapUpdate]:
        """Removes a layer from the map's style.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``layer_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no layer named
            ``layer_id``.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    async def get_style_layer(self, layer_id: str) -> StyleLayerInfo | None:
        """Reads a layer of the map's style, or none when the style has no layer
        named ``layer_id``.

        :raises ~mln.errors.InvalidArgumentError: when ``layer_id`` is empty.
        """

    async def list_style_layers(self) -> Sequence[StyleLayerInfo]:
        """Lists the layers of the map's style, from bottom to top."""

    def move_style_layer(
        self,
        layer_id: str,
        *,
        before_layer_id: str | None = None,
    ) -> Awaitable[MapUpdate]:
        """Moves a layer of the map's style below the layer named
        ``before_layer_id``, or above every layer without one.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``layer_id`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no layer named
            ``layer_id`` or ``before_layer_id``.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    async def get_style_layer_json(self, layer_id: str) -> Json | None:
        """Reads a layer of the map's style as a
        `layer <https://maplibre.org/maplibre-style-spec/layers/>`_ object, or
        none when the style has no layer named ``layer_id``.

        :raises ~mln.errors.InvalidArgumentError: when ``layer_id`` is empty.
        """

    def set_style_root_property(
        self,
        property_name: str,
        property_value: Json,
    ) -> Awaitable[MapUpdate]:
        """Sets a `root property <https://maplibre.org/maplibre-style-spec/root/>`_
        of the map's style, such as ``light``, ``sky``, ``projection``, or
        ``terrain``, without reloading the style.

        ``property_name`` is a root property other than ``sources`` and
        ``layers``, which the source and layer methods change, or an extension's
        member, named ``<namespace>:<name>``. A ``null`` ``property_value`` resets
        the property to its default, as if the style didn't set it.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``property_name`` is empty.
        :raises ~mln.errors.InvalidArgumentError: when ``property_name`` isn't a
            root property, is ``sources`` or ``layers``, or when
            ``property_value`` isn't a valid value for it.
        :raises ~mln.errors.UnsupportedError: when the library can't change the
            property while the style is loaded. Load a style that sets it instead.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    async def get_style_root_property(self, property_name: str) -> Json | None:
        """Reads a `root property <https://maplibre.org/maplibre-style-spec/root/>`_
        of the map's style, or none when neither the style nor the library sets
        it. The library can give a property a value of its own, such as a default
        ``transition``.

        The value can differ in form from the value that was set: a color set as
        ``"#ff0000"`` reads back as ``"rgba(255,0,0,1)"``.

        :raises ~mln.errors.InvalidArgumentError: when ``property_name`` is empty.
        :raises ~mln.errors.InvalidArgumentError: when ``property_name`` isn't a
            root property, or is ``sources`` or ``layers``.
        """

    def set_style_transition_options(
        self,
        *,
        duration_ms: float | None = None,
        delay_ms: float | None = None,
        enable_placement_transitions: bool | None = None,
        easing: UnitBezier | None = None,
    ) -> Awaitable[MapUpdate]:
        """Sets the default transition of the map's style.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param enable_placement_transitions: Whether symbols fade in and out as
            the map places them. Without it, they do.
        :param easing: The share of the change that a transition shows over the
            share of its duration. Without it, transitions ease in and out with
            (0.65, 0, 0.35, 1). A style can't set it, so loading a style clears
            it.
        :raises ~mln.errors.InvalidArgumentError: when the :meth:`duration
            <mln.maps.Map.set_style_transition_options>` or :meth:`delay
            <mln.maps.Map.set_style_transition_options>` is negative or not
            finite, or the :meth:`easing
            <mln.maps.Map.set_style_transition_options>` has a value that isn't
            finite or an x outside [0, 1].
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    async def get_style_transition_options(self) -> StyleTransitionOptions:
        """Reads the default transition of the map's style."""

    def set_style_layer_property(
        self,
        layer_id: str,
        property_name: str,
        property_value: Json,
    ) -> Awaitable[MapUpdate]:
        """Sets a property of a layer in the map's style.

        ``property_name`` is one of the layer's layout or paint
        `properties <https://maplibre.org/maplibre-style-spec/layers/>`_,
        ``filter``, ``minzoom``, ``maxzoom``, ``source``, or ``source-layer``, or
        an extension's member, named ``<namespace>:<name>``. A ``null``
        ``property_value`` resets any of these but ``source`` and ``source-layer``
        to its default.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when ``layer_id`` or
            ``property_name`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no layer named
            ``layer_id``.
        :raises ~mln.errors.InvalidArgumentError: when ``property_value`` isn't a
            valid value of the property.
        :raises ~mln.errors.StateError: while the map's style isn't loaded.
        """

    async def get_style_layer_property(
        self,
        layer_id: str,
        property_name: str,
    ) -> Json | None:
        """Reads a property of a layer in the map's style, or none when the layer
        doesn't set it.

        The value can differ in form from the value that was set: a color set as
        ``"#ff0000"`` reads back as ``"rgba(255,0,0,1)"``.

        :raises ~mln.errors.InvalidArgumentError: when ``layer_id`` or
            ``property_name`` is empty.
        :raises ~mln.errors.NotFoundError: when the style has no layer named
            ``layer_id``.
        """

    def invalidate_expression_functions(
        self,
        function_names: Sequence[str],
    ) -> Awaitable[MapUpdate]:
        """Makes the style re-evaluate what reads host-dependent expression
        functions, those that a plugin registers as reading the host's state, in
        the next frame: the style properties, color ramps, and tiled layouts that
        use one of ``function_names``, or any of them when ``function_names`` is
        empty.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when a name is empty.
        """

    async def __aenter__(self) -> Self:
        """Returns the map."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Releases the map, as :meth:`release` does, unless it was released already.
        When the block raised, a release that fails disposes of the map instead,
        so that the block's exception propagates.
        """

class TileLodMode(enum.IntEnum):
    """How the map picks the level of detail of its tiles."""

    DEFAULT = 0
    """Uses the most detail at the center of the screen."""
    DISTANCE = 1
    """Uses the most detail closest to the camera."""

@dataclass(frozen=True, slots=True)
class MapTileSettings:
    """All the settings for how a map picks the tiles to load, as the keyword
    arguments sets them.
    """

    prefetch_zoom_delta: int
    """How many zoom levels lower the map also loads tiles for."""
    lod_min_radius: float
    """The radius around the view point, in tiles, that keeps full detail."""
    lod_scale: float
    """Scales the distance to the view point."""
    lod_pitch_threshold: float
    """The pitch, in degrees, above which the map lowers the detail."""
    lod_zoom_shift: float
    """Zoom levels to add for picking the detail."""
    lod_mode: TileLodMode

@dataclass(frozen=True, slots=True)
class CameraBounds:
    """All the limits on a map's camera, as the keyword arguments sets them."""

    bounds: LatLngBounds
    """The area that the camera's center stays within, which covers the whole world
    when the camera is :attr:`unbounded <mln.maps.CameraBounds.unbounded>`.
    """
    unbounded: bool
    """Whether no area limits the camera's center."""
    min_zoom: float
    max_zoom: float
    min_pitch: float
    """The lowest pitch, in degrees."""
    max_pitch: float
    """The highest pitch, in degrees."""

@dataclass(frozen=True, slots=True)
class FreeCamera:
    """A map camera's whole position and orientation in three dimensions, as the
    keyword arguments sets them.
    """

    position: Vec3
    orientation: Quaternion

@dataclass(frozen=True, slots=True)
class MapSnapshot:
    """A map's state, as :meth:`~mln.maps.Map.get_snapshot` reads it."""

    generation: int
    """Grows with each change to the map's state."""
    fully_loaded: bool
    """Whether the style and every resource that the view needs have loaded."""
    gesture_in_progress: bool
    """Whether a gesture recognizer's gesture, or the glide and snap after it, moves
    the camera.
    """
    transition_in_progress: bool
    """Whether a camera change is still animating."""
    event_mask: RuntimeEvents
    """The events that the map reports."""
    latest_render_update_generation: int
    """Counts the render updates that the map has made for its render session."""
    tile: MapTileSettings
    bounds: CameraBounds
    free_camera: FreeCamera
    view: MapView
    globe_rendering: bool
    """Whether the map draws as a globe, alone or blending into Mercator."""

@dataclass(frozen=True, slots=True)
class StringFeatureId:
    value: str

@dataclass(frozen=True, slots=True)
class UnsignedIntegerFeatureId:
    value: int

@dataclass(frozen=True, slots=True)
class SignedIntegerFeatureId:
    value: int

@dataclass(frozen=True, slots=True)
class NumberFeatureId:
    """A finite number."""

    value: float

type FeatureId = (
    StringFeatureId
    | UnsignedIntegerFeatureId
    | SignedIntegerFeatureId
    | NumberFeatureId
)
"""The ID of a feature in a source, as the source's data gives it.

The map compares feature IDs as text. A number names the same feature as the
string of its shortest decimal form, so 7, 7.0, and "7" name one feature.

- :class:`StringFeatureId`:
- :class:`UnsignedIntegerFeatureId`:
- :class:`SignedIntegerFeatureId`:
- :class:`NumberFeatureId`: A finite number.
"""

@dataclass(frozen=True, slots=True)
class FeatureStateSelector:
    """The features whose state to set, read, or remove."""

    source_id: str
    source_layer_id: str | None
    """The source layer, for a vector source. Other sources have none."""
    feature_id: FeatureId | None
    """The feature's ID. Setting or reading state needs it. Without it,
    :meth:`~mln.maps.Map.remove_feature_state` removes the state of every feature
    in the source layer.
    """
    state_key: str | None
    """The one key that :meth:`~mln.maps.Map.remove_feature_state` removes, which
    needs a :attr:`feature ID <mln.maps.FeatureStateSelector.feature_id>`. Without
    it, it removes every key.
    """

# ---- mln.plugin_source ----

"""Register asynchronous tile source types, answer their tile requests from any
thread, and reload the tiles of sources whose tiles a host's plugin supplies.
"""

import enum
from dataclasses import dataclass
from typing import final

from mln import Json
from mln.projection import CrsBounds
from mln.style import CanonicalTileId, StyleRasterDemEncoding

__all__ = [
    "EncodedImagePluginTileResponse",
    "GeometryPluginSourceKindOptions",
    "MissingPluginTileResponse",
    "MltPluginTileResponse",
    "MvtPluginTileResponse",
    "PluginGeometrySourceOptions",
    "PluginRasterDemSourceOptions",
    "PluginSourceKindOptions",
    "PluginTileBytes",
    "PluginTileError",
    "PluginTileFetchInfo",
    "PluginTileJson",
    "PluginTileNecessity",
    "PluginTileResponse",
    "PluginTileScheme",
    "PluginTileTimes",
    "RasterDemPluginSourceKindOptions",
    "RasterPluginSourceKindOptions",
    "TileRequest",
    "TileRequested",
]

class PluginTileScheme(enum.IntEnum):
    """Whether a plugin source counts tile rows from the north (XYZ) or the south
    (TMS).
    """

    XYZ = 0
    TMS = 1

class PluginTileNecessity(enum.IntEnum):
    """How urgently the map needs a tile."""

    REQUIRED = 0
    OPTIONAL = 1
    """A tile that the map prefetches, or shows in place of a tile that hasn't
    loaded.
    """

@dataclass(frozen=True, slots=True, kw_only=True)
class PluginGeometrySourceOptions:
    """The default GeoJSON tiling options of a geometry plugin source type."""

    buffer: int | None = None
    """The tile buffer's width in pixels, 128 by default. ``buffer`` * 8192 / the
    tile size must be at most 65535.
    """
    tolerance: float | None = None
    """The simplification tolerance in pixels, 0.375 by default."""
    clip: bool | None = None
    """Whether to cut geometry at the outer edge of a tile's buffer, false by
    default.
    """
    wrap: bool | None = None
    """Whether to wrap geometry across the antimeridian, false by default."""

@dataclass(frozen=True, slots=True, kw_only=True)
class PluginRasterDemSourceOptions:
    """The default elevation options of a raster DEM plugin source type."""

    encoding: StyleRasterDemEncoding | None = None
    """How the tiles encode elevation,
    :attr:`~mln.style.StyleRasterDemEncoding.MAPBOX` by default.
    """

@dataclass(frozen=True, slots=True)
class GeometryPluginSourceKindOptions:
    """GeoJSON, Mapbox Vector Tiles or MapLibre Tiles."""

    value: PluginGeometrySourceOptions

@dataclass(frozen=True, slots=True)
class RasterPluginSourceKindOptions:
    """Encoded images."""

@dataclass(frozen=True, slots=True)
class RasterDemPluginSourceKindOptions:
    """Encoded images of elevation."""

    value: PluginRasterDemSourceOptions

type PluginSourceKindOptions = (
    GeometryPluginSourceKindOptions
    | RasterPluginSourceKindOptions
    | RasterDemPluginSourceKindOptions
)
"""The kind of tiles that a plugin source type supplies, with the kind's defaults.

- :class:`GeometryPluginSourceKindOptions`: GeoJSON, Mapbox Vector Tiles or
  MapLibre Tiles.
- :class:`RasterPluginSourceKindOptions`: Encoded images.
- :class:`RasterDemPluginSourceKindOptions`: Encoded images of elevation.
"""

@dataclass(frozen=True, slots=True)
class PluginTileFetchInfo:
    """A tile fetch that the map asks a plugin source for."""

    source_id: str
    """The source's ID in the map's style."""
    options_json: Json
    """The source's object in the style, as it is."""
    tile_id: CanonicalTileId
    """The tile, whose rows count as the source's
    :meth:`scheme <mln.registry.RegistryBuilder.tile_requests>` says.
    """
    necessity: PluginTileNecessity
    projection_name: str
    """The name of the map's projection, ``"mercator"`` or a registered projection's."""
    tile_bounds: CrsBounds
    """The tile's bounds in the projection's coordinates."""

@dataclass(frozen=True, slots=True)
class PluginTileTimes:
    """When a delivered tile was modified and when it expires, which the map's cache
    keeps to the second.
    """

    modified_unix_ms: int | None
    expires_unix_ms: int | None

@dataclass(frozen=True, slots=True)
class PluginTileJson:
    """A geometry tile as GeoJSON: a ``FeatureCollection``, a ``Feature`` or a
    geometry.
    """

    json: Json
    times: PluginTileTimes

@dataclass(frozen=True, slots=True)
class PluginTileBytes:
    """A tile's encoded bytes."""

    bytes: bytes
    times: PluginTileTimes

@dataclass(frozen=True, slots=True)
class PluginTileError:
    """Why a tile failed to load."""

    message: str
    retrying: bool
    """Whether the map may ask for the tile again, such as before it renders a still
    image.
    """

@dataclass(frozen=True, slots=True)
class MvtPluginTileResponse:
    """Mapbox Vector Tile bytes, for a geometry source. Empty bytes are an empty
    tile.
    """

    value: PluginTileBytes

@dataclass(frozen=True, slots=True)
class MltPluginTileResponse:
    """MapLibre Tile bytes, for a geometry source. Empty bytes are an empty tile."""

    value: PluginTileBytes

@dataclass(frozen=True, slots=True)
class EncodedImagePluginTileResponse:
    """A PNG, JPEG or WebP image, for a raster or raster DEM source."""

    value: PluginTileBytes

@dataclass(frozen=True, slots=True)
class MissingPluginTileResponse:
    """No tile, so the map shows the tiles of lower zoom levels in its place."""

type PluginTileResponse = (
    PluginTileJson
    | MvtPluginTileResponse
    | MltPluginTileResponse
    | EncodedImagePluginTileResponse
    | PluginTileTimes
    | MissingPluginTileResponse
    | PluginTileError
)
"""The answer to a plugin source's tile request, for
:meth:`~mln.plugin_source.TileRequest.deliver`.

- :class:`PluginTileJson`: GeoJSON, for a geometry source.
- :class:`MvtPluginTileResponse`: Mapbox Vector Tile bytes, for a geometry source.
  Empty bytes are an empty tile.
- :class:`MltPluginTileResponse`: MapLibre Tile bytes, for a geometry source.
  Empty bytes are an empty tile.
- :class:`EncodedImagePluginTileResponse`: A PNG, JPEG or WebP image, for a raster
  or raster DEM source.
- :class:`PluginTileTimes`: An empty tile, for a source of any kind.
- :class:`MissingPluginTileResponse`: No tile, so the map shows the tiles of lower
  zoom levels in its place.
- :class:`PluginTileError`: A failure to load the tile.
"""

@final
class TileRequest:
    """A plugin source's tile fetch, which its host answers.

    Answer it once with :meth:`deliver <mln.plugin_source.TileRequest.deliver>`,
    now or later. Dropping it without an answer fails the tile load.
    """

    def deliver(self, response: PluginTileResponse) -> None:
        """Answers the request.

        The map ignores the answer to a request that it
        :meth:`cancelled <mln.plugin_source.TileRequest.wait_for_cancellation>`. A
        failed answer fails the tile load, as dropping the request does.

        The call consumes the tile request: a later call on it raises
        :class:`~mln.errors.StateError`.

        :raises ~mln.errors.InvalidArgumentError: when the response doesn't suit
            the source's kind, such as GeoJSON, MVT or MLT for a raster source or
            an encoded image for a geometry source, when the GeoJSON fails to
            parse, or when an encoded image's bytes are empty.
        :raises ~mln.errors.StateError: when the request was answered.
        """

    async def wait_for_cancellation(self) -> bool:
        """Waits for the map to cancel the request, as it does once it no longer
        needs the tile or reloads it, so that the source can stop working on it.

        Completes with true once the map cancels the request, at once if it has,
        and with false once the request is answered or dropped first.

        :raises ~mln.errors.StateError: when the request was answered, or an
            earlier cancellation of it is pending.
        """

@dataclass(frozen=True, slots=True)
class TileRequested:
    """A tile fetch that the map asks a plugin source for, with the request that
    answers it.
    """

    info: PluginTileFetchInfo
    """The tile that the map asks for."""
    request: TileRequest
    """The request, which its answer takes and dropping fails."""

# ---- mln.projection ----

"""Convert between coordinates, screen points, and projected meters."""

from collections.abc import Sequence
from dataclasses import dataclass
from typing import final

from mln.maps import Camera, EdgeInsets, LatLng, Map, MapView, ScreenPoint

__all__ = [
    "CrsBounds",
    "CrsPoint",
    "MapProjection",
    "ProjectedMeters",
    "project_lat_lng",
    "unproject_meters",
]

@dataclass(frozen=True, slots=True)
class ProjectedMeters:
    """A point in the Web Mercator projection, in meters."""

    northing: float
    easting: float

@dataclass(frozen=True, slots=True)
class CrsPoint:
    """A point in a coordinate reference system's planar coordinates."""

    x: float
    y: float

@dataclass(frozen=True, slots=True)
class CrsBounds:
    """An axis-aligned rectangle in a coordinate reference system's planar
    coordinates, from its least ``x`` and ``y`` to its greatest, with ``y``
    growing north.
    """

    min: CrsPoint
    max: CrsPoint

@final
class MapProjection:
    """Converts coordinates as a map does, for one view of it.

    Over terrain, coordinates convert on the ground that the map drew. The
    projection doesn't follow the map, so create a new one after the map's view or
    terrain changes.
    """

    def __init__(self, for_map: Map, *, view: MapView | None = None) -> None:
        """Creates a projection for a view of a map, such as a frame's, or for the
        map's current view without one.

        A view doesn't record a registered projection, so a projection of a view
        converts in the view's :attr:`projection <mln.maps.MapView.projection>`,
        Mercator or a globe, unless the map draws in a registered projection now,
        which it converts in instead.

        :raises ~mln.errors.InvalidArgumentError: when a part of the view is out
            of range.
        :raises ~mln.errors.StateError: until the map is ready, or when it was
            released.
        """

    def get_camera(self) -> Camera:
        """Reads the projection's camera."""

    def set_camera(
        self,
        *,
        center: LatLng | None = None,
        center_altitude: float | None = None,
        padding: EdgeInsets | None = None,
        anchor: ScreenPoint | None = None,
        zoom: float | None = None,
        bearing: float | None = None,
        pitch: float | None = None,
        roll: float | None = None,
        field_of_view: float | None = None,
    ) -> None:
        """Moves the projection's camera, without changing the map.

        Camera fields that the options leave out keep their values. The style's
        projection stays as the view had it, even at another zoom.

        :param center_altitude: The altitude of the center, in meters above sea
            level.
        :param padding: Insets from the map's edges. The camera centers within the
            rest.
        :param anchor: The screen point that a change to the zoom, bearing, or
            pitch keeps in place. A ``center`` overrides it.
        :param bearing: The rotation from north, in degrees.
        :param pitch: The tilt toward the horizon, in degrees. 0 looks straight
            down.
        :param roll: The roll, in degrees.
        :param field_of_view: The vertical field of view, in degrees.
        :raises ~mln.errors.InvalidArgumentError: when a part of the camera is out
            of range.
        """

    def pixel_for_lat_lng(self, coordinate: LatLng) -> ScreenPoint:
        """Finds the screen point of a coordinate.

        The point is in the copy of the world nearest the camera's center. On a
        globe, a coordinate on the far side also gets a point;
        :meth:`~mln.projection.MapProjection.is_location_occluded` says whether
        the globe hides it.

        :raises ~mln.errors.InvalidArgumentError: when the coordinate isn't on the
            globe.
        """

    def is_location_occluded(self, coordinate: LatLng) -> bool:
        """Reports whether the globe hides a coordinate from the camera.

        Mercator hides nothing, so this reports false unless the view's style
        projection draws a globe.

        :raises ~mln.errors.InvalidArgumentError: when the coordinate isn't on the
            globe.
        """

    def lat_lng_for_pixel(self, point: ScreenPoint) -> LatLng:
        """Finds the coordinate at a screen point.

        The longitude stays between -180 and 180.

        :raises ~mln.errors.InvalidArgumentError: when the point isn't finite.
        """

    def lat_lng_for_pixel_unwrapped(self, point: ScreenPoint) -> LatLng:
        """Finds the coordinate at a screen point, without wrapping its longitude.

        The longitude can fall outside -180 to 180, to show which copy of the
        world the point is in.

        :raises ~mln.errors.InvalidArgumentError: when the point isn't finite.
        """

    def pixels_for_lat_lngs(
        self,
        coordinates: Sequence[LatLng],
    ) -> Sequence[ScreenPoint]:
        """Finds the screen points of several coordinates, as
        :meth:`~mln.projection.MapProjection.pixel_for_lat_lng` does.

        :raises ~mln.errors.InvalidArgumentError: when a coordinate isn't on the
            globe.
        """

    def lat_lngs_for_pixels(self, points: Sequence[ScreenPoint]) -> Sequence[LatLng]:
        """Finds the coordinates at several screen points, as
        :meth:`~mln.projection.MapProjection.lat_lng_for_pixel` does.

        :raises ~mln.errors.InvalidArgumentError: when a point isn't finite.
        """

    def lat_lngs_for_pixels_unwrapped(
        self,
        points: Sequence[ScreenPoint],
    ) -> Sequence[LatLng]:
        """Finds the coordinates at several screen points, as
        :meth:`~mln.projection.MapProjection.lat_lng_for_pixel_unwrapped` does.

        :raises ~mln.errors.InvalidArgumentError: when a point isn't finite.
        """

    def get_terrain_elevation(self, coordinate: LatLng) -> float | None:
        """Reads the height of the terrain that the map drew at a coordinate, in
        meters above sea level with the terrain's exaggeration, or none where the
        map drew no terrain.

        :raises ~mln.errors.InvalidArgumentError: when the coordinate isn't on the
            globe.
        """

    def meters_per_pixel_at_latitude(self, latitude: float) -> float:
        """Computes how many meters one screen pixel covers at ``latitude``, at the
        projection's zoom.

        The result ignores the camera's pitch.

        When the map's style projection is a registered one, such as ``identity``,
        a pixel can cover more meters in one direction than in another. The result
        is then the meters that a pixel covers from left to right on the screen,
        at ``latitude`` on the longitude of the camera's center, which a scale bar
        or an accuracy circle there measures with.

        :raises ~mln.errors.InvalidArgumentError: when the latitude isn't from -90
            to 90.
        """

def project_lat_lng(coordinate: LatLng) -> ProjectedMeters:
    """Converts a coordinate to meters in the Web Mercator projection.

    :raises ~mln.errors.InvalidArgumentError: when the coordinate isn't on the
        globe.
    """

def unproject_meters(meters: ProjectedMeters) -> LatLng:
    """Converts meters in the Web Mercator projection to a coordinate.

    :raises ~mln.errors.InvalidArgumentError: when the meters aren't finite.
    """

# ---- mln.query ----

"""Find the features on the map or in a source."""

from collections.abc import Sequence
from dataclasses import dataclass

from mln import Json
from mln.maps import ScreenBox, ScreenPoint

__all__ = [
    "RenderedFeature",
    "RenderedQueryGeometry",
    "ScreenLineString",
    "SourceFeature",
]

@dataclass(frozen=True, slots=True)
class ScreenLineString:
    """A line through points on the screen."""

    points: Sequence[ScreenPoint]

type RenderedQueryGeometry = ScreenPoint | ScreenBox | ScreenLineString
"""The screen area that a rendered feature query covers, in logical pixels from the
map's top-left corner.

- :class:`ScreenPoint`:
- :class:`ScreenBox`: A box covers only its part inside the map, so a box past
  every edge covers the whole map.
- :class:`ScreenLineString`: A line through one or more points.
"""

@dataclass(frozen=True, slots=True)
class RenderedFeature:
    """A feature that a rendered feature query found."""

    feature: Json
    """The feature, as a GeoJSON feature."""
    layer_id: str
    """The layer that drew the feature."""
    source_id: str
    source_layer_id: str | None
    """The feature's source layer, or none when its source has none."""
    state: Json | None
    """The feature's state, as a JSON object, or none when it has no state."""

@dataclass(frozen=True, slots=True)
class SourceFeature:
    """A feature that a source feature query found."""

    feature: Json
    """The feature, as a GeoJSON feature."""
    source_layer_id: str | None
    """The feature's source layer, or none when its source has none."""

# ---- mln.registry ----

"""Build registries of layer types, source types, expression functions, and
projections for runtimes.
"""

from dataclasses import dataclass
from typing import final

from mln import Stream
from mln.maps import LatLngBounds
from mln.plugin_source import PluginSourceKindOptions, PluginTileScheme, TileRequested

__all__ = [
    "PluginEntryPointModule",
    "PluginLibraryPathModule",
    "PluginModule",
    "PluginWebModule",
    "Registry",
    "RegistryBuilder",
]

@final
class Registry:
    """An immutable set of layer types, source types, expression functions, and
    projections, which runtimes and style expressions use.
    """

@final
class RegistryBuilder:
    """Builds a :class:`~mln.registry.Registry`: a host registers the built-ins and
    its own layer types, source types, expression functions, and projections on
    it, and then builds the registry, after which the builder takes no more.
    """

    def __init__(self) -> None:
        """Creates an empty registry builder.

        :meth:`Register the built-ins <mln.registry.RegistryBuilder.register_builtins>`
        and any other layer or source types, and then
        :meth:`build the registry <mln.registry.RegistryBuilder.build>`.
        """

    def register_builtins(self) -> None:
        """Registers the MapLibre Style Spec's built-in layer types, source types,
        expression functions, and projections.

        :raises ~mln.errors.StateError: when the builder was built, or a plugin's
            entry function is still running on it.
        :raises ~mln.errors.AlreadyExistsError: when the built-ins were registered
            already, or one of them has the name of a type or function that the
            builder has. The builder is left as it was.
        """

    def build(self) -> Registry:
        """Builds an immutable registry of the builder's registrations, which move
        into it. The builder takes no more registrations after.

        :raises ~mln.errors.StateError: when the builder was built, or a plugin's
            entry function is still running on it.
        """

    def load_plugin(self, plugin: PluginModule) -> None:
        """Loads a compiled plugin: runs its entry function, which registers the
        plugin's layer types, expression functions, projections and style members
        on the builder. The registrations take effect only if the entry function
        succeeds; otherwise the builder is left as it was.

        The library keeps its own reference to a WebAssembly module before the
        load returns, and never frees an entry point's user data, which stays
        yours.

        :raises ~mln.errors.InvalidArgumentError: when the library path is empty,
            a WebAssembly module is not a ``WebAssembly.Module`` or lacks the
            plugin ABI's exports, or a registration's descriptor is invalid.
        :raises ~mln.errors.StateError: when the builder was built, or another
            plugin's entry function is still running on it.
        :raises ~mln.errors.UnsupportedError: when this platform can't load the
            module's kind: a library path in the browser, a WebAssembly module
            anywhere else, or an entry point from a language that can't link a
            plugin into the library's module, such as a browser's JavaScript.
        :raises ~mln.errors.NotFoundError: when the library or its entry function
            is not found.
        :raises ~mln.errors.AlreadyExistsError: when a registration's name is
            taken. The builder is left as it was.
        :raises ~mln.errors.FailedError: when loading or instantiating the module
            failed, or the entry function failed.
        """

    def tile_requests(
        self,
        *,
        name: str,
        kind: PluginSourceKindOptions,
        min_zoom: float | None = None,
        max_zoom: float | None = None,
        tile_size: int | None = None,
        scheme: PluginTileScheme | None = None,
        bounds: LatLngBounds | None = None,
        attribution: str | None = None,
        fetches_optional: bool | None = None,
    ) -> Stream[TileRequested]:
        """Registers a plugin source type, whose sources' tiles a callback fetches.

        The builder keeps the callback until it's built or dropped, and then its
        registry, each runtime, map source and tile request that uses the type,
        until they are all gone.

        Returns a :class:`~mln.Stream` of
        :class:`~mln.plugin_source.TileRequested` items, which ends when the
        library stops sending them, as when another call takes its place.

        At most 256 items wait: a full stream drops the newest, and counts it in
        :attr:`~mln.Stream.dropped`.

        :param name: The type's name, the sources' ``"type"`` in style JSON.
        :param kind: The kind of tiles that the type's sources supply.
        :param min_zoom: The lowest zoom level, a whole number from 0 to 32, 0 by
            default.
        :param max_zoom: The highest zoom level, a whole number from 0 to 32, 22
            by default.
        :param tile_size: The width of a tile in pixels, a power of two from 1 to
            8192, 512 by default.
        :param scheme: How the type counts tile rows,
            :attr:`~mln.plugin_source.PluginTileScheme.XYZ` by default.
        :param bounds: The area that the type's tiles cover, or none for the whole
            world.
        :param attribution: The attribution of the type's sources, or none.
        :param fetches_optional: Whether the sources also fetch the tiles that the
            map needs only :attr:`optionally
            <mln.plugin_source.PluginTileNecessity.OPTIONAL>`, false by default.
        :raises ~mln.errors.InvalidArgumentError: when the name is empty, a zoom
            level isn't a whole number from 0 to 32 or the lowest is greater than
            the highest, the tile size isn't a power of two from 1 to 8192, the
            bounds are invalid, the tolerance is negative or not finite, or the
            buffer is too wide for the tile size.
        :raises ~mln.errors.StateError: when the builder was built, or a plugin's
            entry function is still running on it.
        :raises ~mln.errors.AlreadyExistsError: when the builder has a source type
            of the name.
        """

type PluginModule = PluginLibraryPathModule | PluginEntryPointModule | PluginWebModule
"""A compiled plugin, which :meth:`~mln.registry.RegistryBuilder.load_plugin` loads.

- :class:`PluginLibraryPathModule`: A shared library, which the library opens by
  its path. Only on Android, FreeBSD, iOS, Linux, macOS, OpenHarmony, tvOS,
  visionOS and Windows.
- :class:`PluginEntryPointModule`: A plugin's entry function in this process. In
  the browser, only a plugin linked into the library's own module, by an app that
  links the library itself; its registrations run only there, so that maps lay out
  their tiles on their own thread rather than in tile workers.
- :class:`PluginWebModule`: A plugin's own WebAssembly module. Only on the web.
"""

@dataclass(frozen=True, slots=True)
class PluginLibraryPathModule:
    """A plugin in a shared library."""

    path: str
    """The library's path."""
    symbol: str | None
    """The name of the plugin's entry function in the library; none for the plugin
    ABI's default name.
    """
    config: bytes
    """The bytes that the entry function gets, as the plugin defines them."""

@dataclass(frozen=True, slots=True)
class PluginEntryPointModule:
    """A plugin's entry function in this process."""

    entry: int
    """The plugin's entry function, as the plugin ABI declares it."""
    user_data: int | None
    """The pointer that the entry function gets. It is yours: the library never frees
    it.
    """
    config: bytes
    """The bytes that the entry function gets, as the plugin defines them."""

@dataclass(frozen=True, slots=True)
class PluginWebModule:
    """A plugin's own WebAssembly module."""

    module: int
    """The plugin's ``WebAssembly.Module``, with the plugin ABI's exports. The
    library keeps its own reference to it before the load returns.
    """
    config: bytes
    """The bytes that the plugin's entry function gets, as the plugin defines them."""

# ---- mln.render_session ----

"""The life of a render session, its frame demands and results, and the work it runs
on its driver.
"""

import enum
from collections.abc import Awaitable, Sequence
from dataclasses import dataclass
from types import TracebackType
from typing import Final, Self, final

from mln import Json
from mln.errors import ErrorKind
from mln.maps import FrameProjection, LogicalExtent, MapUpdate, MapView
from mln.query import RenderedFeature, RenderedQueryGeometry, SourceFeature
from mln.render_target import GpuSync, RenderSessionCapabilities, RenderTarget
from mln.runtime import RenderMode
from mln.style import PremultipliedRgba8Image
from mln.texture import (
    AcquiredFrameInfo,
    AndroidHardwareBufferFrame,
    D3d12TextureFrame,
    DmaBufFrame,
    DxgiSharedTextureFrame,
    IoSurfaceFrame,
    MetalTextureFrame,
    OpaqueFdFrame,
    OpenGlTextureFrame,
    VulkanTextureFrame,
    WebGlTextureFrame,
    WebGpuTextureFrame,
)

__all__ = [
    "AcquiredFrame",
    "AcquiredFrameView",
    "FRAME_DEMAND_TOKEN_PACED",
    "FRAME_DEMAND_TOKEN_STILL_IMAGE",
    "FrameDemand",
    "FrameDemandFlags",
    "RenderAbandonDisposition",
    "RenderAbandonResult",
    "RenderFrameResult",
    "RenderResult",
    "RenderSession",
    "RenderSessionSnapshot",
    "RenderSessionState",
]

@final
class RenderSession:
    """A render session: what draws a map's frames into a target, on a GPU device."""

    async def detach(self) -> None:
        """Detaches the session from its map and frees its graphics objects.

        Release every acquired frame first. Pending frame demands finish as their
        target not being ready. Once the detach completes, the library no longer
        uses your graphics objects, and you can attach another session to the map.
        Release the session afterward.

        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the detach runs.
        """

    async def release(self) -> None:
        """Releases the session, detaching it first when it is attached.

        Pending frame demands finish as their target not being ready. Once the
        release completes, the library no longer uses your graphics objects, and
        you can attach another session to the map.

        A session that your graphics thread drives detaches at your next service
        of its driver work, so keep servicing it until the release completes. When
        the session isn't attached, such as while it attaches or after it fails,
        or when you release or dispose its map before that service, the release
        abandons it.

        :raises ~mln.errors.StateError: while you hold one of the session's
            acquired frames, or when the session was released.
        """

    def dispose(self) -> None:
        """Releases the session in any state, and finishes in the background.

        Use it from destructors and finalizers, and
        :meth:`~mln.render_session.RenderSession.release` elsewhere. It ends the
        session as a release does, except that it abandons a session whose frames
        you hold, which ends those frames. Keep servicing a session that your
        graphics thread drives until its driver work no longer accepts it. A
        session that was released or disposed already is left as it is.

        The methods that take the render session after a release take it until the
        teardown that this starts ends. A dispose while a release or dispose is
        pending leaves the render session to that teardown.
        """

    async def set_target(self, target: RenderTarget) -> GpuSync | None:
        """Gives the session a window, surface, or ring to render to in place of its
        target, and resizes the map to it.

        Use it to give the session a target again after
        :meth:`~mln.render_session.RenderSession.release_target`, to move it to
        another window or surface, or to give a ring new textures, such as of a
        new size. The session renders to ``target`` with the device that it
        attached with. Once the replacement completes, the session no longer uses
        the old target. A borrowed ring takes only a ring of the kind it attached
        with, with as many textures, with depth textures only when it attached
        with them, and with the same formats, final layouts, and owner. An
        exported ring takes only an exported ring of the kind it attached with,
        with as many textures, and allocates new ones of ``target``'s size.
        Release every acquired frame of a ring first.

        For a borrowed ring, the replacement completes with a
        :class:`~mln.render_target.GpuSync`: wait for it before you reuse or
        destroy the textures that the new ring doesn't have, as
        :meth:`~mln.render_session.RenderSession.release_target` says. When it
        lets go of no textures, such as after a release, the sync is
        :attr:`~mln.render_target.GpuSyncKind.CPU_COMPLETE`. The object that the
        sync names belongs to the session, as
        :meth:`~mln.render_session.RenderSession.release_target` says. For another
        target, the completion has no value.

        :raises ~mln.errors.InvalidArgumentError: when the target breaks a rule of
            its kind, when its size at the session's scale factor is too large,
            when a ring gets more or fewer textures than it attached with, when a
            borrowed ring gets depth textures but not one for each texture, or
            when an exported ring gets export kinds without its own.
        :raises ~mln.errors.StateError: when a window is minimized or has no
            client area, or while you hold one of a ring's acquired frames.
        :raises ~mln.errors.UnsupportedError: when the session renders offscreen,
            when ``target`` is offscreen, when a session that presents gets a
            ring, a borrowed ring gets anything else, or an exported ring gets
            anything else, or when no backend of this build renders to the
            target's kind.
        :raises ~mln.errors.StateError: when a window was minimized or had no
            client area when the replacement ran.
        :raises ~mln.errors.UnsupportedError: when the session's device can't
            render to ``target``, the new target needs a different color format or
            pre-rotation support than the old one, or a borrowed ring's new
            textures differ from the old ones in their formats, final layouts, or
            owner, or in having depth textures. Attach a new session instead.
        :raises ~mln.errors.FailedError: when the library can't render to the new
            target.
        """

    def service_driver_work(self) -> None:
        """Runs the session's ready graphics work on your graphics thread.

        Use it for a session that
        :attr:`~mln.render_target.RenderDriverKind.CALLER_GRAPHICS_THREAD` drives.
        Call it each time :meth:`driver_work_wake <mln.maps.Map.attach>` is
        called, even while you demand no frames, until a detach, release, or
        disposal of the session finishes. It returns once no work is ready.

        The render session belongs to the first thread that calls one of its
        thread-bound methods, until it's released: a call from another thread
        raises :class:`~mln.errors.WrongThreadError`.

        It takes the render session while a release or dispose of it is pending,
        until the teardown that it started ends.

        :raises ~mln.errors.BusyError: when called while a service of the session
            already runs on this thread, from a callback that the service runs.
        :raises ~mln.errors.StateError: when a core worker drives the session.
        :raises ~mln.errors.TargetLostError: once an abandon of the session took
            effect.
        """

    def abandon(self) -> RenderAbandonResult:
        """Stops the session right away, without running its pending graphics work.

        Use it when the target's graphics objects are going away and a detach
        can't finish first. Pending work fails as the target being lost, and
        pending frame demands finish as their target not being ready. Once the
        call returns, the library no longer uses your graphics objects, and you
        can attach another session to the map. Release the session afterward.

        Abandon keeps the session's OpenGL and WebGPU objects until the process
        exits, and reports how many it kept. Detach the session instead to free
        them.

        A session lets go of your graphics objects later when you call this on the
        thread that runs its graphics work: from a callback that the session runs
        there, once the callback returns, and for a session that your graphics
        thread drives, at your next service of its driver work.

        :raises ~mln.errors.BusyError: while a service of the session's driver
            work runs on another thread, or while a view of one of its acquired
            frames is open.
        :raises ~mln.errors.StateError: when the session was detached, abandoned,
            released, or disposed.
        """

    def get_capabilities(self) -> RenderSessionCapabilities:
        """Reads what the session supports."""

    def get_snapshot(self) -> RenderSessionSnapshot:
        """Reads the session's current state."""

    def get_failure(self) -> str:
        """Reads the message of the error that made the session fail.

        :attr:`~mln.render_session.RenderSessionSnapshot.failure` reports the
        error's kind. The message is empty while the session hasn't failed, and
        doesn't change once it fails.
        """

    def demand_frame(self, demand: FrameDemand) -> None:
        """Asks the session to render a frame.

        The frame shows the map commands that you sent before the call, except the
        changes that an open command group holds back, and the map's camera
        animations as they are at the time of the call. Demand each frame when the
        display is ready for it, so that animations move evenly. Frame pacing does
        that for you.

        You can call it once the attach call returns. While the attach runs, the
        demand waits for it to complete. Every demand finishes with one frame
        result that carries its token, which a drain of the session's frame
        results takes. A demand that doesn't force a frame replaces each pending
        demand with the same flags.

        :raises ~mln.errors.InvalidArgumentError: when the token is
            :data:`~mln.render_session.FRAME_DEMAND_TOKEN_STILL_IMAGE` or
            :data:`~mln.render_session.FRAME_DEMAND_TOKEN_PACED`, or the flags
            both force and wait for an update.
        :raises ~mln.errors.TargetLostError: when the session failed because it
            lost its target.
        :raises ~mln.errors.FailedError: when the session failed for another
            reason.
        :raises ~mln.errors.StateError: when you detached, abandoned, released, or
            disposed the session, or discarded a frame from every texture of its
            ring.
        """

    def set_frame_pacing(
        self,
        *,
        maximum_frames_per_second: int | None = None,
        view: int | None = None,
    ) -> None:
        """Paces the session's frames to the display.

        At the first display refresh after the session has something new to draw
        (or immediately when an update lands just after an active follow-up
        refresh), the library demands a frame without flags and with
        :data:`~mln.render_session.FRAME_DEMAND_TOKEN_PACED`, unless you demanded
        one first. Each call replaces the session's pacing, which
        :meth:`~mln.render_session.RenderSession.stop_frame_pacing` stops. You can
        call it once the attach call returns.

        On iOS, macOS, and tvOS, the library uses a ``CADisplayLink`` on a thread
        of its own. With a
        :meth:`view <mln.render_session.RenderSession.set_frame_pacing>`, call it
        on the main thread. The library asks the system for the frame rate limit's
        refresh rate. On iPhone, a rate above 60 needs
        ``CADisableMinimumFrameDurationOnPhone`` in the app's ``Info.plist``.

        On Android, the library uses ``AChoreographer`` on a thread of its own,
        from any thread. ``AChoreographer`` can stop while the phone's display is
        off, even while a Surface on another display, such as an Android Auto
        projection, still shows the map. The library then keeps demanding frames
        from a timer on that thread, within the frame rate limit, until vsyncs
        arrive again.

        On OpenHarmony, the library uses ``OH_NativeVSync``, from any thread.

        :param maximum_frames_per_second: The most frames per second that the
            library demands, greater than zero. It skips display refreshes to stay
            within it. By default, it can demand a frame at every refresh.
        :param view: The ``NSView*`` on macOS, or the ``UIView*`` on iOS and tvOS,
            that shows the session's frames, to pace them to its window's display
            rather than the main one. On iOS and tvOS, set the pacing again when
            the scene moves to another screen, as
            ``windowScene:didUpdateEffectiveGeometry:`` reports.
        :raises ~mln.errors.InvalidArgumentError: when the :meth:`frame rate limit
            <mln.render_session.RenderSession.set_frame_pacing>` is zero.
        :raises ~mln.errors.UnsupportedError: on the other platforms, such as
            visionOS, Linux, and Windows, where the library has no source of
            display refreshes, on macOS before 14, and for a :meth:`view
            <mln.render_session.RenderSession.set_frame_pacing>` on a platform
            other than macOS, iOS, and tvOS.
        :raises ~mln.errors.TargetLostError: when the session failed because it
            lost its target.
        :raises ~mln.errors.FailedError: when the session failed for another
            reason, on iOS, macOS, and tvOS when the system has no display to
            follow, and on Android and OpenHarmony when the system can't report
            the display's refreshes to the process.
        :raises ~mln.errors.StateError: when you attached the session with a
            redraw wake, or detached, abandoned, released, or disposed it, and for
            a :meth:`view <mln.render_session.RenderSession.set_frame_pacing>` off
            the main thread or, on iOS and tvOS, in no window.
        """

    def stop_frame_pacing(self) -> None:
        """Stops the session's frame pacing, if it has one.

        :raises ~mln.errors.TargetLostError: when the session failed because it
            lost its target.
        :raises ~mln.errors.FailedError: when the session failed for another
            reason.
        :raises ~mln.errors.StateError: when you attached the session with a
            redraw wake, or detached, abandoned, released, or disposed it.
        """

    def drain_frame_results(self) -> Sequence[RenderFrameResult]:
        """Takes the frame results that the session has queued, which are none when
        no result is queued.
        """

    def resize(self, extent: LogicalExtent) -> Awaitable[MapUpdate]:
        """Resizes the session's target and its map, and sets the map's scale factor.

        Use it when the window changes size, or moves to a display with another
        scale factor. The map keeps its loaded tiles, and draws its next frame at
        the new size and scale factor. You can call it once the attach call
        returns. While the attach runs, the resize waits for it to complete.

        An exported ring gets textures of the new size. The frames that you hold
        keep their textures, of the old size, until you release or discard them.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :raises ~mln.errors.InvalidArgumentError: when the extent has no size, its
            scale factor isn't finite and positive, or its physical size is too
            large.
        :raises ~mln.errors.UnsupportedError: when the session renders into a
            borrowed ring. Give it new textures of the new size instead.
        :raises ~mln.errors.StateError: when the session failed, or you detached,
            abandoned, released, or disposed it.
        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the resize applies.
        """

    async def release_target(self) -> GpuSync | None:
        """Lets go of the session's surface or textures, and keeps the rest of the
        session.

        Use it when the platform takes a surface away, such as when your app goes
        to the background. Release every acquired frame first. Frame demands that
        are still pending, and later ones until you give the session a new target,
        finish as their target not being ready. Once the release of a window or
        surface completes, you can destroy it. An Android or OpenHarmony window
        can go away sooner, as its target says.

        For a borrowed ring, the release completes with a
        :class:`~mln.render_target.GpuSync` of the session's producer sync kind,
        or :attr:`~mln.render_target.GpuSyncKind.CPU_COMPLETE` when the session
        has no textures since an earlier release. Wait for it before you reuse or
        destroy the textures, as you wait for an acquired frame's producer sync:
        for :attr:`~mln.render_target.GpuSyncKind.QUEUE_ORDER`, destroy them once
        work that you submit to the queue after the completion has finished. The
        session's GPU work on the textures, and its waits for the consumer syncs
        that you released its frames with, end there, so keep those syncs until
        then too. The session keeps nothing of the released textures: a texture
        that a later target gives it again is a new one, even one that you
        discarded a frame of. For another target, the completion has no value.

        The object that the sync names belongs to the session. It stays valid
        until the session's next release or replacement of its target completes,
        until a detach or release of the session completes, or until an abandon of
        it returns.

        :raises ~mln.errors.UnsupportedError: when the session renders offscreen.
        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the release runs.
        :raises ~mln.errors.FailedError: when the session can't submit its work on
            a borrowed ring's textures. It keeps them then.
        """

    async def barrier(self) -> None:
        """Ends the session's pending frame demands and waits for its earlier work.

        Frame demands that haven't started, including those that wait for a map
        update, finish as having no update.

        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the barrier runs.
        """

    async def reduce_memory_use(self) -> None:
        """Frees memory that the session's renderer can rebuild, such as caches.

        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the work runs.
        """

    async def clear_data(self) -> None:
        """Clears the data that the session's renderer holds, such as loaded tiles,
        and draws the map again.

        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the work runs.
        """

    async def dump_debug_logs(self) -> None:
        """Logs debugging information about the session's renderer.

        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the work runs.
        """

    def acquire_frame(self) -> AcquiredFrame | None:
        """Takes the newest rendered frame from the session's texture ring, if one is
        ready.

        Older frames that you haven't acquired are dropped, and the session can
        render over a frame before you acquire it. While you hold a frame in every
        texture of the ring, new frames wait until you release one. When no frame
        is ready, it succeeds with none.

        :raises ~mln.errors.UnsupportedError: when the session's capabilities lack
            :attr:`~mln.render_target.RenderSessionCapabilityFlags.FRAME_ACQUISITION`.
        :raises ~mln.errors.TargetLostError: when the session failed because it
            lost its target.
        :raises ~mln.errors.FailedError: when the session failed for another
            reason.
        :raises ~mln.errors.StateError: when you detached, abandoned, released, or
            disposed the session.
        """

    async def query_rendered_features(
        self,
        geometry: RenderedQueryGeometry,
        *,
        layer_ids: Sequence[str] = (),
        filter: Json | None = None,
    ) -> Sequence[RenderedFeature]:
        """Finds the features that the session drew in an area of the screen.

        The query reads the last frame that the session rendered. A feature that
        several layers draw appears once for each layer. The topmost layer's
        features come first, and the bottom layer's last.

        :param layer_ids: The layers to query. Without them, the query covers
            every layer.
        :param filter: A `filter
            <https://maplibre.org/maplibre-style-spec/expressions/>`_ that each
            feature must match. Without one, every feature matches.
        :raises ~mln.errors.InvalidArgumentError: when a point isn't finite, the
            line string has no points, or the filter isn't a valid filter.
        :raises ~mln.errors.StateError: when the session was detached, abandoned,
            released or disposed.
        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the query runs.
        """

    async def query_source_features(
        self,
        source_id: str,
        *,
        source_layer_ids: Sequence[str] = (),
        filter: Json | None = None,
    ) -> Sequence[SourceFeature]:
        """Finds the features of the source named ``source_id``.

        The query covers only the tiles that the source has loaded for the current
        view. A source loads tiles only while a visible layer uses it.

        :param source_layer_ids: The source layers to query. A vector source finds
            features only in the source layers named here.
        :param filter: A `filter
            <https://maplibre.org/maplibre-style-spec/expressions/>`_ that each
            feature must match. Without one, every feature matches.
        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty, or
            the filter isn't a valid filter.
        :raises ~mln.errors.StateError: when the session was detached, abandoned,
            released or disposed.
        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the query runs.
        """

    async def get_cluster_children(self, source_id: str, cluster_id: int) -> Json:
        """Reads the children of a cluster in a clustered GeoJSON source.

        ``cluster_id`` is the ``cluster_id`` property of a cluster feature. The
        result is a GeoJSON feature collection of the clusters and points that the
        cluster splits into at the next zoom level.

        The query reads the source's data from the session's most recent render
        attempt, so a change to the data shows once the session tries to render
        again.

        A cluster ID belongs to one version of the source's data. After the data
        changes, feature queries can return IDs from the earlier version until the
        source's tiles reload, and such an ID fails as not found or names a
        different cluster. Query the features again for current IDs.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.StateError: when the session was detached, abandoned,
            released or disposed.
        :raises ~mln.errors.NotFoundError: when the session's most recent render
            attempt had no source named ``source_id``, or the source has no
            cluster ``cluster_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source isn't a GeoJSON
            source with clustering turned on.
        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the query runs.
        """

    async def get_cluster_leaves(
        self,
        source_id: str,
        cluster_id: int,
        limit: int,
        offset: int,
    ) -> Json:
        """Reads the points in a cluster of a clustered GeoJSON source.

        ``cluster_id`` is the ``cluster_id`` property of a cluster feature. The
        result is a GeoJSON feature collection of the original point features. It
        skips the first ``offset`` points and then holds up to ``limit`` of them,
        so a ``limit`` of 0 gives an empty collection.

        A cluster ID can go out of date as
        :meth:`~mln.render_session.RenderSession.get_cluster_children` describes.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.StateError: when the session was detached, abandoned,
            released or disposed.
        :raises ~mln.errors.NotFoundError: when the session's most recent render
            attempt had no source named ``source_id``, or the source has no
            cluster ``cluster_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source isn't a GeoJSON
            source with clustering turned on.
        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the query runs.
        """

    async def get_cluster_expansion_zoom(self, source_id: str, cluster_id: int) -> int:
        """Reads the zoom level at which a cluster of a clustered GeoJSON source
        splits.

        ``cluster_id`` is the ``cluster_id`` property of a cluster feature. At the
        result's zoom level, the cluster splits into two or more clusters or
        points.

        A cluster ID can go out of date as
        :meth:`~mln.render_session.RenderSession.get_cluster_children` describes.

        :raises ~mln.errors.InvalidArgumentError: when ``source_id`` is empty.
        :raises ~mln.errors.StateError: when the session was detached, abandoned,
            released or disposed.
        :raises ~mln.errors.NotFoundError: when the session's most recent render
            attempt had no source named ``source_id``, or the source has no
            cluster ``cluster_id``.
        :raises ~mln.errors.InvalidArgumentError: when the source isn't a GeoJSON
            source with clustering turned on.
        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the query runs.
        """

    async def read_texture(self) -> PremultipliedRgba8Image:
        """Reads the pixels of the last frame that the session rendered, with their
        rows packed.

        :raises ~mln.errors.UnsupportedError: when the session's capabilities lack
            readback.
        :raises ~mln.errors.StateError: when the session was detached, abandoned,
            released or disposed.
        :raises ~mln.errors.StateError: when the session hasn't rendered a frame
            since it attached, resized, or changed its target.
        :raises ~mln.errors.TargetLostError: when the session loses its target
            before the readback runs.
        """

    async def __aenter__(self) -> Self:
        """Returns the render session."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Releases the render session, as :meth:`release` does, unless it was
        released already. When the block raised, a release that fails disposes of
        the render session instead, so that the block's exception propagates.
        """

class RenderAbandonDisposition(enum.IntEnum):
    """What an abandon of a render session did with its graphics objects."""

    CLEAN = 0
    QUARANTINED = 1
    """It kept some objects that it couldn't destroy safely. They stay allocated
    until the process exits.
    """

@dataclass(frozen=True, slots=True)
class RenderAbandonResult:
    """The outcome of an abandon of a render session."""

    disposition: RenderAbandonDisposition
    quarantined_resource_count: int

class RenderSessionState(enum.IntEnum):
    """Where a render session is in its life."""

    ATTACHING = 1
    ATTACHED = 2
    DETACHING = 3
    DETACHED = 4
    FAILED = 5
    ABANDONED = 6

class FrameDemandFlags(enum.IntFlag):
    """How a frame demand behaves.

    Without flags, a demand draws a frame when the map changed since the last one,
    and otherwise finishes as having no update. A session with a surface target
    shows each frame that it draws.
    """

    FORCE = 1
    """Draws a frame even when nothing changed since the last one. It can't be
    combined with :attr:`~mln.render_session.FrameDemandFlags.WAIT_FOR_UPDATE`.
    """
    WAIT_FOR_UPDATE = 2
    """When the map has nothing new to draw, waits for its next update instead of
    finishing as having no update.
    """

@dataclass(frozen=True, slots=True)
class FrameDemand:
    """A demand for one frame."""

    flags: FrameDemandFlags
    token: int
    """A value of your choice that the demand's frame result carries, other than
    :data:`~mln.render_session.FRAME_DEMAND_TOKEN_STILL_IMAGE` and
    :data:`~mln.render_session.FRAME_DEMAND_TOKEN_PACED`.
    """

class RenderResult(enum.IntEnum):
    """How a frame demand finished."""

    RENDERED = 0
    NO_UPDATE = 1
    """The map had nothing new to draw."""
    TARGET_NOT_READY = 2
    """The target couldn't take a frame, such as while a window is hidden or
    destroyed, or after a release of the session's target. Demand a frame again
    later.
    """
    SUPERSEDED = 3
    """A later demand with the same flags replaced this one."""
    FAILED = 4
    """The session failed, and its failure says why. Once a release of the session
    completes, you can attach a new session.
    """

@dataclass(frozen=True, slots=True)
class RenderFrameResult:
    """How one frame demand finished."""

    disposition: RenderResult
    token: int
    """The token of your demand, :data:`~mln.render_session.FRAME_DEMAND_TOKEN_PACED`
    for a demand of the session's frame pacing, or
    :data:`~mln.render_session.FRAME_DEMAND_TOKEN_STILL_IMAGE` for the session's
    demand of a still image.
    """
    map_update_generation: int
    """The map update that a rendered frame shows. The frame includes a command's
    change when this is at least the command's
    :attr:`~mln.maps.MapUpdate.render_update_generation`.
    """
    generation: int
    frame_generation: int
    needs_repaint: bool
    view: MapView | None
    """The camera and extent that a rendered frame shows. None for a demand that
    rendered nothing.
    """
    frame_projection: FrameProjection | None
    """Where a rendered frame drew the map, for drawing into its frame with depth.
    None for a demand that rendered nothing.
    """
    mode: RenderMode

@dataclass(frozen=True, slots=True)
class RenderSessionSnapshot:
    """The state of a render session at one moment."""

    state: RenderSessionState
    extent: LogicalExtent
    """The target's logical size, and the map's scale factor."""
    generation: int
    frame_generation: int
    acquired_frame_count: int
    failure: ErrorKind | None
    """Why the session failed: a lost target, or a failure for another reason. None
    until it fails.
    """
    has_target: bool
    """Whether the session is attached and has a target to render to. It's false from
    when :meth:`~mln.render_session.RenderSession.release_target` completes until
    you give the session a new target.
    """

@final
class AcquiredFrame:
    """A rendered frame that you hold to read or show.

    The frame's texture stays the session's: the session renders into it again
    once you give the frame back with
    :meth:`~mln.render_session.AcquiredFrame.release`, or never again until the
    ring's release with :meth:`~mln.render_session.AcquiredFrame.discard`.
    Dropping a frame that you neither released nor discarded discards it.
    """

    def get_result(self) -> RenderFrameResult:
        """Reads the frame result of the frame.

        It succeeds whatever the session's state.

        :raises ~mln.errors.StateError: when you released or discarded the frame.
        """

    def get_producer_sync(self) -> GpuSync:
        """Reads what to wait for before you read the frame's texture.

        The object that the sync names belongs to the session. It stays valid
        until you release or discard the frame, or the session is abandoned or
        disposed. A view from :meth:`~mln.render_session.AcquiredFrame.view_begin`
        keeps it valid until the view ends.

        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def release(self, consumer_completion: GpuSync) -> None:
        """Gives the frame back to the session once you're done reading it.

        ``consumer_completion`` says when your GPU work on the texture, and on its
        depth texture, finishes. Pass
        :attr:`~mln.render_target.GpuSyncKind.CPU_COMPLETE` when that work has
        already finished, or a :attr:`~mln.render_target.GpuSyncKind.SYNC_FD` of
        -1, which Vulkan exports for a semaphore that is already signaled. The
        session waits for that point before it renders into the textures again. If
        that wait fails, such as for an OpenGL fence outside the session's share
        group, the session fails.

        Once the release succeeds, the session owns the sync file descriptor or
        the OpenGL fence that ``consumer_completion`` names. After a failure, they
        stay yours.

        A call that succeeds ends the acquired frame: a later call on it raises
        :class:`~mln.errors.StateError`. After a failure, you can call it again.

        :raises ~mln.errors.InvalidArgumentError: when ``consumer_completion``
            names no object of a kind that names one, or a sync file that is
            neither a file descriptor nor -1.
        :raises ~mln.errors.BusyError: while a view of the frame is open.
        :raises ~mln.errors.UnsupportedError: when
            :attr:`~mln.render_target.RenderSessionCapabilities.consumer_sync_kinds`
            lacks the kind of ``consumer_completion``.
        """

    def discard(self) -> None:
        """Gives up the frame without saying when your GPU stops reading it.

        Because your GPU may still read the frame's texture, the session never
        renders into that texture again, even when
        :meth:`~mln.render_session.RenderSession.set_target` gives it the texture
        again, until :meth:`~mln.render_session.RenderSession.release_target`
        releases the ring. A view that is open on the frame keeps the frame's sync
        objects in place until it ends.

        A call that succeeds ends the acquired frame: a later call on it raises
        :class:`~mln.errors.StateError`. After a failure, you can call it again.

        :raises ~mln.errors.StateError: when you released or discarded the frame.
        """

    def view_begin(self) -> AcquiredFrameView:
        """Keeps the frame's texture and sync objects in place while you use them.

        Until the view ends, :meth:`~mln.render_session.AcquiredFrame.release` and
        :meth:`~mln.render_session.RenderSession.abandon` fail as busy, and a
        disposal of the session keeps the frame's objects.

        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        :raises ~mln.errors.StateError: when you released or discarded the frame.
        """

    def get_info(self) -> AcquiredFrameInfo:
        """Reads the size, scale factor, and ring slot of the frame's texture.

        It succeeds until you release or discard the frame, whatever the session's
        state.

        :raises ~mln.errors.UnsupportedError: when the frame has no texture.
        """

    def get_metal_texture(self) -> MetalTextureFrame:
        """Gets the Metal texture of the frame.

        It gets a borrowed ring's texture, or an exported ring's on a Metal
        device: the texture of the IOSurface that
        :meth:`~mln.render_session.AcquiredFrame.get_io_surface` gets, and the
        frame's depth texture with :meth:`keep_depth <mln.maps.Map.attach>`. Wait
        for :meth:`~mln.render_session.AcquiredFrame.get_producer_sync` before you
        use them.

        The texture and device stay valid until you release or discard the frame,
        or the session is abandoned or disposed. A view from
        :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps them valid
        until it ends.

        Only on iOS, macOS, tvOS and visionOS. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the frame's texture is of a
            different render backend.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_vulkan_texture(self) -> VulkanTextureFrame:
        """Gets the Vulkan image of the frame.

        It gets a borrowed ring's image, or an exported ring's on a Vulkan device:
        the image whose memory the ring shares, and the frame's depth image with
        :meth:`keep_depth <mln.maps.Map.attach>`. A borrowed ring's frame leaves
        them with the queue family that its
        :class:`~mln.render_target.VulkanImageOwner` names. An exported ring's
        frame releases them to ``VK_QUEUE_FAMILY_FOREIGN_EXT`` for Android
        hardware buffers, and for dmabufs on a device with
        ``VK_EXT_queue_family_foreign``, and to ``VK_QUEUE_FAMILY_EXTERNAL``
        otherwise. Acquire them from that queue family. Wait for
        :meth:`~mln.render_session.AcquiredFrame.get_producer_sync` before you use
        them.

        The image, view, and device stay valid until you release or discard the
        frame, or the session is abandoned or disposed. A view from
        :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps them valid
        until it ends.

        Only on Android, FreeBSD, Linux, macOS, OpenHarmony and Windows.
        Elsewhere, it raises :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the frame's texture is of a
            different render backend.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_open_gl_texture(self) -> OpenGlTextureFrame:
        """Gets the OpenGL texture of the frame.

        It gets a borrowed ring's texture, or an exported ring's on an OpenGL
        device whose shared memory stays bound as an OpenGL texture while acquired
        (a dmabuf or an Android hardware buffer), and the frame's depth texture
        with :meth:`keep_depth <mln.maps.Map.attach>`, in the device's share
        group. An exported ring's textures hold the frame upside down from
        OpenGL's rows, top row first, as the exported buffer's readers take it, so
        negate clip y to draw into them. Wait for
        :meth:`~mln.render_session.AcquiredFrame.get_producer_sync` before you use
        them.

        The textures stay valid until you release or discard the frame, or the
        session is abandoned or disposed. A view from
        :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps them valid
        until it ends.

        :raises ~mln.errors.UnsupportedError: when the frame's texture is of a
            different render backend, or for a DXGI exported ring on Windows: read
            it with
            :meth:`~mln.render_session.AcquiredFrame.get_dxgi_shared_texture`
            instead.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_web_gl_texture(self) -> WebGlTextureFrame:
        """Gets the WebGL2 texture of the frame.

        The web objects stay valid until you release or discard the frame, or the
        session is abandoned or disposed. Don't release them. A view from
        :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps them valid
        until it ends.

        Only on the web. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the frame isn't of a WebGL2
            device.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_web_gpu_texture(self) -> WebGpuTextureFrame:
        """Gets the WebGPU texture of the frame.

        Only on the web. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: in every build: the library can't
            lend a WebGPU frame's texture yet.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_io_surface(self) -> IoSurfaceFrame:
        """Gets the IOSurface of an exported ring's frame.

        Wait for :meth:`~mln.render_session.AcquiredFrame.get_producer_sync`
        before you read the surface. Once you release or discard the frame, the
        session may render into the surface again. For an API that takes a
        ``CVPixelBuffer``, wrap the surface with
        ``CVPixelBufferCreateWithIOSurface``. A reference that you take with
        ``CFRetain``, or a pixel buffer that wraps the surface, keeps the
        surface's memory, but not its contents.

        The surface stays valid until you release or discard the frame, or the
        session is abandoned or disposed. A view from
        :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps it valid until
        it ends.

        Only on iOS, macOS, tvOS and visionOS. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the session's ring shares its
            textures in another way.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_dma_buf(self) -> DmaBufFrame:
        """Gets the dmabuf of an exported ring's frame.

        Wait for :meth:`~mln.render_session.AcquiredFrame.get_producer_sync`
        before you read the buffer. Once you release or discard the frame, the
        session may render into the buffer again. You can map a buffer with
        ``DRM_FORMAT_MOD_LINEAR``, which has one plane, with ``mmap``, and bracket
        your reads with ``DMA_BUF_IOCTL_SYNC``.

        The session owns the planes' file descriptors, so don't close them. They
        stay valid until you release or discard the frame, or the session is
        abandoned or disposed, and a view from
        :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps them valid
        until it ends. To keep the buffer after you release the frame, duplicate
        each file descriptor with ``dup``. A duplicate keeps the buffer's memory,
        but not its contents.

        Only on FreeBSD and Linux. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the session's ring shares its
            textures in another way.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_android_hardware_buffer(self) -> AndroidHardwareBufferFrame:
        """Gets the Android hardware buffer of an exported ring's frame.

        Wait for :meth:`~mln.render_session.AcquiredFrame.get_producer_sync`
        before you read the buffer. Once you release or discard the frame, the
        session may render into the buffer again. A reference that you take with
        ``AHardwareBuffer_acquire`` keeps the buffer's memory, but not its
        contents.

        The buffer stays valid until you release or discard the frame, or the
        session is abandoned or disposed. A view from
        :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps it valid until
        it ends.

        Only on Android. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the session's ring shares its
            textures in another way.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_d3d12_texture(self) -> D3d12TextureFrame:
        """Gets the D3D12 texture of the frame.

        It gets a borrowed ring's texture, or an exported ring's on a D3D12
        device: the resource whose memory the ring shares, and the frame's depth
        resource with :meth:`keep_depth <mln.maps.Map.attach>`. Wait for
        :meth:`~mln.render_session.AcquiredFrame.get_producer_sync` before you use
        them.

        The resources and device stay valid until you release or discard the
        frame, or the session is abandoned or disposed. A view from
        :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps them valid
        until it ends.

        Only on Windows. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the frame isn't of a D3D12
            device.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_dxgi_shared_texture(self) -> DxgiSharedTextureFrame:
        """Gets the DXGI shared texture of an exported ring's frame.

        Wait for :meth:`~mln.render_session.AcquiredFrame.get_producer_sync`
        before you read the texture. Once you release or discard the frame, the
        session may render into the texture again. Open the handle with
        ``ID3D11Device1::OpenSharedResource1`` or
        ``ID3D12Device::OpenSharedHandle``. A texture that you open keeps its
        memory, but not its contents.

        The session owns the handle, so don't close it. It stays valid until you
        release or discard the frame, or the session is abandoned or disposed, and
        a view from :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps it
        valid until it ends. To keep the handle after you release the frame,
        duplicate it with ``DuplicateHandle``.

        Only on Windows. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the session's ring shares its
            textures in another way.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

    def get_opaque_fd(self) -> OpaqueFdFrame:
        """Gets the memory of an exported ring's frame, as an opaque file descriptor.

        Wait for :meth:`~mln.render_session.AcquiredFrame.get_producer_sync`
        before you read the image. Once you release or discard the frame, the
        session may render into the image again.

        The session owns the file descriptors, so don't close them. They stay
        valid until you release or discard the frame, or the session is abandoned
        or disposed, and a view from
        :meth:`~mln.render_session.AcquiredFrame.view_begin` keeps them valid
        until it ends. An import takes the descriptor, so import a duplicate from
        ``dup``. Memory that you import keeps the image's memory, but not its
        contents.

        Only on Android, FreeBSD, Linux and OpenHarmony. Elsewhere, it raises
        :class:`~mln.errors.UnsupportedError`.

        :raises ~mln.errors.UnsupportedError: when the session's ring shares its
            textures in another way.
        :raises ~mln.errors.TargetLostError: when the session failed, or you
            detached, abandoned, or disposed it.
        """

@final
class AcquiredFrameView:
    """A view that keeps an acquired frame's texture and sync objects in place until
    it ends.
    """

    def close(self) -> None:
        """Ends the acquired frame view now, rather than once it's collected. A later
        call on it raises :class:`~mln.errors.StateError`, and closing it again
        does nothing. Once the frame's last view ends,
        :meth:`~mln.render_session.AcquiredFrame.release` and
        :meth:`~mln.render_session.RenderSession.abandon` no longer fail as busy,
        and a frame that you discarded while a view was open returns to its
        session.
        """

    def __enter__(self) -> Self:
        """Returns the acquired frame view."""

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Ends the acquired frame view, as :meth:`close` does."""

FRAME_DEMAND_TOKEN_STILL_IMAGE: Final[int]
"""The token of the frame results of the demand that a session holds for a still
image of its map, which says how that demand runs. Your own demands can't use it.
"""

FRAME_DEMAND_TOKEN_PACED: Final[int]
"""The token of the frame results of the demands of a session's frame pacing, which
:meth:`~mln.render_session.RenderSession.set_frame_pacing` sets. Your own demands
can't use it.
"""

# ---- mln.render_target ----

"""The targets that render sessions render into, and the options, capabilities,
graphics contexts, and GPU synchronization that they share.
"""

import enum
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Final, NewType

from mln.maps import LogicalExtent, LogicalSize

__all__ = [
    "AndroidWindowTarget",
    "D3d12BorrowedTexture",
    "D3d12BorrowedTexturesTarget",
    "D3d12CompositionKind",
    "D3d12CompositionTarget",
    "DepthStencilFormats",
    "DmaBufFormat",
    "EglContextDescriptor",
    "ExportedRingTarget",
    "GpuExportKind",
    "GpuExportKinds",
    "GpuSync",
    "GpuSyncKind",
    "GpuSyncKinds",
    "MetalBorrowedTexture",
    "MetalBorrowedTexturesTarget",
    "MetalLayerTarget",
    "OffscreenTarget",
    "OhosWindowTarget",
    "OpenGlBorrowedTexture",
    "OpenGlBorrowedTexturesTarget",
    "OpenGlClientApi",
    "OpenGlContextProviders",
    "OpenGlSurfaceTarget",
    "PhysicalSize",
    "RenderBackend",
    "RenderBackends",
    "RenderDriverKind",
    "RenderSessionCapabilities",
    "RenderSessionCapabilityFlags",
    "RenderTarget",
    "RenderTargetKinds",
    "TEXTURE_RING_MAX_DEPTH",
    "VulkanBorrowedTexture",
    "VulkanBorrowedTexturesTarget",
    "VulkanImageOwner",
    "VulkanNonDispatchableHandle",
    "VulkanSurfaceTarget",
    "WaylandSurfaceTarget",
    "WebCanvasTarget",
    "WebGlBorrowedTexture",
    "WebGlBorrowedTexturesTarget",
    "WebGlContextDescriptor",
    "WebGpuBorrowedTexture",
    "WebGpuBorrowedTexturesTarget",
    "WglContextDescriptor",
    "Win32WindowTarget",
    "XlibWindowTarget",
    "compute_physical_size",
    "open_gl_supported_context_providers",
    "supported_render_backends",
]

VulkanNonDispatchableHandle = NewType("VulkanNonDispatchableHandle", int)
"""A Vulkan non-dispatchable handle, such as a ``VkImage``, as an integer. It is
never ``VK_NULL_HANDLE`` (0), which names none where a handle is optional.
"""

@dataclass(frozen=True, slots=True)
class PhysicalSize:
    """A size in physical pixels."""

    width: int
    height: int

class RenderBackend(enum.IntEnum):
    """A render backend."""

    METAL = 1
    VULKAN = 2
    OPEN_GL = 3
    WEB_GPU = 4
    D3D12 = 5
    """D3D12, on Windows. It compiles its shaders at run time with DXC, which your
    app ships: ``dxcompiler.dll``, 1.8.2502 or later, beside your app's executable
    or in another directory of the DLL search path, which doesn't take the
    library's own directory. Without it, the library renders on another backend.
    """

class RenderBackends(enum.IntFlag):
    """A set of render backends."""

    METAL = 1
    VULKAN = 2
    OPEN_GL = 4
    WEB_GPU = 8
    D3D12 = 16
    """D3D12, on Windows. It compiles its shaders at run time with DXC, which your
    app ships: ``dxcompiler.dll``, 1.8.2502 or later, beside your app's executable
    or in another directory of the DLL search path, which doesn't take the
    library's own directory. Without it, the library renders on another backend.
    """

class RenderDriverKind(enum.IntEnum):
    """The thread that runs a render session's graphics work."""

    CORE_WORKER = 1
    """A library thread."""
    CALLER_GRAPHICS_THREAD = 2
    """Your thread, when it services the session's driver work."""

class RenderSessionCapabilityFlags(enum.IntFlag):
    """What a render session can do."""

    FRAME_ACQUISITION = 1
    """Acquiring the frames that it renders."""
    READBACK = 2
    """Copying its texture to memory."""
    PRESENTATION = 4
    """Showing frames on a surface."""

class GpuSyncKind(enum.IntEnum):
    """How one side waits for the other's GPU work on a shared texture.

    A sync file descriptor or an OpenGL fence signals once, so a release of an
    acquired frame that succeeds takes the one you pass. A Vulkan timeline
    semaphore, Metal shared event, or D3D12 fence counts up with each frame, so
    the one you pass stays yours. Keep it valid until a detach or release of the
    session completes.
    """

    CPU_COMPLETE = 0
    """The work has already finished, so there is nothing to wait for."""
    OPEN_GL_FENCE = 1
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a ``GLsync`` in the
    session's share group.
    """
    QUEUE_ORDER = 2
    """The work was submitted to the queue that both sides share, so work submitted
    to that queue later runs after it.
    """
    VULKAN_TIMELINE_SEMAPHORE = 3
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a ``VkSemaphore``.
    Wait until it reaches the :attr:`value <mln.render_target.GpuSync.value>`.
    """
    SYNC_FD = 4
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a sync file
    descriptor. A descriptor of -1, as Vulkan exports for a semaphore that has
    already signaled, counts as
    :attr:`~mln.render_target.GpuSyncKind.CPU_COMPLETE`.
    """
    METAL_SHARED_EVENT = 5
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is an
    ``MTLSharedEvent``. Wait until it reaches the
    :attr:`value <mln.render_target.GpuSync.value>`.
    """
    D3D12_FENCE = 6
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a shared Windows
    handle to an ``ID3D12Fence``. Wait until it reaches the
    :attr:`value <mln.render_target.GpuSync.value>`.
    """

class GpuSyncKinds(enum.IntFlag):
    """A set of GPU sync kinds."""

    CPU_COMPLETE = 1
    """The work has already finished, so there is nothing to wait for."""
    OPEN_GL_FENCE = 2
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a ``GLsync`` in the
    session's share group.
    """
    QUEUE_ORDER = 4
    """The work was submitted to the queue that both sides share, so work submitted
    to that queue later runs after it.
    """
    VULKAN_TIMELINE_SEMAPHORE = 8
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a ``VkSemaphore``.
    Wait until it reaches the :attr:`value <mln.render_target.GpuSync.value>`.
    """
    SYNC_FD = 16
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a sync file
    descriptor. A descriptor of -1, as Vulkan exports for a semaphore that has
    already signaled, counts as
    :attr:`~mln.render_target.GpuSyncKind.CPU_COMPLETE`.
    """
    METAL_SHARED_EVENT = 32
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is an
    ``MTLSharedEvent``. Wait until it reaches the
    :attr:`value <mln.render_target.GpuSync.value>`.
    """
    D3D12_FENCE = 64
    """The :attr:`handle <mln.render_target.GpuSync.handle>` is a shared Windows
    handle to an ``ID3D12Fence``. Wait until it reaches the
    :attr:`value <mln.render_target.GpuSync.value>`.
    """

@dataclass(frozen=True, slots=True)
class RenderSessionCapabilities:
    """What an attached render session supports."""

    driver: RenderDriverKind
    texture_ring_depth: int
    """How many textures the session's texture ring has."""
    flags: RenderSessionCapabilityFlags
    producer_sync_kind: GpuSyncKind
    """The kind of :class:`~mln.render_target.GpuSync` that an acquired frame's
    producer sync reports.
    """
    consumer_sync_kinds: GpuSyncKinds
    """The kinds of :class:`~mln.render_target.GpuSync` that a release of an acquired
    frame accepts. They depend on the target and on what the device supports.
    """
    export_kind: GpuExportKind
    """How an exported ring shares its textures, which says which getter gets an
    acquired frame's texture, or :attr:`~mln.render_target.GpuExportKind.NONE` for
    another target.
    """

@dataclass(frozen=True, slots=True)
class GpuSync:
    """A point in GPU work that the other side waits for before using a texture."""

    kind: GpuSyncKind
    handle: int
    """The object to wait on, for the kinds that name one."""
    value: int

class DepthStencilFormats(enum.IntFlag):
    """A set of formats of depth and stencil textures."""

    DEPTH24_STENCIL8 = 1
    """24-bit normalized depth and 8-bit stencil: ``VK_FORMAT_D24_UNORM_S8_UINT``,
    ``MTLPixelFormatDepth24Unorm_Stencil8``, ``GL_DEPTH24_STENCIL8``, or
    ``WGPUTextureFormat_Depth24PlusStencil8`` (``depth24plus-stencil8``).
    """
    DEPTH32_FLOAT_STENCIL8 = 2
    """32-bit float depth and 8-bit stencil: ``VK_FORMAT_D32_SFLOAT_S8_UINT``,
    ``MTLPixelFormatDepth32Float_Stencil8``, ``GL_DEPTH32F_STENCIL8``, or
    ``WGPUTextureFormat_Depth32FloatStencil8`` (``depth32float-stencil8``).
    """

class RenderTargetKinds(enum.IntFlag):
    """A set of kinds of :data:`render targets <mln.render_target.RenderTarget>`,
    each the bit of its kind's value less one.
    """

    OFFSCREEN = 1
    METAL_LAYER = 2
    WIN32_WINDOW = 4
    XLIB_WINDOW = 8
    WAYLAND_SURFACE = 16
    ANDROID_WINDOW = 32
    OHOS_WINDOW = 64
    VULKAN_SURFACE = 512
    OPEN_GL_SURFACE = 1024
    METAL_BORROWED_TEXTURES = 2048
    VULKAN_BORROWED_TEXTURES = 4096
    OPEN_GL_BORROWED_TEXTURES = 8192
    WEB_GPU_BORROWED_TEXTURES = 16384
    EXPORTED_RING = 32768
    WEB_CANVAS = 65536
    D3D12_BORROWED_TEXTURES = 131072
    D3D12_COMPOSITION = 262144
    WEB_GL_BORROWED_TEXTURES = 524288

class OpenGlClientApi(enum.IntEnum):
    """The OpenGL API that a context renders with."""

    UNSPECIFIED = 0
    GL = 1
    GLES = 2

class OpenGlContextProviders(enum.IntFlag):
    """A set of platform APIs that provide OpenGL contexts."""

    WGL = 1
    EGL = 2
    WEB_GL = 4

@dataclass(frozen=True, slots=True)
class WglContextDescriptor:
    """Your WGL context, which each session's context shares objects with."""

    device_context: int
    """An ``HDC`` with the pixel format of
    :attr:`~mln.render_target.WglContextDescriptor.share_context`.
    """
    share_context: int
    """Your ``HGLRC``."""
    get_proc_address: int | None
    """Your ``wglGetProcAddress``, or none to use the system's."""

@dataclass(frozen=True, slots=True)
class EglContextDescriptor:
    """Your EGL context, which each session's context shares objects with.

    Each session makes its context on ``display`` with ``config`` and the client
    API and version of
    :attr:`~mln.render_target.EglContextDescriptor.share_context`.
    """

    display: int
    """An ``EGLDisplay``, which you initialized."""
    config: int
    """The ``EGLConfig`` of
    :attr:`~mln.render_target.EglContextDescriptor.share_context`.
    """
    share_context: int
    """Your ``EGLContext``."""
    get_proc_address: int | None
    """Your ``eglGetProcAddress``, or none to use the system's."""

@dataclass(frozen=True, slots=True)
class WebGlContextDescriptor:
    """The WebGL2 context that an OpenGL device wraps."""

    context: int
    """Your ``WebGL2RenderingContext``."""

class GpuExportKind(enum.IntEnum):
    """A way to share a texture's memory with another API or process."""

    NONE = 0
    """The texture isn't shared."""
    IO_SURFACE = 1
    """An ``IOSurfaceRef``."""
    DMA_BUF = 2
    """A Linux dmabuf, as file descriptors with a DRM format and modifier."""
    ANDROID_HARDWARE_BUFFER = 3
    """An ``AHardwareBuffer*``."""
    DXGI_SHARED_HANDLE = 4
    """A DXGI shared texture's NT handle."""
    OPAQUE_FD = 5
    """A Vulkan or OpenGL opaque memory file descriptor."""

class GpuExportKinds(enum.IntFlag):
    """A set of ways to share a texture's memory."""

    IO_SURFACE = 1
    """An ``IOSurfaceRef``."""
    DMA_BUF = 2
    """A Linux dmabuf, as file descriptors with a DRM format and modifier."""
    ANDROID_HARDWARE_BUFFER = 4
    """An ``AHardwareBuffer*``."""
    DXGI_SHARED_HANDLE = 8
    """A DXGI shared texture's NT handle."""
    OPAQUE_FD = 16
    """A Vulkan or OpenGL opaque memory file descriptor."""

type RenderTarget = (
    OffscreenTarget
    | MetalLayerTarget
    | Win32WindowTarget
    | XlibWindowTarget
    | WaylandSurfaceTarget
    | AndroidWindowTarget
    | OhosWindowTarget
    | VulkanSurfaceTarget
    | OpenGlSurfaceTarget
    | MetalBorrowedTexturesTarget
    | VulkanBorrowedTexturesTarget
    | OpenGlBorrowedTexturesTarget
    | WebGpuBorrowedTexturesTarget
    | ExportedRingTarget
    | WebCanvasTarget
    | D3d12BorrowedTexturesTarget
    | D3d12CompositionTarget
    | WebGlBorrowedTexturesTarget
)
"""What a render session renders into: one kind of target, and its descriptor.

Every target has a size in logical pixels, which sets the map's size. The session
renders it at the map's scale factor. A borrowed or exported ring hands each frame
to you: acquire it from the session, and release it with your GPU's
synchronization once you have read it.

The session uses the objects that the descriptor names until a replacement or
release of the target completes, a detach or release of the session completes, or
an abandon of it returns, except as a kind's descriptor says. A window target
presents without waiting for the display, so demand at most one frame per display
refresh.

- :class:`OffscreenTarget`: An image that the session allocates, and that you read
  back.
- :class:`MetalLayerTarget`: A ``CAMetalLayer``. Only on iOS, macOS, tvOS and
  visionOS.
- :class:`Win32WindowTarget`: A Win32 window. Only on Windows.
- :class:`XlibWindowTarget`: An X11 window, through Xlib. Only on FreeBSD and
  Linux.
- :class:`WaylandSurfaceTarget`: A Wayland surface. Only on FreeBSD and Linux.
- :class:`AndroidWindowTarget`: An Android ``ANativeWindow``. Only on Android.
- :class:`OhosWindowTarget`: An OpenHarmony ``OHNativeWindow``. Only on
  OpenHarmony.
- :class:`VulkanSurfaceTarget`: A ``VkSurfaceKHR`` on the instance of a Vulkan
  device. Only on Android, FreeBSD, Linux, macOS, OpenHarmony and Windows.
- :class:`OpenGlSurfaceTarget`: An ``EGLSurface`` or ``HDC`` for the context that
  an OpenGL device wraps.
- :class:`MetalBorrowedTexturesTarget`: A ring of your Metal textures. Only on
  iOS, macOS, tvOS and visionOS.
- :class:`VulkanBorrowedTexturesTarget`: A ring of your Vulkan images. Only on
  Android, FreeBSD, Linux, macOS, OpenHarmony and Windows.
- :class:`OpenGlBorrowedTexturesTarget`: A ring of your OpenGL textures.
- :class:`WebGpuBorrowedTexturesTarget`: A ring of your WebGPU textures. Only on
  the web.
- :class:`ExportedRingTarget`: A ring of textures that the session allocates and
  shares with you.
- :class:`WebCanvasTarget`: A canvas to present to, with the device's backend.
  Only on the web.
- :class:`D3d12BorrowedTexturesTarget`: A ring of your D3D12 textures. Only on
  Windows.
- :class:`D3d12CompositionTarget`: A DirectComposition visual or XAML
  ``SwapChainPanel`` that shows a D3D12 swap chain. Only on Windows.
- :class:`WebGlBorrowedTexturesTarget`: A ring of your WebGL2 textures. Only on
  the web.
"""

@dataclass(frozen=True, slots=True)
class OffscreenTarget:
    """An image that the session allocates and renders at the map's scale factor,
    which you read back from the session.
    """

    logical_size: LogicalSize

@dataclass(frozen=True, slots=True)
class MetalLayerTarget:
    """A ``CAMetalLayer`` to present to.

    The session sets the layer's device, pixel format, and drawable size.
    """

    logical_size: LogicalSize
    layer: int
    """Your ``CAMetalLayer*``."""

@dataclass(frozen=True, slots=True)
class Win32WindowTarget:
    """A Win32 window to present to.

    On an OpenGL device, the session sets the window's pixel format, so don't set
    one yourself. While the window is minimized, frame demands finish without a
    frame, as the target isn't ready.
    """

    logical_size: LogicalSize
    window: int
    """Your ``HWND``."""

@dataclass(frozen=True, slots=True)
class XlibWindowTarget:
    """An X11 window to present to, through Xlib.

    Keep the display connected until the session's detach completes.
    """

    logical_size: LogicalSize
    display: int
    """Your ``Display*``."""
    window: int
    """Your ``Window``, on ``display``."""

@dataclass(frozen=True, slots=True)
class WaylandSurfaceTarget:
    """A Wayland surface to present to.

    Keep the display connected until the session's detach completes. On an OpenGL
    device, if you also use EGL on the display, initialize it before you attach.
    """

    logical_size: LogicalSize
    display: int
    """Your ``wl_display*``."""
    surface: int
    """Your ``wl_surface*``, on ``display``."""

@dataclass(frozen=True, slots=True)
class AndroidWindowTarget:
    """An Android window to present to.

    The session takes its own reference to the window, so you can release yours
    once the call returns. When the platform destroys the window, such as in
    ``SurfaceHolder.Callback.surfaceDestroyed``, release the session's target, or
    give the session another window, without waiting for that to complete. A frame
    to the destroyed window finishes as not ready, or as rendered if the window
    went away while the frame was presenting.
    """

    logical_size: LogicalSize
    window: int
    """Your ``ANativeWindow*``."""

@dataclass(frozen=True, slots=True)
class OhosWindowTarget:
    """An OpenHarmony window to present to.

    The session takes its own reference to the window, so you can release yours
    once the call returns. When the platform destroys the window, such as in an
    ``XComponent``'s ``onSurfaceDestroyed`` callback, release the target or give
    the session another window without waiting, as for an Android window.
    """

    logical_size: LogicalSize
    window: int
    """Your ``OHNativeWindow*``."""

@dataclass(frozen=True, slots=True)
class WebCanvasTarget:
    """A canvas to present to.

    The session makes the canvas's "webgpu" or "webgl2" context with the device's
    backend, and sets the canvas's size to
    :attr:`~mln.render_target.WebCanvasTarget.logical_size` at the map's scale
    factor. Attached without a device, it renders with the build's backend: a
    WebGPU build asks the browser for a device, and attaches once it has one. For
    an OpenGL device that wraps your WebGL2 context, the canvas must be the
    context's own.

    When the browser loses a WebGPU session's device, the session fails as its
    target is lost, and once you release it, you can attach a new session to the
    canvas. After Chromium's GPU process restarts, though, an ``OffscreenCanvas``
    in a Web Worker shows no new frames, and the worker gets no more animation
    frames: the page has to load again.
    """

    logical_size: LogicalSize
    canvas: int
    """An ``OffscreenCanvas``, such as one from
    ``HTMLCanvasElement.transferControlToOffscreen()`` that you posted to the
    library's Web Worker, or an ``HTMLCanvasElement`` when the library runs on the
    page's thread.
    """
    format: str | None
    """For a WebGPU device, the ``GPUTextureFormat`` to configure the canvas with,
    such as ``bgra8unorm``. Without one, the canvas takes the format that the
    device's adapter prefers.
    """

@dataclass(frozen=True, slots=True)
class VulkanSurfaceTarget:
    """Your Vulkan surface to present to.

    Make it with the instance of the Vulkan device that you attach on. The
    device's queue family must support presenting to the surface. The session
    creates the swapchain, and destroys it but not the surface.
    """

    logical_size: LogicalSize
    surface: VulkanNonDispatchableHandle
    """Your ``VkSurfaceKHR``."""

@dataclass(frozen=True, slots=True)
class OpenGlSurfaceTarget:
    """Your OpenGL surface to present to, with the context that the OpenGL device you
    attach on wraps.

    The session makes its context current on the surface for each frame, and swaps
    the surface's buffers to present.
    """

    logical_size: LogicalSize
    surface: int
    """Your ``EGLSurface`` on the context's display, with its config, or your ``HDC``
    with the context's pixel format.
    """

@dataclass(frozen=True, slots=True)
class MetalBorrowedTexture:
    """A Metal texture of a borrowed ring."""

    texture: int
    """Your ``MTLTexture``."""

@dataclass(frozen=True, slots=True)
class MetalBorrowedTexturesTarget:
    """A ring of your Metal textures to render into, on the Metal device that you
    attach on.

    :attr:`~mln.render_target.MetalBorrowedTexturesTarget.physical_width` and
    :attr:`~mln.render_target.MetalBorrowedTexturesTarget.physical_height` give
    the textures' size in pixels, which is usually
    :attr:`~mln.render_target.MetalBorrowedTexturesTarget.logical_size` times the
    map's scale factor. The textures must all have that size, the device's
    ``MTLDevice``, one pixel format, one sample, and
    ``MTLTextureUsageRenderTarget``. The ring holds up to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct textures.

    Give the ring
    :attr:`~mln.render_target.MetalBorrowedTexturesTarget.depth_textures` to draw
    into each frame depth-tested against the map, as a frame's projection says:
    one for each of ``textures``, at the same index, or none. Each frame clears
    the one at its slot, renders the map's depth and stencil into it, and stores
    them. They must have the size of ``textures``, one of the depth and stencil
    pixel formats that the device's capabilities report, one sample,
    ``MTLTextureUsageRenderTarget``, and a storage mode other than
    ``MTLStorageModeMemoryless``.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[MetalBorrowedTexture]
    depth_textures: Sequence[MetalBorrowedTexture]

@dataclass(frozen=True, slots=True)
class VulkanBorrowedTexture:
    """A Vulkan image of a borrowed ring."""

    image: VulkanNonDispatchableHandle
    """Your ``VkImage``."""
    image_view: VulkanNonDispatchableHandle
    """A 2D ``VkImageView`` of ``image`` with one mip level and one layer."""

class VulkanImageOwner(enum.IntEnum):
    """The queue family that a borrowed image goes to after each frame.

    With :attr:`~mln.render_target.VulkanImageOwner.EXTERNAL` or
    :attr:`~mln.render_target.VulkanImageOwner.FOREIGN`, acquire the image on your
    side before you read it. You don't need to release it back.
    """

    GRAPHICS_QUEUE = 0
    """The image stays with the queue family of the device's queue."""
    EXTERNAL = 1
    """Each frame releases the image to ``VK_QUEUE_FAMILY_EXTERNAL``."""
    FOREIGN = 2
    """Each frame releases the image to ``VK_QUEUE_FAMILY_FOREIGN_EXT``."""

@dataclass(frozen=True, slots=True)
class VulkanBorrowedTexturesTarget:
    """A ring of your Vulkan images to render into, on the Vulkan device that you
    attach on.

    :attr:`~mln.render_target.VulkanBorrowedTexturesTarget.physical_width` and
    :attr:`~mln.render_target.VulkanBorrowedTexturesTarget.physical_height` give
    the images' size in pixels, which is usually
    :attr:`~mln.render_target.VulkanBorrowedTexturesTarget.logical_size` times the
    map's scale factor. Each image must have that size, ``format``, and
    ``VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT``, and belong to the device's
    ``VkDevice``. The ring holds up to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct images.

    Give the ring
    :attr:`~mln.render_target.VulkanBorrowedTexturesTarget.depth_textures` to draw
    into each frame depth-tested against the map, as a frame's projection says:
    one for each of ``textures``, at the same index, or none. Each frame clears
    the one at its slot, renders the map's depth and stencil into it, stores them,
    and leaves it in
    :attr:`~mln.render_target.VulkanBorrowedTexturesTarget.depth_final_layout`,
    with ``owner`` as for the color image. They must have the size of
    ``textures``,
    :attr:`~mln.render_target.VulkanBorrowedTexturesTarget.depth_format`, one
    sample, and ``VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT``, and their views
    both the depth and the stencil aspect.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[VulkanBorrowedTexture]
    format: int
    """The images' ``VkFormat``."""
    final_layout: int
    """The ``VkImageLayout`` that each frame leaves its image in."""
    owner: VulkanImageOwner
    depth_textures: Sequence[VulkanBorrowedTexture]
    depth_format: int
    """The depth images' ``VkFormat``, one of the depth and stencil formats that the
    device's capabilities report.
    """
    depth_final_layout: int
    """The ``VkImageLayout`` that each frame leaves its depth image in."""

@dataclass(frozen=True, slots=True)
class OpenGlBorrowedTexture:
    """An OpenGL texture of a borrowed ring."""

    texture: int
    """Your texture name."""

@dataclass(frozen=True, slots=True)
class OpenGlBorrowedTexturesTarget:
    """A ring of your OpenGL textures to render into, on an OpenGL device that wraps
    your context.

    :attr:`~mln.render_target.OpenGlBorrowedTexturesTarget.physical_width` and
    :attr:`~mln.render_target.OpenGlBorrowedTexturesTarget.physical_height` give
    the textures' size in pixels, which is usually
    :attr:`~mln.render_target.OpenGlBorrowedTexturesTarget.logical_size` times the
    map's scale factor. Each texture must be in your context's share group, with
    RGBA8 storage of that size. The ring holds up to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct textures.

    Give the ring
    :attr:`~mln.render_target.OpenGlBorrowedTexturesTarget.depth_textures` to draw
    into each frame depth-tested against the map, as a frame's projection says:
    one for each of ``textures``, at the same index, or none. Each frame clears
    the one at its slot, and renders the map's depth and stencil into it. They
    must be ``GL_TEXTURE_2D`` textures in the share group, with storage of the
    size of ``textures`` in one of the depth and stencil formats that the device's
    capabilities report.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[OpenGlBorrowedTexture]
    target: int
    """The textures' target. It must be ``GL_TEXTURE_2D``."""
    depth_textures: Sequence[OpenGlBorrowedTexture]

@dataclass(frozen=True, slots=True)
class WebGlBorrowedTexture:
    """A WebGL2 texture of a borrowed ring."""

    texture: int
    """Your ``WebGLTexture``."""

@dataclass(frozen=True, slots=True)
class WebGlBorrowedTexturesTarget:
    """A ring of your WebGL2 textures to render into, on an OpenGL device that wraps
    your ``WebGL2RenderingContext``.

    :attr:`~mln.render_target.WebGlBorrowedTexturesTarget.physical_width` and
    :attr:`~mln.render_target.WebGlBorrowedTexturesTarget.physical_height` give
    the textures' size in pixels, which is usually
    :attr:`~mln.render_target.WebGlBorrowedTexturesTarget.logical_size` times the
    map's scale factor. Each texture must be a ``GL_TEXTURE_2D`` texture of your
    context with ``RGBA8`` storage of that size. The ring holds up to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct textures.

    Give the ring
    :attr:`~mln.render_target.WebGlBorrowedTexturesTarget.depth_textures` to draw
    into each frame depth-tested against the map, as a frame's projection says:
    one for each of ``textures``, at the same index, or none. Each frame clears
    the one at its slot, and renders the map's depth and stencil into it. They
    must be distinct ``GL_TEXTURE_2D`` textures of your context, with storage of
    the size of ``textures`` in one of the depth and stencil formats that the
    device's capabilities report.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[WebGlBorrowedTexture]
    depth_textures: Sequence[WebGlBorrowedTexture]

@dataclass(frozen=True, slots=True)
class WebGpuBorrowedTexture:
    """A WebGPU texture of a borrowed ring."""

    texture: int
    """Your ``GPUTexture``."""

@dataclass(frozen=True, slots=True)
class WebGpuBorrowedTexturesTarget:
    """A ring of your WebGPU textures to render into, on a WebGPU device that wraps
    yours.

    :attr:`~mln.render_target.WebGpuBorrowedTexturesTarget.physical_width` and
    :attr:`~mln.render_target.WebGpuBorrowedTexturesTarget.physical_height` give
    the textures' size in pixels, which is usually
    :attr:`~mln.render_target.WebGpuBorrowedTexturesTarget.logical_size` times the
    map's scale factor. Each texture must be 2D with that size, ``format``, one
    layer, one mip level, one sample, and ``GPUTextureUsage.RENDER_ATTACHMENT``.
    The ring holds up to :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH`
    distinct textures.

    Give the ring
    :attr:`~mln.render_target.WebGpuBorrowedTexturesTarget.depth_textures` to draw
    into each frame depth-tested against the map, as a frame's projection says:
    one for each of ``textures``, at the same index, or none. Each frame clears
    the one at its slot, renders the map's depth and stencil into it, and stores
    them. They must be 2D with the size of ``textures``,
    :attr:`~mln.render_target.WebGpuBorrowedTexturesTarget.depth_format`, one
    layer, one mip level, one sample, and ``GPUTextureUsage.RENDER_ATTACHMENT``.

    The ring renders on a device that wraps your ``GPUDevice``, which no build
    makes yet: an attach with the ring fails as unsupported.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[WebGpuBorrowedTexture]
    format: str
    """The textures' ``GPUTextureFormat``, such as ``rgba8unorm``."""
    depth_textures: Sequence[WebGpuBorrowedTexture]
    depth_format: str | None
    """The depth textures' ``GPUTextureFormat``, one of the depth and stencil formats
    that the device's capabilities report.
    """

@dataclass(frozen=True, slots=True)
class D3d12BorrowedTexture:
    """A D3D12 texture of a borrowed ring."""

    resource: int
    """Your ``ID3D12Resource``."""

@dataclass(frozen=True, slots=True)
class D3d12BorrowedTexturesTarget:
    """A ring of your D3D12 textures to render into, on the D3D12 device that you
    attach on.

    :attr:`~mln.render_target.D3d12BorrowedTexturesTarget.physical_width` and
    :attr:`~mln.render_target.D3d12BorrowedTexturesTarget.physical_height` give
    the textures' size in pixels, which is usually
    :attr:`~mln.render_target.D3d12BorrowedTexturesTarget.logical_size` times the
    map's scale factor. Each texture must be a 2D resource of the device with that
    size, one mip level, one array slice, one sample,
    ``D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET``, and one typed color format that
    the device renders into, such as ``DXGI_FORMAT_R8G8B8A8_UNORM`` or
    ``DXGI_FORMAT_B8G8R8A8_UNORM``. The ring holds up to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH` distinct textures, and
    references each.

    Each texture is in ``state`` when the session has it, and each frame leaves it
    there.

    Give the ring
    :attr:`~mln.render_target.D3d12BorrowedTexturesTarget.depth_textures` to draw
    into each frame depth-tested against the map, as a frame's projection says:
    one for each of ``textures``, at the same index, or none. Each frame clears
    the one at its slot, renders the map's depth and stencil into it, stores them,
    and leaves it in
    :attr:`~mln.render_target.D3d12BorrowedTexturesTarget.depth_state`. They must
    have the size of ``textures``, one of the depth and stencil formats that the
    device's capabilities report (``DXGI_FORMAT_D24_UNORM_S8_UINT`` or
    ``DXGI_FORMAT_D32_FLOAT_S8X24_UINT``), one sample, and
    ``D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL``.
    """

    logical_size: LogicalSize
    physical_width: int
    physical_height: int
    textures: Sequence[D3d12BorrowedTexture]
    state: int
    """The textures' ``D3D12_RESOURCE_STATES``."""
    depth_textures: Sequence[D3d12BorrowedTexture]
    depth_state: int
    """The depth textures' ``D3D12_RESOURCE_STATES``."""

class D3d12CompositionKind(enum.IntEnum):
    """What shows a D3D12 composition swap chain."""

    VISUAL = 1
    """An ``IDCompositionVisual``, whose content the session sets to its swap chain."""
    SWAP_CHAIN_PANEL = 2
    """A XAML ``SwapChainPanel``'s ``ISwapChainPanelNative``, of WinUI or UWP, whose
    swap chain the session sets.
    """

@dataclass(frozen=True, slots=True)
class D3d12CompositionTarget:
    """A composition swap chain to present to, which your DirectComposition visual or
    XAML ``SwapChainPanel`` shows.

    The session renders on D3D12: on the D3D12 device that you attach on, or on
    one that it makes without a device. It makes a flip-model swap chain for
    composition of :attr:`~mln.render_target.D3d12CompositionTarget.logical_size`
    at the map's scale factor, with premultiplied alpha, and sets it as the
    visual's content or the panel's swap chain. Commit your DirectComposition
    device once the attach completes. A panel takes its swap chain only on its UI
    thread: attach it there, with the session driven from the caller's graphics
    thread, and service the session there. Scale the visual or the panel to show
    the swap chain at the display's scale. The session references ``object`` until
    a replacement or release of the target completes, or the session ends.
    """

    logical_size: LogicalSize
    kind: D3d12CompositionKind
    object: int
    """Your ``IDCompositionVisual*`` or ``ISwapChainPanelNative*``."""

@dataclass(frozen=True, slots=True)
class DmaBufFormat:
    """A DRM format and modifier that you can import."""

    fourcc: int
    """A DRM fourcc code, such as ``DRM_FORMAT_ABGR8888``."""
    modifier: int
    """A DRM format modifier, such as ``DRM_FORMAT_MOD_LINEAR``."""

@dataclass(frozen=True, slots=True)
class ExportedRingTarget:
    """A ring of textures that the session allocates on its device and shares with
    you, in one of the ways that you can import.

    Each texture has the size in pixels of
    :attr:`~mln.render_target.ExportedRingTarget.logical_size` at the map's scale
    factor. A resize of the session gives the ring textures of the new size, and a
    frame that you hold keeps its texture of the old size until you release or
    discard it.

    The ring shares its textures in the first kind of
    :attr:`~mln.render_target.ExportedRingTarget.export_kinds` that the device
    exports, in this order, and the session's capabilities report it:

    - :attr:`~mln.render_target.GpuExportKind.IO_SURFACE`: IOSurfaces of the pixel
      format ``kCVPixelFormatType_32BGRA``, which Metal names
      ``MTLPixelFormatBGRA8Unorm``. An acquired frame gives its surface.
    - :attr:`~mln.render_target.GpuExportKind.ANDROID_HARDWARE_BUFFER`: hardware
      buffers of the format ``AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM``, with the
      usage ``AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT``,
      ``AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE``, and the bits of
      :attr:`~mln.render_target.ExportedRingTarget.android_hardware_buffer_usage`.
      An acquired frame gives its buffer.
    - :attr:`~mln.render_target.GpuExportKind.DXGI_SHARED_HANDLE`: textures of the
      format ``DXGI_FORMAT_B8G8R8A8_UNORM`` on the device's GPU, which bind as
      shader resources and render targets: D3D11 textures on a Vulkan or OpenGL
      device, and committed D3D12 resources in a shared heap on a D3D12 device,
      which each frame leaves in ``D3D12_RESOURCE_STATE_COMMON``. Open them on a
      D3D11 or D3D12 device of the same adapter, which you pick with the device
      options' adapter LUID on Vulkan and D3D12. An acquired frame gives its
      texture, and on a D3D12 device its resource.
    - :attr:`~mln.render_target.GpuExportKind.DMA_BUF`: dmabufs of a format and
      modifier from :attr:`~mln.render_target.ExportedRingTarget.dma_buf_formats`.
      An acquired frame gives its buffer.
    - :attr:`~mln.render_target.GpuExportKind.OPAQUE_FD`: the memory of Vulkan
      images, which only a Vulkan device or an OpenGL context with
      ``GL_EXT_memory_object_fd`` on the same GPU and driver imports. To pick the
      GPU, create the device with the device options' adapter UUID set to your
      context's ``GL_DEVICE_UUID_EXT``. An acquired frame gives its memory.

    A device's capabilities report the kinds that it exports. Attach with the
    session driven by a core worker. Without a device, the session renders on the
    first of the platform's backends whose device exports one of
    :attr:`~mln.render_target.ExportedRingTarget.export_kinds`.

    Each frame hands over finished on the CPU, in queue order on a D3D12 device or
    a Metal device that wraps your command queue, or with the GPU synchronization
    that crosses APIs on its platform: a Metal shared event for an IOSurface, a
    D3D12 fence for a DXGI shared texture, and a sync file descriptor for the
    others, where the device has them. For a reader that waits on none of them,
    such as a Wayland compositor without explicit synchronization or Flutter's
    ``copyPixelBuffer``, leave them out of the producer sync kinds of the attach
    options, so that each frame finishes before you acquire it, and release each
    frame only once the reader is done with its texture. Give the ring 3 textures,
    so the session can render while you hold two frames.
    """

    logical_size: LogicalSize
    texture_count: int
    """How many textures the ring has, from 1 to
    :data:`~mln.render_target.TEXTURE_RING_MAX_DEPTH`.
    """
    export_kinds: GpuExportKinds
    """The ways of sharing a texture that you can import."""
    dma_buf_formats: Sequence[DmaBufFormat]
    """The dmabuf formats and modifiers that you import, most preferred first, such
    as those that ``eglQueryDmaBufModifiersEXT()`` reports. A ring exports dmabufs
    only of one of them. The library renders only ``DRM_FORMAT_ABGR8888`` and
    ``DRM_FORMAT_ARGB8888``. A modifier can give a buffer more planes than its
    format has, such as a plane of compression metadata, and the library takes any
    such modifier that its GPU can render into and share. The library takes no
    implicit modifier: it skips ``DRM_FORMAT_MOD_INVALID``, so a list of only that
    one gets no dmabuf.
    """
    android_hardware_buffer_usage: int
    """More ``AHARDWAREBUFFER_USAGE_*`` bits that your reads of a hardware buffer
    need, such as ``AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN``, or zero.
    """

TEXTURE_RING_MAX_DEPTH: Final = 8
"""The most textures that a borrowed or exported ring holds."""

def compute_physical_size(extent: LogicalExtent) -> PhysicalSize:
    """Computes the size in pixels of a target with a logical size and scale factor.

    This is the size at which the library draws a surface or exported target of
    ``extent``. A dimension is zero for a target too small to cover a pixel, which
    the library draws no frames into.

    :raises ~mln.errors.InvalidArgumentError: when the extent's size or scale
        factor isn't positive, or when the scaled size doesn't fit in 32 bits.
    """

def supported_render_backends() -> RenderBackends:
    """Returns the render backends that this build of the library draws with, and
    that a GPU device can render with.
    """

def open_gl_supported_context_providers() -> OpenGlContextProviders:
    """Returns the platform APIs whose OpenGL contexts an OpenGL device of this build
    wraps.
    """

# ---- mln.runtime ----

"""Create runtimes, control how they load and cache resources, and receive their
events.
"""

import enum
from collections.abc import Awaitable, Sequence
from dataclasses import dataclass
from types import TracebackType
from typing import NewType, Self, final

from mln import Json, Started, Stream
from mln.maps import (
    LogicalExtent,
    Map,
    MapMode,
    OfflineRegionDefinition,
    OfflineRegionExpiry,
    OfflineRegionInfo,
    TerrainSkirtLength,
)
from mln.registry import Registry

__all__ = [
    "CacheDatabaseOperation",
    "CameraChangeMode",
    "CameraChangeParts",
    "CameraChangeSource",
    "HttpHeader",
    "HttpHeaderRule",
    "HttpHeaderRules",
    "MapLoadError",
    "NetworkMode",
    "NetworkStatus",
    "None_RuntimeEventPayload",
    "OfflineRegionDownloadState",
    "OfflineRegionId",
    "OfflineRegionStatus",
    "RenderMode",
    "RenderingStats",
    "ResourceErrorReason",
    "ResourceKind",
    "ResourceKinds",
    "ResourceLoadingMethod",
    "ResourcePriority",
    "ResourceRange",
    "ResourceRequest",
    "ResourceRequestInfo",
    "ResourceRequested",
    "ResourceResponse",
    "ResourceResponseStatus",
    "ResourceRoute",
    "ResourceStoragePolicy",
    "ResourceTransformRule",
    "ResourceTransformRules",
    "ResourceUsage",
    "Runtime",
    "RuntimeEvent",
    "RuntimeEventCameraChange",
    "RuntimeEventGlyphs",
    "RuntimeEventLoadingFailed",
    "RuntimeEventOfflineRegionResponseError",
    "RuntimeEventOfflineRegionStatus",
    "RuntimeEventPayload",
    "RuntimeEventRenderFrame",
    "RuntimeEventSourceChanged",
    "RuntimeEventSprite",
    "RuntimeEventStyleImage",
    "RuntimeEventTileAction",
    "RuntimeEventType",
    "RuntimeEvents",
    "TileId",
    "TileOperation",
    "UrlMatchFlags",
    "UrlQueryParameter",
    "get_network_mode",
    "get_network_status",
    "set_network_mode",
]

class CameraChangeMode(enum.IntEnum):
    """Whether a camera change jumps or animates."""

    IMMEDIATE = 0
    ANIMATED = 1

class CameraChangeSource(enum.IntEnum):
    """What moved the camera."""

    COMMAND = 0
    """A camera command outside a gesture, or the map itself, as when a resize keeps
    the camera within its bounds.
    """
    GESTURE = 1
    """A gesture that a gesture recognizer recognized."""
    MOMENTUM = 2
    """The glide and snap after a gesture recognizer's gesture."""

class CameraChangeParts(enum.IntFlag):
    """The parts of the camera that a gesture moves.

    A part that a limit holds, such as the zoom at its maximum, still reports that
    the gesture moves it. A zoom, a rotation, or a tilt about a screen point also
    moves the center to keep the point in place, but reports only its own part.
    """

    PAN = 1
    """The center moves with the map's content, as a drag moves it."""
    ZOOM = 2
    BEARING = 4
    PITCH = 8

class MapLoadError(enum.IntEnum):
    """Why a map failed to load a style."""

    UNKNOWN = 0
    STYLE_PARSE = 1
    """The style document isn't a valid style."""
    STYLE_LOAD = 2
    """The style's request failed, such as with a 404 or a missing file."""

class TileOperation(enum.IntEnum):
    """A step in loading a tile."""

    REQUESTED_FROM_CACHE = 0
    REQUESTED_FROM_NETWORK = 1
    LOAD_FROM_NETWORK = 2
    LOAD_FROM_CACHE = 3
    START_PARSE = 4
    END_PARSE = 5
    ERROR = 6
    CANCELLED = 7
    NULL_OP = 8

@dataclass(frozen=True, slots=True)
class RenderingStats:
    """Statistics about the frames that a map renders."""

    encoding_time_ms: float
    """The time that the frame took to encode, in milliseconds."""
    rendering_time_ms: float
    """The time that the frame took to render, in milliseconds."""
    frame_count: int
    """The frames rendered so far."""
    draw_call_count: int
    """The draw calls in the frame."""
    total_draw_call_count: int
    """The draw calls in every frame so far."""

@dataclass(frozen=True, slots=True)
class RuntimeEventRenderFrame:
    """The details of
    :attr:`~mln.runtime.RuntimeEventType.MAP_RENDER_FRAME_FINISHED`.
    """

    mode: RenderMode
    needs_repaint: bool
    placement_changed: bool
    stats: RenderingStats

@dataclass(frozen=True, slots=True)
class RuntimeEventCameraChange:
    """The details of :attr:`~mln.runtime.RuntimeEventType.MAP_CAMERA_WILL_CHANGE`
    and :attr:`~mln.runtime.RuntimeEventType.MAP_CAMERA_DID_CHANGE`.
    """

    mode: CameraChangeMode
    source: CameraChangeSource
    parts: CameraChangeParts
    """The parts of the camera that a gesture or its momentum moves. Empty for
    :attr:`~mln.runtime.CameraChangeSource.COMMAND`.
    """

@dataclass(frozen=True, slots=True)
class RuntimeEventLoadingFailed:
    """The details of :attr:`~mln.runtime.RuntimeEventType.MAP_LOADING_FAILED`."""

    error: MapLoadError

@dataclass(frozen=True, slots=True)
class RuntimeEventStyleImage:
    """The details of :attr:`~mln.runtime.RuntimeEventType.MAP_STYLE_IMAGE_MISSING`."""

    image_id: str

@dataclass(frozen=True, slots=True)
class RuntimeEventSourceChanged:
    """The details of :attr:`~mln.runtime.RuntimeEventType.MAP_SOURCE_CHANGED`."""

    source_id: str

@dataclass(frozen=True, slots=True)
class TileId:
    """The ID of a tile.

    :attr:`~mln.runtime.TileId.canonical_x` and
    :attr:`~mln.runtime.TileId.canonical_y` place the tile in the source's grid at
    zoom :attr:`~mln.runtime.TileId.canonical_z`.
    :attr:`~mln.runtime.TileId.overscaled_z` is the zoom that the map draws the
    tile at, and is greater when the source has no tiles that deep.
    :attr:`~mln.runtime.TileId.wrap` says which copy of the world holds the tile:
    zero for the main one, negative to the west, and positive to the east.
    """

    overscaled_z: int
    wrap: int
    canonical_z: int
    canonical_x: int
    canonical_y: int

@dataclass(frozen=True, slots=True)
class RuntimeEventTileAction:
    """The details of :attr:`~mln.runtime.RuntimeEventType.MAP_TILE_ACTION`."""

    source_id: str
    """The source that the tile belongs to."""
    operation: TileOperation
    tile_id: TileId

@dataclass(frozen=True, slots=True)
class RuntimeEventGlyphs:
    """The details of a glyph event.

    The event covers the glyphs from :attr:`~mln.runtime.RuntimeEventGlyphs.first`
    to :attr:`~mln.runtime.RuntimeEventGlyphs.last`, both included.
    """

    font_stack: Sequence[str]
    """The fonts that the glyphs come from, in order of preference."""
    first: int
    last: int
    font_face: bool

@dataclass(frozen=True, slots=True)
class RuntimeEventSprite:
    """The details of a sprite event.

    :attr:`~mln.runtime.RuntimeEventSprite.id` and
    :attr:`~mln.runtime.RuntimeEventSprite.url` are both empty when the style has
    no sprite.
    """

    id: str
    url: str

@dataclass(frozen=True, slots=True)
class RuntimeEventOfflineRegionStatus:
    """The details of
    :attr:`~mln.runtime.RuntimeEventType.OFFLINE_REGION_STATUS_CHANGED`.
    """

    region_id: OfflineRegionId
    status: OfflineRegionStatus

@dataclass(frozen=True, slots=True)
class RuntimeEventOfflineRegionResponseError:
    """The details of
    :attr:`~mln.runtime.RuntimeEventType.OFFLINE_REGION_RESPONSE_ERROR`.
    """

    region_id: OfflineRegionId
    reason: ResourceErrorReason

@dataclass(frozen=True, slots=True)
class None_RuntimeEventPayload:
    """An event without details."""

type RuntimeEventPayload = (
    None_RuntimeEventPayload
    | RuntimeEventCameraChange
    | RuntimeEventLoadingFailed
    | RuntimeEventRenderFrame
    | RuntimeEventStyleImage
    | RuntimeEventTileAction
    | RuntimeEventSourceChanged
    | RuntimeEventOfflineRegionStatus
    | RuntimeEventOfflineRegionResponseError
    | RuntimeEventGlyphs
    | RuntimeEventSprite
)
"""The details of an event, which its type selects.

- :class:`None_RuntimeEventPayload`: An event without details.
- :class:`RuntimeEventCameraChange`:
- :class:`RuntimeEventLoadingFailed`:
- :class:`RuntimeEventRenderFrame`:
- :class:`RuntimeEventStyleImage`:
- :class:`RuntimeEventTileAction`:
- :class:`RuntimeEventSourceChanged`:
- :class:`RuntimeEventOfflineRegionStatus`:
- :class:`RuntimeEventOfflineRegionResponseError`:
- :class:`RuntimeEventGlyphs`:
- :class:`RuntimeEventSprite`:
"""

@dataclass(frozen=True, slots=True)
class RuntimeEvent:
    """An event that a runtime or one of its maps raised."""

    event_type: RuntimeEventType
    source: Map | None
    """The map that raised the event, or none for an event of the runtime's own, one
    of :attr:`~mln.runtime.RuntimeEvents.ALL_RUNTIME_EVENTS`. A map that nothing
    holds any more, such as one whose release completed, is none too.
    """
    generation: int
    """For a map event, a snapshot of the map with this generation or a later one
    includes what the event reports. Zero for a runtime event.
    """
    message: str | None
    """The error's text for an event that reports a failure, or none."""
    payload: RuntimeEventPayload
    """The event's details."""

class NetworkStatus(enum.IntEnum):
    """Whether the library may use the network."""

    ONLINE = 1
    OFFLINE = 2

class NetworkMode(enum.IntEnum):
    """How the library decides whether it may use the network."""

    AUTOMATIC = 1
    """Follows the operating system's network reachability while a runtime is alive,
    and assumes online where the platform can't report it.
    """
    ONLINE = 2
    """Permits network requests whatever the operating system's reachability."""
    OFFLINE = 3
    """Disables network requests whatever the operating system's reachability."""

OfflineRegionId = NewType("OfflineRegionId", int)
"""The ID of an offline region in a runtime's database."""

class OfflineRegionDownloadState(enum.IntEnum):
    """Whether an offline region is downloading."""

    INACTIVE = 0
    ACTIVE = 1

@dataclass(frozen=True, slots=True)
class OfflineRegionStatus:
    """The download progress of an offline region."""

    download_state: OfflineRegionDownloadState
    completed_resource_count: int
    """The resources downloaded so far, tiles included."""
    completed_resource_size: int
    """The size of the downloaded resources in bytes, tiles included."""
    completed_tile_count: int
    required_tile_count: int
    completed_tile_size: int
    """The size of the downloaded tiles in bytes."""
    required_resource_count: int
    """The resources that the region needs, tiles included. Until
    :attr:`~mln.runtime.OfflineRegionStatus.required_resource_count_is_precise` is
    true, this is only a lower bound.
    """
    required_resource_count_is_precise: bool
    complete: bool
    """Whether the region has downloaded every resource it needs."""

class ResourceKind(enum.IntEnum):
    """The kind of a resource that the library loads."""

    UNKNOWN = 0
    STYLE = 1
    SOURCE = 2
    TILE = 3
    GLYPHS = 4
    SPRITE_IMAGE = 5
    SPRITE_JSON = 6
    IMAGE = 7
    PLUGIN = 8
    """A file that a plugin layer type's resource property names."""

class ResourceKinds(enum.IntFlag):
    """A set of resource kinds."""

    UNKNOWN = 1
    STYLE = 2
    SOURCE = 4
    TILE = 8
    GLYPHS = 16
    SPRITE_IMAGE = 32
    SPRITE_JSON = 64
    IMAGE = 128
    PLUGIN = 256
    """A file that a plugin layer type's resource property names."""
    ALL = 511

class UrlMatchFlags(enum.IntFlag):
    """How a URL pattern matches a request's URL.

    A pattern matches the whole URL, query included. Without flags, it matches
    only the URL that equals it exactly.
    """

    GLOB = 1
    """The URL matches the pattern as a glob. ``*`` matches any characters except
    ``/``, ``**`` matches any characters, and ``?`` matches one character except
    ``/``. ``\\`` makes the next character match only itself. For example,
    ``https://*.example.com/tiles/**`` matches every URL under ``/tiles/`` on each
    subdomain of ``example.com``.
    """

class ResourceLoadingMethod(enum.IntEnum):
    """Where a request may load its resource from."""

    ALL = 0
    """The cache or the network."""
    CACHE_ONLY = 1
    NETWORK_ONLY = 2

class ResourcePriority(enum.IntEnum):
    """The priority of a resource request."""

    REGULAR = 0
    LOW = 1

class ResourceUsage(enum.IntEnum):
    """Whether a request loads a resource for a map or an offline region."""

    ONLINE = 0
    OFFLINE = 1

class ResourceStoragePolicy(enum.IntEnum):
    """Whether the library keeps a loaded resource in its cache."""

    PERMANENT = 0
    VOLATILE = 1

class ResourceResponseStatus(enum.IntEnum):
    """The outcome of a resource request."""

    OK = 0
    ERROR = 1
    NO_CONTENT = 2
    """The resource exists and is empty."""
    NOT_MODIFIED = 3
    """The earlier copy that the request's ``prior_`` fields describe is current."""

class ResourceErrorReason(enum.IntEnum):
    """Why a resource request failed."""

    OTHER = 0
    """A reason that no other value names."""
    NOT_FOUND = 1
    SERVER = 2
    """The server reported an error."""
    CONNECTION = 3
    """The server couldn't be reached."""
    RATE_LIMIT = 4

@dataclass(frozen=True, slots=True)
class ResourceRange:
    """The bytes from :attr:`~mln.runtime.ResourceRange.start` to
    :attr:`~mln.runtime.ResourceRange.end` of a resource, both included.
    """

    start: int
    end: int

@dataclass(frozen=True, slots=True)
class ResourceRequestInfo:
    """A request that a resource provider serves.

    When the cache holds an earlier copy of the resource, the ``prior_`` fields
    describe it.
    """

    requested_url: str
    """The URL as the style names it."""
    resolved_url: str
    """The URL to load, after the library expands any shorthand in
    :attr:`~mln.runtime.ResourceRequestInfo.requested_url` and before any resource
    transform. Routes match this URL.
    """
    kind: ResourceKind
    loading_method: ResourceLoadingMethod
    priority: ResourcePriority
    usage: ResourceUsage
    storage_policy: ResourceStoragePolicy
    range: ResourceRange | None
    """The only bytes of the resource that the request wants, or none for all of it."""
    prior_modified_unix_ms: int | None
    prior_expires_unix_ms: int | None
    prior_etag: str | None
    """The earlier copy's entity tag, or none when it has none."""
    prior_data: bytes

@dataclass(frozen=True, slots=True)
class ResourceResponse:
    """The answer to a resource request."""

    status: ResourceResponseStatus
    error_reason: ResourceErrorReason
    """Why the request failed, for :attr:`~mln.runtime.ResourceResponseStatus.ERROR`."""
    bytes: bytes
    """The resource, for :attr:`~mln.runtime.ResourceResponseStatus.OK`."""
    error_message: str | None
    """A description of the error, for
    :attr:`~mln.runtime.ResourceResponseStatus.ERROR`, or none for a generic one.
    """
    must_revalidate: bool
    """Whether the library must not use this copy once it expires until it requests
    the resource again, not even while the server can't be reached, as
    ``Cache-Control: must-revalidate`` or ``no-cache`` says.
    """
    modified_unix_ms: int | None
    expires_unix_ms: int | None
    """When this copy stops being fresh. Without it, the copy never expires."""
    etag: str | None
    """The resource's entity tag, or none when it has none."""
    retry_after_unix_ms: int | None
    """When to retry, for :attr:`~mln.runtime.ResourceResponseStatus.ERROR`."""
    no_store: bool
    """Whether the library must not store this copy, as ``Cache-Control: no-store``
    says.
    """

@final
class ResourceRequest:
    """A network request that a resource provider serves.

    Answer it once, with :meth:`~mln.runtime.ResourceRequest.complete` or
    :meth:`~mln.runtime.ResourceRequest.pass_through`, now or later. Dropping it
    without an answer fails the request with
    :attr:`~mln.runtime.ResourceErrorReason.OTHER`.
    """

    def complete(self, response: ResourceResponse) -> None:
        """Answers the request.

        A failed answer fails the request with
        :attr:`~mln.runtime.ResourceErrorReason.OTHER`, as dropping it does.

        The call consumes the resource request: a later call on it raises
        :class:`~mln.errors.StateError`.

        :raises ~mln.errors.StateError: when the library cancelled the request, or
            it was answered.
        """

    def pass_through(self) -> None:
        """Hands the request back to the library to load as usual.

        A failed call fails the request with
        :attr:`~mln.runtime.ResourceErrorReason.OTHER`, as dropping it does.

        The call consumes the resource request: a later call on it raises
        :class:`~mln.errors.StateError`.

        :raises ~mln.errors.StateError: when the library cancelled the request, or
            it was answered.
        """

    def is_cancelled(self) -> bool:
        """Reads whether the library cancelled the request, which then no longer
        accepts an answer. An answered request reads as cancelled.
        """

    async def wait_for_cancellation(self) -> bool:
        """Waits for the library to cancel the request, so that its provider can stop
        working on it.

        Completes with true once the library cancels the request, at once if it
        has, and with false once the request is answered or dropped first.

        :raises ~mln.errors.StateError: when the request was answered, or an
            earlier cancellation of it is pending.
        """

@dataclass(frozen=True, slots=True)
class ResourceRoute:
    """The requests that a resource provider serves."""

    kinds: ResourceKinds
    """The kinds of resource that the route covers. None covers every kind."""
    flags: UrlMatchFlags
    url: str

@dataclass(frozen=True, slots=True)
class ResourceRequested:
    """A request that a
    :meth:`ResourceProviderCallback <mln.runtime.Runtime.resource_requests>`
    serves.
    """

    info: ResourceRequestInfo
    """What the request asks for."""
    request: ResourceRequest
    """The request, which its answer takes and dropping fails."""

@dataclass(frozen=True, slots=True)
class UrlQueryParameter:
    """A query parameter that a :class:`~mln.runtime.ResourceTransformRule` adds to a
    URL.

    Give :attr:`~mln.runtime.UrlQueryParameter.name` and
    :attr:`~mln.runtime.UrlQueryParameter.value` unencoded. The library
    percent-encodes every byte of them except the letters, digits, ``-``, ``.``,
    ``_``, and ``~``, and adds them as ``name=value``.
    """

    name: str
    value: str

@dataclass(frozen=True, slots=True)
class ResourceTransformRule:
    """Query parameters to add to the URLs of requests that match a pattern.

    The library adds the parameters, in order, at the end of the URL's query and
    before any fragment. It keeps the parameters that the URL already has, even
    one with the same name.
    """

    kinds: ResourceKinds
    """The kinds of resource that the rule covers. None covers every kind."""
    flags: UrlMatchFlags
    url: str
    parameters: Sequence[UrlQueryParameter]

@dataclass(frozen=True, slots=True)
class ResourceTransformRules:
    """The rules that rewrite request URLs, which decide for a
    :meth:`ResourceTransformCallback <mln.runtime.Runtime.set_resource_transform>`
    where a host's own code can't.

    The first rule that matches a request adds its parameters, and no other. A
    request that no rule matches keeps its URL. A rule whose URL holds a NUL, or
    is a glob of more than 4096 tokens, matches no request.
    """

    rules: Sequence[ResourceTransformRule]

@dataclass(frozen=True, slots=True)
class HttpHeader:
    """An HTTP header.

    ``Accept`` and ``User-Agent`` replace the defaults the library sends for the
    request. :attr:`~mln.runtime.HttpHeader.name` can't be a header that the
    library or the platform manages: ``Accept-Encoding``, ``Connection``,
    ``Content-Length``, ``Host``, ``If-Modified-Since``, ``If-None-Match``,
    ``Keep-Alive``, ``Proxy-Authorization``, ``Proxy-Connection``, ``Range``,
    ``TE``, ``Trailer``, ``Transfer-Encoding``, or ``Upgrade``. Header names
    ignore letter case, and a later header of a name replaces an earlier one. The
    library drops a header with a name it manages, a name that isn't an HTTP field
    name, or a value with control characters other than tabs.
    """

    name: str
    value: str

@dataclass(frozen=True, slots=True)
class HttpHeaderRule:
    """Headers to add to the HTTP requests whose URL matches a pattern."""

    kinds: ResourceKinds
    """The kinds of resource that the rule covers. None covers every kind."""
    flags: UrlMatchFlags
    url: str
    headers: Sequence[HttpHeader]

@dataclass(frozen=True, slots=True)
class HttpHeaderRules:
    """The rules that add headers to HTTP requests, which decide for an
    :meth:`HttpHeaderTransformCallback <mln.runtime.Runtime.set_http_header_transform>`
    where a host's own code can't.

    The first rule that matches a request adds its headers, and no other. A rule
    whose URL holds a NUL, or is a glob of more than 4096 tokens, matches no
    request.
    """

    rules: Sequence[HttpHeaderRule]

class RuntimeEventType(enum.IntEnum):
    """The kind of an event.

    Only maps in :attr:`~mln.maps.MapMode.CONTINUOUS` raise
    :attr:`~mln.runtime.RuntimeEventType.MAP_LOADING_FINISHED`,
    :attr:`~mln.runtime.RuntimeEventType.MAP_IDLE`, and the render frame and
    render map events. Offline region events come only for the regions and types
    that the runtime observes.
    """

    MAP_CAMERA_WILL_CHANGE = 1
    MAP_CAMERA_IS_CHANGING = 2
    MAP_CAMERA_DID_CHANGE = 3
    MAP_STYLE_LOADED = 4
    MAP_LOADING_STARTED = 5
    """The map started to load a style."""
    MAP_LOADING_FINISHED = 6
    """The map loaded its style and everything that the current view needs, and
    rendered the result.
    """
    MAP_LOADING_FAILED = 7
    """The map failed to load a style."""
    MAP_IDLE = 8
    """The map rendered a complete frame and has nothing left to load, animate, or
    redraw.
    """
    MAP_RENDER_ERROR = 9
    """Rendering a frame failed on the GPU, as when the device runs out of memory or
    the driver rejects a shader. The frame shows what did render. A map in
    :attr:`~mln.maps.MapMode.CONTINUOUS` raises it once for a run of failed
    frames, and renders again shortly in case the failure passes.
    """
    MAP_RENDER_FRAME_STARTED = 10
    MAP_RENDER_FRAME_FINISHED = 11
    MAP_RENDER_MAP_STARTED = 12
    MAP_RENDER_MAP_FINISHED = 13
    MAP_STYLE_IMAGE_MISSING = 14
    """The style uses an image that it doesn't have."""
    MAP_TILE_ACTION = 15
    """A tile moved to another step of loading."""
    MAP_SOURCE_CHANGED = 16
    """A source in the style changed, such as when its TileJSON loads."""
    OFFLINE_REGION_STATUS_CHANGED = 17
    OFFLINE_REGION_RESPONSE_ERROR = 18
    """A resource that the region needs failed to download."""
    MAP_GLYPHS_REQUESTED = 19
    MAP_GLYPHS_LOADED = 20
    MAP_GLYPHS_ERROR = 21
    MAP_SPRITE_REQUESTED = 22
    MAP_SPRITE_LOADED = 23
    MAP_SPRITE_ERROR = 24

class RuntimeEvents(enum.IntFlag):
    """A set of event types."""

    MAP_CAMERA_WILL_CHANGE = 2
    MAP_CAMERA_IS_CHANGING = 4
    MAP_CAMERA_DID_CHANGE = 8
    MAP_STYLE_LOADED = 16
    MAP_LOADING_STARTED = 32
    """The map started to load a style."""
    MAP_LOADING_FINISHED = 64
    """The map loaded its style and everything that the current view needs, and
    rendered the result.
    """
    MAP_LOADING_FAILED = 128
    """The map failed to load a style."""
    MAP_IDLE = 256
    """The map rendered a complete frame and has nothing left to load, animate, or
    redraw.
    """
    MAP_RENDER_ERROR = 512
    """Rendering a frame failed on the GPU, as when the device runs out of memory or
    the driver rejects a shader. The frame shows what did render. A map in
    :attr:`~mln.maps.MapMode.CONTINUOUS` raises it once for a run of failed
    frames, and renders again shortly in case the failure passes.
    """
    MAP_RENDER_FRAME_STARTED = 1024
    MAP_RENDER_FRAME_FINISHED = 2048
    MAP_RENDER_MAP_STARTED = 4096
    MAP_RENDER_MAP_FINISHED = 8192
    MAP_STYLE_IMAGE_MISSING = 16384
    """The style uses an image that it doesn't have."""
    MAP_TILE_ACTION = 32768
    """A tile moved to another step of loading."""
    MAP_SOURCE_CHANGED = 65536
    """A source in the style changed, such as when its TileJSON loads."""
    OFFLINE_REGION_STATUS_CHANGED = 131072
    OFFLINE_REGION_RESPONSE_ERROR = 262144
    """A resource that the region needs failed to download."""
    MAP_GLYPHS_REQUESTED = 524288
    MAP_GLYPHS_LOADED = 1048576
    MAP_GLYPHS_ERROR = 2097152
    MAP_SPRITE_REQUESTED = 4194304
    MAP_SPRITE_LOADED = 8388608
    MAP_SPRITE_ERROR = 16777216
    ALL_MAP_EVENTS = 33161214
    """Every event that a map raises."""
    ALL_RUNTIME_EVENTS = 393216
    """Every event that a runtime raises itself."""
    ALL = 33554430
    """Every event."""

class RenderMode(enum.IntEnum):
    """Whether a frame drew the map complete, or lacked resources that are still
    loading.
    """

    PARTIAL = 0
    FULL = 1

class CacheDatabaseOperation(enum.IntEnum):
    """A maintenance action on a runtime's cache database.

    The cache database is the file that :class:`cache_path <mln.runtime.Runtime>`
    names. It holds the ambient cache, meaning the resources that maps loaded, and
    the offline regions.
    """

    CLEAR = 1
    """Deletes the ambient cache's resources and frees the space they used. Offline
    regions keep their resources.
    """
    INVALIDATE = 2
    """Keeps the ambient cache's resources, but makes them stale: maps check each one
    with the server when they next use it, and show it meanwhile unless the server
    requires checking it first. Offline regions keep their resources as they are.
    """
    PACK = 3
    """Compacts the whole database file to free the disk space that it no longer
    uses.
    """
    RESET = 4
    """Deletes the whole database, offline regions included, and starts an empty one."""

@final
class Runtime:
    """A runtime: maps, and the resource loading, cache, and offline regions that
    they share.
    """

    def events(self) -> Stream[RuntimeEvent]:
        """Sends the events of the runtime and its maps to a callback.

        The callback replaces the one set before.

        Returns a :class:`~mln.Stream` of :class:`~mln.runtime.RuntimeEvent`
        items, which ends when the library stops sending them, as when another
        call takes its place.

        Sends the command that registers the stream before it returns: when the
        command fails, the stream raises its error after the items that wait.

        Closing the stream, or dropping it, ends it too, and calls
        :meth:`~mln.runtime.Runtime.clear_event_handler` unless it ended already.

        At most 1024 items wait: a stream that would hold more raises
        :class:`~mln.errors.StreamOverflowError` once you have the items that
        wait, which ends it.
        """

    def resource_requests(
        self,
        *,
        routes: Sequence[ResourceRoute] = (),
    ) -> Stream[ResourceRequested]:
        """Serves the runtime's network requests through a callback.

        The provider receives the network requests that its routes match, and the
        library loads the rest as usual. A provider can serve URL schemes that the
        library can't load itself. The provider replaces the one set before.

        Returns a :class:`~mln.Stream` of :class:`~mln.runtime.ResourceRequested`
        items, which ends when the library stops sending them, as when another
        call takes its place.

        Sends the command that registers the stream before it returns: when the
        command fails, the stream raises its error after the items that wait.

        Closing the stream, or dropping it, ends it too, and calls
        :meth:`~mln.runtime.Runtime.clear_resource_provider` unless it ended
        already.

        At most 256 items wait: a full stream drops the newest, and counts it in
        :attr:`~mln.Stream.dropped`.

        :param routes: The requests that the provider serves. Without routes, it
            serves every network request.
        :raises ~mln.errors.InvalidArgumentError: when a route's URL holds a NUL,
            or is a glob of more than 4096 tokens.
        """

    def clear_resource_provider(self) -> Awaitable[None]:
        """Removes the runtime's resource provider, so the library loads every
        request itself.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    def set_resource_transform(self, rules: ResourceTransformRules) -> Awaitable[None]:
        """Rewrites the URLs of the runtime's network requests.

        The transform replaces the one set before.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param rules: The rules that rewrite request URLs, which decide for a
            :meth:`ResourceTransformCallback
            <mln.runtime.Runtime.set_resource_transform>` where a host's own code
            can't. The first rule that matches a request adds its parameters, and
            no other. A request that no rule matches keeps its URL. A rule whose
            URL holds a NUL, or is a glob of more than 4096 tokens, matches no
            request.
        """

    def clear_resource_transform(self) -> Awaitable[None]:
        """Stops rewriting the URLs of the runtime's network requests.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    def set_http_header_transform(self, rules: HttpHeaderRules) -> Awaitable[None]:
        """Adds headers to the runtime's HTTP requests.

        The transform replaces the one set before. A redirect to another origin
        drops its headers.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.

        :param rules: The rules that add headers to HTTP requests, which decide
            for an :meth:`HttpHeaderTransformCallback
            <mln.runtime.Runtime.set_http_header_transform>` where a host's own
            code can't. The first rule that matches a request adds its headers,
            and no other. A rule whose URL holds a NUL, or is a glob of more than
            4096 tokens, matches no request.
        """

    def clear_http_header_transform(self) -> Awaitable[None]:
        """Stops adding headers to the runtime's HTTP requests.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    def __init__(
        self,
        *,
        asset_path: str | None = None,
        cache_path: str | None = None,
        registry: Registry | None = None,
        user_agent: str | None = None,
    ) -> None:
        """Creates a runtime.

        A runtime holds maps and the resource loading, cache, and offline regions
        that they share.

        :param asset_path: The directory that ``asset://`` URLs load from. Without
            one, they load from the working directory, or the app's assets on
            Android.
        :param cache_path: The path of the cache database file, which holds the
            ambient cache and offline regions. Its directory must be writable.
            Without one, the cache stays in memory.
        :param registry: A registry of layer types, source types, and expression
            functions. Without one, the runtime uses the library's default
            registry, which holds the MapLibre Style Spec built-ins only.
        :param user_agent: The ``User-Agent`` header of the runtime's HTTP
            requests outside the browser, when a header transform doesn't set its
            own. Without one, the library's default.
        :raises ~mln.errors.InvalidArgumentError: when the cache database file
            that :class:`cache_path <mln.runtime.Runtime>` names can't be opened
            or created, or when :class:`user_agent <mln.runtime.Runtime>` isn't a
            valid HTTP ``User-Agent`` header value.
        :raises ~mln.errors.UnsupportedError: in a browser for a cache path: the
            browser caches the runtime's requests.
        """

    async def run_cache_database_operation(
        self,
        operation: CacheDatabaseOperation,
    ) -> None:
        """Runs a maintenance action on the runtime's cache database.

        :raises ~mln.errors.UnsupportedError: without a cache database: in a
            browser, or in a build without SQLite.
        """

    async def set_maximum_ambient_cache_size(self, size: int) -> None:
        """Limits the size of the runtime's ambient cache.

        ``size`` is in bytes. Offline regions don't count toward it. It defaults
        to 50 MB, or to 0 in a browser when the runtime has no cache file.

        :raises ~mln.errors.UnsupportedError: without an ambient cache: in a
            browser, or in a build without one.
        """

    def clear_event_handler(self) -> Awaitable[None]:
        """Stops sending the events of the runtime and its maps to a callback.

        Sends the command before it returns. Await the result to learn when the
        command finishes, and whether it failed.
        """

    async def release(self) -> None:
        """Releases a runtime.

        Release the runtime's maps first.

        :raises ~mln.errors.StateError: when the runtime has maps that aren't
            released, or was released.
        """

    def dispose(self) -> None:
        """Releases a runtime in any state, without waiting.

        The runtime finishes its teardown after its maps are released. A runtime
        that was released or disposed already is left as it is.
        """

    async def create_offline_region(
        self,
        definition: OfflineRegionDefinition,
        metadata: bytes,
    ) -> OfflineRegionInfo:
        """Creates an offline region in the runtime's cache database.

        ``metadata`` holds any bytes to store with the region, such as its name.
        The region doesn't download until
        :meth:`~mln.runtime.Runtime.set_offline_region_download_state` makes its
        download active.

        :raises ~mln.errors.InvalidArgumentError: when the definition has no style
            URL, bounds whose corners are off the globe or out of order, a
            geometry that isn't a GeoJSON geometry with a coordinate, a negative
            or reversed zoom range, or a negative or infinite pixel ratio.
        :raises ~mln.errors.UnsupportedError: without a cache database.
        """

    async def get_offline_region(
        self,
        region_id: OfflineRegionId,
    ) -> OfflineRegionInfo | None:
        """Reads the offline region ``region_id``, or none when the cache database
        has no region with that ID.

        :raises ~mln.errors.UnsupportedError: without a cache database.
        """

    async def list_offline_regions(self) -> Sequence[OfflineRegionInfo]:
        """Lists the offline regions in the runtime's cache database.

        :raises ~mln.errors.UnsupportedError: without a cache database.
        """

    async def merge_offline_regions(
        self,
        side_database_path: str,
    ) -> Sequence[OfflineRegionInfo]:
        """Copies the offline regions of another cache database into the runtime's
        cache database.

        A region whose definition and metadata match one that the runtime's
        database already has isn't copied again. The result lists the runtime's
        copy of each region in the other database.

        :raises ~mln.errors.InvalidArgumentError: when ``side_database_path``
            isn't a readable database file.
        :raises ~mln.errors.UnsupportedError: without a cache database.
        """

    async def update_offline_region_metadata(
        self,
        region_id: OfflineRegionId,
        metadata: bytes,
    ) -> OfflineRegionInfo:
        """Replaces the metadata of the offline region ``region_id``.

        :raises ~mln.errors.UnsupportedError: without a cache database.
        :raises ~mln.errors.NotFoundError: when the cache database has no region
            ``region_id``.
        """

    async def get_offline_region_status(
        self,
        region_id: OfflineRegionId,
    ) -> OfflineRegionStatus:
        """Reads the download progress of the offline region ``region_id``.

        While the download is active, the counts cover what it has visited. Once
        it's inactive, they cover every resource the region holds, including those
        that only earlier versions of its style listed, so the completed counts
        can exceed the required counts.

        :raises ~mln.errors.UnsupportedError: without a cache database.
        :raises ~mln.errors.NotFoundError: when the cache database has no region
            ``region_id``.
        """

    async def get_offline_region_expiry(
        self,
        region_id: OfflineRegionId,
    ) -> OfflineRegionExpiry:
        """Reads how long the resources of the offline region ``region_id`` stay
        usable.

        :raises ~mln.errors.UnsupportedError: without a cache database.
        :raises ~mln.errors.NotFoundError: when the cache database has no region
            ``region_id``.
        """

    async def set_offline_region_observed(
        self,
        region_id: OfflineRegionId,
        events: RuntimeEvents,
    ) -> None:
        """Selects the events that the runtime reports about the download of the
        offline region ``region_id``.

        ``events`` holds events of
        :attr:`~mln.runtime.RuntimeEvents.ALL_RUNTIME_EVENTS` and replaces the
        region's previous selection. No events stops the region's events.

        :raises ~mln.errors.InvalidArgumentError: when ``events`` holds a map's
            event.
        :raises ~mln.errors.UnsupportedError: without a cache database.
        :raises ~mln.errors.NotFoundError: when the cache database has no region
            ``region_id``.
        """

    async def set_offline_region_download_state(
        self,
        region_id: OfflineRegionId,
        state: OfflineRegionDownloadState,
    ) -> None:
        """Starts or pauses the download of the offline region ``region_id``.

        A download fetches the resources that the region lacks, and checks those
        that are stale with the server, keeping each stored copy until its refresh
        arrives. Setting the state that the download already has does nothing. A
        download stops when the runtime closes.

        :raises ~mln.errors.UnsupportedError: without a cache database.
        :raises ~mln.errors.NotFoundError: when the cache database has no region
            ``region_id``.
        """

    async def invalidate_offline_region(self, region_id: OfflineRegionId) -> None:
        """Makes each resource of the offline region ``region_id`` stale, so maps
        check it with the server when they next use it.

        The region keeps its resources, and maps show them while they check them,
        except those that the server requires checking first. Starting the
        region's download again checks every resource with the server. If the
        style or a TileJSON document is then missing or invalid, the download
        reports an offline region response error and goes on from the stored copy.
        Resources that the current style no longer lists stay in the region until
        it's deleted.

        :raises ~mln.errors.UnsupportedError: without a cache database.
        :raises ~mln.errors.NotFoundError: when the cache database has no region
            ``region_id``.
        """

    async def delete_offline_region(self, region_id: OfflineRegionId) -> None:
        """Deletes the offline region ``region_id`` from the runtime's cache
        database.

        :raises ~mln.errors.UnsupportedError: without a cache database.
        :raises ~mln.errors.NotFoundError: when the cache database has no region
            ``region_id``.
        """

    def create_map(
        self,
        *,
        initial_extent: LogicalExtent,
        map_mode: MapMode,
        event_mask: RuntimeEvents | None = None,
        tile_cache_enabled: bool | None = None,
        fallback_font_faces: Json | None = None,
        system_fonts_enabled: bool | None = None,
        local_ideographs_enabled: bool | None = None,
        terrain_skirt_length: TerrainSkirtLength | None = None,
        terrain_drape_memory_limit: int | None = None,
        text_language: str | None = None,
    ) -> Started[Map]:
        """Creates a map on the runtime.

        Calls on the map before it's ready wait for it, and those that complete
        fail as invalid state when its creation fails.

        Returns a :class:`~mln.Started` at once: await it for the object once it's
        ready, or take its :attr:`~mln.Started.object` before then, when your own
        calls make it ready.

        :param initial_extent: The map's first size, and its scale factor. The
            map's render sessions render at its scale factor.
        :param event_mask: The events that the map reports. Without it, the map
            reports them all.
        :param tile_cache_enabled: Whether the map keeps tiles in memory after
            they leave the view, so they show again without loading. Without it,
            the map keeps them.
        :param fallback_font_faces: Fonts for the text that a style's own fonts
            don't draw. A JSON array of font files, each an object with a ``url``
            and an optional ``unicode-range``, as in a font face of a style's
            ``font-faces``. They shape, in order, the text that glyph PBFs can't
            shape, such as Myanmar or Devanagari, or all the text of a style
            without glyph PBFs, and draw the glyphs that come from local fonts:
            those a style's PBFs lack, and CJK with :meth:`local ideographs
            <mln.runtime.Runtime.create_map>`. Without them, the system's fonts
            alone.
        :param system_fonts_enabled: Whether the map draws from the system's fonts
            what the style's fonts and the :meth:`fallback font faces
            <mln.runtime.Runtime.create_map>` don't: fonts that the platform's
            font matcher picks for the font stack's names, or for the character
            and the user's preferred languages. It shapes with them the text that
            glyph PBFs can't shape, and all the text of a style without glyph
            PBFs. Without it, the map does. The first map that uses them waits for
            the matcher to load. In the browser, the browser draws those glyphs in
            the font stack's families, then its sans-serif font, one at a time.
        :param local_ideographs_enabled: Whether CJK ideographs, kana and hangul
            come from local fonts (the :meth:`fallback font faces
            <mln.runtime.Runtime.create_map>`, then the system's) before glyph
            PBFs, rather than from a glyph PBF downloaded for every few
            characters. Without it, they do.
        :param terrain_skirt_length: The terrain's skirts. Without it,
            :attr:`~mln.maps.TerrainSkirtLength.AUTO`.
        :param terrain_drape_memory_limit: The most GPU memory, in bytes, for the
            layers drawn over the terrain. Past it, the terrain farthest from the
            center of the view looks blurrier. Without it, there's no limit.
        :param text_language: The language of the map's text, a BCP 47 tag such as
            ``sr`` or ``zh-Hant``. Fonts that draw some letters in forms of their
            own for a language, such as Serbian Cyrillic's or Traditional
            Chinese's, draw the text in that language's forms. It applies to the
            text that the map shapes with font files: a style's ``font-faces``,
            the :meth:`fallback font faces <mln.runtime.Runtime.create_map>` and
            the system's fonts. Without it, each font's default forms.
        :raises ~mln.errors.InvalidArgumentError: when the :meth:`initial extent
            <mln.runtime.Runtime.create_map>` has no area or a scale factor that
            isn't finite and positive, or the :meth:`fallback font faces
            <mln.runtime.Runtime.create_map>` aren't a list of font files.
        """

    async def __aenter__(self) -> Self:
        """Returns the runtime."""

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        """Releases the runtime, as :meth:`release` does, unless it was released
        already. When the block raised, a release that fails disposes of the
        runtime instead, so that the block's exception propagates.
        """

def get_network_status() -> NetworkStatus:
    """Reads whether the library may currently use the network.

    In :attr:`~mln.runtime.NetworkMode.AUTOMATIC`, it's the operating system's
    latest reachability while a runtime is alive, and
    :attr:`~mln.runtime.NetworkStatus.ONLINE` otherwise.
    """

def get_network_mode() -> NetworkMode:
    """Reads how the library decides whether it may use the network."""

def set_network_mode(mode: NetworkMode) -> None:
    """Sets how the library decides whether it may use the network.

    The mode starts as :attr:`~mln.runtime.NetworkMode.AUTOMATIC` and applies to
    every runtime in the process. While the status is
    :attr:`~mln.runtime.NetworkStatus.OFFLINE`, the library starts no network
    requests. The requests that wait retry when the status returns to
    :attr:`~mln.runtime.NetworkStatus.ONLINE` or the active network path changes.
    """

# ---- mln.style ----

"""Read and change the sources, layers, and images of a map's style."""

import enum
from collections.abc import Sequence
from dataclasses import dataclass

from mln import Json
from mln.maps import LatLngBounds, UnitBezier

__all__ = [
    "CanonicalTileId",
    "GeoJsonSourceInfo",
    "ImageContent",
    "ImageStretch",
    "PremultipliedRgba8Image",
    "StyleImageInfo",
    "StyleImageTextFit",
    "StyleLayerInfo",
    "StyleLayerVisibility",
    "StyleRasterDemEncoding",
    "StyleSourceInfo",
    "StyleSourceTileInfo",
    "StyleSourceType",
    "StyleTileScheme",
    "StyleTransitionOptions",
    "StyleVectorTileEncoding",
]

@dataclass(frozen=True, slots=True)
class CanonicalTileId:
    """A tile's zoom level ``z``, column ``x``, and row ``y``, with row 0 at the
    north.
    """

    z: int
    x: int
    y: int

class StyleSourceType(enum.IntEnum):
    """The type of a style source."""

    UNKNOWN = 0
    """A type that a registry adds, such as a plugin source's."""
    VECTOR = 1
    RASTER = 2
    RASTER_DEM = 3
    GEO_JSON = 4
    IMAGE = 5
    VIDEO = 6

class StyleTileScheme(enum.IntEnum):
    """Whether a tileset counts tile rows from the north (XYZ) or the south (TMS)."""

    XYZ = 0
    TMS = 1

class StyleVectorTileEncoding(enum.IntEnum):
    """The format of vector tiles."""

    MVT = 0
    """Mapbox Vector Tiles."""
    MLT = 1
    """MapLibre Tiles."""

class StyleRasterDemEncoding(enum.IntEnum):
    """How a raster DEM tile encodes elevation in its colors."""

    MAPBOX = 0
    TERRARIUM = 1

@dataclass(frozen=True, slots=True)
class ImageStretch:
    """A range of image pixels, from ``from`` to ``to``, that stretches to fit text."""

    from_: float
    to: float

@dataclass(frozen=True, slots=True)
class ImageContent:
    """The area of an image, in image pixels, that text fits inside."""

    left: float
    top: float
    right: float
    bottom: float

class StyleImageTextFit(enum.IntEnum):
    """How an image stretches to fit text along one axis."""

    STRETCH_OR_SHRINK = 0
    STRETCH_ONLY = 1
    PROPORTIONAL = 2

class StyleLayerVisibility(enum.IntEnum):
    """Whether a layer shows."""

    VISIBLE = 0
    NONE = 1

@dataclass(frozen=True, slots=True)
class StyleSourceTileInfo:
    """The tiles of a source, as the style lists them."""

    tile_urls: Sequence[str]
    min_zoom: float
    max_zoom: float
    scheme: StyleTileScheme

@dataclass(frozen=True, slots=True)
class GeoJsonSourceInfo:
    """The options of a GeoJSON source in the map's style, as the keyword arguments
    describes them.
    """

    min_zoom: float
    max_zoom: float
    tolerance: float
    cluster_max_zoom: float
    cluster_properties: Json | None
    """The ``clusterProperties`` object, or none."""
    buffer: int
    cluster_radius: int
    cluster_min_points: int
    line_metrics: bool
    cluster: bool

@dataclass(frozen=True, slots=True)
class StyleSourceInfo:
    """A source in the map's style."""

    id: str
    source_type: StyleSourceType
    is_volatile: bool
    attribution: str | None
    """The source's attribution, if any."""
    url: str | None
    """The URL of the source's TileJSON or data, if any."""
    tile_json: StyleSourceTileInfo | None
    """The tiles that the style lists in the source itself, instead of at a URL."""
    bounds: LatLngBounds | None
    tile_size: int | None
    vector_encoding: StyleVectorTileEncoding | None
    raster_encoding: StyleRasterDemEncoding | None
    geo_json: GeoJsonSourceInfo | None
    """A GeoJSON source's options."""

@dataclass(frozen=True, slots=True)
class StyleLayerInfo:
    """A layer in the map's style."""

    id: str
    layer_type: str
    """The layer's `type <https://maplibre.org/maplibre-style-spec/layers/#type>`_,
    such as ``fill``.
    """
    source_id: str | None
    """The ID of the layer's source, for a layer that has one."""
    source_layer: str | None
    """The layer of a vector source that the layer draws, if any."""
    min_zoom: float
    """The zoom level where the layer starts to show, or negative infinity when the
    layer doesn't set one.
    """
    max_zoom: float
    """The zoom level where the layer stops showing, or infinity when the layer
    doesn't set one.
    """
    visibility: StyleLayerVisibility

@dataclass(frozen=True, slots=True)
class PremultipliedRgba8Image:
    """An image of 8-bit RGBA pixels whose colors are multiplied by their alpha."""

    width: int
    height: int
    stride: int
    """The number of bytes from the start of one row to the start of the next, at
    least ``width`` * 4.
    """
    pixels: bytes
    """The rows of pixels, ``stride`` bytes apart, from the top row down."""

@dataclass(frozen=True, slots=True)
class StyleImageInfo:
    """An image in the map's style."""

    width: int
    height: int
    pixels: bytes
    """The premultiplied RGBA pixels, in rows of ``width`` * 4 bytes, from the top
    row down.
    """
    stretch_x: Sequence[ImageStretch]
    stretch_y: Sequence[ImageStretch]
    content: ImageContent | None
    text_fit_width: StyleImageTextFit | None
    text_fit_height: StyleImageTextFit | None
    pixel_ratio: float
    sdf: bool
    keep_unused: bool

@dataclass(frozen=True, slots=True, kw_only=True)
class StyleTransitionOptions:
    """The default
    `transition <https://maplibre.org/maplibre-style-spec/transition/>`_ for
    changes to a style's paint properties.
    """

    duration_ms: float | None = None
    delay_ms: float | None = None
    enable_placement_transitions: bool | None = None
    """Whether symbols fade in and out as the map places them. Without it, they do."""
    easing: UnitBezier | None = None
    """The share of the change that a transition shows over the share of its
    duration. Without it, transitions ease in and out with (0.65, 0, 0.35, 1). A
    style can't set it, so loading a style clears it.
    """

# ---- mln.style_expression ----

"""Parse and evaluate style expressions without a map."""

import enum
from collections.abc import Sequence
from dataclasses import dataclass
from typing import final

from mln import Json
from mln.maps import LatLng
from mln.registry import Registry
from mln.style import CanonicalTileId

__all__ = [
    "StyleExpression",
    "StyleExpressionCamera",
    "StyleExpressionInfo",
    "StyleExpressionType",
    "StyleExpressionTypeKind",
]

class StyleExpressionTypeKind(enum.IntEnum):
    """The type of a style expression's result, or of the items of an array result."""

    VALUE = 0
    """Any type."""
    NUMBER = 1
    STRING = 2
    BOOLEAN = 3
    COLOR = 4
    OBJECT = 5
    FORMATTED = 6
    IMAGE = 7
    PADDING = 8
    VARIABLE_ANCHOR_OFFSET_COLLECTION = 9
    ARRAY = 10

@dataclass(frozen=True, slots=True)
class StyleExpressionType:
    """The type of a style expression's result."""

    kind: StyleExpressionTypeKind
    item_kind: StyleExpressionTypeKind
    """The type of each item when ``kind`` is
    :attr:`~mln.style_expression.StyleExpressionTypeKind.ARRAY`. It can't be an
    array itself.
    """
    item_count: int
    """The length of an array, or 0 for any length."""

@dataclass(frozen=True, slots=True)
class StyleExpressionCamera:
    """Camera state supplied when evaluating a standalone style expression."""

    zoom: float
    bearing: float
    """Bearing in degrees clockwise from north."""
    pitch: float
    """Pitch in degrees from nadir."""
    roll: float
    """Roll in degrees."""
    field_of_view: float
    """Vertical field of view in degrees."""
    center: LatLng
    """Camera center in WGS84 degrees."""
    center_altitude: float
    """Center altitude in meters above sea level."""
    viewport_width: float
    """Viewport width in logical pixels."""
    viewport_height: float
    """Viewport height in logical pixels."""
    meters_per_pixel: float
    """Ground resolution at the camera center in meters per logical pixel."""
    is_globe: bool
    """True when evaluating in globe projection."""

@dataclass(frozen=True, slots=True)
class StyleExpressionInfo:
    """What a style expression's result depends on."""

    is_feature_constant: bool
    """True when the result doesn't depend on the feature or its state."""
    is_zoom_constant: bool
    """True when the result doesn't depend on the zoom level."""

@final
class StyleExpression:
    """A parsed style expression, which any number of threads may evaluate at once."""

    def __init__(
        self,
        expression: Json,
        *,
        expected_type: StyleExpressionType | None = None,
        registry: Registry | None = None,
    ) -> None:
        """Parses a style
        `expression <https://maplibre.org/maplibre-style-spec/expressions/>`_ to
        evaluate without a map.

        :param expected_type: The type that the result must have.
        :param registry: The registry whose expression functions are available
            while parsing. Without one, parsing has the MapLibre Style Spec's
            built-in functions.
        :raises ~mln.errors.InvalidArgumentError: when ``expression`` isn't a
            valid expression, or its result can't have the expected type.
        """

    def get_info(self) -> StyleExpressionInfo:
        """Reads what a style expression's result depends on."""

    def evaluate(
        self,
        *,
        zoom: float | None = None,
        color_ramp_parameter: float | None = None,
        feature: Json | None = None,
        feature_state: Json | None = None,
        global_state: Json | None = None,
        canonical_tile_id: CanonicalTileId | None = None,
        available_images: Sequence[str] = (),
        camera: StyleExpressionCamera | None = None,
    ) -> Json:
        """Evaluates a style expression, and returns its result as a JSON value.

        A number in the result that isn't finite has no value. An sRGB color is
        ``["rgba", r, g, b, a]``, with red, green, and blue from 0 to 255 and
        alpha from 0 to 1, and a wide-gamut color is ``["to-color",
        "color(display-p3 …)"]``, each exact only to single precision. Formatted
        text is a ``["format", …]`` expression, an image is ``{"name": …,
        "available": …}``, padding is ``[top, right, bottom, left]``, and a
        variable anchor offset is ``[anchor, [x, y], …]``.

        :param color_ramp_parameter: The value of ``heatmap-density``,
            ``line-progress``, and ``elevation``.
        :param feature: The feature to evaluate against, as a GeoJSON feature, if
            any.
        :param feature_state: The feature's state, as a JSON object, if any.
        :param global_state: The values that ``global-state`` reads, as a JSON
            object, if any.
        :param canonical_tile_id: The tile that holds the feature. ``within`` and
            ``distance`` need it to read the feature's geometry.
        :param available_images: The IDs of the images that ``image`` treats as
            available.
        :param camera: Camera state read by custom ``CAMERA`` expression
            functions.
        :raises ~mln.errors.InvalidArgumentError: when the expression fails to
            evaluate, such as when it reads an input that isn't set.
        """

# ---- mln.texture ----

"""Read the pixels and textures of the frames that a render session renders."""

from collections.abc import Sequence
from dataclasses import dataclass

from mln.render_target import VulkanNonDispatchableHandle

__all__ = [
    "AcquiredFrameInfo",
    "AndroidHardwareBufferFrame",
    "D3d12TextureFrame",
    "DmaBufFrame",
    "DmaBufPlane",
    "DxgiSharedTextureFrame",
    "IoSurfaceFrame",
    "MetalTextureFrame",
    "OpaqueFdDepth",
    "OpaqueFdFrame",
    "OpenGlTextureFrame",
    "VulkanTextureFrame",
    "WebGlTextureFrame",
    "WebGpuTextureFrame",
]

@dataclass(frozen=True, slots=True)
class AcquiredFrameInfo:
    """The texture of an acquired frame, whatever its render backend."""

    width: int
    """The texture's width in pixels."""
    height: int
    """The texture's height in pixels."""
    scale_factor: float
    """The map's scale factor in the frame."""
    slot: int
    """The texture's index in its ring: in a borrowed ring's descriptor's
    ``textures``, or among an exported ring's textures.
    """

@dataclass(frozen=True, slots=True)
class MetalTextureFrame:
    """The Metal texture of an acquired frame.

    The depth members are set when the frame has a depth texture: one of a
    borrowed ring's
    :attr:`~mln.render_target.MetalBorrowedTexturesTarget.depth_textures`, or an
    exported ring's with :meth:`keep_depth <mln.maps.Map.attach>`. Otherwise they
    are zero.
    """

    texture: int
    """The ``MTLTexture``."""
    device: int
    """The texture's ``MTLDevice``."""
    pixel_format: int
    """The texture's ``MTLPixelFormat``."""
    depth_texture: int | None
    """The ``MTLTexture`` that holds the frame's depth and stencil."""
    depth_pixel_format: int
    """The depth texture's ``MTLPixelFormat``."""

@dataclass(frozen=True, slots=True)
class VulkanTextureFrame:
    """The Vulkan image of an acquired frame.

    The depth members are set when the frame has a depth image, as for
    :class:`~mln.texture.MetalTextureFrame`. Otherwise they are zero.
    """

    image: VulkanNonDispatchableHandle
    """The ``VkImage``."""
    image_view: VulkanNonDispatchableHandle
    """The ``VkImageView``."""
    device: int
    """The image's ``VkDevice``."""
    format: int
    """The image's ``VkFormat``."""
    layout: int
    """The ``VkImageLayout`` that the frame left the image in."""
    depth_image: VulkanNonDispatchableHandle | None
    """The ``VkImage`` that holds the frame's depth and stencil."""
    depth_image_view: VulkanNonDispatchableHandle | None
    """A ``VkImageView`` of the depth image's depth and stencil aspects."""
    depth_format: int
    """The depth image's ``VkFormat``."""
    depth_layout: int
    """The ``VkImageLayout`` that the frame left the depth image in."""

@dataclass(frozen=True, slots=True)
class WebGpuTextureFrame:
    """The WebGPU texture of an acquired frame.

    The depth members are set when the frame has a depth texture, as for
    :class:`~mln.texture.MetalTextureFrame`. Otherwise they are none.
    """

    texture: int
    """The ``GPUTexture``."""
    device: int
    """The texture's ``GPUDevice``."""
    format: str
    """The texture's ``GPUTextureFormat``."""
    depth_texture: int | None
    """The ``GPUTexture`` that holds the frame's depth and stencil."""
    depth_format: str | None
    """The depth texture's ``GPUTextureFormat``."""

@dataclass(frozen=True, slots=True)
class OpenGlTextureFrame:
    """The OpenGL texture of an acquired frame.

    The depth members are set when the frame has a depth texture, as for
    :class:`~mln.texture.MetalTextureFrame`. Otherwise they are zero.
    """

    texture: int
    target: int
    depth_texture: int | None
    """The ``GL_TEXTURE_2D`` texture that holds the frame's depth and stencil."""
    depth_internal_format: int
    """The depth texture's internal format, such as ``GL_DEPTH24_STENCIL8``, or zero
    for a borrowed ring's.
    """

@dataclass(frozen=True, slots=True)
class WebGlTextureFrame:
    """The WebGL2 texture of an acquired frame.

    The depth member is set when the frame has a depth texture: one of a borrowed
    ring's :attr:`~mln.render_target.WebGlBorrowedTexturesTarget.depth_textures`.
    """

    texture: int
    """The ``WebGLTexture``."""
    target: int
    """The texture's target (``GL_TEXTURE_2D``)."""
    depth_texture: int | None
    """The ``WebGLTexture`` that holds the frame's depth and stencil."""

@dataclass(frozen=True, slots=True)
class IoSurfaceFrame:
    """The IOSurface of an exported ring's acquired frame."""

    surface: int
    """The ``IOSurfaceRef``."""

@dataclass(frozen=True, slots=True)
class DmaBufPlane:
    """Where one plane of a dmabuf keeps its data."""

    fd: int
    """The file descriptor of the dmabuf that holds the plane. The planes of a buffer
    often share one.
    """
    offset: int
    """The bytes from the start of the dmabuf to the plane's first byte."""
    stride: int
    """The bytes from the start of one row to the start of the next."""

@dataclass(frozen=True, slots=True)
class DmaBufFrame:
    """The dmabuf of an exported ring's acquired frame."""

    fourcc: int
    modifier: int
    planes: Sequence[DmaBufPlane]
    """The buffer's planes, in the order that its fourcc and modifier define. Import
    all of them, as ``EGL_EXT_image_dma_buf_import_modifiers`` planes 0 and up, or
    with one ``zwp_linux_buffer_params_v1.add`` call each.
    """

@dataclass(frozen=True, slots=True)
class AndroidHardwareBufferFrame:
    """The Android hardware buffer of an exported ring's acquired frame."""

    buffer: int
    """The ``AHardwareBuffer*``."""

@dataclass(frozen=True, slots=True)
class D3d12TextureFrame:
    """The D3D12 texture of an acquired frame.

    The depth members are set when the frame has a depth texture, as for
    :class:`~mln.texture.MetalTextureFrame`. Otherwise they are zero.
    """

    resource: int
    """The ``ID3D12Resource``."""
    device: int
    """The resource's ``ID3D12Device``."""
    format: int
    """The resource's ``DXGI_FORMAT``."""
    state: int
    """The ``D3D12_RESOURCE_STATES`` that the frame left the resource in."""
    depth_resource: int | None
    """The ``ID3D12Resource`` that holds the frame's depth and stencil."""
    depth_format: int
    """The depth resource's ``DXGI_FORMAT``."""
    depth_state: int
    """The ``D3D12_RESOURCE_STATES`` that the frame left the depth resource in."""

@dataclass(frozen=True, slots=True)
class DxgiSharedTextureFrame:
    """The DXGI shared texture of an exported ring's acquired frame."""

    format: int
    """The texture's ``DXGI_FORMAT``."""
    handle: int
    """The texture's shared NT ``HANDLE``."""

@dataclass(frozen=True, slots=True)
class OpaqueFdFrame:
    """The memory of an exported ring's acquired frame, as an opaque file descriptor.

    The memory holds a 2D Vulkan image of ``format``, with one mip level, one
    layer, optimal tiling, and the usage ``VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT``,
    ``VK_IMAGE_USAGE_SAMPLED_BIT``, and ``VK_IMAGE_USAGE_TRANSFER_SRC_BIT``, which
    a Vulkan image that imports it has too. In OpenGL, import it with
    ``glImportMemoryFdEXT()`` and ``GL_HANDLE_TYPE_OPAQUE_FD_EXT``, and make the
    texture with ``GL_TEXTURE_TILING_EXT`` set to ``GL_OPTIMAL_TILING_EXT`` and
    ``glTexStorageMem2DEXT()`` at offset 0. Each frame leaves the image in
    ``VK_IMAGE_LAYOUT_GENERAL``, released to ``VK_QUEUE_FAMILY_EXTERNAL``.
    """

    fd: int
    """The file descriptor of the image's memory."""
    allocation_size: int
    """The size of the memory in bytes."""
    dedicated: bool
    """Whether the memory is the image's own, which an import says, such as with
    ``GL_DEDICATED_MEMORY_OBJECT_EXT``.
    """
    format: int
    """The image's ``VkFormat``: ``VK_FORMAT_R8G8B8A8_UNORM``, OpenGL's ``GL_RGBA8``."""
    depth: OpaqueFdDepth | None
    """The memory of the frame's depth image, with
    :meth:`keep_depth <mln.maps.Map.attach>` on a device whose
    :attr:`~mln.gpu_device.GpuDeviceCapabilities.depth_export_kinds` has
    :attr:`~mln.render_target.GpuExportKind.OPAQUE_FD`. None otherwise.
    """

@dataclass(frozen=True, slots=True)
class OpaqueFdDepth:
    """The memory of an exported ring's depth image, as an opaque file descriptor.

    The memory holds a 2D Vulkan image of ``format``, with one mip level, one
    layer, optimal tiling, and the usage
    ``VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT``,
    ``VK_IMAGE_USAGE_SAMPLED_BIT``, and ``VK_IMAGE_USAGE_TRANSFER_SRC_BIT``. Each
    frame leaves it in ``VK_IMAGE_LAYOUT_GENERAL``, released to
    ``VK_QUEUE_FAMILY_EXTERNAL``. In OpenGL, import it as the frame's image, and
    make its texture with the internal format that
    :class:`~mln.render_target.DepthStencilFormats` names for ``format``.
    """

    fd: int
    """The file descriptor of the depth image's memory."""
    allocation_size: int
    """The size of the memory in bytes."""
    dedicated: bool
    """Whether the memory is the depth image's own."""
    format: int
    """The depth image's ``VkFormat``."""
