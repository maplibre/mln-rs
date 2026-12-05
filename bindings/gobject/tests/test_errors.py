"""Errors: a `GError` of `MAPLIBRE_ERROR` whose code is the error's kind, and
`G_IO_ERROR_CANCELLED` for a cancelled call."""

from collections.abc import Awaitable, Callable
from typing import Any

import pytest
from conftest import json, map_options, run, runtime
from gi.repository import Gio, GLib, MapLibre

EMPTY_STYLE = {"version": 8, "sources": {}, "layers": []}
SOURCE = {"type": "geojson", "data": {"type": "FeatureCollection", "features": []}}


def test_a_failed_call_raises_the_error_of_its_kind() -> None:
    async def calls() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        await the_map.set_style_json_async(json(EMPTY_STYLE), None)
        await the_map.add_style_source_json_async("source", json(SOURCE), None)
        released = await rt.create_map_async(map_options(), None)
        await released.release_async(None)
        cases: list[tuple[str, Callable[[], Awaitable[Any]], MapLibre.Error]] = [
            (
                "a layer without a type",
                lambda: the_map.add_style_layer_json_async(
                    json({"id": "a"}), None, None
                ),
                MapLibre.Error.INVALID_ARGUMENT,
            ),
            (
                "a missing layer",
                lambda: the_map.remove_style_layer_async("missing", None),
                MapLibre.Error.NOT_FOUND,
            ),
            (
                "a source added twice",
                lambda: the_map.add_style_source_json_async(
                    "source", json(SOURCE), None
                ),
                MapLibre.Error.ALREADY_EXISTS,
            ),
            (
                "a released map",
                lambda: released.get_camera_async(None),
                MapLibre.Error.INVALID_STATE,
            ),
        ]
        for case, call, kind in cases:
            with pytest.raises(GLib.Error) as raised:
                await call()
            assert raised.value.domain == "maplibre-error-quark", case
            assert raised.value.code == kind, case
            assert raised.value.message, case

    run(calls())


def test_a_synchronous_call_sets_its_error() -> None:
    cases = [
        (
            lambda: MapLibre.StyleExpression.create(json(["nope"]), None),
            "Unknown expression",
        ),
        (
            lambda: MapLibre.logging_set_async_severity_mask(
                MapLibre.LogSeverities(1 << 9)
            ),
            "unknown bits",
        ),
    ]
    for call, message in cases:
        with pytest.raises(GLib.Error) as raised:
            call()
        assert raised.value.domain == "maplibre-error-quark"
        assert raised.value.code == MapLibre.Error.INVALID_ARGUMENT
        assert message in raised.value.message


def test_the_error_domain_names_every_kind_and_the_bindings_own() -> None:
    assert MapLibre.error_quark() == GLib.quark_from_string("maplibre-error-quark")
    nicks = [
        (MapLibre.Error.INVALID_ARGUMENT, "invalid-argument"),
        (MapLibre.Error.WRONG_THREAD, "wrong-thread"),
        (MapLibre.Error.STREAM_OVERFLOW, "stream-overflow"),
    ]
    for code, nick in nicks:
        assert code.value_nick == nick


def test_a_call_cancelled_before_it_starts_fails_as_cancelled() -> None:
    async def cancelled() -> None:
        rt = runtime()
        cancellable = Gio.Cancellable()
        cancellable.cancel()
        with pytest.raises(GLib.Error) as raised:
            await rt.create_map_async(map_options(), cancellable)
        assert raised.value.matches(Gio.io_error_quark(), Gio.IOErrorEnum.CANCELLED)

    run(cancelled())
