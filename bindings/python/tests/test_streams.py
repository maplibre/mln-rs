"""A stream callback's calls are an async iterator of its items."""

import asyncio
from pathlib import Path

import pytest
from mln import errors, logging, runtime


async def open_cache(path: Path) -> None:
    """Opens the cache database at `path`, and waits until the runtime has."""
    async with runtime.Runtime(cache_path=str(path)) as rt:
        await rt.run_cache_database_operation(runtime.CacheDatabaseOperation.PACK)


async def test_calls_arrive_in_order_as_items(corrupt_cache: Path) -> None:
    messages = logging.set_callback(platform_severities=logging.LogSeverities(0))
    await open_cache(corrupt_cache)
    logging.clear_callback()
    received = [message async for message in messages]
    database = [
        message for message in received if message.event == logging.LogEvent.DATABASE
    ]
    assert [message.severity for message in database] == [
        logging.LogSeverity.ERROR,
        logging.LogSeverity.WARNING,
    ]
    assert isinstance(database[0], logging.LogMessage)
    assert isinstance(database[0].event, logging.LogEvent)
    assert "file is not a database" in database[0].message


async def test_a_waiting_consumer_wakes_for_the_next_item(corrupt_cache: Path) -> None:
    messages = logging.set_callback(platform_severities=logging.LogSeverities(0))
    waiting = asyncio.ensure_future(anext(messages))
    await asyncio.sleep(0)
    assert not waiting.done()
    await open_cache(corrupt_cache)
    message = await asyncio.wait_for(waiting, timeout=30)
    assert isinstance(message, logging.LogMessage)


async def test_dropping_the_callback_ends_the_iterator() -> None:
    ends = {
        "replaced": lambda: logging.set_callback(
            platform_severities=logging.LogSeverities(0)
        ),
        "cleared": logging.clear_callback,
    }
    for case, end in ends.items():
        messages = logging.set_callback(platform_severities=logging.LogSeverities(0))
        waiting = asyncio.ensure_future(anext(messages))
        await asyncio.sleep(0)
        end()
        with pytest.raises(StopAsyncIteration):
            await asyncio.wait_for(waiting, timeout=30)
        assert [message async for message in messages] == [], case


async def test_a_cancelled_wait_loses_no_item(corrupt_cache: Path) -> None:
    messages = logging.set_callback(platform_severities=logging.LogSeverities(0))
    waiting = asyncio.ensure_future(anext(messages))
    await asyncio.sleep(0)
    waiting.cancel()
    with pytest.raises(asyncio.CancelledError):
        await waiting
    await open_cache(corrupt_cache)
    logging.clear_callback()
    received = [message async for message in messages]
    assert [
        message.severity
        for message in received
        if message.event == logging.LogEvent.DATABASE
    ] == [
        logging.LogSeverity.ERROR,
        logging.LogSeverity.WARNING,
    ]


async def test_a_full_stream_drops_its_oldest_item(tmp_path: Path) -> None:
    messages = logging.set_callback(platform_severities=logging.LogSeverities(0))
    # 512 opens of a corrupt cache log an error and a warning each, which
    # fill the stream's 1024 places, and a reset logs one warning more.
    for index in range(512):
        path = tmp_path / f"{index}.db"
        path.write_bytes(b"not a database" * 100)
        await open_cache(path)
    async with runtime.Runtime(cache_path=str(tmp_path / "0.db")) as rt:
        await rt.run_cache_database_operation(runtime.CacheDatabaseOperation.RESET)
    logging.clear_callback()
    received = [message async for message in messages]
    assert len(received) == 1024
    # The first error went.
    assert [message.severity for message in received[:2]] == [
        logging.LogSeverity.WARNING,
        logging.LogSeverity.ERROR,
    ]
    assert received[-1].severity == logging.LogSeverity.WARNING


async def test_one_consumer_waits_at_a_time() -> None:
    messages = logging.set_callback(platform_severities=logging.LogSeverities(0))
    waiting = asyncio.ensure_future(anext(messages))
    await asyncio.sleep(0)
    with pytest.raises(RuntimeError, match="already waiting"):
        await anext(messages)
    logging.clear_callback()
    with pytest.raises(StopAsyncIteration):
        await waiting


def test_registration_fields_are_checked_before_the_callback_is_set() -> None:
    cases = [
        ({"platform_severities": "all"}, TypeError, "platform_severities"),
        ({"platform_severities": 1 << 9}, errors.InvalidArgumentError, "unknown bits"),
        ({}, TypeError, "platform_severities"),
    ]
    for kwargs, error, message in cases:
        with pytest.raises(error, match=message):
            logging.set_callback(**kwargs)  # type: ignore[arg-type]
