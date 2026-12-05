# The GObject binding

mln-rs as a GObject library: a C header, `maplibre-gobject.h`, whose gtk-doc
comments carry GObject Introspection's annotations, and a shared library that
implements it. g-ir-scanner and g-ir-compiler make its typelib, through which
any introspection host calls it: Python with PyGObject, JavaScript with GJS,
Vala, and others.

tools/binding-gen writes the header and the Rust adapter that implements it from
the binding model (`emit/gobject`), over the handwritten runtime in
`src/runtime`. `mise run generate:bindings` writes the adapter into
`src/generated` and the header into `api.h`, the binding's API dump.

- `mise run gobject:build` builds the library with its `system-glib` feature,
  which links the system's GLib, and puts it in `target/gobject` with its
  header, `MapLibre-0.gir` and `MapLibre-0.typelib`. Without the feature, as in
  the workspace's own builds, the library is empty.
- `mise run gobject:test` compiles a C file against the header with every
  warning as an error, and runs the tests in `tests` through the typelib.
- `mise run gobject:fixture` builds, introspects and tests the adapter of
  binding-gen's fixture surface (tools/binding-gen/fixture-gobject), which holds
  shapes that the binding surface doesn't, such as a stream that can't drop its
  items.

## Shapes

- An object is a final `GObject` class, one instance per object. Options are a
  class whose properties are the options' fields, which a constructor or method
  takes as a nullable argument, or returns; a field that is optional by its bit
  has a `<name>-set` property, as `GtkTextTag`'s do.
- A record of plain values that never grows is a boxed struct with public
  fields; any other record is an opaque boxed type with a getter of each field,
  and a constructor where a host passes one in. A union is an opaque boxed type
  with a constructor of each variant, its kind as an enum, and a getter of each
  variant's payload.
- Enums are `GEnum`s and flags `GFlags`. JSON is a `GVariant` (`a{sv}`, `av`,
  `x`, `t`, `d`, `s`, `b`, and an empty maybe for `null`), bytes `GBytes`, and
  lists arrays with their length. A property can't hold a C array, so an options
  property's list is a `GVariant` array: `ad` of numbers, or `a(ddu)` of tuples
  for records of numbers such as `MapLibreGestureNotch`.
- Errors are `GError`s of the domain `MAPLIBRE_ERROR`, whose codes,
  `MapLibreError`, are the library's error kinds and the binding's own. Every
  function of an object takes a `GError` location.
- A call whose result comes later is an `_async` and `_finish` pair, as GIO's
  are: a `GTask` whose callback runs on the main context that was thread-default
  where the call was made. A cancelled call finishes with
  `G_IO_ERROR_CANCELLED`, and drops its result.
- A stream callback is a `MapLibre<Item>Stream`, a subclass of `MapLibreStream`,
  which emits its `item` signal for each item, in order, on the creator's main
  context, and `closed` once the library stops sending them. A full stream drops
  the items that its overflow names and counts them in its `dropped` property,
  or, if it can't drop them, closes with `MAPLIBRE_ERROR_STREAM_OVERFLOW`.
  `maplibre_stream_close()` or the last reference ends it without a `closed`
  signal, and revokes its callback.
- A wake is a `MapLibreSignal`, whose `wake` signal stands for every wake since
  its last emission, on the main context that was thread-default where it was
  made.
- An object's thread-bound method fails with `MAPLIBRE_ERROR_WRONG_THREAD` on
  any thread but the first that called one.

No library thread runs a host's code or touches its objects: results and items
reach the host's main context by an idle source, and the host's thread turns
them into GLib's values.

## Introspection

g-ir-scanner reads the header itself, with `--warn-all --warn-error`; the
binding writes no `.gir` of its own. The scanner pairs an `_async` with its
`_finish` by their names, so the header has no `(finish-func)` annotation, which
the formatter would wrap past the scanner's reading.

## System dependencies

GLib 2.80 and GObject Introspection 1.80 or later, with pkg-config: on macOS,
`mise bootstrap packages apply` installs them from Homebrew, with cairo, which
PyGObject's pycairo builds against; on Debian and Ubuntu, `libglib2.0-dev`,
`gir1.2-glib-2.0-dev` (GLib's GIRs, which g-ir-scanner includes),
`libgirepository-2.0-dev`, `gobject-introspection`, `pkg-config` and
`libcairo2-dev`.

The tests run in PyGObject, from the environment of `uv.lock`. Homebrew's GLib
typelibs name their libraries without a path, so on macOS the tests run the
environment's Python with `DYLD_LIBRARY_PATH` naming GLib's, which `uv run`
doesn't pass on. They run their coroutines on the main context's event loop of
PyGObject's `GLibEventLoopPolicy` themselves: a thread's main context has one
loop, and pytest-asyncio makes one per test.
