"""Feeds a widget's raw input to a map's gesture recognizer, which moves the
camera.

A drag pans, a right or Ctrl drag rotates and pitches, touches pan, pinch, twist
and tilt, a touchpad pinch zooms and rotates, a mouse wheel zooms about the
pointer, a touchpad scroll pans, and a double click zooms in, or out with Shift.
The arrow keys pan, plus and minus zoom, and Escape drops a drag. A release
keeps the map gliding.
"""

from __future__ import annotations

import logging
import math

from gi.repository import Gdk, GLib, Graphene, Gtk, MapLibre

log = logging.getLogger(__name__)

# The keys that pan, by how far the map's content moves, and that zoom, by how
# many levels.
KEY_PANS = {
    Gdk.KEY_Left: (100, 0),
    Gdk.KEY_Right: (-100, 0),
    Gdk.KEY_Up: (0, 100),
    Gdk.KEY_Down: (0, -100),
}
KEY_ZOOMS = {
    Gdk.KEY_plus: 1,
    Gdk.KEY_equal: 1,
    Gdk.KEY_KP_Add: 1,
    Gdk.KEY_minus: -1,
    Gdk.KEY_KP_Subtract: -1,
}

# A touchscreen's primary contact also arrives as button and motion events,
# which its touch events carry already.
EMULATED = (
    Gdk.EventType.BUTTON_PRESS,
    Gdk.EventType.MOTION_NOTIFY,
    Gdk.EventType.BUTTON_RELEASE,
)

MOUSE = 0


