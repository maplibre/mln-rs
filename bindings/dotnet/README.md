# MapLibre Native for .NET

The .NET binding of mln-rs's C API (`ffi/c`). It calls the C library directly,
through `LibraryImport` and `UnmanagedCallersOnly` callbacks, with runtime
marshalling off, so it works under Native AOT. `examples/wpf` is a WPF map app
over the binding, and `examples/dotnet-snapshot` a console program that renders
a map to a PNG.

- `src/MapLibre.Native/obj/generated` holds the binding's types and functions,
  which the build generates before it compiles, from the binding model
  (`ffi/runtime/api.json`), with `binding-gen emit dotnet` (tools/binding-gen):
  the public API in namespace `MapLibre.Native`, one file a module, and in
  `Interop/` the C structs, imports and callbacks. None of it is committed:
  `api.txt` is the binding's public API, after the handwritten runtime's, which
  `mise run generate:bindings` writes and binding-gen's tests check, and
  tools/binding-gen/tests/fixtures/surface/dotnet holds the emitter's output for
  the shapes that the C API's surface lacks so far, which
  `tests/MapLibre.Native.Fixture` compiles.
- `src/MapLibre.Native` is the handwritten runtime that the generated source
  uses: object handles, the memory of a call, completions, streams, wakes, and
  the user data that carries a callback through the C API.

```csharp
using MapLibre.Native;

await using var runtime = new Runtime();
await using Map map = await runtime.CreateMapAsync(new MapOptions
{
    InitialExtent = new LogicalExtent(512, 512, 2),
    MapMode = MapMode.Static,
});
await map.SetStyleUrlAsync("https://demotiles.maplibre.org/style.json");
```

## How the C API looks in .NET

- A failed call throws the exception of its error's kind, such as
  `InvalidArgumentException`, an `ArgumentException`, or `BusyException`, an
  `InvalidOperationException`. Each implements `IMapLibreException`, whose
  `Kind` is its `ErrorKind`, and carries the library's message.
- An object is a sealed class that owns its C handle through a `SafeHandle`. One
  whose teardown is immediate is `IDisposable`. One whose teardown takes time,
  such as a runtime, map or render session, has `ReleaseAsync`, which completes
  once its teardown has, and `Dispose`, which ends it at once and lets the
  teardown finish in the background; `DisposeAsync` releases it. An object that
  nobody disposes is disposed once the garbage collector finds it. An object
  that the library hands back, such as an event's map, is the one its owner
  holds.
- A call that the library completes later returns a `Task`, which a
  `CancellationToken` ends the wait for, not the call. A call that the library
  refuses at once, such as one on a released object, throws at once. A
  constructor whose object becomes ready later returns a `Started<T>`, whose
  `Object` the caller owns at once, and which awaits the object once it's ready,
  or disposes it and throws when it can't be.
- A callback that the library calls from its threads, such as a log handler or a
  resource provider, is an `EventStream<T>`: an `IAsyncEnumerable<T>` and a
  `ChannelReader<T>` of its calls, which holds up to its capacity of them and
  drops the oldest or the newest, as the model says, or ends with a
  `StreamOverflowException`. Disposing it revokes the registration. A callback
  that the library waits for, such as a resource transform, is a delegate, which
  runs on the library's thread and must return quickly; an exception that it
  throws answers the library with a failure, and `Callbacks.ExceptionThrown`
  reports it.
- A wake, such as a render session's frame wake, is a `Signal` that a thread of
  yours waits on with `WaitAsync`.
- Records are records, and record structs where every field is a value. Options
  are records whose properties are none, an empty list, or a default unless
  they're `required`. Enums and `[Flags]` enums have the C values, and a union,
  such as `RenderTarget`, is an abstract record whose variants are its nested
  records. JSON is `JsonNode`, bytes are `ReadOnlyMemory<byte>`, and lists are
  `IReadOnlyList<T>`.
- The model's items that this binding has no form for yet are left out, and
  `api.txt` lists them.

## Threads

Any thread can call the binding, as the C API allows: the library serializes a
map's commands, and the binding locks the few calls that one caller makes at a
time, such as draining a render session's frame results. Completions, streams
and wakes come from the library's threads, and a task continues on the thread
pool, never on the library's thread. A delegate that the library waits for runs
on the library's thread. Once the process starts to exit, callbacks return at
once, so that the library's threads never wait on a runtime that's shutting
down.

## Building and testing

`mise run dotnet:test` builds the binding, its tests and the C library with
Cargo's dev profile, checks the format of the handwritten and generated source
with `dotnet format`, and runs the tests (`tests/MapLibre.Native.Tests`) with
xUnit. `mise run dotnet:build` passes its arguments to `dotnet build`. The build
treats the analyzers' warnings as errors. The tests render offscreen, on Metal
on macOS and on Vulkan elsewhere, and skip the exported textures where no device
exports them.

The build generates the binding through Cargo and copies the C library from
Cargo's target directory beside the app, so it builds in this repository.
`-p:MapLibreNativeDir=<dir>` takes the C library from another directory instead,
without building it.
