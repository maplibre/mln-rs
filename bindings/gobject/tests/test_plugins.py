"""A registry builder loads a compiled plugin from a shared library."""

import json as json_text
import os
from pathlib import Path

import pytest
from conftest import json
from gi.repository import GLib, MapLibre

# The test plugin's `test.config-tag` expression returns its configuration's
# tag.
CONFIG = json_text.dumps({"color": [0, 0, 1, 1], "tag": "gobject-ok"}).encode()


@pytest.fixture
def plugin_library() -> str:
    """The plugin-c crate's dynamic_test_plugin example, a shared library,
    whose path `mise run gobject:test` passes in MLN_DYNAMIC_TEST_PLUGIN."""
    path = os.environ.get("MLN_DYNAMIC_TEST_PLUGIN")
    if not path:
        pytest.fail(
            "MLN_DYNAMIC_TEST_PLUGIN names no dynamic_test_plugin library: "
            "run the suite with `mise run gobject:test`"
        )
    if not Path(path).is_file():
        pytest.fail(f"MLN_DYNAMIC_TEST_PLUGIN names no file: {path}")
    return path


def library(
    path: str, symbol: str | None = None, config: bytes = b""
) -> MapLibre.PluginModule:
    module = MapLibre.PluginLibraryPathModule.new(path, symbol, GLib.Bytes.new(config))
    return MapLibre.PluginModule.new_library_path(module)


def evaluate(expression: list[object], registry: MapLibre.Registry) -> object:
    options = MapLibre.StyleExpressionOptions.new()
    options.props.registry = registry
    return (
        MapLibre.StyleExpression.new(json(expression), options).evaluate(None).unpack()
    )


@pytest.mark.parametrize(
    ("symbol", "config", "tag"),
    [
        (None, CONFIG, "gobject-ok"),
        ("mln_plugin_entry", b"", "default"),
    ],
)
def test_a_plugin_librarys_expressions_evaluate_with_its_configuration(
    plugin_library: str, symbol: str | None, config: bytes, tag: str
) -> None:
    builder = MapLibre.RegistryBuilder.new()
    assert builder.register_builtins()
    assert builder.load_plugin(library(plugin_library, symbol, config))
    registry = builder.build()
    assert evaluate(["test.double", 21], registry) == 42
    assert evaluate(["test.config-tag"], registry) == tag


def test_a_plugin_that_fails_to_load_raises_its_error(plugin_library: str) -> None:
    builder = MapLibre.RegistryBuilder.new()
    missing = str(Path(plugin_library).with_name("no_such_plugin"))
    cases: list[tuple[MapLibre.PluginModule, MapLibre.Error]] = [
        (library(""), MapLibre.Error.INVALID_ARGUMENT),
        (library(missing), MapLibre.Error.NOT_FOUND),
        (library(plugin_library, "no_such_entry"), MapLibre.Error.NOT_FOUND),
    ]
    for plugin, code in cases:
        with pytest.raises(GLib.Error) as raised:
            builder.load_plugin(plugin)
        assert raised.value.code == code
    # The builder is as it was: the plugin loads after the failures.
    assert builder.load_plugin(library(plugin_library))
    builder.build()
    with pytest.raises(GLib.Error) as raised:
        builder.load_plugin(library(plugin_library))
    assert raised.value.code == MapLibre.Error.INVALID_STATE
