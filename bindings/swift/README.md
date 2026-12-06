# MapLibre Native for Swift

The Swift binding of mln-rs's C API (`ffi/c`). It calls the C library directly:
`CMapLibreNative` imports the library's headers, and the `MapLibreNative` module
wraps them in Swift's terms. `examples/swiftui` is a SwiftUI map app over the
binding, on macOS and the iPhone.

- `Sources/MapLibreNative/Generated`, the binding's types and functions, is
  generated at build time from the binding model (`ffi/runtime/api.json`) by
  `binding-gen emit swift` (tools/binding-gen): a file for each of the model's
  modules, and `MapLibreError+Kind.swift`, the kind of each failing
  `mln_status`. None is committed: `api.txt` is their public API, after the
  handwritten runtime's, which `mise run generate:bindings` writes and
  binding-gen's tests check, and tools/binding-gen/tests/fixtures/surface/swift
  holds the emitter's output for the shapes that the C API's surface lacks so
  far.
- `Sources/MapLibreNative/Runtime` is the handwritten runtime that the generated
  sources call: calls and their diagnostics, the arena that holds a call's C
  arguments, objects' handles, completions, streams and wakes. It's in the same
  module as the generated sources, so its mechanics stay internal.

```swift
import MapLibreNative

let expression = try StyleExpression(#"["*", ["zoom"], 2]"#)
let json = try expression.evaluate(StyleExpressionInputs(zoom: 3))

let runtime = try Runtime()
let map = try await runtime.createMap(
  MapOptions(
    initialExtent: LogicalExtent(width: 512, height: 512, scaleFactor: 2),
    mapMode: .continuous
  )
).value
try map.setStyleURL("https://demotiles.maplibre.org/style.json")
```

## How the C API looks in Swift

- Names follow the Swift API Design Guidelines: initialisms keep one case
  (`styleURL`, `GPUDevice`), an accessor drops the C API's `get`
  (`map.camera()`), and a first argument whose label would repeat the call's
  name or its type has none (`setStyleURL(_:)`, `resize(_:)`).
- A function that can fail throws `MapLibreError`, typed: its `kind` says what
  went wrong, and its `message` holds the library's diagnostic. `kind.category`
  groups the kinds as the other bindings' error types do. A function that the
  model says can't fail doesn't throw; it stops the program if the library
  rejects its arguments, which happens only for a handle that was released.
- An object is a final class that holds its C handle, equal only to itself.
  Dropping the last reference tears it down: it releases a single-phase object
  and disposes of a two-phase one, such as a runtime or a map, which finishes
  its teardown in the background. A two-phase object also has `release() async`,
  which completes once its teardown does, and `dispose()`. Either leaves later
  calls, and the teardown when it goes away, to fail or do nothing. A scoped
  object, such as a frame's view, has `close()` to end its scope before it goes
  away.
- A completion is an `async` function. A command, which changes state, returns
  its `Pending` result instead, after it sends the command: commands run in the
  order they're sent, and awaiting `value` waits for one. A constructor that
  returns its object at once returns `Started`, whose `value` awaits the object
  once it's ready. Cancelling a task that awaits ends its wait with
  `.cancelled`; the work still runs to its end.
- A stream callback's calls are an `EventStream` of its items, which the
  function that registers the callback returns, as `Logging.messages(...)` and
  `Runtime.events()` do. At most the model's capacity of items wait: a full
  stream drops the oldest or the newest, and counts them in `dropped`, or ends
  with `.streamOverflow` once its consumer has the items that wait. Finishing
  the stream, cancelling the task that iterates it, or dropping it revokes the
  callback, unless another took its place first.
- A synchronous callback is a `@Sendable` closure in its registration struct,
  such as `ResourceTransform`, which the library calls on its own thread and
  waits for: it must return quickly and not call the library. Where the model
  gives rules, the struct takes them in the closure's place.
- A wake is a `Signal`, an async sequence that yields once for any number of
  wakes since the last.
- Options, records and registrations are structs whose initializers default what
  the model does: none for an optional, empty for a list, and an options field's
  defaults. Enums are open structs of their values, as a newer library can
  return one that this binding doesn't name; flags are `OptionSet`s.
- Every value crosses as a copy: a result's text, lists and records are the
  caller's own.

## Plugins

`RegistryBuilder.loadPlugin(_:)` loads a compiled plugin, such as one that
`mln-rs-plugin-c` (ffi/plugin-c) builds, whose entry function registers its
layer types, expression functions and projections:

```swift
let builder = RegistryBuilder()
try builder.registerBuiltins()
try builder.loadPlugin(.libraryPath(PluginLibraryPathModule(path: pluginPath)))
let runtime = try Runtime(RuntimeOptions(registry: try builder.build()))
```

`.libraryPath` opens a shared library by its path, and its `symbol` names the
entry function when it isn't the plugin ABI's default. An app that links the C
library statically, as an iOS, tvOS or visionOS app does, links its plugins with
it: each plugin exports its entry function with a symbol of its own
(`export_plugin!(my_plugin_entry, …)`), which the app declares in its bridging
header and passes to `.entryPoint` as a `NativePointer` of its address.
`.webModule` loads only in a browser.

## Threads

The binding's objects are `Sendable`, and so is every value: a call can come
from any thread or task, as the C API allows. The exceptions are the methods
that the docs call thread-bound, such as a session's `serviceDriverWork()`: the
library binds the object to the first thread that calls one of them, and Swift's
tasks can move between threads, so make those calls from one thread of your own.
The library's callbacks run on its threads: a stream's items, a completion's
result and a wake hop to the awaiting task, and only a synchronous callback's
closure runs there.

## Building and testing

`mise run swift:test` type-checks binding-gen's fixture binding against the
fixture's headers with the runtime, runs the Swift Testing suite
(`Tests/MapLibreNativeTests`) against this checkout's C library, and lints every
source, the generated ones included, with swift-format (`.swift-format`).
`mise run swift:build` builds the binding, with `swift build`'s arguments, or
`swift test`'s after `test`, such as
`mise run swift:build test --filter Streams`.

Both pack the C library with Cargo's dev profile into `target/swift-native`,
write the generated sources and format them with swift-format, and build with
the extracted archive's pkg-config file on `PKG_CONFIG_PATH`, which
`CMapLibreNative` reads; `MLN_NATIVE` names the archive, whose library the tests
load. On macOS, Xcode's Swift builds it; on Linux, the Swift that mise pins,
Ubuntu 24.04's build, with the libxml2 it loads (`tools/swift-env.sh`).
