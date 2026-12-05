"""Values cross by copy and come back as they went: records, unions, flags,
JSON as `GVariant`s, bytes as `GBytes`, and 64-bit integers."""

from pathlib import Path

from conftest import extent, json, map_options, run, runtime
from gi.repository import GLib, MapLibre


def lat_lng(latitude: float, longitude: float) -> MapLibre.LatLng:
    value = MapLibre.LatLng()
    value.latitude = latitude
    value.longitude = longitude
    return value


def test_json_round_trips_as_a_variant() -> None:
    values = {
        "object": {"nested": {"list": [1, 2.5, True, None, "text"]}},
        "int64": -(2**62),
        "double": 0.25,
        "string": "é",
        "null": None,
    }

    async def round_trip() -> None:
        the_map = await runtime().create_map_async(map_options(), None)
        await the_map.set_style_json_async(
            json({"version": 8, "sources": {}, "layers": []}), None
        )
        for name, value in values.items():
            await the_map.set_global_state_property_async(name, json(value), None)
        await the_map.set_global_state_property_async(
            "uint64", GLib.Variant("t", 2**63 + 5), None
        )
        state = await the_map.get_global_state_async(None)
        assert state.get_type_string() == "a{sv}"
        assert state.unpack() == {**values, "uint64": 2**63 + 5}
        assert state.lookup_value("int64", None).get_type_string() == "x"

    run(round_trip())


def test_records_unions_bytes_and_64_bit_ids_round_trip(tmp_path: Path) -> None:
    async def round_trip() -> None:
        rt = runtime(tmp_path / "cache.db")
        bounds = MapLibre.LatLngBounds()
        bounds.southwest = lat_lng(-1, -2)
        bounds.northeast = lat_lng(3, 4)
        pyramid = MapLibre.OfflineTilePyramidRegionDefinition.new(
            "https://example.com/style.json", bounds, 1.0, 5.0, 2.0, True
        )
        definition = MapLibre.OfflineRegionDefinition.new_tile_pyramid(pyramid)
        assert (
            definition.get_kind() == MapLibre.OfflineRegionDefinitionKind.TILE_PYRAMID
        )
        metadata = bytes(range(256))
        created = await rt.create_offline_region_async(
            definition, GLib.Bytes.new(metadata), None
        )
        region_id = created.get_id()
        assert isinstance(region_id, int)
        info = await rt.get_offline_region_async(region_id, None)
        assert info.get_id() == region_id
        assert info.get_metadata().get_data() == metadata
        stored = info.get_definition()
        assert stored.get_kind() == MapLibre.OfflineRegionDefinitionKind.TILE_PYRAMID
        assert stored.get_geometry() is None
        tiles = stored.get_tile_pyramid()
        assert tiles.get_style_url() == "https://example.com/style.json"
        assert (tiles.get_min_zoom(), tiles.get_max_zoom()) == (1.0, 5.0)
        assert tiles.get_pixel_ratio() == 2.0
        assert tiles.get_include_ideographs()
        stored_bounds = tiles.get_bounds()
        assert (
            stored_bounds.southwest.latitude,
            stored_bounds.southwest.longitude,
        ) == (
            -1,
            -2,
        )
        assert (
            stored_bounds.northeast.latitude,
            stored_bounds.northeast.longitude,
        ) == (
            3,
            4,
        )
        assert await rt.get_offline_region_async(region_id + 2**40, None) is None

    run(round_trip())


def test_unsigned_64_bit_arguments_cross_whole() -> None:
    async def calls() -> None:
        assert await runtime().set_maximum_ambient_cache_size_async(2**63 + 1, None)

    run(calls())


def test_options_properties_hold_records_and_flags() -> None:
    options = MapLibre.MapOptions.new()
    assert not options.props.event_mask_set
    events = MapLibre.RuntimeEvents.MAP_IDLE | MapLibre.RuntimeEvents.MAP_STYLE_LOADED
    options.props.event_mask = events
    assert options.props.event_mask == events
    assert options.props.event_mask_set
    options.props.initial_extent = extent(64, 32)
    held = options.props.initial_extent
    assert (held.width, held.height, held.scale_factor) == (64, 32, 1.0)
    options.props.event_mask_set = False
    assert options.props.event_mask != events


def test_a_plain_record_is_a_struct_with_public_fields() -> None:
    value = lat_lng(1.5, -2)
    copied = value.copy()
    value.latitude = 0
    assert (copied.latitude, copied.longitude) == (1.5, -2)
