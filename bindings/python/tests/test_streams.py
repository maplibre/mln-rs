"""A stream callback's calls are an async iterator of its items."""

import asyncio
import gc
import importlib
import typing
from pathlib import Path

import mln
import pytest
from mln import errors, log, runtime


async def open_cache(path: Path) -> None:
    """Opens the cache database at `path`, and waits until the runtime has."""
    async with runtime.Runtime(cache_path=str(path)) as rt:
        await rt.run_cache_database_operation(runtime.CacheDatabaseOperation.PACK)


async def test_calls_arrive_in_order_as_items(corrupt_cache: Path) -> None:
    messages = log.messages(platform_severities=log.LogSeverities(0))
    await open_cache(corrupt_cache)
    log.clear_callback()
    received = [message async for message in messages]
    database = [
        message for message in received if message.event == log.LogEvent.DATABASE
    ]
    assert [message.severity for message in database] == [
        log.LogSeverity.ERROR,
        log.LogSeverity.WARNING,
    ]
    assert isinstance(database[0], log.LogMessage)
    assert isinstance(database[0].event, log.LogEvent)
    assert "file is not a database" in database[0].message
    # A database error's code is SQLite's: SQLITE_NOTADB.
    assert database[0].code == 26


async def test_a_waiting_consumer_wakes_for_the_next_item(corrupt_cache: Path) -> None:
    messages = log.messages(platform_severities=log.LogSeverities(0))
    waiting = asyncio.ensure_future(anext(messages))
    await asyncio.sleep(0)
    assert not waiting.done()
    await open_cache(corrupt_cache)
    message = await asyncio.wait_for(waiting, timeout=30)
    assert isinstance(message, log.LogMessage)


async def test_dropping_the_callback_ends_the_iterator() -> None:
    ends = {
        "replaced": lambda: log.messages(platform_severities=log.LogSeverities(0)),
        "cleared": log.clear_callback,
    }
    for case, end in ends.items():
        messages = log.messages(platform_severities=log.LogSeverities(0))
        waiting = asyncio.ensure_future(anext(messages))
        await asyncio.sleep(0)
        end()
        with pytest.raises(StopAsyncIteration):
            await asyncio.wait_for(waiting, timeout=30)
        assert [message async for message in messages] == [], case


async def test_a_cancelled_wait_loses_no_item(corrupt_cache: Path) -> None:
    messages = log.messages(platform_severities=log.LogSeverities(0))
    waiting = asyncio.ensure_future(anext(messages))
    await asyncio.sleep(0)
    waiting.cancel()
    with pytest.raises(asyncio.CancelledError):
        await waiting
    await open_cache(corrupt_cache)
    log.clear_callback()
    received = [message async for message in messages]
    assert [
        message.severity
        for message in received
        if message.event == log.LogEvent.DATABASE
    ] == [
        log.LogSeverity.ERROR,
        log.LogSeverity.WARNING,
    ]


async def test_a_full_stream_drops_its_oldest_items(tmp_path: Path) -> None:
    async def opens(count: int) -> int:
        for index in range(count):
            path = tmp_path / f"{index}.db"
            path.write_bytes(b"not a database" * 100)
            await open_cache(path)
        return count

    one = log.messages(platform_severities=log.LogSeverities(0))
    await opens(1)
    log.clear_callback()
    last = [message async for message in one]
    assert last
    messages = log.messages(platform_severities=log.LogSeverities(0))
    sent = await opens(1024 // len(last) + 2) * len(last)
    log.clear_callback()
    received = [message async for message in messages]
    assert len(received) == 1024
    assert messages.dropped == sent - 1024
    # The newest items stay, in order.
    assert received[-len(last) :] == last


async def test_closing_a_stream_ends_it_and_revokes_its_callback(
    corrupt_cache: Path, capfd: pytest.CaptureFixture[str]
) -> None:
    messages = log.messages(platform_severities=log.LogSeverities(0))
    waiting = asyncio.ensure_future(anext(messages))
    await asyncio.sleep(0)
    await messages.aclose()
    with pytest.raises(StopAsyncIteration):
        await asyncio.wait_for(waiting, timeout=30)
    capfd.readouterr()
    await open_cache(corrupt_cache)
    assert [message async for message in messages] == []
    # Without a callback, the messages go to the platform's log.
    assert "file is not a database" in capfd.readouterr().err
    await messages.aclose()


async def test_dropping_a_stream_revokes_its_callback(
    corrupt_cache: Path, capfd: pytest.CaptureFixture[str]
) -> None:
    messages = log.messages(platform_severities=log.LogSeverities(0))
    del messages
    gc.collect()
    capfd.readouterr()
    await open_cache(corrupt_cache)
    assert "file is not a database" in capfd.readouterr().err


async def test_closing_a_replaced_stream_keeps_its_replacement(
    corrupt_cache: Path,
) -> None:
    first = log.messages(platform_severities=log.LogSeverities(0))
    async with log.messages(platform_severities=log.LogSeverities(0)) as second:
        await first.aclose()
        await open_cache(corrupt_cache)
        assert isinstance(await anext(second), log.LogMessage)
    assert [message async for message in second] == []


async def test_a_full_stream_that_cant_drop_items_ends_with_an_error() -> None:
    # A source that sends its items at once, into a stream of two.
    testing = importlib.import_module("mln._native")._testing
    stream = testing.synthetic(2, "fail", ["first", "second", "third", "fourth"])
    assert [await anext(stream), await anext(stream)] == ["first", "second"]
    with pytest.raises(errors.StreamOverflowError):
        await anext(stream)
    with pytest.raises(StopAsyncIteration):
        await anext(stream)
    assert stream.dropped == 1


async def test_a_failed_registration_ends_the_stream_with_its_error() -> None:
    testing = importlib.import_module("mln._native")._testing
    for failure, error in [
        (None, StopAsyncIteration),
        ("no handler", errors.FailedError),
    ]:
        stream = testing.registered(["first"], failure)
        assert await anext(stream) == "first"
        with pytest.raises(error):
            await anext(stream)
        with pytest.raises(StopAsyncIteration):
            await anext(stream)


def test_a_stream_annotates_its_items() -> None:
    assert typing.get_origin(mln.Stream[log.LogMessage]) is mln.Stream


async def test_one_consumer_waits_at_a_time() -> None:
    messages = log.messages(platform_severities=log.LogSeverities(0))
    waiting = asyncio.ensure_future(anext(messages))
    await asyncio.sleep(0)
    with pytest.raises(RuntimeError, match="already waiting"):
        await anext(messages)
    log.clear_callback()
    with pytest.raises(StopAsyncIteration):
        await waiting


def test_registration_fields_are_checked_before_the_callback_is_set() -> None:
    cases = [
        ({"platform_severities": "all"}, TypeError, "platform_severities"),
        ({"platform_severities": 1 << 9}, errors.InvalidArgumentError, "unknown bits"),
        (
            {"platform_severities": 1 << 40},
            errors.InvalidArgumentError,
            "platform_severities",
        ),
        ({}, TypeError, "platform_severities"),
    ]
    for kwargs, error, message in cases:
        with pytest.raises(error, match=message):
            log.messages(**kwargs)  # type: ignore[arg-type]
