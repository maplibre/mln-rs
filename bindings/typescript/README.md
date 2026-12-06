# mln-rs for TypeScript

The `@maplibre/native` package: mln-rs's binding surface (ffi/runtime/src/api)
for TypeScript on Node 24 and later, Bun, Deno, browsers, React Native and
OpenHarmony's ArkTS, over a native module, `mln_js`, that calls the FFI runtime
directly: a Node-API module, or in a browser, a WebAssembly module.

```ts
import { log, Runtime, StyleExpression } from "@maplibre/native";

const messages = log.messages({ platformSeverities: 0 });
{
  await using runtime = new Runtime();
  await runtime.runCacheDatabaseOperation("clear");
}
const expression = new StyleExpression(["+", ["zoom"], 1]);
console.log(expression.evaluate({ zoom: 3 })); // 4
log.clearCallback();
for await (const message of messages) {
  console.log(message.severity, message.message);
}
```

## Layout

tools/binding-gen generates the binding from ffi/runtime/api.json
(`mise run generate:bindings`):

- `src/generated/*.rs`, committed: the native module's functions and
  conversions.
- `src/generated/*.ts`, written by each build: the package's modules, which hold
  the classes, interfaces and unions, and call the native module's functions.
- `api.d.ts`, committed: the package's public API, the declarations of those
  modules and of what the handwritten entries, `src/index.ts` and
  `src/browser.ts`, export themselves or re-export by name. binding-gen reads
  the entries, so its freshness check fails when they change and the dump
  doesn't.

`src/runtime` is the handwritten part (src/runtime/README.md): the native
module's runtime, over Node-API or wasm-bindgen, and the `Stream` and `Wake`
classes. `src/index.ts` is the package's API, which each host's entry binds and
re-exports:

- `src/node.ts`, for Node, Bun and Deno, loads the native module from
  `build/mln_js.node`, or the path that `MLN_JS_ADDON` names.
- `src/browser.ts`, a browser's (package.json's `browser` condition), and
  `src/web`, its loader and the script of its tile workers' Web Workers.
- `src/hermes.ts`, React Native's (the `react-native` condition), binds the
  native module that the `react-native` package's TurboModule installs.
- `src/arkts.ts`, ArkTS's, which the `ohpm` package builds, imports the native
  module as `libmln_js.so`.

## Hosts

The package's entry, `src/node.ts`, loads the native module through `require`,
which Node, Bun and Deno each give a Node-API module, so one entry serves all
three. In this checkout, each runs the package's TypeScript as it is: Node
strips its types, so it uses only TypeScript's erasable syntax. A dependent gets
the JavaScript and declarations that `mise run typescript:build` compiles into
`dist/` (tsconfig.build.json), which package.json's exports name, since Node
strips no types under `node_modules` and a dependent's compiler would check the
sources with its own settings. Deno needs the permissions to load the module,
read it, and read `MLN_JS_ADDON`:

```sh
node app.ts
bun app.ts
deno run --allow-ffi --allow-read --allow-env=MLN_JS_ADDON app.ts
```

## React Native and ArkTS

React Native's Hermes has no Node-API, so the `react-native` package
(react-native/README.md) links `mln_js` into a TurboModule over Node-API on JSI,
a C++ shim of the Node-API functions that the module calls
(src/runtime/README.md lists them). The shim's thread-safe functions post to
React Native's `CallInvoker`, which runs each call on the JavaScript thread.

OpenHarmony and HarmonyOS have Node-API, and load `libmln_js.so` from a HAR:
`mise -E target-ohos run typescript:ohpm` builds it into
`build/ohpm/maplibre-native-<version>.har`, for the arm64-v8a and x86_64 ABIs,
with the package's TypeScript bundled into JavaScript by Vite (ohpm/README.md).
[examples/react-native](../../examples/react-native) and
[examples/arkui](../../examples/arkui) are map apps over each.

Neither engine has `Symbol.asyncDispose` or `using` declarations: their entries
define the symbol, so `release()` and `dispose()` work as elsewhere, while an
app's own `await using` needs its compiler to lower it.

## Plugins

A registry builder's `loadPlugin` loads a compiled plugin, such as one that
`mln-rs-plugin-c` (ffi/plugin-c) builds, whose entry function registers its
layer types, expression functions and projections:

