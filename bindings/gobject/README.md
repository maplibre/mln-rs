# The GObject binding

mln-rs as a GObject library: a C header, `maplibre-gobject.h`, whose gtk-doc
comments carry GObject Introspection's annotations, and a shared library,
`libmaplibre-gobject-0`, that implements it. g-ir-scanner and g-ir-compiler make
its typelib, `MapLibre-0`, through which any introspection host calls it: Python
with PyGObject, JavaScript with GJS, Vala, and others. `examples/gtk` is a GTK 4
map app over the binding, in Python.

```python
import gi

gi.require_version("MapLibre", "0")
from gi.events import GLibEventLoopPolicy
from gi.repository import MapLibre


async def main() -> None:
    messages = MapLibre.logging_messages(MapLibre.LogSeverities(0))
    messages.connect("item", lambda _stream, message: print(message.get_message()))
    rt = MapLibre.Runtime.new(None)
    await rt.run_cache_database_operation_async(
        MapLibre.CacheDatabaseOperation.CLEAR, None
    )
    await rt.release_async(None)
    messages.close()


GLibEventLoopPolicy().get_event_loop().run_until_complete(main())
```

The namespace is `MapLibre`, its C types' prefix `MapLibre` and its functions'
`maplibre_`, which keeps clear of the C library's `mln_` symbols when a process
loads both.

## Layout

tools/binding-gen writes the header and the Rust adapter that implements it from
the binding model (`emit/gobject`), and `mise run generate:bindings` commits
them:

- `src/generated`: the adapter, the classes, boxed types, enums and exported C
  functions of the surface.
- `api.h`: the header, the binding's API dump. Its closing comment lists what
  the binding leaves out, with the reason.

`src/runtime` is the handwritten part: the dispatch of the library's results to
a host's main context, `GTask` completions, the stream queue and its signals,
`MapLibreWake`, one `GObject` per library object, options' properties, and
`GVariant` JSON, errors and thread checks.

## Build and test

```sh
mise run gobject:build    # the library, header, GIR and typelib, into target/gobject
mise run gobject:test     # the header compiled with -Werror, ruff, then pytest
mise run gobject:fixture  # the same over binding-gen's fixture surface
```

`gobject:build` builds the crate with its `system-glib` feature, which links the
system's GLib, and installs the library under its soname, or on macOS its
install name. Without the feature, as in the workspace's own builds, the library
is empty. `gobject:fixture` builds, introspects and tests the adapter of
binding-gen's fixture surface (tools/binding-gen/fixture-gobject), which holds
shapes that the binding surface doesn't, such as a stream that can't drop its
items, and drives the runtime's wakes from the host.

The tests run in PyGObject, from the environment of `uv.lock`, and render
offscreen, on Metal on macOS and on Vulkan elsewhere, such as Mesa's lavapipe on
a machine without a GPU. Homebrew's GLib typelibs name their libraries without a
path, so on macOS the tasks run the environment's Python with
`DYLD_LIBRARY_PATH` naming GLib's, which `uv run` doesn't pass on. The tests run
their coroutines on the main context's event loop of PyGObject's
`GLibEventLoopPolicy` themselves: a thread's main context has one loop, and
pytest-asyncio makes one per test.

## Shapes

- An object is a final `GObject` class, one instance per library object, so an
  object that the library hands back is the one the host holds. Options are a
  class whose properties are the options' fields, which a constructor or method
  takes as a nullable argument, where none means the defaults, or returns; a
  field that is optional by its bit has a `<name>-set` property, as
  `GtkTextTag`'s do.
- An object's constructor is its class's `_new`, which introspection hosts call
  as one, as `MapLibre.Runtime.new()` in PyGObject; `g_object_new()` makes no
  object of the library's.
- A two-phase object has `release_async`/`_finish`, and
  `release_in_background()`, which ends it at once and lets its teardown finish
  without waiting, as the model's dispose does: `dispose` is the name of
  GObject's own vfunc, which Vala's classes inherit. Its last reference does the
  same unless it was released, and never blocks.
- A record of plain values that never grows is a boxed struct with public
  fields; any other record is an opaque boxed type with a getter of each field,
  and a constructor where a host passes one in. A union is an opaque boxed type
  with a constructor of each variant, its kind as an enum, and a getter of each
  variant's payload.
- Enums are `GEnum`s and flags `GFlags`. JSON is a `GVariant`, bytes `GBytes`,
  64-bit integers `gint64` and `guint64`, and lists arrays with their length. A
  property can't hold a C array, so an options property's list is a `GVariant`
  array: `ad` of numbers, or `a(ddu)` of tuples for records of numbers such as
  `MapLibreGestureNotch`.
