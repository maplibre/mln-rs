"""A render session renders a map offscreen or into an exported ring, signals
its frames through a `MapLibreSignal`, and keeps its thread-bound calls to one
thread."""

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


# A red background with the western hemisphere filled blue, from inline GeoJSON,
# so the map loads nothing over the network.
WEST_BLUE = {
    "version": 8,
    "sources": {
        "west": {
            "type": "geojson",
            "data": {
                "type": "Polygon",
                "coordinates": [
                    [[-180, -85], [0, -85], [0, 85], [-180, 85], [-180, -85]]
                ],
            },
        }
    },
    "layers": [
        {"id": "bg", "type": "background", "paint": {"background-color": "red"}},
        {
            "id": "west",
            "type": "fill",
            "source": "west",
            "paint": {"fill-color": "blue", "fill-antialias": False},
        },
    ],
}


def logical_size(width: int, height: int) -> MapLibre.LogicalSize:
    size = MapLibre.LogicalSize()
    size.width = width
    size.height = height
    return size


def offscreen(width: int, height: int) -> MapLibre.RenderTarget:
    target = MapLibre.OffscreenTarget()
    target.logical_size = logical_size(width, height)
    return MapLibre.RenderTarget.new_offscreen(target)


def pixel(image: MapLibre.PremultipliedRgba8Image, x: int, y: int) -> bytes:
    start = y * image.get_stride() + x * 4
    return image.get_pixels().get_data()[start : start + 4]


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


def test_a_static_map_renders_offscreen_and_reads_back() -> None:
    async def renders() -> None:
        options = map_options()
        options.props.map_mode = MapLibre.MapMode.STATIC
        the_map = await runtime().create_map_async(options, None)
        await the_map.set_style_json_async(json(WEST_BLUE), None)
        session = await the_map.attach_async(
            offscreen(64, 32),
            None,
            attach_options(MapLibre.RenderDriverKind.CORE_WORKER),
            None,
        )
        # The image waits for the GeoJSON source's tiles, which the library's
        # threads make while the main loop runs.
        assert await the_map.request_still_image_async(None)
        image = await session.read_texture_async(None)
        assert (image.get_width(), image.get_height()) == (64, 32)
        assert pixel(image, 16, 16) == bytes([0, 0, 255, 255])
        assert pixel(image, 48, 16) == bytes([255, 0, 0, 255])
        assert await session.release_async(None)

    run(renders())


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
        assert session.release_in_background()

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


async def render_and_acquire(
    session: MapLibre.RenderSession, woken: asyncio.Event, token: int
) -> MapLibre.AcquiredFrame:
    """Renders a frame of `token`, which sets `woken` through the session's
    frame wake, and acquires it."""
    demand = MapLibre.FrameDemand.new(MapLibre.FrameDemandFlags.FORCE, token)
    assert session.demand_frame(demand)
    results = session.drain_frame_results()
    while not results:
        await asyncio.wait_for(woken.wait(), timeout=30)
        woken.clear()
        results = session.drain_frame_results()
    assert [(result.get_token(), result.get_disposition()) for result in results] == [
        (token, MapLibre.RenderResult.RENDERED)
    ]
    frame = session.acquire_frame()
    assert frame is not None
    return frame


def texture_size(
    session: MapLibre.RenderSession, frame: MapLibre.AcquiredFrame
) -> tuple[int, int, float]:
    """The size in pixels and scale factor of the frame's exported texture."""
    kind = session.get_capabilities().get_export_kind()
    if kind == MapLibre.GpuExportKind.IO_SURFACE:
        surface = frame.get_io_surface()
        assert surface.get_surface()
        return (surface.get_width(), surface.get_height(), surface.get_scale_factor())
    assert kind == MapLibre.GpuExportKind.OPAQUE_FD
    memory = frame.get_opaque_fd()
    assert memory.get_fd() >= 0
    return (memory.get_width(), memory.get_height(), memory.get_scale_factor())


def test_an_exported_ring_lends_its_frames_until_a_release_or_discard() -> None:
    # Without a device, the session renders on the first of the platform's
    # backends whose device exports one of the kinds: IOSurfaces on Apple's
    # platforms, and Vulkan memory elsewhere.
    ring = MapLibre.ExportedRingTarget.new(
        logical_size(64, 32),
        3,
        MapLibre.GpuExportKinds.IO_SURFACE | MapLibre.GpuExportKinds.OPAQUE_FD,
        [],
        0,
    )
    finished = MapLibre.GpuSync.new(MapLibre.GpuSyncKind.CPU_COMPLETE, 0, 0)

    async def lends() -> None:
        the_map = await runtime().create_map_async(map_options(), None)
        await the_map.set_style_json_async(json(RED), None)
        frames = MapLibre.Signal.new()
        woken = asyncio.Event()
        frames.connect("wake", lambda _signal: woken.set())
        try:
            session = await the_map.attach_async(
                MapLibre.RenderTarget.new_exported_ring(ring),
                None,
                attach_options(
                    MapLibre.RenderDriverKind.CORE_WORKER, frame_wake=frames
                ),
                None,
            )
        except GLib.Error as error:
            if error.matches(MapLibre.error_quark(), MapLibre.Error.UNSUPPORTED):
                pytest.skip("no device here exports an IOSurface or opaque memory")
            raise
        # Without producer sync kinds, a frame finishes before it's acquired.
        first = await render_and_acquire(session, woken, 1)
        assert first.get_result().get_token() == 1
        assert first.get_producer_sync().get_kind() == MapLibre.GpuSyncKind.CPU_COMPLETE
        width, height, scale_factor = texture_size(session, first)
        extent = MapLibre.LogicalExtent()
        (extent.width, extent.height, extent.scale_factor) = (64, 32, scale_factor)
        size = MapLibre.render_target_compute_physical_size(extent)
        assert (width, height) == (size.width, size.height)
        # A view holds the frame, so a release fails and leaves it to release
        # again once the view ends.
        view = first.view_begin()
        with pytest.raises(GLib.Error) as raised:
            first.release(finished)
        assert raised.value.code == MapLibre.Error.BUSY
        view.close()
        assert first.release(finished)
        with pytest.raises(GLib.Error) as raised:
            first.get_result()
        assert raised.value.code == MapLibre.Error.INVALID_STATE

        # A discard ends the frame even while a view of it is open.
        second = await render_and_acquire(session, woken, 2)
        view = second.view_begin()
        assert second.discard()
        with pytest.raises(GLib.Error) as raised:
            second.get_result()
        assert raised.value.code == MapLibre.Error.INVALID_STATE
        view.close()
        assert await session.release_async(None)
        frames.close()

    run(lends())
