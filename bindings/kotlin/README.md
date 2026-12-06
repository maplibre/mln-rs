# MapLibre Native for Kotlin

The Kotlin Multiplatform binding of mln-rs, in package `org.maplibre.mln`. Its
public API is common Kotlin, which calls `internal expect object NativeApi`, the
library's functions, as each platform implements them. On the JVM, `NativeApi`
calls the C library (`ffi/c`) through java.lang.foreign, with Java bindings of
the C headers that jextract generates as the build runs; on Kotlin/Native,
through cinterop's bindings of the same headers. No struct layout is written by
hand. On Android, it calls the binding's own JNI library (`android`), whose Rust
binding-gen generates over the binding surface (`ffi/runtime`). In a browser,
Kotlin/JS and Kotlin/Wasm call the native module of the TypeScript binding's
browser package (bindings/typescript).

- `build/generated/mln` holds the binding's types and functions, which the build
  generates before it compiles, from the binding model (`ffi/runtime/api.json`),
  with `binding-gen emit kotlin` (tools/binding-gen), and formats with ktlint:
  the public API, one file a module, in `commonMain`, and each backend's calls,
  codecs and C callbacks in `jvmMain`, `nativeMain` and `webMain`, with the
  cinterop definition of the C headers. None of it is committed: `api.txt` is
  the binding's public API, after the handwritten common runtime's, which
  `mise run generate:bindings` writes and binding-gen's tests check.
- `src/commonMain` is the handwritten runtime that the generated code uses:
  object handles, completions, streams and wakes. `src/jvmMain` and
  `src/nativeMain` are each backend's: the memory of a call, the C callbacks and
  the user data that carries a callback through the C API, and on the JVM
  loading the library. `src/webMain` is the browser's: the JavaScript values of
  a call, its promises, streams and wakes, the handles of the library's objects,
  and `MapLibre.init`; `src/jsMain` and `src/wasmJsMain` hold how each catches
  what JavaScript throws.
- `src/jniMain` is the JNI backend's handwritten runtime, which Android and
  `jni-host` share: the bytes that a call's values cross as, the objects that
  the library calls back, and the handles of the library's objects.
  `src/androidMain` holds Android's own API: `MapLibre.init` and `NativeWindow`.
- `android` is the Cargo package of the Android target's JNI library,
  `libmln_kotlin`, whose generated exports (`src/generated`) are committed,
  which the build compiles for each ABI and packages. `jni-host` builds the same
  backend for the desktop's JVM, so that the common tests run over the JNI
  library without a device.
- `build-logic` is the build's Gradle plugins, with the tasks that run
  binding-gen, jextract and Cargo, and the targets: the JVM, Android,
  Kotlin/Native's `linuxX64`, `linuxArm64`, `macosArm64`, `iosArm64` and
  `iosSimulatorArm64`, and the browser's `js` and `wasmJs`; and the JNI
  backend's desktop project.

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

The binding is one Kotlin Multiplatform library, whose targets are the JVM,
Android, Kotlin/Native, and in a browser Kotlin/JS and Kotlin/Wasm. The build
has the Android target in the target-android environment, whose NDK builds its
JNI library (`ANDROID_NDK_HOME`). `examples/compose` is a Compose Multiplatform
app over the binding, on the desktop and Android.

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
- An object is a class that owns its handle. One whose teardown is immediate is
  `AutoCloseable`. One whose teardown takes time, such as a runtime, map or
  render session, has `suspend fun release()`, which returns once its teardown
  has, and `close()`, which `use {}` calls: it disposes the object, ending it at
  once and letting the teardown finish in the background. An object that nobody
  closes is disposed once the garbage collector finds it. An object that the
  library hands back, such as an event's map, is the one its owner holds.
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
- A web object, such as a canvas or a `GPUDevice`, is a `WebObject`: in a
  browser, the JavaScript object itself, which `asWebObject()` makes one of. Off
  the web nothing is one, and a call that takes or gives one throws
  `UnsupportedException`.

## Plugins

`RegistryBuilder.loadPlugin` loads a compiled plugin, such as one that
`mln-rs-plugin-c` (ffi/plugin-c) builds, whose entry function registers its
layer types, expression functions and projections:

```kotlin
val registry =
    RegistryBuilder().use { builder ->
        builder.registerBuiltins()
        builder.loadPlugin(PluginModule.LibraryPath(PluginLibraryPathModule("libmy_plugin.so", config = ByteArray(0))))
        builder.build()
    }
```

- `LibraryPath` opens a shared library by its path, on the JVM, Android and
  Kotlin/Native's desktops. On Android, package the plugin's library in the
  app's `jniLibs` and pass the app's `applicationInfo.nativeLibraryDir` joined
  with its file name, such as `libmy_plugin.so`.
