# MapLibre Native for Kotlin

The Kotlin Multiplatform binding of mln-rs, in package `org.maplibre.mln`. Its
public API is common Kotlin, which calls `internal expect object NativeApi`, the
library's functions, as each platform implements them. On the JVM, `NativeApi`
calls the C library (`ffi/c`) through java.lang.foreign, with Java bindings of
the C headers that jextract generates as the build runs; on Kotlin/Native,
through cinterop's bindings of the same headers. No struct layout is written by
hand. On Android, it calls the binding's own JNI library (`android`), whose Rust
binding-gen generates over the binding surface (`ffi/runtime`).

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
- `src/jniMain` is the JNI backend's handwritten runtime, which Android and
  `jni-host` share: the bytes that a call's values cross as, the objects that
  the library calls back, and the handles of the library's objects.
  `src/androidMain` holds `MapLibre.init`.
- `android` is the Android target: the Cargo package of its JNI library,
  `libmln_kotlin`, whose generated exports (`src/generated`) are committed, and
  the Gradle project that builds the library for each ABI and packages it.
  `jni-host` builds the same backend for the desktop's JVM, so that the common
  tests run over the JNI library without a device.
- `build-logic` is the build's Gradle plugins, with the tasks that run
  binding-gen and jextract, and the targets: the JVM, and Kotlin/Native's
  `linuxX64`, `linuxArm64`, `macosArm64`, `iosArm64` and `iosSimulatorArm64`;
  and the JNI backend's projects.

```kotlin
import org.maplibre.mln.LogicalExtent
import org.maplibre.mln.MapLibreRuntime
import org.maplibre.mln.MapMode

MapLibreRuntime().use { runtime ->
    runtime.createMap(LogicalExtent(512u, 512u, 2.0), MapMode.STATIC).use { map ->
        map.setStyleUrl("https://demotiles.maplibre.org/style.json")
    }
}
```

The binding's targets are the JVM, Android and Kotlin/Native. Kotlin/JS and
Kotlin/Wasm, which would call the TypeScript binding's browser package, are
still to come, and so are examples of a Kotlin app, such as one with Compose.

## How the library looks in Kotlin

- Names come from the binding model, in Kotlin's case, except the runtime and
  the map, which are `MapLibreRuntime` and `MapLibreMap`: as `Runtime` and
  `Map`, a file that star-imports the package would take them for
  `java.lang.Runtime` and `kotlin.collections.Map`.

- A failed call throws the exception of its error's kind, such as
  `InvalidArgumentException`, an `IllegalArgumentException`, or
  `NotFoundException`, a `NoSuchElementException`. Each is a
  `MapLibreException`, whose `kind` is its `ErrorKind`, and carries the
  library's message. `CancelledException`, the library's cancellation, is a
  `RuntimeException` of its own, so that coroutines don't take it for theirs.
- An object is a class that owns its handle. One whose teardown is immediate
  is `AutoCloseable`. One whose teardown takes time, such as a runtime, map or
  render session, has `suspend fun release()`, which returns once its teardown
  has, and `close()`, which `use {}` calls: it disposes the object, ending it at
  once and letting the teardown finish in the background. An object that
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

## Android

An Android app calls `MapLibre.init(context)` once before any other call: the
library fetches HTTP(S) through the app's Java VM, loads `asset://` URLs from
its assets and looks up the system's fonts for its languages.

Android calls the library through JNI, not java.lang.foreign: Android's runtime
has no Panama, and its Java can't call a C function without a JNI library. So
the binding brings its own, which calls the binding surface in Rust directly,
with no C API between: binding-gen generates an export of each of `NativeApi`'s
functions, and the Kotlin that calls it (`build/generated/mln/jniMain`).

- A call crosses JNI once. Its values cross as one byte array, which the
  generated Kotlin writes and the generated Rust reads, and its result likewise;
  what the library calls back, such as a completion, a flow's sink, a
  synchronous callback or a wake, crosses in an array beside it. Each value is
  one copy, with no field read through JNI's reflection, and Kotlin's value
  classes, whose JVM names Kotlin mangles, never cross by name.
- An object crosses as its handle in the library's table, which holds the Rust
  object. A handle that the library gives Kotlin names the object's owner too,
  so that an event's map is the one its owner holds. A daemon thread drops the
  table's entry of each handle that the garbage collector finds, through a
  phantom reference: Android has `java.lang.ref.Cleaner` only from API 33.
- The library's threads attach themselves to the Java VM as daemons, once, the
  first time they call back, and detach when they end, so a callback runs on the
  library's thread, as on the JVM. A callback looks up no class: it calls a
  method of the object that Kotlin gave, which never throws, since it reports
  what the caller's code throws. Once the VM starts to exit, the callbacks
  return at once.
- Every export catches a panic, and throws the exception of a failure's kind,
  which Kotlin's `errorOf` makes from its status, as the other backends'.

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

The tests also run over the JNI library on the desktop's JVM (`jni-host`), which
`mise run kotlin:test` builds with Cargo's dev profile.
`mise -E target-android run kotlin:android-test` runs them on this checkout's
Android emulator, or a device assigned to it: Gradle builds the JNI library for
its ABI with the NDK of the target-android environment, packages it in the
device tests' app, and runs the tests with a runner that calls `MapLibre.init`.
An Android app can't start another process, so the test that exits a process
with the library live is skipped there.

`mise -E target-apple run kotlin:ios-test` builds the C library for the iPhone
simulator and runs the tests on this checkout's own simulator.

CI runs the tests on the JVM and `linuxX64`, over the JNI library on the
desktop's JVM, and on the Android emulator. It builds none of the Apple targets
(`macosArm64`, `iosArm64` and `iosSimulatorArm64`), so `src/appleTest`'s
exported-frame test runs only where someone runs `kotlin:test` or
`kotlin:ios-test` on a Mac.

`mise run kotlin:fixture` compiles binding-gen's fixture binding, the emitter's
snapshot of the shapes that the C API lacks, with the runtime, against
jextract's and cinterop's bindings of the fixture's headers (`fixture`), for the
JVM and `linuxX64`.
