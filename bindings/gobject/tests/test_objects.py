"""Objects: their constructors, their one `GObject` each, and their two-phase
teardown."""

import asyncio
import gc
import threading

import pytest
from conftest import map_options, run, runtime
from gi.repository import GLib, GObject, MapLibre


def test_creates_an_object_with_or_without_its_options() -> None:
    for options in (None, MapLibre.RuntimeOptions.new()):
        created = MapLibre.Runtime.new(options)
        assert isinstance(created, MapLibre.Runtime)
        assert created.release_in_background()


def test_each_object_has_its_own_gobject() -> None:
    async def creates() -> None:
        rt = runtime()
        first = await rt.create_map_async(map_options(), None)
        second = await rt.create_map_async(map_options(), None)
        assert isinstance(first, MapLibre.Map)
        assert first is not second
        assert first != second

    run(creates())


def test_an_object_from_the_library_is_the_gobject_that_holds_it() -> None:
    async def events() -> None:
        rt = runtime()
        stream = rt.events()
        sources: list[MapLibre.Map | None] = []
        loaded = asyncio.get_running_loop().create_future()

        def on_item(_stream: MapLibre.Stream, event: MapLibre.RuntimeEvent) -> None:
            sources.append(event.get_source())
            if not loaded.done():
                loaded.set_result(None)

        stream.connect("item", on_item)
        the_map = await rt.create_map_async(
            map_options(MapLibre.RuntimeEvents.MAP_STYLE_LOADED), None
        )
        await the_map.set_style_json_async(
            GLib.Variant("a{sv}", {"version": GLib.Variant("x", 8)}), None
        )
        await asyncio.wait_for(loaded, timeout=30)
        stream.close()
        assert sources
        assert all(source is the_map for source in sources)

    run(events())


def test_a_second_release_fails_and_a_second_dispose_does_nothing() -> None:
    async def release(rt: MapLibre.Runtime) -> None:
        assert await rt.release_async(None)

    async def dispose(rt: MapLibre.Runtime) -> None:
        assert rt.release_in_background()

    async def teardowns() -> None:
        for first in (release, dispose):
            rt = runtime()
            await first(rt)
            with pytest.raises(GLib.Error) as raised:
                await rt.release_async(None)
            assert raised.value.code == MapLibre.Error.INVALID_STATE
            assert rt.release_in_background()

    run(teardowns())


def test_a_refused_release_leaves_the_object_live() -> None:
    async def releases() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        # A runtime releases only once its maps are released.
        with pytest.raises(GLib.Error) as raised:
            await rt.release_async(None)
        assert raised.value.code == MapLibre.Error.INVALID_STATE
        assert await the_map.release_async(None)
        assert await rt.release_async(None)

    run(releases())


def test_a_torn_down_object_fails_every_call_with_invalid_state() -> None:
    async def calls() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        assert await the_map.release_async(None)
        with pytest.raises(GLib.Error) as raised:
            await the_map.get_camera_async(None)
        assert raised.value.domain == "maplibre-error-quark"
        assert raised.value.code == MapLibre.Error.INVALID_STATE
        assert rt.release_in_background()
        with pytest.raises(GLib.Error) as raised:
            rt.events()
        assert raised.value.code == MapLibre.Error.INVALID_STATE

    run(calls())


def test_dropping_objects_on_any_thread_returns() -> None:
    async def creates() -> list[GObject.Object]:
        rt = runtime()
        return [rt, await rt.create_map_async(map_options(), None)]

    objects = run(creates())

    def drop() -> None:
        objects.clear()
        gc.collect()

    thread = threading.Thread(target=drop)
    thread.start()
    thread.join(timeout=30)
    assert not thread.is_alive()
    assert objects == []


def test_a_gobject_that_the_library_didnt_make_fails_its_calls() -> None:
    empty = MapLibre.Map()
    for call in (empty.get_snapshot, empty.release_in_background):
        with pytest.raises(GLib.Error) as raised:
            call()
        assert raised.value.domain == "maplibre-error-quark"
        assert raised.value.code == MapLibre.Error.INVALID_STATE