- Errors are `GError`s of the domain `MAPLIBRE_ERROR`, whose codes,
  `MapLibreError`, are the library's error kinds and the binding's own:
  `WRONG_THREAD` and `STREAM_OVERFLOW`. Every function of an object takes a
  `GError` location.
- A call whose result comes later is an `_async` and `_finish` pair, as GIO's
  are, and a constructor whose object starts later is `new_async`/`_finish`. The
  call sends its command before it returns. A cancelled `GCancellable` finishes
  the call with `G_IO_ERROR_CANCELLED`, and drops its result.
- A stream callback is a `MapLibre<Item>Stream`, a subclass of `MapLibreStream`,
  which the function that registers the callback returns. It emits `item` for
  each item, in order, and `closed` once the library stops sending them, with
  the error of a registering command that failed. A full stream drops the items
  that its overflow names and counts them in its `dropped` property, or, if it
  can't drop them, closes with `MAPLIBRE_ERROR_STREAM_OVERFLOW` once the items
  before are emitted. `maplibre_stream_close()` or the last reference ends it
  without a `closed` signal, and revokes its callback unless the stream closed
  already, as one that another call replaced has: closing it never revokes its
  replacement.
- A wake is a `MapLibreWake`, whose `wake` signal stands for every wake since
  its last emission. Once closed or gone, it emits nothing more.
- A synchronous callback is the rule table that the model gives in its place,
  such as `MapLibreResourceTransformRules`, which the library applies itself.
- An object's thread-bound method fails with `MAPLIBRE_ERROR_WRONG_THREAD` on
  any thread but the first that called one.

## Threads

Every signal, and every `GTask`'s callback, runs on the main context that was
thread-default where the host made the call, or made the signal: the main
context of the thread that called, or of the context it pushed. That context's
loop must run for them to arrive.

No library thread runs a host's code, emits a signal or touches a host's
objects. A library thread hands a result, an item or a wake to an idle source on
the host's main context, which turns it into GLib's values on the host's thread.
A host that runs its language on one thread, as PyGObject's GIL and GJS's
SpiderMonkey do, never meets the library's threads, and a process may exit with
the library's objects, calls and streams live.

## Design choices

- **Subclassing with glib-rs.** The adapter is Rust over the binding surface
  (ffi/runtime/src/api), not over the C library. Its classes, properties,
  signals and boxed types are registered with gtk-rs's `glib` and `gio`, through
  `#[glib::object_subclass]`, as librsvg's are, instead of hand-written
  `class_init` code. Its C functions convert with glib-rs's `translate` traits,
  and each catches panics and logs through `tracing`.
- **g-ir-scanner reads the header.** The emitter writes an annotated header, and
  g-ir-scanner reads it with `--warn-all --warn-error`, as any GObject library's
  build does; the binding writes no `.gir` of its own. The scanner's dumper
  calls the library's `*_get_type`s, so a header that doesn't match the library
  fails the build. The scanner pairs an `_async` with its `_finish` by their
  names, so the header has no `(finish-func)` annotation, which the formatter
  would wrap past the scanner's reading.
- **Signals for streams.** Events are signals, GObject's idiom for them, on an
  object that holds the stream's queue, its overflow and its revocation, rather
  than a callback argument that a host can't run on a library thread.
- **Rule tables for synchronous callbacks.** An introspection host's language
  can't run on a library thread while its own thread holds it, so a callback
  that the library must call synchronously is the rules that the model gives in
  its place, or left out when the model gives none.
- **`GVariant` for JSON.** A JSON value is a `GVariant`: an object is `a{sv}`,
  an array `av`, a number `x`, `t` or `d`, a string `s`, a boolean `b`, and
  `null` an empty maybe, which introspection hosts unpack into their own values.
- **Opaque unions.** Introspection handles C unions badly, so a union is a boxed
  type with a constructor of each variant and getters.

## System dependencies

GLib 2.80 and GObject Introspection 1.80 or later, with pkg-config: on macOS,
`mise bootstrap packages apply` installs them from Homebrew, with cairo, which
PyGObject's pycairo builds against; on Debian and Ubuntu, `libglib2.0-dev`,
`gir1.2-glib-2.0-dev` (GLib's GIRs, which g-ir-scanner includes),
`libgirepository-2.0-dev`, `gobject-introspection`, `pkg-config` and
`libcairo2-dev`.
