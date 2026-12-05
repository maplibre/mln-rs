# MapLibre Native for Kotlin

The Kotlin Multiplatform binding of mln-rs's C API (`ffi/c`), in package
`org.maplibre.mln`. Its public API is common Kotlin, which calls
`internal expect object NativeApi`, the library's functions, as each platform
implements them. On the JVM, `NativeApi` calls the C library through
java.lang.foreign, with Java bindings of the C headers that jextract generates
as the build runs; on Kotlin/Native, through cinterop's bindings of the same
headers. No struct layout is written by hand.

- `build/generated/mln` holds the binding's types and functions, which the build
  generates before it compiles, from the binding model (`ffi/runtime/api.json`),
  with `binding-gen emit kotlin` (tools/binding-gen), and formats with ktlint:
  the public API, one file a module, in `commonMain`, and each backend's calls,
  codecs and C callbacks in `jvmMain` and `nativeMain`, with the cinterop
  definition of the C headers. None of it is committed: `api.txt` is the
  binding's public API, after the handwritten common runtime's, which
  `mise run generate:bindings` writes and binding-gen's tests check.
- `src/commonMain` is the handwritten runtime that the generated code uses:
  object handles, completions, streams and wakes. `src/jvmMain` and
  `src/nativeMain` are each backend's: the memory of a call, the C callbacks and
  the user data that carries a callback through the C API, and on the JVM
  loading the library.
- `build-logic` is the build's Gradle plugin, with the tasks that run
  binding-gen and jextract, and the targets: the JVM, and Kotlin/Native's
  `linuxX64`, `linuxArm64`, `macosArm64`, `iosArm64` and `iosSimulatorArm64`.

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
  an exception that it throws answers the library with a failure, and is logged:
  on the JVM to `System.Logger`, and on Kotlin/Native to standard error.
- A wake, such as a render session's frame wake, is a `Wake`, whose `signals`
  flow holds one wake until a collector takes it.
- Options are a function's named arguments, each with its default.

## Kotlin/Native

Kotlin/Native calls the C library directly, through cinterop's bindings of its
headers, which the build generates from the cinterop definition that binding-gen
writes. The definition binds each enum that crosses as its integer, so that the
generated calls convert a value as the JVM's do.

- A C callback is a `staticCFunction`, and the user data that finds its target
  is a `StableRef`, which the library's release of the user data disposes.
  Kotlin/Native attaches a library thread that calls into Kotlin to its runtime
  itself, so a callback runs on the library's thread, as it does on the JVM.
- An object that nobody closes is disposed by a cleaner (`createCleaner`) once
  the garbage collector finds it. Once the process starts to exit, an `atexit`
  handler makes the C callbacks return at once.
- A program links the C library of Cargo's dev profile: the shared library on a
  desktop, whose path the program records, and the static library on an iPhone.
  Kotlin/Native links a Linux program against its own older glibc, which the
  library's C and C++ dependencies, built for the host's, outgrow, so the
  system's loader resolves those.

## Building and testing

`mise run kotlin:test` builds the C library with Cargo's dev profile, generates
and builds the binding with the JDK that the task pins, lints the handwritten
and the generated Kotlin with ktlint, and runs the tests (`src/commonTest`) on
the JVM and on the host's Kotlin/Native target, `macosArm64` or `linuxX64`. Each
platform's own test source set holds what the common tests need of it, such as a
small HTTP server and the program that a test starts to exit with the library
live, and `src/appleTest` reads an exported frame's IOSurface with Metal. The
JVM's tests load the library that the `maplibre.mln.library` system property
names; a JVM that loads the binding needs `--enable-native-access=ALL-UNNAMED`.

`mise -E target-apple run kotlin:ios-test` builds the C library for the iPhone
simulator and runs the tests on this checkout's own simulator.

`mise run kotlin:fixture` compiles binding-gen's fixture binding, the emitter's
snapshot of the shapes that the C API lacks, with the runtime, against
jextract's and cinterop's bindings of the fixture's headers (`fixture`), for the
JVM and `linuxX64`.
