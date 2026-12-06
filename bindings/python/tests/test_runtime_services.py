"""A runtime's resource provider and events are streams that a host answers
and reads as Python values."""

import asyncio
from pathlib import Path

from mln import maps, runtime

STYLE_URL = "test://style.json"
EMPTY_STYLE = b'{"version":8,"sources":{},"layers":[]}'


def style_response() -> runtime.ResourceResponse:
    return runtime.ResourceResponse(
        status=runtime.ResourceResponseStatus.OK,
        error_reason=runtime.ResourceErrorReason.OTHER,
        bytes=EMPTY_STYLE,
        error_message=None,
        must_revalidate=False,
        modified_unix_ms=None,
        expires_unix_ms=None,
        etag=None,
        retry_after_unix_ms=None,
        no_store=False,
    )


ROUTES = [
    runtime.ResourceRoute(
        kinds=runtime.ResourceKinds(0),
        flags=runtime.UrlMatchFlags.GLOB,
        url="test://**",
    )
]


async def start_download(rt: runtime.Runtime) -> maps.OfflineRegionInfo:
    """Starts the download of an offline region of the style, which requests
    the style first, and observes its status."""
    world = maps.LatLngBounds(
        southwest=maps.LatLng(latitude=-10, longitude=-10),
        northeast=maps.LatLng(latitude=10, longitude=10),
    )
    region = await rt.create_offline_region(
        maps.OfflineTilePyramidRegionDefinition(
            style_url=STYLE_URL,
            bounds=world,
            min_zoom=0,
            max_zoom=0,
            pixel_ratio=1,
            include_ideographs=False,
        ),
        b"",
    )
    await rt.set_offline_region_observed(
        region.id, runtime.RuntimeEvents.OFFLINE_REGION_STATUS_CHANGED
    )
    await rt.set_offline_region_download_state(
        region.id, runtime.OfflineRegionDownloadState.ACTIVE
    )
    return region


async def test_a_provider_serves_a_download_that_events_report(tmp_path: Path) -> None:
    async with runtime.Runtime(cache_path=str(tmp_path / "cache.db")) as rt:
        events = rt.events()
        requests = rt.resource_requests(routes=ROUTES)
        region = await start_download(rt)

        requested = await asyncio.wait_for(anext(requests), timeout=30)
        assert requested.info.requested_url == STYLE_URL
        assert requested.info.kind == runtime.ResourceKind.STYLE
        requested.request.complete(style_response())

        async def complete_status() -> runtime.RuntimeEvent:
            async for event in events:
                payload = event.payload
                if (
                    isinstance(payload, runtime.RuntimeEventOfflineRegionStatus)
                    and payload.region_id == region.id
                    and payload.status.complete
                ):
                    return event
            raise AssertionError("the events ended before the download did")

        event = await asyncio.wait_for(complete_status(), timeout=30)
        assert (
            event.event_type == runtime.RuntimeEventType.OFFLINE_REGION_STATUS_CHANGED
        )
        assert event.source is None
        assert event.generation == 0


async def test_closing_a_replaced_provider_keeps_its_replacement(
    tmp_path: Path,
) -> None:
    async with runtime.Runtime(cache_path=str(tmp_path / "cache.db")) as rt:
        first = rt.resource_requests(routes=ROUTES)
        second = rt.resource_requests(routes=ROUTES)
        await first.aclose()
        await start_download(rt)
        requested = await anext(second)
        assert requested.info.requested_url == STYLE_URL
        requested.request.complete(style_response())
        await second.aclose()
