"""A render session attaches to a map, renders its frames, and reads them back."""

import asyncio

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
