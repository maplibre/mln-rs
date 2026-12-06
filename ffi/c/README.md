# mln-rs-c

The MapLibre Native C API: the headers in `include/` define it, and this crate
implements it as the C library `libmaplibre_native_c`.

The language bindings come from the binding model (ffi/runtime/api.json), not
from these headers: tools/binding-gen generates them, as it generates most of
the headers.
[maplibre-native-ffi](https://github.com/maplibre/maplibre-native-ffi), which
generated its bindings from the handwritten headers' `MLN_BINDING` annotations,
pins mln-rs at the last commit whose headers were handwritten.

## Changing the API

- The binding surface, the annotated items in ffi/runtime/src/api, defines most
  of the API: `mise run generate:bindings` writes a header in `include/` for
  each of its modules, and their exports in `src/exports`. Change the surface,
  not a generated header or export, and run `mise run generate:bindings` and
  then `mise run generate:c-abi`. Its rustdoc is the headers' reference.
- The other headers are handwritten: C's own primitives (below), and the plugin
  ABI's standalone `maplibre_plugin_abi.h`, for plugin authors. After editing
  one of C's primitives, run `mise run generate:c-abi`. `src/lib.rs` explains
  what it generates and how to implement a function.
- The exports name an object of the binding surface by handle through
  `handles::CObject`, which each object's table implements by hand. Its entry
  can hold state that only the C API needs, and handwritten functions resolve
  and store objects through the same trait.
- Put logic that isn't particular to C, which other language bindings would
  share, in the internal FFI runtime (ffi/runtime) instead of this crate.
- Wrap every non-trivial `extern "C"` entry point in `export!` (for
  status-returning functions) or `crate::export::catch_and_log` (for void
  functions) so panics never unwind into C callers.
- Test what the API adds in this crate's tests, and its behavior as a C caller
  sees it in the ABI suite (tools/c-abi-test), which `mise run test:c-abi` runs
  against the library.
- Follow the guidelines below when you design or review a change to the API.

## The binding model and the headers

The functions and types of the binding surface get their C form from the binding
model's rules (ffi/runtime/README.md, and the lowering that tools/binding-gen's
`emit::c_abi` tabulates), which the generator applies to every generated
declaration: unions, presence masks, `size` members, out parameters, lent lists
and completions all take their form from the model. A handwritten declaration
takes that form when the model takes it over.

C's own primitives, which every generated header uses, stay outside the model
and handwritten in headers of their own: `mln_status`, whose values
`mln_ffi_model::c::Status` lists, `mln_diagnostic`, `mln_buffer_view`,
`MLN_HANDLE_NULL`, completions, delivery queues, `mln_wake`,
`binding_support.h`, `web.h`'s object handles, Android's `mln_android_init`, and
the inline helpers for C callers, such as `helpers.h`.

A language binding over the C library ports these primitives by hand, in its
language's own terms: a completion becomes its future or callback, a delivery
queue its executor, and a wake its event. The Zig binding's
`bindings/zig/src/support.zig` is the reference port. The binding model names
the primitives' types where the surface uses them (`Completion`, `Wake`), and
each binding generator writes the code that converts them through its port.

`maplibre_plugin_abi.h` is the plugin ABI: what a compiled plugin, native or
WebAssembly, exports and calls, as `mln_registry_builder_load_plugin()` loads
it. `maplibre_native_c.h` doesn't include it, and nothing generates from it: a
plugin author includes it, or uses `mln-rs-plugin-c` (ffi/plugin-c) from Rust.
Its types never cross the host API, where a plugin's entry function is a
`void*`, which C callers cast from the function, as in
`(void*)(uintptr_t)mln_plugin_entry`.

## Plugins

A registry builder loads a compiled plugin with
`mln_registry_builder_load_plugin()`, in one of three kinds of module. Plugin
loading is part of the binding surface (`RegistryBuilder::load_plugin` and
`PluginModule` in ffi/runtime/src/api/registry.rs), so the generated
`registry.h` declares it and every language binding has it:

- `MLN_PLUGIN_MODULE_KIND_LIBRARY_PATH`: a shared library, which the library
  opens by its path, on every platform but the browser. On Android, pass the
  app's `nativeLibraryDir` joined with the library's mapped file name.
- `MLN_PLUGIN_MODULE_KIND_ENTRY_POINT`: a plugin linked into the app, by its
  entry function. A host that links the library statically, such as an iOS app,
  builds its plugin with a unique entry symbol
  (`mln_plugin_c::export_plugin!(unique_symbol, …)`) and passes the symbol's
  address.
