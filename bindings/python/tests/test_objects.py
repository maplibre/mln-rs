"""Objects: their constructors, teardown, and what dropping them does."""

import asyncio
import gc
import threading

import pytest
from mln import errors, registry, runtime, style_expression


async def test_leaving_the_context_releases_the_object() -> None:
    async with runtime.Runtime() as rt:
        assert isinstance(rt, runtime.Runtime)
    with pytest.raises(errors.StateError):
        rt.dispose()


async def test_leaving_the_context_after_a_teardown_does_nothing() -> None:
    async with runtime.Runtime() as released:
        await released.release()
    async with runtime.Runtime() as disposed:
        disposed.dispose()
    with pytest.raises(errors.StateError):
        await released.release()


async def test_teardown_happens_once() -> None:
    cases = [
        ("release", "release"),
        ("release", "dispose"),
        ("dispose", "release"),
        ("dispose", "dispose"),
    ]

    async def call(rt: runtime.Runtime, name: str) -> None:
        if name == "release":
            await rt.release()
        else:
            rt.dispose()

    for first, second in cases:
        rt = runtime.Runtime()
        await call(rt, first)
        with pytest.raises(errors.StateError):
            await call(rt, second)


def test_dropping_an_object_on_any_thread_returns() -> None:
    def drop() -> None:
        runtimes = [runtime.Runtime() for _ in range(4)]
        del runtimes
        gc.collect()

    thread = threading.Thread(target=drop)
    thread.start()
    thread.join(timeout=30)
    assert not thread.is_alive()
    drop()


async def test_dropping_an_object_never_waits_for_the_loop() -> None:
    rt = runtime.Runtime()
    task = asyncio.create_task(
        rt.run_cache_database_operation(runtime.CacheDatabaseOperation.CLEAR)
    )
    del rt
    gc.collect()
    await task


def test_objects_compare_by_identity() -> None:
    first = style_expression.StyleExpression(1)
    second = style_expression.StyleExpression(1)
    assert first == first
    assert first != second
    assert len({first, first, second}) == 2


def test_objects_without_a_constructor_come_only_from_the_library() -> None:
    with pytest.raises(TypeError):
        registry.Registry()


def test_classes_take_arguments_by_keyword_as_their_options() -> None:
    with pytest.raises(TypeError):
        runtime.Runtime("cache.db")  # type: ignore[misc]
    with pytest.raises(TypeError, match="cache_path"):
        runtime.Runtime(cache_path=1)  # type: ignore[arg-type]