class Gestures:
    def __init__(self, widget: Gtk.Widget) -> None:
        self._widget = widget
        self._recognizer: MapLibre.GestureRecognizer | None = None
        # The mouse button that went down and hasn't lifted, and the touches
        # that have, by their recognizer IDs.
        self._button = 0
        self._touches: dict[Gdk.EventSequence, int] = {}
        self._next_touch = 1
        # The touchpad pinch's scale so far.
        self._pinch_scale = 1.0
        # When the recognizer next needs a tick.
        self._tick: int | None = None
        self._timeout: int | None = None

        events = Gtk.EventControllerLegacy()
        events.connect("event", self._on_event)
        widget.add_controller(events)
        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", self._on_key)
        keys.connect("modifiers", self._on_modifiers)
        widget.add_controller(keys)
        # Drags and keys whose end the widget can't see end here.
        focus = Gtk.EventControllerFocus()
        focus.connect("leave", lambda _focus: self._cancel())
        widget.add_controller(focus)

    def set_map(self, the_map: MapLibre.Map | None) -> None:
        """Moves `the_map`'s camera from now on, or no map's."""
        self._cancel()
        self._recognizer = (
            the_map.create_gesture_recognizer(None) if the_map is not None else None
        )
        self._schedule(None)

    # PyGObject can't pass the signal's event, a GdkEvent, which is no GObject,
    # so the handler reads it from the controller.
    def _on_event(self, controller: Gtk.EventControllerLegacy, _event: None) -> bool:
        event = controller.get_current_event()
        kind = event.get_event_type()
        if event.get_pointer_emulated() and kind in EMULATED:
            return False
        match kind:
            case Gdk.EventType.BUTTON_PRESS:
                return self._on_press(event)
            case Gdk.EventType.MOTION_NOTIFY if self._button:
                return self._handle_pointer("pointer_move", MOUSE, event)
            case Gdk.EventType.BUTTON_RELEASE if event.get_button() == self._button:
                self._button = 0
                return self._handle_pointer("pointer_up", MOUSE, event)
            case Gdk.EventType.TOUCH_BEGIN:
                self._widget.grab_focus()
                self._touches[event.get_event_sequence()] = self._next_touch
                self._next_touch += 1
                return self._handle_down(
                    self._touches[event.get_event_sequence()],
                    MapLibre.PointerKind.TOUCH,
                    MapLibre.GestureDragAction.PAN,
                    event,
                    # Touches pinch, and a held second tap zooms.
                    MapLibre.GesturePointerFlags.ALLOW_PINCH
                    | MapLibre.GesturePointerFlags.ALLOW_TAP_DRAG,
                )
            case Gdk.EventType.TOUCH_UPDATE:
                touch = self._touches.get(event.get_event_sequence())
                return touch is not None and self._handle_pointer(
                    "pointer_move", touch, event
                )
            case Gdk.EventType.TOUCH_END:
                touch = self._touches.pop(event.get_event_sequence(), None)
                return touch is not None and self._handle_pointer(
                    "pointer_up", touch, event
                )
            case Gdk.EventType.TOUCH_CANCEL:
                touch = self._touches.pop(event.get_event_sequence(), None)
                return touch is not None and self._handle_pointer(
                    "pointer_cancel", touch, event
                )
            case Gdk.EventType.SCROLL:
                return self._on_scroll(event)
            case Gdk.EventType.TOUCHPAD_PINCH:
                return self._on_pinch(event)
        return False

    # The primary button pans and the secondary one rotates and tilts. The
    # others mean nothing to the map.
    def _on_press(self, event: Gdk.ButtonEvent) -> bool:
        button = event.get_button()
        if self._button or button not in (Gdk.BUTTON_PRIMARY, Gdk.BUTTON_SECONDARY):
            return False
        self._widget.grab_focus()
        self._button = button
        pen = event.get_device().get_source() == Gdk.InputSource.PEN
        return self._handle_down(
            MOUSE,
            MapLibre.PointerKind.PEN if pen else MapLibre.PointerKind.MOUSE,
            MapLibre.GestureDragAction.ROTATE
            if button == Gdk.BUTTON_SECONDARY
            else MapLibre.GestureDragAction.PAN,
            event,
            MapLibre.GesturePointerFlags(0),
        )

    # A wheel's detents zoom a third of a level each, eased, and a touchpad's
    # scrolling pans.
    def _on_scroll(self, event: Gdk.ScrollEvent) -> bool:
        match event.get_direction():
            case Gdk.ScrollDirection.UP:
                dx, dy = 0.0, -1.0
            case Gdk.ScrollDirection.DOWN:
                dx, dy = 0.0, 1.0
            case Gdk.ScrollDirection.SMOOTH:
                dx, dy = event.get_deltas()
            case _:
                return False
        if dx == 0 and dy == 0:
            return False
        if event.get_unit() == Gdk.ScrollUnit.WHEEL:
            return self._handle_delta(event, discrete=True, zoom=-dy / 3)
        return self._handle_delta(event, pan=(-dx, -dy))

    # GTK reports the pinch's scale since it began, and its turn since the last
    # event, clockwise in radians. Its updates are continuous deltas, which
    # glide on when it ends.
    def _on_pinch(self, event: Gdk.TouchpadEvent) -> bool:
        match event.get_gesture_phase():
            case Gdk.TouchpadGesturePhase.BEGIN:
                self._pinch_scale = 1.0
                return True
            case Gdk.TouchpadGesturePhase.UPDATE:
                scale = event.get_pinch_scale()
                zoom = math.log2(scale / self._pinch_scale)
                self._pinch_scale = scale
                bearing = -math.degrees(event.get_pinch_angle_delta())
                return self._handle_delta(event, zoom=zoom, bearing=bearing)
            case Gdk.TouchpadGesturePhase.END:
                end = MapLibre.GestureDeltaEnd.new(None)
                return self._handle(MapLibre.GestureInput.new_delta_end(end))
        return self._handle(MapLibre.GestureInput.new_delta_cancel())

    def _on_key(
        self,
        _controller: Gtk.EventControllerKey,
        keyval: int,
        _keycode: int,
        _state: Gdk.ModifierType,
    ) -> bool:
        if keyval == Gdk.KEY_Escape and self._button:
            self._button = 0
            return self._handle(
                MapLibre.GestureInput.new_pointer_cancel(pointer(MOUSE))
            )
        if keyval in KEY_PANS:
            delta = gesture_delta(None, discrete=True, pan=KEY_PANS[keyval])
        elif keyval in KEY_ZOOMS:
            delta = gesture_delta(None, discrete=True, zoom=KEY_ZOOMS[keyval])
        else:
            return False
        return self._handle(MapLibre.GestureInput.new_delta(delta))

    # Ctrl rotates and tilts on a drag, and Shift zooms out on a double click.
    def _on_modifiers(
        self, _controller: Gtk.EventControllerKey, state: Gdk.ModifierType
    ) -> bool:
        modes = MapLibre.GestureModes(0)
        if state & Gdk.ModifierType.CONTROL_MASK:
            modes |= MapLibre.GestureModes.ROTATE
        if state & Gdk.ModifierType.SHIFT_MASK:
            modes |= MapLibre.GestureModes.ZOOM_OUT
        self._handle(MapLibre.GestureInput.new_modes(modes))
        return False

    # Cancels the pointers that are down, and lets go of the keys.
    def _cancel(self) -> None:
        if self._button:
            self._button = 0
            self._handle(MapLibre.GestureInput.new_pointer_cancel(pointer(MOUSE)))
        for touch in self._touches.values():
            self._handle(MapLibre.GestureInput.new_pointer_cancel(pointer(touch)))
        self._touches.clear()
        self._handle(MapLibre.GestureInput.new_modes(MapLibre.GestureModes(0)))

    def _handle_down(
        self,
        pointer_id: int,
        kind: MapLibre.PointerKind,
        drag_action: MapLibre.GestureDragAction,
        event: Gdk.Event,
        flags: MapLibre.GesturePointerFlags,
    ) -> bool:
        down = MapLibre.GesturePointerDown()
        down.id = pointer_id
        down.kind = kind
        down.position = self._position(event)
        down.drag_action = drag_action
        down.flags = flags
        return self._handle(MapLibre.GestureInput.new_pointer_down(down))

    def _handle_pointer(self, kind: str, pointer_id: int, event: Gdk.Event) -> bool:
        constructor = getattr(MapLibre.GestureInput, f"new_{kind}")
        return self._handle(constructor(pointer(pointer_id, self._position(event))))

    def _handle_delta(
        self,
        event: Gdk.Event,
        *,
        discrete: bool = False,
        pan: tuple[float, float] = (0, 0),
        zoom: float = 0,
        bearing: float = 0,
    ) -> bool:
        delta = gesture_delta(
            self._position(event),
            discrete=discrete,
            pan=pan,
            zoom=zoom,
            bearing=bearing,
        )
        return self._handle(MapLibre.GestureInput.new_delta(delta))

    # Whether the recognizer used the input.
    def _handle(self, gesture_input: MapLibre.GestureInput) -> bool:
        if self._recognizer is None:
            return False
        try:
            result = self._recognizer.handle_input(gesture_input, now())
        except GLib.Error as error:
            log.warning("gesture input failed: %s", error.message)
            return False
        self._schedule(result)
        return result.get_handled()

    # Ticks the recognizer when its last result asks: at every tick of the
    # widget's frame clock while something moves, or at a time.
    def _schedule(self, result: MapLibre.GestureResult | None) -> None:
        if self._timeout is not None:
            GLib.source_remove(self._timeout)
            self._timeout = None
        next_tick = result.get_next_tick() if result is not None else None
        if next_tick == MapLibre.GestureNextTick.FRAME:
            if self._tick is None:
                self._tick = self._widget.add_tick_callback(self._on_frame)
            return
        if self._tick is not None:
            self._widget.remove_tick_callback(self._tick)
            self._tick = None
        if next_tick == MapLibre.GestureNextTick.AT:
            delay = max(0, math.ceil(result.get_next_tick_ms() - now()))
            self._timeout = GLib.timeout_add(delay, self._on_timeout)

    def _on_frame(self, _widget: Gtk.Widget, _clock: Gdk.FrameClock) -> bool:
        self._tick = None
        self._tick_recognizer()
        return GLib.SOURCE_REMOVE

    def _on_timeout(self) -> bool:
        self._timeout = None
        self._tick_recognizer()
        return GLib.SOURCE_REMOVE

    def _tick_recognizer(self) -> None:
        if self._recognizer is None:
            return
        try:
            self._schedule(self._recognizer.tick(now()))
        except GLib.Error as error:
            log.warning("gesture tick failed: %s", error.message)

    # An event's position in the widget, in logical pixels. GDK reports it in
    # the surface, which may also hold the window's shadow.
    def _position(self, event: Gdk.Event) -> MapLibre.ScreenPoint:
        _, x, y = event.get_position()
        native = self._widget.get_native()
        offset_x, offset_y = native.get_surface_transform()
        surface_point = Graphene.Point().init(x - offset_x, y - offset_y)
        _, point = native.compute_point(self._widget, surface_point)
        return screen_point(point.x, point.y)


# Inputs and ticks share one clock, in milliseconds.
def now() -> float:
    return GLib.get_monotonic_time() / 1000


def screen_point(x: float, y: float) -> MapLibre.ScreenPoint:
    point = MapLibre.ScreenPoint()
    (point.x, point.y) = (x, y)
    return point


def pointer(
    pointer_id: int, position: MapLibre.ScreenPoint | None = None
) -> MapLibre.GesturePointer:
    value = MapLibre.GesturePointer()
    value.id = pointer_id
    value.position = position or screen_point(0, 0)
    return value


def gesture_delta(
    anchor: MapLibre.ScreenPoint | None,
    *,
    discrete: bool = False,
    pan: tuple[float, float] = (0, 0),
    zoom: float = 0,
    bearing: float = 0,
) -> MapLibre.GestureDelta:
    """A delta that holds `anchor` in place, or the camera's center without
    one."""
    return MapLibre.GestureDelta.new(
        anchor, discrete, screen_point(*pan), zoom, bearing, 0
    )