- `MLN_PLUGIN_MODULE_KIND_WEB_MODULE`: a plugin's own `WebAssembly.Module`, in
  the browser.

### WebAssembly

The browser has no prebuilt C library: JavaScript apps use the TypeScript
binding's browser build (bindings/typescript), which loads a plugin's own
`WebAssembly.Module` (`MLN_PLUGIN_MODULE_KIND_WEB_MODULE`). Each plugin runs in
an instance of its own, with its own memory, whose calls a JavaScript bridge
copies between the two memories (bindings/typescript/src/web/plugin_bridge.ts).
The registry remembers the steps that built it, its built-ins and its plugin
modules, and each of a map's tile workers' Web Workers replays them to build its
own registry, with its own instance of each plugin.

A Rust app that builds the library from source for `wasm32-unknown-unknown`
links `ffi/c` as an rlib, and can also load the plugins that it links into its
own `.wasm` module by their entry functions
(`MLN_PLUGIN_MODULE_KIND_ENTRY_POINT`). Their registrations run only in that
module, which no tile worker can replay, so the maps of a registry with such a
plugin lay out their tiles on their own thread. The app puts the JavaScript
objects that it lends the library, such as a render target's canvas, in
`mln_ffi_runtime::web`'s table, whose IDs are `web.h`'s `mln_web_object`s.

WebGL2 builds lend a plugin layer's `Draws::lend` the context and framebuffer as
`mln_web_object`s, to a plugin linked into the app's module only; WebGPU builds
don't lend yet (`maplibre/mln-rs#263`).

## API guidelines

If a rule doesn't fit a case, change the rule in the same PR instead of making
an exception. When a tool enforces a rule, delete it here.

### Compatibility

`MLN_C_VERSION` and `mln_c_version()` are the API's epoch. In epoch 0, nothing
stays compatible: make breaking changes when they improve the API, and don't add
compatibility shims. In epoch 1 and later, a release doesn't break the API, ABI,
or documented behavior of earlier releases with the same epoch. A breaking
change increments the epoch.

### Annotations

The headers carry no `MLN_BINDING` annotations: the language bindings are
generated from the binding model (ffi/runtime/api.json), which says who owns
each value, how long it lives, whether it can be null, and how each function
runs, and port the primitives by hand from their docs.

### Naming

- Name a function `mln_<owner>_<verb>[_<noun>]`, where the owner is the type of
  its first parameter: `mln_map_get_style_layer` takes an `mln_map`. A function
  without a handle parameter starts with its subsystem instead:
  `mln_log_set_callback`.
- Use `get_` for a function that reads one value, `list_` for one that reads all
  of them, and `is_` for a predicate.
- Prefer the MapLibre style spec's terms over engine terms.
- Camera terms from the style spec keep their spec names and units: `bearing`,
  `pitch`, `roll`, and `field_of_view` are in degrees, and `center_altitude` is
  in meters. Their comments state the unit.
- A `_size` is a count of bytes, and a `_count` is a count of items. A
  `_capacity` is the bytes that a caller's buffer holds, and a `_length` the
  bytes of a string without its terminating NUL.
- When another plain number's type doesn't show its unit, end its name with the
  unit: `duration_ms`, `expires_unix_ms`.

### General API design

- `base.h` states the statuses that every function can return, for a bad handle,
  size, bit, enum value or pointer, and which threads can call a function. A
  function's comment lists only the statuses of its own.
- A function that returns an error status must not change any state, except an
  answer to a request, such as `mln_resource_request_complete`. An answer ends
  its handle whatever it returns.
- An asynchronous function takes an `mln_completion`, which receives its result.
- Fix surprising behavior instead of documenting it. When a contract is hard to
  state, change the API instead of writing more prose.

### Handles

A handle is an opaque 64-bit ID for state that the library owns and keeps
between calls, such as a runtime, a map, a parsed style expression, or a
delivery queue. Callers can copy and compare handles and pass them between
threads, but can't see the state behind a handle, and must not create or decode
one. `MLN_HANDLE_NULL` is the null handle. The library never reuses a released
handle.

```c
typedef uint64_t mln_style_expression;
typedef uint64_t mln_map;

// A create function writes the handle to an output that must hold the null
// handle on entry.
mln_style_expression expression = MLN_HANDLE_NULL;
mln_style_expression_create(json, NULL, &expression, NULL);
mln_style_expression_release(expression);
```

Most handles are freed right away, so they have one teardown function,
`void _release(handle)`. Some handles can't be freed until other work finishes,
such as a runtime that has to wait for its maps to retire. These have two:

