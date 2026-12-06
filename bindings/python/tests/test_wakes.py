"""A wake feeds a signal, an async iterator of the wakes that come."""

import asyncio
import importlib

import mln
import pytest


async def test_a_signal_yields_for_wakes_before_and_while_its_consumer_waits() -> None:
    testing = importlib.import_module("mln._native")._testing
    signal = mln.Signal()
    notifier = testing.wake(signal)
    for _ in range(3):
        notifier.notify()
    await asyncio.wait_for(anext(signal), timeout=30)
    waiting = asyncio.ensure_future(anext(signal))
    notifier.notify()
    await asyncio.wait_for(waiting, timeout=30)


async def test_a_closed_signal_ends_and_drops_later_wakes() -> None:
    testing = importlib.import_module("mln._native")._testing
    async with mln.Signal() as signal:
        notifier = testing.wake(signal)
    notifier.notify()
    with pytest.raises(StopAsyncIteration):
        await anext(signal)


def test_none_turns_a_wake_off_and_anything_else_is_a_type_error() -> None:
    testing = importlib.import_module("mln._native")._testing
    testing.wake(None).notify()
    with pytest.raises(TypeError, match="Signal"):
        testing.wake(lambda: None)