- `EntryPoint` takes the address of an entry function that the process links
  already, as a `Long`. Kotlin/Native on an iPhone links the C library
  statically, and the app's plugins with it: each plugin exports its entry
  function with a symbol of its own (`export_plugin!(my_plugin_entry, …)`),
  whose address the app passes. Kotlin/JS and Kotlin/Wasm can't link a plugin
  into the browser's library, so there it fails as unsupported.
- `WebModule` loads a plugin's own `WebAssembly.Module` in a browser, on
  Kotlin/JS and Kotlin/Wasm.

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

A render session presents to a `Surface`, such as a `SurfaceView`'s, through the
surface's `NativeWindow`, whose `target` is the session's render target:

```kotlin
val session =
    NativeWindow(holder.surface).use { window ->
        map.attach(
            target = window.target(LogicalSize(width, height)),
            driver = RenderDriverKind.CORE_WORKER,
            producerSyncKinds = GpuSyncKinds.NONE,
            keepDepth = false,
        )
    }
```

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

## Browsers

In a browser, the binding runs over the TypeScript binding's browser package,
`@maplibre/native` (bindings/typescript), which `mise run typescript:web-build`
builds into `bindings/typescript/build/web`. An app depends on it as an npm
package, and serves its files as they are, as the package's README says: it
loads its WebAssembly builds, its tile workers' script and its font shaper by
URLs relative to its own. The app calls `MapLibre.init()` once before any other
call, which loads the package's build of a backend, WebGPU's or WebGL2's, or
loads it with the package's own `init()`. Kotlin/JS and Kotlin/Wasm share one
backend, `webMain`, whose JavaScript runs as each would write it, so the two
convert values alike.

```kotlin
/** Shows a map in [canvas], an `OffscreenCanvas` that the page transferred to the worker. */
suspend fun showMap(canvas: JsAny): RenderSession {
    MapLibre.init(WebBackend.WEBGL2)
    val map = MapLibreRuntime().createMap(LogicalExtent(512u, 512u, 1.0), MapMode.CONTINUOUS)
    map.setStyleUrl("https://demotiles.maplibre.org/style.json")
    return map.attach(
        target = RenderTarget.WebCanvas(WebCanvasTarget(LogicalSize(512u, 512u), canvas.asWebObject())),
        driver = RenderDriverKind.CORE_WORKER,
        producerSyncKinds = GpuSyncKinds.NONE,
        keepDepth = false,
    )
}
```

`NativeApi` calls the package's native module, the table of functions that its
own classes call, which `nativeModule()` hands out: each of `NativeApi`'s
functions is one of the module's, which takes and gives the TypeScript binding's
JavaScript values, and binding-gen generates both sides from the same model.
Over the package's classes instead, Kotlin would wrap objects that wrap the
module's, and Kotlin/Wasm, which holds a JavaScript object only as an opaque
`JsAny`, would call them through as many declarations again.

- The library runs on the thread that loads it, in tasks of its own between the
  page's or the worker's, and never blocks it: what it completes resumes a
  coroutine, and what a stream sends reaches its flow, once the code that runs
  returns. Load it in a dedicated Web Worker, so that the map's work doesn't
  delay the page.
- An object is its JavaScript object, which the package disposes of once the
  garbage collector finds it. An object that the library hands back is the one
  that its owner holds.
- A callback that the library waits for, such as a resource transform, has no
  thread to run on while the library waits, so a call that takes one throws
  `UnsupportedException`.
- A browser has no files: a runtime takes no cache path, and has no offline
  regions.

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

`mise run kotlin:js-test` and `mise run kotlin:wasm-test` build the browser
package (`typescript:web-build`) and run the tests as Kotlin/JS and as
Kotlin/Wasm in headless Chromium, the one that examples/web's playwright-core
pins (`pnpm -C examples/web exec playwright-core install --no-shell chromium`),
once with the package's WebGPU build and once with its WebGL2 build, or with the
one that `--backend` names. Karma serves the package beside the tests as it is,
and loads it before the first test (`karma.config.d`); on Linux, Chromium draws
on the SwiftShader that it bundles. `src/webTest` renders into an
`OffscreenCanvas` and reads it back with a 2D context, and the tests of a
callback that the library waits for, of files and of processes skip there.
Gradle runs the browser's builds on the Node.js that mise pins, whose npm
installs their packages from `kotlin-js-store`.

CI runs the tests on the JVM and `linuxX64`, over the JNI library on the
desktop's JVM, on the Android emulator, and in Chromium as Kotlin/JS and
Kotlin/Wasm. It builds none of the Apple targets (`macosArm64`, `iosArm64` and
`iosSimulatorArm64`), so `src/appleTest`'s exported-frame test runs only where
someone runs `kotlin:test` or `kotlin:ios-test` on a Mac.

`mise run kotlin:fixture` compiles binding-gen's fixture binding, the emitter's
snapshot of the shapes that the C API lacks, with the runtime, against
jextract's and cinterop's bindings of the fixture's headers (`fixture`), for the
JVM and `linuxX64`, and for Kotlin/JS and Kotlin/Wasm.
