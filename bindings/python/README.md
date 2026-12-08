# mln-rs for Python

The `mln` package: mln-rs's binding surface (ffi/runtime/src/api) for Python
3.12 and later, over a pyo3 extension module that calls the FFI runtime
directly.

```python
import asyncio

from mln import log, runtime, style_expression


async def main() -> None:
    messages = log.messages(
        platform_severities=log.LogSeverities(0)
    )
    async with runtime.Runtime() as rt:
        await rt.run_cache_database_operation(
            runtime.CacheDatabaseOperation.CLEAR
        )
    expression = style_expression.StyleExpression(["+", ["zoom"], 1])
    print(expression.evaluate(zoom=3))  # 4.0
    log.clear_callback()
    async for message in messages:
        print(message.severity.name, message.message)


asyncio.run(main())
```

## Layout

tools/binding-gen generates the binding from ffi/runtime/api.json
(`mise run generate:bindings`):

- `src/generated`, committed: the extension module's classes, functions and
  conversions.
- `python/mln`, written by each build: the Python modules, which hold the
  records, enums and exceptions and re-export the extension module's classes and
  functions, and their stubs.
- `api.pyi`, committed: the stubs, which are the package's public API.

`src/runtime` is the handwritten part of the extension module: calls into the
library with the GIL released, the thread that hands what the library's threads
deliver to Python, completions as coroutines, callbacks as `mln.Stream`s, and
objects' identity.

A module takes the surface's name unless Python's builtins or standard library
have it: `logging` is `mln.log` and `map` is `mln.maps`. Each kind of error is
an exception of `mln.errors`, which is also the builtin exception that it means,
as `InvalidArgumentError` is a `ValueError`.

## How it behaves

The package is asyncio's: a function whose work completes later is a coroutine,
and a callback's calls are an `mln.Stream`, an async iterator bounded as the
surface's stream says, which counts what it drops. Closing a stream, or dropping
it, revokes its callback. Library threads never run Python code or wait for the
GIL, and stop handing anything to Python when the interpreter exits; a forked
child starts its own thread to hand them over, though on macOS the library's
work uses system libraries that don't work in a child that `os.fork()` made. An
object compares by identity, and a two-phase object is an async context manager
that releases it unless it was released already; dropping one never blocks.

## Plugins

`RegistryBuilder.load_plugin` loads a compiled plugin, such as one that
`mln-rs-plugin-c` (ffi/plugin-c) builds, whose entry function registers its
layer types, expression functions and projections:

```python
builder = registry.RegistryBuilder()
builder.register_builtins()
builder.load_plugin(
    registry.PluginLibraryPathModule(path="libmy_plugin.so", symbol=None, config=b"")
)
rt = runtime.Runtime(registry=builder.build())
```

A `PluginLibraryPathModule` is a shared library, which the library opens by its
path; `symbol` names its entry function when it isn't the plugin ABI's default.
A `PluginEntryPointModule` is the address of an entry function that the process
has already, such as one that a plugin linked into another extension module
exports with a symbol of its own (`export_plugin!(my_plugin_entry, …)`), as
`ctypes` gives it. A `PluginWebModule` loads only in a browser.

## Build and test

```sh
mise run python:build  # the package, into bindings/python/.venv
mise run python:test   # ruff and mypy on the package, then pytest
```

The tests render offscreen, on Metal on macOS and on Vulkan elsewhere, such as
Mesa's lavapipe on a machine without a GPU. The plugin tests load the plugin-c
crate's `dynamic_test_plugin` example, which `python:test` builds
(tools/dynamic-test-plugin.sh) and names in `MLN_DYNAMIC_TEST_PLUGIN`; they fail
without it.
