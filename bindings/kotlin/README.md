# MapLibre Native for Kotlin

The Kotlin Multiplatform binding of mln-rs's C API (`ffi/c`), in package
`org.maplibre.mln`. Its public API is common Kotlin, which calls
`internal expect object NativeApi`, the library's functions, as each platform
implements them. On the JVM, `NativeApi` calls the C library through
java.lang.foreign, with Java bindings of the C headers that jextract generates
as the build runs, so that no struct layout is written by hand.

- `build/generated/mln` holds the binding's types and functions, which the build
  generates before it compiles, from the binding model (`ffi/runtime/api.json`),
  with `binding-gen emit kotlin` (tools/binding-gen), and formats with ktlint:
  the public API, one file a module, in `commonMain`, and the JVM's calls,
  codecs and C callbacks in `jvmMain`. None of it is committed: `api.txt` is the
  binding's public API, after the handwritten common runtime's, which
  `mise run generate:bindings` writes and binding-gen's tests check.
- `src/commonMain` is the handwritten runtime that the generated code uses:
  object handles, completions, streams and wakes. `src/jvmMain` is the JVM's:
  loading the library, the memory of a call, upcalls and the user data that
  carries a callback through the C API.
- `build-logic` is the build's Gradle plugin, with the tasks that run
  binding-gen and jextract.

```kotlin
import org.maplibre.mln.*

Runtime().use { runtime ->
    runtime.createMap(LogicalExtent(512u, 512u, 2.0), MapMode.STATIC).use { map ->
        map.setStyleUrl("https://demotiles.maplibre.org/style.json")
    }
}
```

## How the C API looks in Kotlin

- A failed call throws the exception of its error's kind, such as
  `InvalidArgumentException`, an `IllegalArgumentException`, or
  `NotFoundException`, a `NoSuchElementException`. Each is a
  `MapLibreException`, whose `kind` is its `ErrorKind`, and carries the
  library's message. `CancelledException`, the library's cancellation, is a
  `RuntimeException` of its own, so that coroutines don't take it for theirs.
- An object is a class that owns its C handle. One whose teardown is immediate
  is `AutoCloseable`. One whose teardown takes time, such as a runtime, map or
  render session, has `suspend fun release()`, which returns once its teardown
  has, and `dispose()`, which ends it at once and lets the teardown finish in
  the background; its `close()`, and so `use {}`, disposes it. An object that
  nobody closes is disposed once the garbage collector finds it. An object that
  the library hands back, such as an event's map, is the one its owner holds.
- A call that the library completes later is a `suspend fun`, which sends the
  call before it suspends; cancelling the coroutine ends the wait, not the call.
  A call that the library refuses at once, such as one on a released object,
  throws at once. A constructor whose object becomes ready later suspends until
  it is, and closes the object when it fails or the coroutine is cancelled.
- A callback that the library calls from its threads, such as a log handler or a
  resource provider, is a cold `Flow` of its calls: collecting it registers the
  callback, which a later registration replaces, and the end of the collection
  revokes it. The flow holds up to its capacity of calls and drops the oldest or
  the newest, as the model says, or ends with a `StreamOverflowException`. A
  callback that the library waits for, such as a resource transform, is a
  `fun interface`, which runs on the library's thread and must return quickly;
  an exception that it throws answers the library with a failure, and is logged.
- A wake, such as a render session's frame wake, is a `Wake`, whose `signals`
  flow holds one wake until a collector takes it.
- Options are a function's named arguments, each with its default.

## Building and testing

`mise run kotlin:test` builds the C library with Cargo's dev profile, generates
and builds the binding with the JDK that the task pins, lints the handwritten
and the generated Kotlin with ktlint, and runs the tests on the JVM: the common
ones (`src/commonTest`), and the JVM's own (`src/jvmTest`), such as the JVM's
exit with the library live. The tests load the library that the
`maplibre.mln.library` system property names; a JVM that loads the binding needs
`--enable-native-access=ALL-UNNAMED`.

`mise run kotlin:fixture` compiles binding-gen's fixture binding, the emitter's
snapshot of the shapes that the C API lacks, with the runtime, against
jextract's bindings of the fixture's headers (`fixture`).