- `_release(handle, completion)` is for an orderly shutdown. It rejects a handle
  that isn't ready, such as a runtime that still has maps, and the completion
  runs once teardown finishes.
- `_dispose(handle)` is for destructors and finalizers, which can't wait or
  handle errors. It accepts the handle in any state and finishes teardown in the
  background.

Bindings name these `release` and `dispose` in their own case, such as
`ReleaseAsync` and `Dispose` in .NET, and have no other name for either.

### Types that may grow

In epoch 1 and later, a release can add to the API but can't break existing
declarations. Code built against older headers must keep working with a newer
library, so each type is declared in a way that lets later releases extend it.

```c
typedef enum mln_status : int32_t {
  MLN_STATUS_OK = 0,
  MLN_STATUS_INVALID_ARGUMENT = -1,
  MLN_STATUS_INVALID_STATE = -2,
  // A later release adds -3, -4, and so on.
} mln_status;

typedef struct mln_diagnostic {
  uint32_t size; // sizeof(mln_diagnostic) in the caller's headers
  char message[MLN_DIAGNOSTIC_MESSAGE_CAPACITY];
  // A later release adds members here.
} mln_diagnostic;

typedef struct mln_lat_lng { // No size: this type never changes.
  double latitude;
  double longitude;
} mln_lat_lng;
```

- Use fixed-width integers, `size_t`, `float`, `double`, and `bool`.
- An enum declares a fixed underlying type, usually `uint32_t`. A later release
  can add values, so code that reads an enum from the library must accept values
  its headers don't name.
- A struct that can grow begins with `uint32_t size`, and a later release adds
  members only at its end. The side that allocates the struct sets `size` to its
  `sizeof`, and the other side reads or writes only the members within that
  size. Such a struct crosses only on its own, behind a pointer, or as an item
  of a list that gives its stride.
- A struct or union that another struct embeds by value never grows, and has no
  `size`: growing it would move every member after it. A later release extends
  the struct that holds it instead, as `mln_map_snapshot` could gain members
  beside its `mln_map_view`. tools/binding-gen rejects a sized type embedded by
  value. A function takes such a struct by pointer only as an optional
  parameter, whose null is none, or as a union.
- A small value type that is not intended to grow, such as a coordinate or an
  ID, does not need `size`.

### Option bags

An options struct holds a function's settings. Each optional setting has a bit
in the struct's `fields` member. The library reads a setting only when its bit
is set. For a struct that configures one call, the library uses the setting's
default otherwise, so a struct with only `size` set selects every default.

```c
typedef enum mln_style_expression_option_field : uint32_t {
  MLN_STYLE_EXPRESSION_OPTION_EXPECTED_TYPE = 1U << 0U,
} mln_style_expression_option_field;

typedef struct mln_style_expression_options {
  uint32_t size;
  mln_style_expression_option_fields fields;
  mln_style_expression_type expected_type;
} mln_style_expression_options;

mln_style_expression_options options = {.size = sizeof(options)};
options.fields = MLN_STYLE_EXPRESSION_OPTION_EXPECTED_TYPE;
options.expected_type.kind = MLN_STYLE_EXPRESSION_TYPE_KIND_NUMBER;
```

- A member with no sensible default, such as a width or a Vulkan device, is
  required instead, and has no bit.
- A struct that updates state a handle keeps, such as the one
  `mln_map_set_viewport_options` takes, changes only the settings whose bits are
  set. The others keep their current values instead of returning to defaults,
  and the function's comment says so.
- A function that reads back the settings of such a struct reports a record that
  holds every setting, without `size` or `fields`. The record is named for what
  it holds, without `_options`: `mln_camera` for `mln_camera_options`. A
  function that writes the record through a pointer wraps it in a struct that
  begins with `size`, as `mln_map_projection_camera_result` wraps an
  `mln_camera`.

### Data in and out

Neither side frees memory that the other allocated. Data passed into a function
is borrowed for the call. Data that the library returns is either written into
storage that the caller provides, or lent by the library until a stated point,
such as when a callback returns.

```c
// Borrowed for the call: the caller can free json once it returns.
mln_style_expression_create(json, NULL, &expression, NULL);

// Written into the caller's buffer. The first call reports the length.
size_t length = 0;
mln_style_expression_evaluate(expression, NULL, NULL, 0, &length, NULL);
char* result = malloc(length + 1);
mln_style_expression_evaluate(
  expression, NULL, result, length + 1, &length, NULL
);

// Lent until the callback returns, so the caller copies what it keeps.
void on_complete(void* user_data, const mln_completion_result* result) {
  keep_copy(result->diagnostic);
}
```

