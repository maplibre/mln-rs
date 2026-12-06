"""A gesture recognizer takes inputs and reports events as the union's dataclasses."""

from mln import gesture, maps, runtime


async def test_inputs_and_events_cross_as_the_unions_dataclasses() -> None:
    position = maps.ScreenPoint(x=10.0, y=20.0)
    down = gesture.GesturePointerDown(
        id=1,
        kind=gesture.PointerKind.MOUSE,
        position=position,
        drag_action=gesture.GestureDragAction.PAN,
        flags=gesture.GesturePointerFlags(0),
    )
    up = gesture.PointerUpGestureInput(gesture.GesturePointer(id=1, position=position))
    extent = maps.LogicalExtent(width=256, height=256, scale_factor=1.0)
    notches = [gesture.GestureNotch(spacing=1.0, offset=0.0, kind=7)]
    async with runtime.Runtime() as rt:
        async with await rt.create_map(
            initial_extent=extent, map_mode=maps.MapMode.STATIC
        ) as the_map:
            recognizer = the_map.create_gesture_recognizer(
                axes=gesture.GestureAxes(
                    zoom=gesture.GestureAxisOptions(notches=notches)
                ),
            )
            pressed = recognizer.handle_input(down, 0.0)
            lifted = recognizer.handle_input(up, 10.0)
    assert pressed.handled
    assert list(pressed.events) == []
    assert list(lifted.events) == [
        gesture.TapGestureEvent(gesture.GestureTap(id=1, position=position))
    ]
