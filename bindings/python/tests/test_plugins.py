"""A registry builder loads a compiled plugin from a shared library."""

import json
import os
from pathlib import Path

import pytest
from mln import (
    Json,
    errors,
    maps,
    registry,
    render_target,
    runtime,
    style,
    style_expression,
)

# The test plugin draws its layer in the color of its configuration, and its
# `test.config-tag` expression returns the configuration's tag.
BLUE_CONFIG = json.dumps({"color": [0, 0, 1, 1], "tag": "python-ok"}).encode()

# A red background under the test plugin's layer, which covers each tile that
# has a feature with a quad of its configured color.
PLUGIN_STYLE: Json = {
    "version": 8,
    "sources": {
        "world": {
            "type": "geojson",
            "data": {
                "type": "Polygon",
                "coordinates": [
                    [[-180, -85], [180, -85], [180, 85], [-180, 85], [-180, -85]]
                ],
            },
        }
    },
    "layers": [
        {"id": "bg", "type": "background", "paint": {"background-color": "red"}},
        {"id": "quad", "type": "test.dynamic-layer", "source": "world"},
    ],
}


@pytest.fixture
def plugin_library() -> str:
    """The plugin-c crate's dynamic_test_plugin example, a shared library,
    whose path `mise run python:test` passes in MLN_DYNAMIC_TEST_PLUGIN."""
    path = os.environ.get("MLN_DYNAMIC_TEST_PLUGIN")
    if not path:
        pytest.fail(
            "MLN_DYNAMIC_TEST_PLUGIN names no dynamic_test_plugin library: "
            "run the suite with `mise run python:test`"
        )
    if not Path(path).is_file():
        pytest.fail(f"MLN_DYNAMIC_TEST_PLUGIN names no file: {path}")
    return path


def load(
    path: str, *, symbol: str | None = None, config: bytes = b""
) -> registry.Registry:
    builder = registry.RegistryBuilder()
    builder.register_builtins()
    builder.load_plugin(
        registry.PluginLibraryPathModule(path=path, symbol=symbol, config=config)
    )
    return builder.build()


def pixel(image: style.PremultipliedRgba8Image, x: int, y: int) -> bytes:
    start = y * image.stride + x * 4
    return image.pixels[start : start + 4]


async def test_a_plugin_librarys_layer_draws_in_its_configured_color(
    plugin_library: str,
) -> None:
    plugins = load(plugin_library, config=BLUE_CONFIG)
    extent = maps.LogicalExtent(width=64, height=32, scale_factor=1.0)
    target = render_target.OffscreenTarget(
        logical_size=maps.LogicalSize(width=64, height=32)
    )
    async with (
        runtime.Runtime(registry=plugins) as rt,
        await rt.create_map(
            initial_extent=extent, map_mode=maps.MapMode.STATIC
        ) as the_map,
    ):
        await the_map.set_style_json(PLUGIN_STYLE)
        async with await the_map.attach(
            target,
            driver=render_target.RenderDriverKind.CORE_WORKER,
            producer_sync_kinds=render_target.GpuSyncKinds(0),
            keep_depth=False,
        ) as session:
            await the_map.request_still_image()
            image = await session.read_texture()
    assert pixel(image, 32, 16) == bytes([0, 0, 255, 255])


@pytest.mark.parametrize(
    ("symbol", "config", "tag"),
    [
        (None, BLUE_CONFIG, "python-ok"),
        ("mln_plugin_entry", b"", "default"),
    ],
)
def test_a_plugin_librarys_expressions_evaluate_with_its_configuration(
    plugin_library: str, symbol: str | None, config: bytes, tag: str
) -> None:
    plugins = load(plugin_library, symbol=symbol, config=config)
    StyleExpression = style_expression.StyleExpression
    assert StyleExpression(["test.double", 21], registry=plugins).evaluate() == 42
    assert StyleExpression(["test.config-tag"], registry=plugins).evaluate() == tag


def test_a_plugin_that_fails_to_load_raises_its_error(plugin_library: str) -> None:
    builder = registry.RegistryBuilder()
    cases: list[tuple[registry.PluginModule, type[errors.Error]]] = [
        (
            registry.PluginLibraryPathModule(path="", symbol=None, config=b""),
            errors.InvalidArgumentError,
        ),
        (
            registry.PluginLibraryPathModule(
                path=str(Path(plugin_library).with_name("no_such_plugin")),
                symbol=None,
                config=b"",
            ),
            errors.NotFoundError,
        ),
        (
            registry.PluginLibraryPathModule(
                path=plugin_library, symbol="no_such_entry", config=b""
            ),
            errors.NotFoundError,
        ),
        # Only a browser loads a WebAssembly module.
        (registry.PluginWebModule(module=0, config=b""), errors.UnsupportedError),
    ]
    for plugin, error in cases:
        with pytest.raises(error):
            builder.load_plugin(plugin)
    # The builder is as it was: the plugin loads after the failures.
    builder.load_plugin(
        registry.PluginLibraryPathModule(path=plugin_library, symbol=None, config=b"")
    )
    builder.build()
    with pytest.raises(errors.StateError):
        builder.load_plugin(
            registry.PluginLibraryPathModule(
                path=plugin_library, symbol=None, config=b""
            )
        )
