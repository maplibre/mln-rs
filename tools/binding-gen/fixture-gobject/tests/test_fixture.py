"""The fixture's adapter through its typelib, as an introspection host calls
it: construction, an `_async` call awaited on GLib's main loop, a GError of
`MAPLIBRE_ERROR`, a stream's ordered `item` signals on the main context, and a
`MapLibreSignal`'s coalesced wakes.

`mise run gobject:fixture` builds the typelib and runs these with
GI_TYPELIB_PATH naming it."""

import asyncio
import gc
import threading
from collections.abc import Coroutine
from typing import Any

import gi
import pytest

gi.require_version("MapLibre", "0")

from gi.events import GLibEventLoopPolicy  # noqa: E402
from gi.repository import GLib, MapLibre  # noqa: E402

POLICY = GLibEventLoopPolicy()


def run(coroutine: Coroutine[Any, Any, Any]) -> Any:
    """Runs `coroutine` on the main context's GLib event loop."""
    return POLICY.get_event_loop().run_until_complete(coroutine)


def new_runtime(cache_path: str = "cache.db") -> MapLibre.Runtime:
    options = MapLibre.RuntimeOptions(cache_path=cache_path)
    return MapLibre.Runtime.new(options)


def test_constructs_an_object_from_its_options() -> None:
    runtime = new_runtime("tiles.db")
    info = runtime.get_info()
    assert info.get_cache_path() == "tiles.db"
    assert info.get_map_count() == 0
    assert runtime.get_info().get_snapshot().get_data() in (None, b"")


def test_options_left_unset_hold_their_defaults() -> None:
    options = MapLibre.RuntimeOptions()
    assert not options.props.maximum_cache_size_set
    options.props.maximum_cache_size = 1024
    assert options.props.maximum_cache_size_set
    options.props.maximum_cache_size_set = False
    assert options.props.maximum_cache_size == 0


def test_awaits_an_async_call_on_the_main_loop() -> None:
    async def calls() -> None:
        runtime = new_runtime()
        assert await runtime.get_cache_size_async(None) == 0
        settings = await runtime.read_settings_async(None)
        assert settings.unpack() == {"label": ""}

    run(calls())


def test_completes_a_command() -> None:
    async def command() -> None:
        runtime = new_runtime()
        assert await runtime.set_cache_limit_async(4096, None)

    run(command())


def test_raises_the_error_of_its_kind() -> None:
    runtime = new_runtime()
    center = MapLibre.LatLng()
    center.latitude = 1.5
    surface = MapLibre.Surface.new_anchored(center)
    assert surface.get_kind() == MapLibre.SurfaceKind.ANCHORED
    map_ = runtime.create_map(surface)
    assert map_.get_surface().get_anchored().latitude == 1.5
    with pytest.raises(GLib.Error) as raised:
        map_.follow(map_)
    assert raised.value.domain == "maplibre-error-quark"
    assert raised.value.code == MapLibre.Error.INVALID_ARGUMENT


def test_one_object_has_one_gobject() -> None:
    runtime = new_runtime()
    map_ = runtime.create_map(MapLibre.Surface.new_detached())
    map_.follow(None)
    assert runtime.create_map(MapLibre.Surface.new_detached()) is not map_


def test_emits_a_streams_items_in_order_on_the_main_context() -> None:
    runtime = new_runtime()
    stream = runtime.events()
    items: list[int] = []

    async def receive() -> None:
        received = asyncio.get_running_loop().create_future()

        def on_item(_stream: MapLibre.Stream, event: MapLibre.RuntimeEvent) -> None:
            items.append(event.get_region())
            assert event.get_message() == f"event {event.get_region()}"
            if len(items) == 3 and not received.done():
                received.set_result(None)

        stream.connect("item", on_item)
        MapLibre.fixture_send_events(runtime, 3)
        await asyncio.wait_for(received, timeout=10)

    run(receive())
    assert items == [0, 1, 2]
    stream.close()
    MapLibre.fixture_send_events(runtime, 1)
    while GLib.MainContext.default().iteration(False):
        pass
    assert items == [0, 1, 2]


