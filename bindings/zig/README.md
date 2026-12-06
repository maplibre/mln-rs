# MapLibre Native for Zig

The Zig binding of mln-rs's C API (`ffi/c`). It calls the C library directly:
translate-c reads the library's headers, and the binding wraps them in Zig's
terms. `examples/sdl` is an SDL map app over the binding, on macOS and Linux.

- `maplibre_native.zig`, the binding's types and functions, is generated at
  build time from the binding model (`ffi/runtime/api.json`) by
  `binding-gen emit zig` (tools/binding-gen), with `errors.zig`, the error of
  each failing `mln_status`, `WrongThread` included. Neither is committed:
  `api.txt` is their public API, after the handwritten runtime's, which
  `mise run generate:bindings` writes and binding-gen's tests check, and
  tools/binding-gen/tests/fixtures/surface/zig holds the emitter's output for
  the shapes that the C API's surface lacks so far.
- `src/support.zig` is the handwritten runtime that the generated source imports
  as `support`: diagnostics, delivery queues, completions, and the user data
  that carries a callback through the C API. It re-exports the errors.

```zig
const mln = @import("maplibre_native");

var diagnostic: mln.Diagnostic = .{};
const expression = mln.StyleExpression.create("[\"*\", [\"zoom\"], 2]", .{}, &diagnostic) catch |err| {
    std.log.err("{t}: {s}", .{ err, diagnostic.message() });
    return err;
};
defer expression.deinit();
const json = try expression.evaluate(allocator, .{ .zoom = 3 }, &diagnostic);
defer allocator.free(json);
```

## How the C API looks in Zig

- A function that can fail returns an error of `mln.Error` and takes an optional
  `*mln.Diagnostic` last, which holds the library's message after a failure. A
  function that the model says can't fail returns its value; it panics if the
  library rejects its arguments, which happens only for a handle that was
  released.
- An object is a struct that holds its C handle. One whose teardown is immediate
  has `deinit`; a runtime has `release`, which completes once its teardown
  finishes, and `dispose`.
- Options are structs whose fields default to none, and setting a field sets its
  bit in the C mask. Enums are open to values that a newer library adds, flags
  are `packed struct(u32)`s with their named sets, and a union, such as
  `RenderTarget`, is a tagged union over the C kinds. Each record, option and
  union has `toC`, and each registration `intoC`, which moves its callback into
  the C registration.
- Text, JSON and bytes are `[]const u8`, and lists are slices. A function that
  converts a list, or returns text, takes an `std.mem.Allocator`; the caller
  frees returned text.
- A callback is a struct of a context, a function for each call and a `deinit`
  that runs once, after the last call or when the function that takes the
  callback fails; `init` builds one from a typed context. A registration or
  `mln.Completion(T)`, which receives a value of `T` or an error, names an
  `mln.DeliveryQueue`, whose `dispatch` runs its calls on a thread of yours, or
  none, to run them on the library's threads. The binding holds each callback in
  memory of `std.heap.c_allocator`'s until its `deinit` runs, as the library
  releases it from any thread.
- The model's items that this binding has no form for yet are left out, and
  `api.txt` lists them.

## Plugins

`RegistryBuilder.loadPlugin` loads a compiled plugin, such as one that
`mln-rs-plugin-c` (ffi/plugin-c) builds, whose entry function registers its
layer types, expression functions and projections:

```zig
const builder: mln.RegistryBuilder = .create();
defer builder.deinit();
try builder.registerBuiltins(&diagnostic);
try builder.loadPlugin(.{ .library_path = .{ .path = "libmy_plugin.so", .config = "" } }, &diagnostic);
const registry = try builder.build(&diagnostic);
```

`.library_path` is a shared library, which the library opens by its path, and
`.symbol` names its entry function when it isn't the plugin ABI's default. A
program that links its plugin statically, as an iPhone app does, passes the
address of the plugin's entry function as `.entry_point`'s `entry`: the plugin
exports it with a symbol of its own (`export_plugin!(my_plugin_entry, …)`), so
that it doesn't collide with another's. `.web_module` loads only in a browser.

## Building and testing

`mise run zig:test` packs the C library with Cargo's dev profile, as
`mise run package:native` packs a release, and runs `zig build test` against it:
the binding's tests, and `zig fmt --check` of its generated and handwritten
source. `mise run zig:build` passes its arguments to `zig build`. The tests
render offscreen, on Metal on macOS and on Vulkan elsewhere, such as Mesa's
lavapipe on a machine without a GPU. The plugin test loads the plugin-c crate's
`dynamic_test_plugin` example, which `zig:test` builds
(tools/dynamic-test-plugin.sh) and names in `MLN_DYNAMIC_TEST_PLUGIN`; it fails
without it.

`zig build` takes `-Dnative=<dir>`, the absolute path of an extracted native
archive, whose headers and shared library it builds and links against. It
generates the binding through Cargo, so it builds in this repository.