```ts
const builder = new RegistryBuilder();
builder.registerBuiltins();
builder.loadPlugin({
  kind: "library-path",
  path: "libmy_plugin.so",
  config: new Uint8Array(),
});
await using runtime = new Runtime({ registry: builder.build() });
```

- `"library-path"`: a shared library, which the library opens by its path, on
  Node, Bun and Deno, and in a React Native or ArkTS app. `symbol` names its
  entry function when it isn't the plugin ABI's default.
- `"entry-point"`: the address, as a `bigint`, of an entry function that the
  process links already. An app that links the library statically, as a React
  Native app on iOS does, links its plugin too, exported with a symbol of its
  own (`export_plugin!(my_plugin_entry, …)`), and its native code gives the
  symbol's address to JavaScript. A browser's JavaScript can't link a plugin
  into the library's module, so there it throws "unsupported".
- `"web-module"`: a plugin's own `WebAssembly.Module`, in a browser (below).

## Browsers

`mise run typescript:web-build` builds the package for a browser into
`build/web`: the TypeScript compiled to JavaScript (tsconfig.web.json), beside
the native module's two builds, one that draws with WebGPU (`webgpu/`) and one
that draws with WebGL2 (`gl/`), and the font-face shaper's module, which both
load once a style declares font faces. `init()` loads one build, by default
WebGPU's where the browser has it, and starts the tile workers' Web Workers that
lay out the maps' tiles:

```ts
import { init, Runtime } from "@maplibre/native";

await init(); // or init({ backend: "webgl2" })
await using runtime = new Runtime();
```

Load the package in a dedicated Web Worker, so that the map's work doesn't delay
the page. A map draws into an `OffscreenCanvas` (a web canvas target), which you
can transfer from the page's canvas, or into your WebGL2 textures. A registry
builder loads a compiled plugin's own `WebAssembly.Module`, such as one that
`mln-rs-plugin-c` (ffi/plugin-c) builds for `wasm32-unknown-unknown`, in an
instance with a memory of its own:

```ts
const builder = new RegistryBuilder();
builder.registerBuiltins();
const module = await WebAssembly.compileStreaming(fetch("plugin.wasm"));
builder.loadPlugin({ kind: "web-module", module, config: new Uint8Array() });
await using runtime = new Runtime({ registry: builder.build() });
```

The tile workers build the same registry, by the same steps, with an instance of
each plugin of their own. Where you register layer, source or expression types
of your own otherwise, run your own tile workers' script that builds the same
registry and serves each port with `serveTileWorker(port, registry)`. A browser
has no files: a runtime takes no cache path, and has no offline regions. A
binding of another language that runs over the package, as Kotlin/JS and
Kotlin/Wasm do (bindings/kotlin), calls the native module's functions in place
of the package's classes, through `nativeModule()`.
[examples/browser](../../examples/browser) is a page over the package.

## Threads

The library works on threads of its own, and no JavaScript runs on them: what
they deliver reaches JavaScript through a dispatcher, one Node-API thread-safe
function for each environment, the main thread's and each worker's, which runs
it on that environment's thread.

- A function whose work completes later returns a promise. A query or operation
  takes `{ signal }`, an `AbortSignal` whose abort rejects the promise with its
  reason and drops the value, while the library's work goes on. A command, and a
  function that starts an object, takes none, since its work was sent when it
  was called.
- A callback's calls are a `Stream`, an async iterator bounded as the surface's
  stream says: a full one drops its oldest or newest item, which `dropped`
  counts, or throws a `MapLibreError` of kind `"stream-overflow"` after the
  items that wait, as the model's overflow policy says. Its function registers
  the callback when it's called. Ending the stream, as a `break` out of its loop
  or an `await using` scope does, revokes the callback, unless a later call
  replaced it, which ends the stream instead.
- A callback that the library calls and waits for, such as a resource transform,
  is a value of rules that the library applies on its own threads, since no host
  lets a library thread wait for JavaScript without risking a deadlock.
- A host's wake is a `Wake`, whose one item stands for every wake since its
  consumer took the last.
- In a browser, the library runs on the thread that loaded it, in tasks of its
  own between the page's or worker's, and never blocks it. What it hands back
  runs in a microtask once the code that runs returns, so no callback runs
  inside the call that started it.
