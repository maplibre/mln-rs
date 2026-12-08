"""Streams: a stream callback's calls as the `item` signals of a
`MapLibreStream`, on the main context that was thread-default where it was
made, with `closed` once the library stops sending them."""

import gc
from pathlib import Path

import pytest
from conftest import drain, json, map_options, run, runtime
from gi.repository import GLib, MapLibre

NONE = MapLibre.LogSeverities(0)


def open_cache(path: Path) -> None:
    """Opens the cache database at `path`, and waits until the runtime has."""

    async def opens() -> None:
        rt = runtime(path)
        assert await rt.run_cache_database_operation_async(
            MapLibre.CacheDatabaseOperation.PACK, None
        )
        assert await rt.release_async(None)

    run(opens())


class Received:
    """What a stream emitted: its items' messages and its `closed` errors."""

    def __init__(self, stream: MapLibre.Stream) -> None:
        self.items: list[MapLibre.LogMessage] = []
        self.closed: list[GLib.Error | None] = []
        stream.connect("item", lambda _stream, item: self.items.append(item))
        stream.connect("closed", lambda _stream, error: self.closed.append(error))

    def database(self) -> list[MapLibre.LogSeverity]:
        return [
            item.get_severity()
            for item in self.items
            if item.get_event() == MapLibre.LogEvent.DATABASE
        ]


def test_emits_its_items_in_order_and_then_closed(corrupt_cache: Path) -> None:
    messages = MapLibre.logging_messages(NONE)
    received = Received(messages)
    open_cache(corrupt_cache)
    MapLibre.logging_clear_callback()
    drain(GLib.MainContext.default())
    assert received.database() == [
        MapLibre.LogSeverity.ERROR,
        MapLibre.LogSeverity.WARNING,
    ]
    database = [
        item
        for item in received.items
        if item.get_event() == MapLibre.LogEvent.DATABASE
    ]
    assert "file is not a database" in database[0].get_message()
    assert received.closed == [None]


def test_emits_on_the_context_that_was_thread_default_where_it_was_made(
    corrupt_cache: Path,
) -> None:
    context = GLib.MainContext.new()
    context.push_thread_default()
    try:
        messages = MapLibre.logging_messages(NONE)
    finally:
        context.pop_thread_default()
    received = Received(messages)
    open_cache(corrupt_cache)
    assert received.items == []
    drain(context)
    assert received.database() == [
        MapLibre.LogSeverity.ERROR,
        MapLibre.LogSeverity.WARNING,
    ]


def test_a_full_stream_drops_by_its_overflow_and_counts_the_drops(
    tmp_path: Path,
) -> None:
    def opens(count: int) -> None:
        for index in range(count):
            path = tmp_path / f"{index}.db"
            path.write_bytes(b"not a database" * 100)
            open_cache(path)

    one = MapLibre.logging_messages(NONE)
    last = Received(one)
    opens(1)
    MapLibre.logging_clear_callback()
    drain(GLib.MainContext.default())
    per_open = len(last.items)
    assert per_open
    # A context that nothing dispatches until the library has sent them all.
    context = GLib.MainContext.new()
    context.push_thread_default()
    try:
        messages = MapLibre.logging_messages(NONE)
    finally:
        context.pop_thread_default()
    received = Received(messages)
    count = 1024 // per_open + 2
    opens(count)
    MapLibre.logging_clear_callback()
    drain(context)
    sent = count * per_open
    assert len(received.items) == 1024
    assert messages.get_dropped() == sent - 1024
    assert messages.props.dropped == sent - 1024
    # A log stream drops its oldest items: the newest stay, in order.
    assert [item.get_message() for item in received.items[-per_open:]] == [
        item.get_message() for item in last.items
    ]
    assert received.closed == [None]


def test_closing_a_stream_revokes_its_callback(
    corrupt_cache: Path, capfd: pytest.CaptureFixture[str]
) -> None:
    messages = MapLibre.logging_messages(NONE)
    received = Received(messages)
    messages.close()
    capfd.readouterr()
    open_cache(corrupt_cache)
    drain(GLib.MainContext.default())
    assert received.items == []
    # Without a callback, the messages go to the platform's log.
    assert "file is not a database" in capfd.readouterr().err
    # A host that ends a stream hears nothing more from it.
    messages.close()
    assert received.closed == []


def test_dropping_a_streams_last_reference_revokes_its_callback(
    corrupt_cache: Path, capfd: pytest.CaptureFixture[str]
) -> None:
    messages = MapLibre.logging_messages(NONE)
    del messages
    gc.collect()
    capfd.readouterr()
    open_cache(corrupt_cache)
    drain(GLib.MainContext.default())
    # Without a callback, the messages go to the platform's log.
    assert "file is not a database" in capfd.readouterr().err


def test_closing_a_replaced_stream_keeps_its_replacement(corrupt_cache: Path) -> None:
    first = MapLibre.logging_messages(NONE)
    replaced = Received(first)
    second = MapLibre.logging_messages(NONE)
    received = Received(second)
    drain(GLib.MainContext.default())
    assert replaced.closed == [None]
    first.close()
    open_cache(corrupt_cache)
    drain(GLib.MainContext.default())
    assert received.database() == [
        MapLibre.LogSeverity.ERROR,
        MapLibre.LogSeverity.WARNING,
    ]
    assert replaced.items == []
    assert received.closed == []
    second.close()


def test_a_full_stream_that_cant_drop_closes_with_an_overflow() -> None:
    # A context that nothing dispatches until the runtime has sent them all.
    context = GLib.MainContext.new()

    async def overflows() -> MapLibre.Stream:
        rt = runtime()
        context.push_thread_default()
        try:
            events = rt.events()
        finally:
            context.pop_thread_default()
        the_map = await rt.create_map_async(
            map_options(MapLibre.RuntimeEvents.MAP_STYLE_LOADED), None
        )
        # Runtime events can't drop items: each style that loads sends one.
        for index in range(1100):
            style = {"version": 8, "name": str(index), "sources": {}, "layers": []}
            await the_map.set_style_json_async(json(style), None)
        assert await the_map.release_async(None)
        assert await rt.release_async(None)
        return events

    events = run(overflows())
    received = Received(events)
    drain(context)
    assert len(received.items) == 1024
    [error] = received.closed
    assert error is not None
    assert error.matches(MapLibre.error_quark(), MapLibre.Error.STREAM_OVERFLOW)
