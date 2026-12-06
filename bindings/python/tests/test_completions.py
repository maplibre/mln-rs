"""A function whose result is a completion is a coroutine of its value."""

import asyncio
import threading
import typing
from pathlib import Path

import mln
import pytest
from mln import errors, maps, runtime


async def test_a_completion_resolves_its_coroutine(tmp_path: Path) -> None:
    rt = runtime.Runtime(cache_path=str(tmp_path / "cache.db"))
    operation = rt.run_cache_database_operation(runtime.CacheDatabaseOperation.PACK)
    assert asyncio.iscoroutine(operation)
    await operation
    await rt.release()


async def test_coroutines_run_as_tasks_and_together(tmp_path: Path) -> None:
    rt = runtime.Runtime(cache_path=str(tmp_path / "cache.db"))
    operations = [
        asyncio.create_task(rt.run_cache_database_operation(operation))
        for operation in runtime.CacheDatabaseOperation
    ]
    assert await asyncio.gather(*operations) == [None] * len(operations)
    await rt.release()


async def test_a_failed_start_raises_when_awaited() -> None:
    rt = runtime.Runtime()
    await rt.release()
    operation = rt.run_cache_database_operation(runtime.CacheDatabaseOperation.CLEAR)
    with pytest.raises(errors.StateError, match="released"):
        await operation


async def test_a_cancelled_coroutine_drops_its_result() -> None:
    rt = runtime.Runtime()
    task = asyncio.create_task(rt.release())
    await asyncio.sleep(0)
    task.cancel()
    with pytest.raises(asyncio.CancelledError):
        await task
    # The release went ahead: the runtime is gone.
    with pytest.raises(errors.StateError):
        await rt.release()


def test_each_thread_awaits_on_its_own_loop() -> None:
    released: list[threading.Thread] = []

    def run() -> None:
        async def release() -> None:
            rt = runtime.Runtime()
            await rt.release()
            released.append(threading.current_thread())

        asyncio.run(release())

    threads = [threading.Thread(target=run) for _ in range(4)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join(timeout=30)
    assert len(released) == 4


async def test_a_command_is_sent_before_it_is_awaited() -> None:
    rt = runtime.Runtime()
    cleared = rt.clear_event_handler()
    assert not asyncio.iscoroutine(cleared)
    # The release follows the command, which ran first.
    await rt.release()
    await cleared


async def test_a_command_that_fails_to_send_raises_at_once() -> None:
    rt = runtime.Runtime()
    await rt.release()
    with pytest.raises(errors.StateError, match="released"):
        rt.clear_event_handler()


async def test_a_sent_command_is_awaited_once() -> None:
    rt = runtime.Runtime()
    cleared = rt.clear_event_handler()
    await cleared
    with pytest.raises(RuntimeError, match="awaited already"):
        await cleared
    await rt.release()


async def test_a_started_object_is_there_at_once_and_awaits_its_readiness() -> None:
    extent = maps.LogicalExtent(width=64, height=64, scale_factor=1.0)
    async with runtime.Runtime() as rt:
        started = rt.create_map(initial_extent=extent, map_mode=maps.MapMode.STATIC)
        assert isinstance(started, mln.Started)
        the_map = started.object
        assert await started is the_map
        with pytest.raises(RuntimeError, match="awaited already"):
            await started
        assert started.object is the_map
        await the_map.release()
    assert typing.get_origin(mln.Started[maps.Map]) is mln.Started
