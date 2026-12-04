"""A wake is a callable that the running event loop calls."""

import asyncio
import importlib
import threading

import pytest


async def test_wakes_that_come_while_a_call_waits_join_it() -> None:
    testing = importlib.import_module("mln._native")._testing
    calls: list[int] = []
    called = asyncio.Event()

    def woken() -> None:
        calls.append(threading.get_ident())
        called.set()

    notifier = testing.wake(woken)
    for _ in range(3):
        notifier.notify()
    await asyncio.wait_for(called.wait(), timeout=30)
    called.clear()
    notifier.notify()
    await asyncio.wait_for(called.wait(), timeout=30)
    assert calls == [threading.get_ident()] * 2


async def test_none_turns_a_wake_off_and_anything_else_is_a_type_error() -> None:
    testing = importlib.import_module("mln._native")._testing
    testing.wake(None).notify()
    with pytest.raises(TypeError, match="callable"):
        testing.wake(3)


def test_a_wake_needs_a_running_loop() -> None:
    testing = importlib.import_module("mln._native")._testing
    with pytest.raises(RuntimeError, match="running event loop"):
        testing.wake(lambda: None)