def test_a_full_stream_that_cant_drop_items_closes_with_an_overflow() -> None:
    runtime = new_runtime()
    stream = runtime.events()
    items: list[int] = []
    errors: list[GLib.Error | None] = []
    stream.connect("item", lambda _stream, event: items.append(event.get_region()))
    stream.connect("closed", lambda _stream, error: errors.append(error))

    async def receive() -> None:
        closed = asyncio.get_running_loop().create_future()
        stream.connect("closed", lambda *_: closed.done() or closed.set_result(None))
        MapLibre.fixture_send_events(runtime, 70)
        await closed

    run(receive())
    assert items == list(range(64))
    assert len(errors) == 1
    error = errors[0]
    assert error is not None
    assert error.domain == "maplibre-error-quark"
    assert error.code == MapLibre.Error.STREAM_OVERFLOW
    MapLibre.fixture_send_events(runtime, 1)
    while GLib.MainContext.default().iteration(False):
        pass
    assert items == list(range(64))


def drain(context: GLib.MainContext) -> None:
    """Dispatches what `context` has ready, without waiting."""
    while context.iteration(False):
        pass


def watched(signal: MapLibre.Signal | None) -> MapLibre.Runtime:
    """A runtime that wakes `signal` each time its cache is restored."""
    runtime = new_runtime()
    options = MapLibre.WatchOptions()
    if signal is not None:
        options.props.wake = signal
    assert runtime.watch(options)
    return runtime


def test_a_signal_emits_once_for_the_wakes_since_its_last_emission() -> None:
    signal = MapLibre.Signal.new()
    threads: list[int] = []
    signal.connect("wake", lambda _signal: threads.append(threading.get_ident()))
    runtime = watched(signal)
    snapshot = GLib.Bytes.new(b"")
    for _ in range(3):
        assert runtime.restore(snapshot)
    # A wake never emits in the call that wakes it.
    assert threads == []
    drain(GLib.MainContext.default())
    assert threads == [threading.get_ident()]
    # A wake from another thread emits on the signal's main context.
    waker = threading.Thread(target=runtime.restore, args=(snapshot,))
    waker.start()
    waker.join()
    drain(GLib.MainContext.default())
    assert threads == [threading.get_ident()] * 2


def test_a_signal_emits_on_the_context_that_was_thread_default_where_it_was_made() -> (
    None
):
    context = GLib.MainContext.new()
    context.push_thread_default()
    try:
        signal = MapLibre.Signal.new()
    finally:
        context.pop_thread_default()
    wakes: list[MapLibre.Signal] = []
    signal.connect("wake", wakes.append)
    assert watched(signal).restore(GLib.Bytes.new(b""))
    drain(GLib.MainContext.default())
    assert wakes == []
    drain(context)
    assert wakes == [signal]


def test_an_ended_signal_emits_no_wake_even_one_that_waits() -> None:
    for ended in ("closed", "dropped"):
        for waiting in (False, True):
            signal = MapLibre.Signal.new()
            wakes: list[None] = []
            signal.connect("wake", lambda _signal, wakes=wakes: wakes.append(None))
            runtime = watched(signal)
            if waiting:
                assert runtime.restore(GLib.Bytes.new(b""))
            kept = None
            if ended == "closed":
                signal.close()
                kept = signal
            # The wake holds no reference: a dropped signal is gone.
            del signal
            gc.collect()
            assert runtime.restore(GLib.Bytes.new(b""))
            drain(GLib.MainContext.default())
            assert wakes == [], f"{ended}, waiting={waiting}"
            del kept


def test_watch_options_without_a_signal_turn_the_wake_off() -> None:
    assert watched(None).restore(GLib.Bytes.new(b""))
    drain(GLib.MainContext.default())
