"""Plugin source types: a registry builder's stream of their tile fetches."""

import asyncio
import gc

import pytest
from mln import errors, plugin_source, registry


async def test_a_source_types_stream_ends_once_its_builder_drops_it() -> None:
    builder = registry.RegistryBuilder()
    requests = builder.tile_requests(
        name="test.python-source",
        kind=plugin_source.RasterPluginSourceKindOptions(),
    )
    del builder
    gc.collect()
    assert await asyncio.wait_for(anext(requests, None), timeout=30) is None


def test_a_kinds_options_reach_the_library() -> None:
    builder = registry.RegistryBuilder()
    # A buffer this wide overflows a 512 pixel tile's coordinates.
    too_wide = plugin_source.GeometryPluginSourceKindOptions(
        plugin_source.PluginGeometrySourceOptions(buffer=70000)
    )
    with pytest.raises(errors.InvalidArgumentError):
        builder.tile_requests(name="test.python-source", kind=too_wide)
    fits = plugin_source.GeometryPluginSourceKindOptions(
        plugin_source.PluginGeometrySourceOptions(buffer=64)
    )
    builder.tile_requests(name="test.python-source", kind=fits)
    with pytest.raises(errors.AlreadyExistsError):
        builder.tile_requests(name="test.python-source", kind=fits)
