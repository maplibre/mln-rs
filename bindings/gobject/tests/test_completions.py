"""Completions: an `_async` call's `GTask`, whose callback runs on the main
context that was thread-default where the call was made."""

import pytest
from conftest import drain, map_options, run, runtime
from gi.repository import Gio, GLib, MapLibre


def test_awaits_a_value_and_a_command() -> None:
    async def calls() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        camera = await the_map.get_camera_async(None)
        assert isinstance(camera, MapLibre.CameraQueryResult)
        assert await the_map.request_repaint_async(None)

    run(calls())


def test_the_callback_runs_on_the_callers_thread_default_context() -> None:
    rt = runtime()
    results: list[MapLibre.Map] = []
    context = GLib.MainContext.new()
    context.push_thread_default()
    try:
        rt.create_map_async(
            map_options(),
            None,
            lambda source, result: results.append(source.create_map_finish(result)),
        )
    finally:
        context.pop_thread_default()
    drain(GLib.MainContext.default())
    assert results == []
    while not results:
        context.iteration(True)
    assert isinstance(results[0], MapLibre.Map)


def test_a_call_cancelled_while_it_runs_fails_as_cancelled() -> None:
    rt = runtime()
    outcomes: list[GLib.Error | MapLibre.Map] = []
    cancellable = Gio.Cancellable()

    def finished(source: MapLibre.Runtime, result: Gio.AsyncResult) -> None:
        try:
            outcomes.append(source.create_map_finish(result))
        except GLib.Error as error:
            outcomes.append(error)

    rt.create_map_async(map_options(), cancellable, finished)
    cancellable.cancel()
    context = GLib.MainContext.default()
    while not outcomes:
        context.iteration(True)
    [outcome] = outcomes
    assert isinstance(outcome, GLib.Error)
    assert outcome.matches(Gio.io_error_quark(), Gio.IOErrorEnum.CANCELLED)


def test_a_dropped_object_still_completes_its_calls() -> None:
    async def calls() -> None:
        rt = runtime()
        call = rt.run_cache_database_operation_async(
            MapLibre.CacheDatabaseOperation.CLEAR, None
        )
        del rt
        assert await call

    run(calls())


def test_finish_takes_only_its_own_result() -> None:
    async def calls() -> None:
        rt = runtime()
        the_map = await rt.create_map_async(map_options(), None)
        results: list[Gio.AsyncResult] = []
        the_map.get_camera_async(None, lambda _source, result: results.append(result))
        while not results:
            GLib.MainContext.default().iteration(True)
        with pytest.raises(GLib.Error):
            the_map.request_repaint_finish(results[0])

    run(calls())
