"""A render session attaches to a map, renders its frames, and reads them back."""

import asyncio

import pytest
from mln import Json, Signal, errors, maps, render_session, render_target, runtime

RED: Json = {
    "version": 8,
    "sources": {},
    "layers": [
        {"id": "bg", "type": "background", "paint": {"background-color": "red"}}
    ],
}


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
