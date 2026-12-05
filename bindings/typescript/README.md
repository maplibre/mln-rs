# mln-rs for TypeScript

The `@maplibre/native` package: mln-rs's binding surface (ffi/runtime/src/api)
for TypeScript on Node 24 and later, over a Node-API module, `mln_js`, that
calls the FFI runtime directly.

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

The package ships TypeScript, which Node runs by stripping its types: it uses
only TypeScript's erasable syntax. Values cross as JavaScript's own: a record is
a plain object, a union is a plain object with a `kind`, an enum is a string, a
flags value is a number with a frozen table of its bits, and a 64-bit integer is
a `bigint`. Each error of the library is a `MapLibreError` with its `kind`; a
value of the wrong type is a `TypeError`, and a number out of range a
`RangeError`.

## How it behaves

A function whose work completes later returns a promise, and a query or
operation takes an `AbortSignal`, whose abort rejects the promise while the
library's work goes on. A callback's calls are a `Stream`, an async iterator
bounded as the surface's stream says, which counts what it drops; ending it, as
a `break` out of its loop does, revokes its callback. A host's wake is a
`Signal`. Library threads never run JavaScript: each environment, the main
thread's and each worker's, has a thread-safe function that hands their results
to its thread. A pending promise, or a stream's or signal's pending `next()`,
keeps the event loop alive; nothing else does, so the process exits with the
library's objects live.

Each object of the library has one JavaScript object, an instance of its class.
A two-phase object, such as a `Runtime`, is `AsyncDisposable`: an `await using`
declaration releases it unless it was released already. A scoped object, such as
a frame's view, is `Disposable`. Others end once they're collected.

## Build and test

```sh
mise run typescript:build  # the native module and modules, into the package
mise run typescript:test   # tsc and oxlint, then the tests (test/run.ts)
```

The tests run on Node with their own harness, one at a time:
`node --expose-gc test/run.ts [pattern]` from this directory runs those whose
names the pattern matches. They render offscreen, on Metal on macOS and on
Vulkan elsewhere, such as Mesa's lavapipe on a machine without a GPU.
