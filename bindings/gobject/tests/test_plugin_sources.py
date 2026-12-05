"""Plugin source types: a registry builder's stream of their tile fetches,
which a host answers with the tiles that a map draws."""

import asyncio
import gc

import pytest
from conftest import json, map_options, run
from gi.repository import GLib, MapLibre
from test_render_session import attach_options, offscreen, pixel

NAME = "test.gobject-source"

# A red background with a fill from a source of the plugin source type, in the
# color of its features' property.
PLUGIN_STYLE = {
    "version": 8,
    "sources": {"plugin": {"type": NAME}},
    "layers": [
        {"id": "bg", "type": "background", "paint": {"background-color": "red"}},
        {
            "id": "fill",
            "type": "fill",
            "source": "plugin",
            "paint": {"fill-color": ["get", "color"], "fill-antialias": False},
        },
    ],
}

# A tile's GeoJSON that covers it with a blue feature.
BLUE_TILE = {
    "type": "FeatureCollection",
    "features": [
        {
            "type": "Feature",
            "properties": {"color": "blue"},
            "geometry": {
                "type": "Polygon",
                "coordinates": [
                    [[-179, -85], [179, -85], [179, 85], [-179, 85], [-179, -85]]
                ],
            },
        }
    ],
}


def source_type(
    kind: MapLibre.PluginSourceKindOptions,
) -> MapLibre.PluginSourceTypeOptions:
    options = MapLibre.PluginSourceTypeOptions.new()
    options.props.name = NAME
    options.props.kind = kind
    return options


def geometry(buffer: int | None = None) -> MapLibre.PluginSourceKindOptions:
    options = MapLibre.PluginGeometrySourceOptions.new()
    if buffer is not None:
        options.props.buffer = buffer
    return MapLibre.PluginSourceKindOptions.new_geometry(options)


def test_a_source_type_serves_the_tiles_that_a_map_draws() -> None:
    builder = MapLibre.RegistryBuilder.create()
    assert builder.register_builtins()
    requests = builder.tile_requests(source_type(geometry()))
    registry = builder.build()
    served: list[str] = []

    def serve(_stream: MapLibre.Stream, requested: MapLibre.TileRequested) -> None:
        source_id = requested.get_info().get_source_id()
        served.append(source_id)
        if source_id == "plugin":
            times = MapLibre.PluginTileTimes.new(False, 0, False, 0)
            tile = MapLibre.PluginTileJson.new(json(BLUE_TILE), times)
            response = MapLibre.PluginTileResponse.new_geo_json(tile)
        else:
            response = MapLibre.PluginTileResponse.new_missing()
        assert requested.get_request().deliver(response)

    requests.connect("item", serve)

    async def draws() -> None:
        options = MapLibre.RuntimeOptions.new()
        options.props.registry = registry
        rt = MapLibre.Runtime.create(options)
        map_opts = map_options()
        map_opts.props.map_mode = MapLibre.MapMode.STATIC
        the_map = await rt.create_map_async(map_opts, None)
        await the_map.set_style_json_async(json(PLUGIN_STYLE), None)
        session = await the_map.attach_async(
            offscreen(64, 32),
            None,
            attach_options(MapLibre.RenderDriverKind.CORE_WORKER),
            None,
        )
        # The still image waits for the source's tiles, which `serve` answers
        # on this main loop.
        assert await the_map.request_still_image_async(None)
        image = await session.read_texture_async(None)
        assert pixel(image, 32, 16) == bytes([0, 0, 255, 255])
        assert await session.release_async(None)
        assert await the_map.release_async(None)
        assert await rt.release_async(None)

    run(draws())
    assert "plugin" in served
    requests.close()


def test_a_source_types_stream_closes_once_its_builder_is_dropped() -> None:
    async def closes() -> None:
        builder = MapLibre.RegistryBuilder.create()
        requests = builder.tile_requests(
            source_type(MapLibre.PluginSourceKindOptions.new_raster())
        )
        closed: list[GLib.Error | None] = []
        ended = asyncio.Event()

        def on_closed(_stream: MapLibre.Stream, error: GLib.Error | None) -> None:
            closed.append(error)
            ended.set()

        requests.connect("closed", on_closed)
        del builder
        gc.collect()
        await asyncio.wait_for(ended.wait(), timeout=30)
        assert closed == [None]

    run(closes())


def test_a_kinds_options_reach_the_library() -> None:
    builder = MapLibre.RegistryBuilder.create()
    # A buffer this wide overflows a 512 pixel tile's coordinates.
    with pytest.raises(GLib.Error) as raised:
        builder.tile_requests(source_type(geometry(70000)))
    assert raised.value.code == MapLibre.Error.INVALID_ARGUMENT
    requests = builder.tile_requests(source_type(geometry(64)))
    with pytest.raises(GLib.Error) as raised:
        builder.tile_requests(source_type(geometry(64)))
    assert raised.value.code == MapLibre.Error.ALREADY_EXISTS
    requests.close()