- Only a pending promise keeps the event loop alive: a completion's, or a
  stream's or wake's `next()` while it waits for an item, as a socket's pending
  read does. The dispatcher holds the loop while any is pending and lets it go
  when the last settles. Objects, streams and wakes that nobody waits on don't,
  so the process exits with them live: the environment's cleanup hook stops the
  dispatcher, which drops what the library delivers after, and the library calls
  no callback once the process has begun to exit.

## How the surface looks in TypeScript

- Types are in one flat namespace, as the model's are, and a module's free
  functions are on an object named for it, as `log.messages()` is.
- Each object of the library has one JavaScript object, an instance of its
  class. A two-phase object, such as a `Runtime`, has `release()`, which
  resolves once its teardown has, and `dispose()`, which doesn't wait, and is
  `AsyncDisposable`: an `await using` declaration releases it unless it was torn
  down already. A scoped object, such as a frame's view, has `close()` and is
  `Disposable`. Others end once they're collected. An object used after its
  teardown throws a `MapLibreError` of kind `"invalid-state"`.
- A function that starts an object, such as `Runtime.createMap`, resolves with
  it once it's ready.
- Values cross as JavaScript's own: a record is a plain object, an options
  argument is one object of optional fields, a union is a plain object with a
  `kind`, an enum is a kebab-case string, a flags value is a number with a
  frozen table of its bits, bytes are a `Uint8Array`, JSON is any JavaScript
  value, and a 64-bit integer is a `bigint`.
- Each error of the library is a `MapLibreError` whose `kind` is a kebab-case
  string, one for each of the library's failing statuses, rather than a class
  for each. A value of the wrong type is a `TypeError`, and a number out of
  range a `RangeError`.
- A web object, such as a canvas or a `WebGLTexture`, is the JavaScript object
  itself. The library holds one that you lend only through the call that takes
  it, and references what it keeps; off the web, a web object throws a
  `MapLibreError` of kind `"unsupported"`.
- A function that starts an object, such as `Map.attach`, gives the object only
  through its promise, so a start that fails ends the object.
- Doc comments are the model's, with the errors that each function throws. The
  model's items that this binding has no form for yet are left out, and
  `api.d.ts` lists them at its end.

## Build and test

```sh
mise run typescript:build      # the native module, modules and dist/, into the package
mise run typescript:test       # tsc and oxlint, the suite on Node, Bun and Deno, then pack-test
mise run typescript:pack-test  # the packed package, installed and imported on Node, Bun and Deno
mise run typescript:web-build  # the browser package, into build/web
mise run typescript:web-test   # the suite in headless Chromium, with WebGPU and WebGL2
mise run typescript:hermes-test  # the suite on Hermes, in a desktop host
mise -E target-ohos run typescript:ohpm        # the ArkTS HAR, into build/ohpm
mise -E target-ohos run typescript:arkts-test  # the suite on the OpenHarmony emulator
mise -E target-android run typescript:react-native-build android  # the TurboModule's libraries
mise -E target-apple run typescript:react-native-build ios
```

The tests run with their own harness and assertions (`test/harness.ts`,
`test/assert.ts`), one at a time, on each host. `test/suites.ts` lists the
suites that every host runs, and `test/node` those that only Node's hosts run,
which run scripts, threads and servers of their own; `test/run.ts` says how to
run them on one, with a pattern that selects the tests whose names it matches.
`test/web/run.ts` runs them in a Web Worker of headless Chromium, the one that
examples/web's playwright-core pins, after a Web Worker that the page terminates
with the library live. `test/hermes` runs them on Hermes in a desktop host
(`host.cpp`, which CMake builds over Hermes, built from a pinned release by
tools/hermes-build.sh), as React Native runs the package: compiled to Hermes
bytecode by `hermesc`, over the Node-API shim. `test/arkts` runs them in a
hypium test HAP on the OpenHarmony emulator, which the SDK's own tools pack and
sign without DevEco Studio's hvigor. A host's runner installs what the suite
needs of it (`test/host.ts`), and a test that needs what it lacks, such as files
in a browser, skips there. They render offscreen, on Metal on macOS and on
Vulkan elsewhere, such as Mesa's lavapipe on a machine without a GPU, or in a
browser into canvases and WebGL2 textures, and skip what the machine can't do.
On Node, Bun and Deno, the plugin tests load the plugin-c crate's
`dynamic_test_plugin` example, which `typescript:test` builds
(tools/dynamic-test-plugin.sh) and names in `MLN_DYNAMIC_TEST_PLUGIN`; they fail
without it.
