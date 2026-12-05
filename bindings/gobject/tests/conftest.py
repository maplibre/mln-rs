"""What the binding's tests share: the typelib, its main loop, and the
library's log settings.

`mise run gobject:test` builds the typelib and runs these with
GI_TYPELIB_PATH naming it."""

from collections.abc import Coroutine, Iterator
from pathlib import Path
from typing import Any

import gi
import pytest

gi.require_version("MapLibre", "0")

from gi.events import GLibEventLoopPolicy  # noqa: E402
from gi.repository import GLib, MapLibre  # noqa: E402

POLICY = GLibEventLoopPolicy()


def run(coroutine: Coroutine[Any, Any, Any]) -> Any:
    """Runs `coroutine` on the main context's GLib event loop."""
    return POLICY.get_event_loop().run_until_complete(coroutine)


def json(value: Any) -> GLib.Variant:
    """`value`, a JSON value, as the `GVariant` that the binding takes."""
    if isinstance(value, dict):
        return GLib.Variant("a{sv}", {key: json(item) for key, item in value.items()})
    if isinstance(value, list):
        return GLib.Variant("av", [json(item) for item in value])
    if isinstance(value, bool):
        return GLib.Variant("b", value)
    if isinstance(value, int):
        return GLib.Variant("x", value)
    if isinstance(value, float):
        return GLib.Variant("d", value)
    if isinstance(value, str):
        return GLib.Variant("s", value)
    return GLib.Variant.new_maybe(GLib.VariantType("v"), None)


def extent(width: int, height: int) -> MapLibre.LogicalExtent:
    value = MapLibre.LogicalExtent()
    value.width = width
    value.height = height
    value.scale_factor = 1.0
    return value


def map_options(
    events: MapLibre.RuntimeEvents | None = None,
) -> MapLibre.MapOptions:
    options = MapLibre.MapOptions.new()
    options.props.initial_extent = extent(64, 32)
    if events is not None:
        options.props.event_mask = events
    return options


def runtime(cache_path: Path | None = None) -> MapLibre.Runtime:
    options = MapLibre.RuntimeOptions.new()
    if cache_path is not None:
        options.props.cache_path = str(cache_path)
    return MapLibre.Runtime.create(options)


def drain(context: GLib.MainContext) -> None:
    """Dispatches what `context` has ready, without waiting."""
    while context.iteration(False):
        pass


@pytest.fixture
def corrupt_cache(tmp_path: Path) -> Path:
    """A cache database file that isn't a database, which a runtime that opens
    it logs about, as an error and a warning, before it starts an empty one."""
    path = tmp_path / "cache.db"
    path.write_bytes(b"not a database" * 100)
    return path


@pytest.fixture(autouse=True)
def synchronous_logs() -> Iterator[None]:
    """Logs every message on the thread that logs it, so that a stream has it
    queued by the time the call that logs it completes, and leaves no
    callback behind."""
    MapLibre.logging_set_async_severity_mask(MapLibre.LogSeverities(0))
    yield
    MapLibre.logging_clear_callback()
    drain(GLib.MainContext.default())
    MapLibre.logging_set_async_severity_mask(MapLibre.LogSeverities.DEFAULT)