- Pass text as UTF-8 in an `mln_buffer_view`, not as a NUL-terminated string.
- A function that keeps an input copies it before it returns.
- A synchronous function that returns data of a length the caller can't know
  writes it into a buffer the caller passes, and always reports the full length,
  so the caller can call again with enough room.
- Lent data stays valid until a point that the declaration states, such as when
  a callback returns or a handle is released.

### Callbacks

The library calls caller code through callbacks, to deliver a result, report an
event, or ask the caller for data. A callback comes in a registration struct,
which pairs it with `user_data`, the caller's context pointer, and with a
function that frees that context. The library runs the callback on a thread that
it picks, unless the registration names an `mln_delivery_queue`. Then the
library queues each call, and the callback runs when the caller dispatches the
queue, on a thread the caller chooses.

```c
typedef struct mln_log_handler {
  uint32_t size;
  mln_log_callback callback;
  void* user_data;
  mln_user_data_release release_user_data;
  mln_delivery_queue queue;
  mln_log_severity_flags platform_severities;
} mln_log_handler;

mln_status mln_log_set_callback(
  const mln_log_handler* handler, mln_diagnostic* out_diagnostic
);
```

- The library calls `release_user_data` once, after the last call to the
  callback.
- A registration struct stays a struct even when it holds a single callback, so
  it can gain members without breaking callers.
- A callback accepts a delivery queue unless the library needs the callback's
  result before it can continue.

### Platform-specific APIs

A function that only some platforms can use lists those platforms, and so does a
tagged union's variant: in the surface, `#[ffi(platforms(..))]`, which the
generated headers' docs name. A function that integrates with one platform's own
objects, such as Android's Java VM, goes in that platform's header under
`include/maplibre_native_c/platform/`, and the browser's in `web.h`. A feature
that each platform provides in its own way, such as pacing frames to the
display, is one function for every platform, which returns
`MLN_STATUS_UNSUPPORTED` where the platform lacks it.

A union that describes something of many kinds, such as a render target, has one
variant for each kind, in a struct that holds the kind and the union. Bindings
present the struct as a sum type. A later release adds kinds as new variants.

### Reference comments

The rustdoc of the binding surface is the API reference, which the generator
copies into the headers and every binding, and the comments of the handwritten
declarations are theirs. Write them in plain English for someone integrating the
library: what a declaration does, and what a caller must know to use it
correctly. Promise only that. Behavior that holds today but that an integration
doesn't need stays out of the comment, so we can change it.

Give every function and type a summary. Comment a field or an enum constant only
when its name and type don't say what a caller needs. Name parameters in
backticks.

In a generated header, a comment has the doc's summary and paragraphs, then the
sections that the doc and the model give, in this order: `Threads:`, the doc's
`# Errors` as `Returns:` and its `# Completion errors` as `Completes with:`, and
`Lifetimes:`, which the generator writes from the model. A handwritten comment
has the same sections, written by hand, and leaves out what bindings take over:
completions, `out_diagnostic`, output pointers, `size` fields, and a callback's
`user_data`, release function, and queue. Anything more that a C caller needs
about them goes under `Lifetimes:`.

```rust
/// Removes a source from the map's style.
///
/// # Errors
///
/// - [`ErrorKind::InvalidArgument`] when `source_id` is empty.
/// - [`ErrorKind::InvalidState`] when the map was released.
///
/// # Completion errors
///
/// - [`ErrorKind::NotFound`] when the style has no source named
///   `source_id`.
/// - [`ErrorKind::InvalidState`] when a layer still uses the source, or
///   while the map's style isn't loaded.
#[ffi(execution = command)]
pub fn remove_style_source(&self, source_id: &str) -> Result<Completion<MapUpdate>, Error> {
```

becomes, in `style.h`:

```c
/**
 * Removes a source from the map's style.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when `source_id` is empty.
 * - MLN_STATUS_INVALID_STATE when the map was released.
 *
 * Completes with:
 * - MLN_STATUS_NOT_FOUND when the style has no source named `source_id`.
 * - MLN_STATUS_INVALID_STATE when a layer still uses the source, or while the
 *   map's style isn't loaded.
 *
 * Lifetimes:
 * The library uses `source_id` only until the function returns.
 *
 * On success, the completion result's `value` points to one `mln_map_update`,
 * which stays valid until the callback returns.
 *
 * `completion` may be null when the caller doesn't need the result.
 */
MLN_API mln_status mln_map_remove_style_source(
  mln_map map, mln_buffer_view source_id, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;
```
