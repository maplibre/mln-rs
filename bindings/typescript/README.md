# mln-rs for TypeScript

The `@maplibre/native` package: mln-rs's binding surface (ffi/runtime/src/api)
for TypeScript on Node 24 and later, Bun, Deno and browsers, over a native
module, `mln_js`, that calls the FFI runtime directly: a Node-API module, or in
a browser, a WebAssembly module.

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
- `api.d.ts`, committed: the declarations of those modules, which are the
  package's public API.

`src/runtime` is the handwritten part (src/runtime/README.md): the native
module's runtime, over Node-API or wasm-bindgen, and the `Stream` and `Signal`
classes. `src/index.ts` is the package's API, which each host's entry binds and
re-exports:

- `src/node.ts`, for Node, Bun and Deno, loads the native module from
  `build/mln_js.node`, or the path that `MLN_JS_ADDON` names.
- `src/browser.ts`, a browser's (package.json's `browser` condition), and
  `src/web`, its loader and the script of its tile workers' Web Workers.

## Hosts

The package's entry, `src/node.ts`, loads the native module through `require`,
which Node, Bun and Deno each give a Node-API module, so one entry serves all
three. Each runs the package's TypeScript as it is: Node strips its types, so it
uses only TypeScript's erasable syntax. Deno needs the permissions to load the
module, read it, and read `MLN_JS_ADDON`:

```sh
node app.ts
bun app.ts
deno run --allow-ffi --allow-read --allow-env=MLN_JS_ADDON app.ts
```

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
can transfer from the page's canvas, or into your WebGL2 textures. Where you
register layer, source or expression types of your own, run your own tile
workers' script that builds the same registry and serves each port with
`serveTileWorker(port, registry)`. A browser has no files: a runtime takes no
cache path, and has no offline regions.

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
- A host's wake is a `Signal`, whose one item stands for every wake since its
  consumer took the last.
- In a browser, the library runs on the thread that loaded it, in tasks of its
  own between the page's or worker's, and never blocks it. What it hands back
  runs in a microtask once the code that runs returns, so no callback runs
  inside the call that started it.
- Only a pending promise keeps the event loop alive: a completion's, or a
  stream's or signal's `next()` while it waits for an item, as a socket's
  pending read does. The dispatcher holds the loop while any is pending and lets
  it go when the last settles. Objects, streams and signals that nobody waits on
  don't, so the process exits with them live: the environment's cleanup hook
  stops the dispatcher, which drops what the library delivers after, and the
  library calls no callback once the process has begun to exit.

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
mise run typescript:build      # the native module and modules, into the package
mise run typescript:test       # tsc and oxlint, then the suite on Node, Bun and Deno
mise run typescript:web-build  # the browser package, into build/web
mise run typescript:web-test   # the suite in headless Chromium, with WebGPU and WebGL2
```

The tests run with their own harness and assertions (`test/harness.ts`,
`test/assert.ts`), one at a time, on each host. `test/suites.ts` lists the
suites that every host runs, and `test/node` those that only Node's hosts run,
which run scripts, threads and servers of their own; `test/run.ts` says how to
run them on one, with a pattern that selects the tests whose names it matches.
`test/web/run.ts` runs them in a Web Worker of headless Chromium, the one that
examples/web's playwright-core pins, after a Web Worker that the page terminates
with the library live. A host's runner installs what the suite needs of it
(`test/host.ts`), and a test that needs what it lacks, such as files in a
browser, skips there. They render offscreen, on Metal on macOS and on Vulkan
elsewhere, such as Mesa's lavapipe on a machine without a GPU, or in a browser
into canvases and WebGL2 textures, and skip what the machine can't do.
