"""A gesture recognizer takes its options, notches included, and inputs, and
reports events as the union's boxed values."""

import pytest
from conftest import map_options, run, runtime
from gi.repository import GLib, MapLibre


def point(x: float, y: float) -> MapLibre.ScreenPoint:
    value = MapLibre.ScreenPoint()
    (value.x, value.y) = (x, y)
    return value


def zoom_notches(*notches: tuple[float, float, int]) -> MapLibre.GestureOptions:
    """Gesture options whose zoom reports `notches`: each a spacing, an offset
    and a kind."""
    axis = MapLibre.GestureAxisOptions.new()
    axis.props.notches = GLib.Variant("a(ddu)", list(notches))
    axes = MapLibre.GestureAxes.new()
    axes.props.zoom = axis
    options = MapLibre.GestureOptions.new()
    options.props.axes = axes
    return options


def test_inputs_and_events_cross_as_the_unions_boxed_values() -> None:
    position = point(10, 20)
    down = MapLibre.GesturePointerDown()
    down.id = 1
    down.kind = MapLibre.PointerKind.MOUSE
    down.position = position
    down.drag_action = MapLibre.GestureDragAction.PAN
    down.flags = MapLibre.GesturePointerFlags(0)
    up = MapLibre.GesturePointer()
    (up.id, up.position) = (1, position)

    async def recognizes() -> None:
        options = map_options()
        options.props.map_mode = MapLibre.MapMode.STATIC
        the_map = await runtime().create_map_async(options, None)
        recognizer = the_map.create_gesture_recognizer(zoom_notches((1.0, 0.0, 7)))
        pressed = recognizer.handle_input(
            MapLibre.GestureInput.new_pointer_down(down), 0.0
        )
        lifted = recognizer.handle_input(MapLibre.GestureInput.new_pointer_up(up), 10.0)
        assert pressed.get_handled()
        assert pressed.get_events() == []
        events = lifted.get_events()
        assert [event.get_kind() for event in events] == [MapLibre.GestureEventKind.TAP]
        tap = events[0].get_tap()
        assert (tap.id, tap.position.x, tap.position.y) == (1, 10, 20)

    run(recognizes())


def test_notches_reach_the_library() -> None:
    async def creates() -> None:
        the_map = await runtime().create_map_async(map_options(), None)
        with pytest.raises(GLib.Error) as raised:
            the_map.create_gesture_recognizer(zoom_notches((0.0, 0.0, 7)))
        # A notch's spacing is positive.
        assert raised.value.code == MapLibre.Error.INVALID_ARGUMENT
        assert "notch" in raised.value.message

    run(creates())
