"""A render session renders a map offscreen, signals its frames through a
`MapLibreSignal`, and keeps its thread-bound calls to one thread."""

import asyncio
import threading

import pytest
from conftest import json, map_options, run, runtime
from gi.repository import GLib, MapLibre

RED = {
    "version": 8,
    "sources": {},
    "layers": [
        {"id": "bg", "type": "background", "paint": {"background-color": "red"}}
    ],
}


def offscreen(width: int, height: int) -> MapLibre.RenderTarget:
    size = MapLibre.LogicalSize()
    size.width = width
    size.height = height
    target = MapLibre.OffscreenTarget()
    target.logical_size = size
    return MapLibre.RenderTarget.new_offscreen(target)


def attach_options(
    driver: MapLibre.RenderDriverKind, **wakes: MapLibre.Signal
) -> MapLibre.RenderSessionAttachOptions:
    options = MapLibre.RenderSessionAttachOptions.new()
    options.props.driver = driver
    options.props.producer_sync_kinds = MapLibre.GpuSyncKinds(0)
    options.props.keep_depth = False
    for name, signal in wakes.items():
        options.set_property(name, signal)
    return options


def test_a_session_signals_its_frames_and_reads_them_back() -> None:
    async def renders() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        await the_map.set_style_json_async(json(RED), None)
        frames = MapLibre.Signal.new()
        woken = asyncio.Event()
        frames.connect("wake", lambda _signal: woken.set())
        session = await the_map.attach_async(
            offscreen(64, 32),
            None,
            attach_options(MapLibre.RenderDriverKind.CORE_WORKER, frame_wake=frames),
            None,
        )
        demand = MapLibre.FrameDemand.new(MapLibre.FrameDemandFlags.FORCE, 7)
        assert session.demand_frame(demand)
        results = session.drain_frame_results()
        while not results:
            await asyncio.wait_for(woken.wait(), timeout=30)
            woken.clear()
            results = session.drain_frame_results()
        assert [
            (result.get_token(), result.get_disposition()) for result in results
        ] == [(7, MapLibre.RenderResult.RENDERED)]
        image = await session.read_texture_async(None)
        assert (image.get_width(), image.get_height()) == (64, 32)
        assert image.get_pixels().get_data()[:4] == bytes([255, 0, 0, 255])
        assert await session.release_async(None)
        frames.close()

    run(renders())


def test_a_thread_bound_call_from_another_thread_fails() -> None:
    async def services() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        session = await the_map.attach_async(
            offscreen(16, 16),
            None,
            attach_options(MapLibre.RenderDriverKind.CORE_WORKER),
            None,
        )
        errors: list[GLib.Error] = []

        def service() -> None:
            try:
                session.service_driver_work()
            except GLib.Error as error:
                errors.append(error)

        # The first call binds the session to its thread, even one that the
        # library refuses: a core worker drives this session.
        service()
        thread = threading.Thread(target=service)
        thread.start()
        thread.join(timeout=30)
        assert not thread.is_alive()
        service()
        assert [error.code for error in errors] == [
            MapLibre.Error.INVALID_STATE,
            MapLibre.Error.WRONG_THREAD,
            MapLibre.Error.INVALID_STATE,
        ]
        assert errors[1].domain == "maplibre-error-quark"
        assert session.dispose()

    run(services())


def test_an_offscreen_session_has_no_frames_to_acquire() -> None:
    async def acquires() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        session = await the_map.attach_async(
            offscreen(16, 16),
            None,
            attach_options(MapLibre.RenderDriverKind.CORE_WORKER),
            None,
        )
        with pytest.raises(GLib.Error) as raised:
            session.acquire_frame()
        assert raised.value.code == MapLibre.Error.UNSUPPORTED
        assert await session.release_async(None)

    run(acquires())
