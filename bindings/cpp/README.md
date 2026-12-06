# MapLibre Native for C++

The C++ binding of mln-rs's C API (`ffi/c`): a header-only C++20 library that
calls the C library directly and wraps it in C++'s terms.

- `maplibre_native.hpp`, the binding's types and functions, is generated at
  build time from the binding model (`ffi/runtime/api.json`) by
  `binding-gen emit cpp` (tools/binding-gen), with `maplibre_native/errors.hpp`,
  a code for each failing `mln_status`. Neither is committed: `api.txt` is their
  public API, after the handwritten runtime's, which
  `mise run generate:bindings` writes and binding-gen's tests check, and
  tools/binding-gen/tests/fixtures/surface/cpp holds the emitter's output for
  the shapes that the C API's surface lacks so far. binding-gen formats the
  headers with dprint, as `mise run fix` formats handwritten C++.
- `include/maplibre_native/support.hpp` is the handwritten runtime that the
  generated header includes: errors, delivery queues, completions and wakes, the
  arena that holds a call's C values, and the views of what the library lends.

```cpp
#include <maplibre_native.hpp>

const mln::StyleExpression expression(R"(["*", ["zoom"], 2])");
std::string json = expression.evaluate({.zoom = 3});  // "6.0"

try {
  mln::StyleExpression(R"(["no-such-operator"])");
} catch (const mln::Error& error) {
  // error.errc() == mln::Errc::invalid_argument, and error.message() is the
  // library's message.
}
```

## How the C API looks in C++

Everything is in namespace `mln`, and each module's free functions in a
namespace of its own, such as `mln::logging`.

- A function that fails throws `mln::Error`, a `std::system_error` whose
  `errc()` is the failing status and whose `message()` is the library's message.
  Its `code()` also compares equal to an `mln::ErrorCategory`, the kind of
  failure, and to the `std::errc` that means the same where there is one, such
  as `std::errc::invalid_argument`.
- An object is a move-only class that owns its C handle and tears it down when
  it's destroyed: a release for an object whose teardown is immediate, and a
  dispose for a runtime, map or session, whose `release` tears it down in order
  and completes once that finishes. A dispose after any teardown does nothing.
  `handle()` lends the handle, `std::move(object).into_handle()` gives it up,
  and `T(mln::adopt, handle)` takes one over. A value that names an object it
  doesn't own, such as an event's map, holds a `mln::Borrowed<T>`.
- Records, options and unions are values that own their data, with
  `std::string`, `std::vector` and `std::optional` members, so a callback or
  completion can keep what it receives. An options field that holds a value sets
  its bit in the C mask, and options take designated initializers. A union, such
  as `mln::RenderTarget`, is a class over a `std::variant` of a struct for each
  C kind, which converts implicitly from each. Enums are `enum class`es over the
  C values, open to values that a newer library adds, and flags are classes with
  the set operators, their named sets and an implicit conversion from each of
  their enum's values.
- A registration, such as `mln::LogHandler`, is a struct of a `std::function`
  callback, the queue to run it in, and its fields. The binding moves the
  callback into the C registration, and the library destroys it after its last
  call. A synchronous callback whose result the library waits for answers with
  its return value; an exception that leaves it makes the library use its
  default answer. An exception that leaves any other callback ends the program.
  A callback's text and lists are lent, as `std::string_view`, `std::span` or
  `mln::Strided<T>`, until it returns.
- Asynchronous work takes an `mln::Completion<T>`, a callback of an
  `mln::Result<T>`, which holds the value or the `mln::Error`. A command's
  completion defaults to none. A function that starts an object, such as
  `Runtime::create_map`, returns the object at once and completes once it's
  ready. When the function throws, the completion never runs.
- `api.txt` lists the model's items that this binding has no form for yet, if
  any, under "Left out".

## Plugins

`RegistryBuilder::load_plugin` loads a compiled plugin, such as one that
`mln-rs-plugin-c` (ffi/plugin-c) builds, whose entry function registers its
layer types, expression functions and projections:

```cpp
mln::RegistryBuilder builder;
builder.register_builtins();
builder.load_plugin(mln::PluginModule::LibraryPath{{.path = "libmy_plugin.so"}});
auto registry = builder.build();
```

`LibraryPath` opens a shared library by its path, and its `symbol` names the
entry function when it isn't the plugin ABI's default. A program that links its
plugin statically, as an iOS app does, passes the address of the plugin's entry
function as `EntryPoint`'s `entry`, cast as
`reinterpret_cast<void*>(&my_plugin_entry)`: the plugin exports it with a symbol
of its own (`export_plugin!(my_plugin_entry, …)`), so that it doesn't collide
with another's. `WebModule` loads only in a browser.

## Threads and delivery queues

The binding starts no threads of its own. A callback or completion runs on a
library thread, or, when it names an `mln::DeliveryQueue`, in that queue's
`dispatch()`, on whichever thread of the host's calls it. A queue's wake tells
the host when the empty queue gains calls, from any thread, so a host's loop
sets an event in the wake and dispatches the queue when the event fires.
Destroying a queue drops the calls that wait in it, and destroys their
callbacks. A render session that the host's thread drives
(`RenderDriverKind::caller_graphics_thread`) runs its work in
`RenderSession::service_driver_work()`, after its driver-work wake.

## Building and testing

`mise run cpp:test` packs the C library with Cargo's dev profile, as
`mise run package:native` packs a release, configures and builds bindings/cpp
against the extracted archive with CMake, and runs the tests with CTest.
`mise run cpp:build` passes its arguments to `cmake --build`. The tests render
offscreen, on Metal on macOS and on Vulkan elsewhere, such as Mesa's lavapipe on
a machine without a GPU, and a test that lacks a capability, such as a backend
that exports textures, is skipped.

CMake takes `-DMLN_NATIVE_DIR=<dir>`, an extracted native archive, whose headers
and shared library the binding uses. The build generates the binding through
Cargo, so it builds in this repository. Its targets are `MapLibreNative::cpp`,
the binding, and `MapLibreNative::c`, the C library:

- A project adds this directory with `add_subdirectory()` and links
  `MapLibreNative::cpp`.
- `cmake --install` installs the archive's headers and library with the
  binding's headers and a package that `find_package(MapLibreNativeCpp)` finds.

The tests use doctest, which CMake fetches. `-DMLN_CPP_TESTS=OFF` leaves them
out, as a project that adds this directory does by default. The tests build with
warnings as errors, and `-DMLN_CPP_CLANG_TIDY=ON`, which `mise run cpp:build`
sets, runs the checks of `.clang-tidy` as they build. dprint formats the C++
(`mise run fix`), and `.clang-format` repeats its settings for editors.

## Design choices

- **Header-only.** The binding is inline code over the C library, so a host
  links only the C library and builds the binding with its own compiler and
  flags.
- **C++20.** Designated initializers make options read like keyword arguments,
  `std::span` lends lists, and defaulted comparisons compare values.
- **Exceptions and `Result`.** A synchronous call throws, as the standard
  library does. A completion runs later, often on another thread, where an
  exception can't reach the caller, so it receives a `Result` that holds the
  value or the error.
