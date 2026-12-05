# mln-rs for TypeScript

The `@maplibre/native` package: mln-rs's binding surface (ffi/runtime/src/api)
for TypeScript on Node 24 and later, Bun and Deno, over a Node-API module,
`mln_js`, that calls the FFI runtime directly.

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
module's runtime, over Node-API, and the `Stream` and `Signal` classes.
`src/node.ts`, the package's entry, loads the native module from
`build/mln_js.node`, or the path that `MLN_JS_ADDON` names.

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
- Doc comments are the model's, with the errors that each function throws. The
  model's items that this binding has no form for yet are left out, and
  `api.d.ts` lists them at its end.

## Build and test

```sh
mise run typescript:build  # the native module and modules, into the package
mise run typescript:test   # tsc and oxlint, then the suite on Node, Bun and Deno
```

The tests run with their own harness (`test/harness.ts`), one at a time, on each
host; `test/run.ts` says how to run them on one, with a pattern that selects the
tests whose names it matches. `test/host.ts` holds what differs between hosts.
They render offscreen, on Metal on macOS and on Vulkan elsewhere, such as Mesa's
lavapipe on a machine without a GPU, and skip what the machine can't do.
