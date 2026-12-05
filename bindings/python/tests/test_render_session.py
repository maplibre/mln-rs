"""A render session attaches to a map, renders its frames, and reads them back."""

import asyncio
import ctypes
import ctypes.util
import sys
from collections.abc import Awaitable
from typing import Any

import pytest
from mln import (
    Json,
    Signal,
    errors,
    maps,
    render_session,
    render_target,
    runtime,
    style,
)

RED: Json = {
    "version": 8,
    "sources": {},
    "layers": [
        {"id": "bg", "type": "background", "paint": {"background-color": "red"}}
    ],
}

# A red background with the western hemisphere filled blue, from inline GeoJSON,
# so the map loads nothing over the network.
WEST_BLUE: Json = {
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


def pixel(image: style.PremultipliedRgba8Image, x: int, y: int) -> bytes:
    start = y * image.stride + x * 4
    return image.pixels[start : start + 4]


async def test_a_map_renders_offscreen_and_reads_back() -> None:
    extent = maps.LogicalExtent(width=64, height=32, scale_factor=1.0)
    target = render_target.OffscreenTarget(
        logical_size=maps.LogicalSize(width=64, height=32)
    )
    async with (
        runtime.Runtime() as rt,
        await rt.create_map(
            initial_extent=extent, map_mode=maps.MapMode.STATIC
        ) as the_map,
    ):
        await the_map.set_style_json(WEST_BLUE)
        async with await the_map.attach(
            target,
            driver=render_target.RenderDriverKind.CORE_WORKER,
            producer_sync_kinds=render_target.GpuSyncKinds(0),
            keep_depth=False,
        ) as session:
            # The image waits for the GeoJSON source's tiles, which the
            # library's threads make while this coroutine waits.
            await the_map.request_still_image()
            image = await session.read_texture()
    assert (image.width, image.height) == (64, 32)
    assert pixel(image, 16, 16) == bytes([0, 0, 255, 255])
    assert pixel(image, 48, 16) == bytes([255, 0, 0, 255])


async def test_an_offscreen_session_renders_a_frame_that_reads_back() -> None:
    extent = maps.LogicalExtent(width=64, height=32, scale_factor=1.0)
    async with runtime.Runtime() as rt, Signal() as frames:
        async with await rt.create_map(
            initial_extent=extent, map_mode=maps.MapMode.CONTINUOUS
        ) as the_map:
            await the_map.set_style_json(RED)
            target = render_target.OffscreenTarget(
                logical_size=maps.LogicalSize(width=64, height=32)
            )
            session = await the_map.attach(
                target,
                driver=render_target.RenderDriverKind.CORE_WORKER,
                producer_sync_kinds=render_target.GpuSyncKinds(0),
                frame_wake=frames,
                keep_depth=False,
            )
            demand = render_session.FrameDemand(
                flags=render_session.FrameDemandFlags.FORCE, token=7
            )
            session.demand_frame(demand)
            results = list(session.drain_frame_results())
            while not results:
                await asyncio.wait_for(anext(frames), timeout=30)
                results = list(session.drain_frame_results())
            assert [(result.token, result.disposition) for result in results] == [
                (7, render_session.RenderResult.RENDERED)
            ]
            image = await session.read_texture()
            assert (image.width, image.height) == (64, 32)
            assert image.pixels[:4] == bytes([255, 0, 0, 255])
            await session.release()


async def test_an_offscreen_session_has_no_frames_to_acquire() -> None:
    extent = maps.LogicalExtent(width=16, height=16, scale_factor=1.0)
    async with runtime.Runtime() as rt:
        async with await rt.create_map(
            initial_extent=extent, map_mode=maps.MapMode.CONTINUOUS
        ) as the_map:
            target = render_target.OffscreenTarget(
                logical_size=maps.LogicalSize(width=16, height=16)
            )
            session = await the_map.attach(
                target,
                driver=render_target.RenderDriverKind.CORE_WORKER,
                producer_sync_kinds=render_target.GpuSyncKinds(0),
                keep_depth=False,
            )
            with pytest.raises(errors.UnsupportedError):
                session.acquire_frame()
            await session.release()


FINISHED = render_target.GpuSync(
    kind=render_target.GpuSyncKind.CPU_COMPLETE, handle=0, value=0
)


async def render_and_acquire(
    session: render_session.RenderSession, frames: Signal, token: int
) -> render_session.AcquiredFrame:
    """Renders a frame of ``token`` and acquires it."""
    demand = render_session.FrameDemand(
        flags=render_session.FrameDemandFlags.FORCE, token=token
    )
    session.demand_frame(demand)
    results = list(session.drain_frame_results())
    while not results:
        await asyncio.wait_for(anext(frames), timeout=30)
        results = list(session.drain_frame_results())
    assert [(result.token, result.disposition) for result in results] == [
        (token, render_session.RenderResult.RENDERED)
    ]
    frame = session.acquire_frame()
    assert frame is not None
    return frame


def texture_size(
    session: render_session.RenderSession, frame: render_session.AcquiredFrame
) -> tuple[int, int, float]:
    """The size in pixels and scale factor of the frame's exported texture."""
    match session.get_capabilities().export_kind:
        case render_target.GpuExportKind.IO_SURFACE:
            surface = frame.get_io_surface()
            assert surface.surface != 0
            return (surface.width, surface.height, surface.scale_factor)
        case render_target.GpuExportKind.OPAQUE_FD:
            memory = frame.get_opaque_fd()
            assert memory.fd >= 0
            return (memory.width, memory.height, memory.scale_factor)
        case kind:
            raise AssertionError(f"the ring exports {kind!r}")


async def test_an_exported_ring_lends_its_frames_until_a_release_or_discard() -> None:
    extent = maps.LogicalExtent(width=64, height=32, scale_factor=1.0)
    # Without a device, the session renders on the first of the platform's
    # backends whose device exports one of the kinds: IOSurfaces on Apple's
    # platforms, and Vulkan memory elsewhere.
    target = render_target.ExportedRingTarget(
        logical_size=maps.LogicalSize(width=64, height=32),
        texture_count=3,
        export_kinds=render_target.GpuExportKinds.IO_SURFACE
        | render_target.GpuExportKinds.OPAQUE_FD,
        dma_buf_formats=[],
        android_hardware_buffer_usage=0,
    )
    async with runtime.Runtime() as rt, Signal() as frames:
        async with await rt.create_map(
            initial_extent=extent, map_mode=maps.MapMode.CONTINUOUS
        ) as the_map:
            await the_map.set_style_json(RED)
            try:
                session = await the_map.attach(
                    target,
                    driver=render_target.RenderDriverKind.CORE_WORKER,
                    producer_sync_kinds=render_target.GpuSyncKinds(0),
                    frame_wake=frames,
                    keep_depth=False,
                )
            except errors.UnsupportedError:
                pytest.skip("no device here exports an IOSurface or opaque memory")
            async with session:
                # Without producer sync kinds, a frame finishes before it's
                # acquired.
                first = await render_and_acquire(session, frames, 1)
                assert first.get_result().token == 1
                assert (
                    first.get_producer_sync().kind
                    == render_target.GpuSyncKind.CPU_COMPLETE
                )
                width, height, scale_factor = texture_size(session, first)
                size = render_target.compute_physical_size(
                    maps.LogicalExtent(width=64, height=32, scale_factor=scale_factor)
                )
                assert (width, height) == (size.width, size.height)
                # A view holds the frame, so a release fails and leaves it to
                # release again once the view ends.
                with first.view_begin():
                    with pytest.raises(errors.BusyError):
                        first.release(FINISHED)
                first.release(FINISHED)
                with pytest.raises(errors.StateError):
                    first.get_result()

                # A discard ends the frame even while a view of it is open.
                second = await render_and_acquire(session, frames, 2)
                with second.view_begin():
                    second.discard()
                    with pytest.raises(errors.StateError):
                        second.get_result()


def metal_layer() -> int | None:
    """A new ``CAMetalLayer``, which the caller releases, on macOS."""
    if sys.platform != "darwin":
        return None
    ctypes.CDLL("/System/Library/Frameworks/QuartzCore.framework/QuartzCore")
    objc = ctypes.CDLL(ctypes.util.find_library("objc"))
    objc.objc_getClass.restype = ctypes.c_void_p
    objc.objc_getClass.argtypes = [ctypes.c_char_p]
    layer = objc_send(objc.objc_getClass(b"CAMetalLayer"), b"new")
    return layer or None


def objc_send(receiver: int | None, selector: bytes) -> int | None:
    """Sends ``selector``, which takes no arguments, to ``receiver``."""
    objc = ctypes.CDLL(ctypes.util.find_library("objc"))
    objc.sel_registerName.restype = ctypes.c_void_p
    objc.sel_registerName.argtypes = [ctypes.c_char_p]
    send = ctypes.CFUNCTYPE(ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p)(
        ("objc_msgSend", objc)
    )
    result: int | None = send(receiver, objc.sel_registerName(selector))
    return result


class Driver:
    """Services a session that this thread drives, each time it wakes."""

    def __init__(self, session: render_session.RenderSession, wakes: Signal) -> None:
        self.session = session
        self.wakes = wakes
        self.wake: asyncio.Future[None] | None = None

    async def turn(self, *work: asyncio.Future[Any]) -> bool:
        """Services the session, then waits for its next wake or for ``work``.

        Returns false, without waiting, once the service no longer takes the
        session: the teardown of a release or dispose has ended, which its
        completion tells this loop only later. The wait for the wake stays
        pending across turns rather than being cancelled, so that no wake is
        lost.
        """
        try:
            self.session.service_driver_work()
        except errors.StateError:
            return False
        if self.wake is None or self.wake.done():
            self.wake = asyncio.ensure_future(anext(self.wakes))
        waits: set[asyncio.Future[Any]] = {self.wake, *work}
        done, _ = await asyncio.wait(
            waits, timeout=30, return_when=asyncio.FIRST_COMPLETED
        )
        if not done:
            raise TimeoutError("the session never woke")
        return True

    async def until[T](self, work: Awaitable[T]) -> T:
        """Services the session until ``work`` is done, and returns its result."""
        task = asyncio.ensure_future(work)
        while not task.done() and await self.turn(task):
            pass
        return await asyncio.wait_for(task, timeout=30)

    def close(self) -> None:
        if self.wake is not None:
            self.wake.cancel()


async def test_a_session_that_this_thread_drives_runs_its_work_in_its_services() -> (
    None
):
    # A Metal layer is the target that a session driven on the caller's
    # thread renders to without the host's device or textures.
    layer = metal_layer()
    if layer is None:
        pytest.skip("only macOS has a Metal layer that the test can make")
    try:
        extent = maps.LogicalExtent(width=64, height=32, scale_factor=1.0)
        async with runtime.Runtime() as rt, Signal() as wakes:
            async with await rt.create_map(
                initial_extent=extent, map_mode=maps.MapMode.CONTINUOUS
            ) as the_map:
                await the_map.set_style_json(RED)
                target = render_target.MetalLayerTarget(
                    logical_size=maps.LogicalSize(width=64, height=32), layer=layer
                )
                # The attach completes in a service of the session, which
                # the started object gives before then.
                started = the_map.attach(
                    target,
                    driver=render_target.RenderDriverKind.CALLER_GRAPHICS_THREAD,
                    producer_sync_kinds=render_target.GpuSyncKinds(0),
                    frame_wake=wakes,
                    driver_work_wake=wakes,
                    keep_depth=False,
                )
                driver = Driver(started.object, wakes)
                try:
                    session = await driver.until(started)
                    assert session is started.object
                    assert (
                        session.get_capabilities().driver
                        == render_target.RenderDriverKind.CALLER_GRAPHICS_THREAD
                    )
                    demand = render_session.FrameDemand(
                        flags=render_session.FrameDemandFlags.FORCE, token=3
                    )
                    session.demand_frame(demand)
                    results = list(session.drain_frame_results())
                    while not results:
                        await driver.turn()
                        results = list(session.drain_frame_results())
                    assert [
                        (result.token, result.disposition) for result in results
                    ] == [(3, render_session.RenderResult.RENDERED)]
                    # The release detaches the session in a later service,
                    # which still takes the released session.
                    await driver.until(session.release())
                    with pytest.raises(errors.StateError):
                        session.service_driver_work()
                finally:
                    # A dispose of a released session does nothing.
                    started.object.dispose()
                    driver.close()
    finally:
        objc_send(layer, b"release")
