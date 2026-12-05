// Objects: one JavaScript object for each of the library's, and their
// teardown.

import assert from "node:assert/strict";

import {
  Map as MapLibreMap,
  Registry,
  RegistryBuilder,
  Runtime,
  StyleExpression,
} from "../src/node.ts";
import { native } from "../src/runtime/native.ts";
import { rejectsKind, test } from "./harness.ts";

test("an object is the instance that its constructor makes", async () => {
  class Subclass extends Runtime {
    readonly label = "mine";
  }
  await using runtime = new Subclass();
  assert.ok(runtime instanceof Runtime);
  assert.equal(runtime.label, "mine");
  await runtime.clearEventHandler();
});

test("objects that the library returns are instances of their classes", async () => {
  await using runtime = new Runtime();
  await using map = await runtime.createMap({
    initialExtent: { width: 64, height: 64, scaleFactor: 1 },
    mapMode: "static",
  });
  assert.ok(map instanceof MapLibreMap);
  const builder = new RegistryBuilder();
  assert.ok(builder.build() instanceof Registry);
});

test("objects compare by identity", () => {
  const first = new StyleExpression(1);
  const second = new StyleExpression(1);
  assert.equal(new Set([first, first, second]).size, 2);
  assert.notEqual(first, second);
});

test("a method refuses an object of another class, or one the library didn't make", () => {
  const expression = new StyleExpression(1);
  const strangers: [string, object][] = [
    ["another class", new RegistryBuilder()],
    ["a plain object", {}],
    [
      "a constructor-less instance",
      Object.create(StyleExpression.prototype) as object,
    ],
  ];
  for (const [what, stranger] of strangers) {
    assert.throws(
      () => StyleExpression.prototype.getInfo.call(stranger),
      (error: unknown) =>
        error instanceof TypeError && /this must be/.test(error.message),
      what,
    );
  }
  assert.deepEqual(expression.getInfo(), {
    isFeatureConstant: true,
    isZoomConstant: true,
  });
});

test("leaving an `await using` scope releases the object", async () => {
  let escaped: Runtime;
  {
    await using runtime = new Runtime();
    escaped = runtime;
  }
  await rejectsKind(escaped.release(), "invalid-state");
});

test("leaving the scope after a teardown does nothing", async () => {
  const teardowns: [string, (runtime: Runtime) => Promise<void> | void][] = [
    ["release", async (runtime) => runtime.release()],
    [
      "dispose",
      (runtime) => {
        runtime.dispose();
      },
    ],
  ];
  for (const [what, teardown] of teardowns) {
    const runtime = new Runtime();
    {
      await using scoped = runtime;
      await teardown(scoped);
    }
    await rejectsKind(runtime.release(), "invalid-state");
    // A second dispose leaves the object as it is.
    runtime.dispose();
    await runtime[Symbol.asyncDispose]();
    assert.equal(native.objectIsLive(runtime), false, what);
  }
});

/** Makes objects that nothing reaches once it returns. */
function abandon(): unknown[] {
  return Array.from({ length: 4 }, () => [
    new Runtime(),
    new StyleExpression(["zoom"]),
  ]);
}

test("an object that nothing reaches is finalized without a teardown", async () => {
  abandon();
  // The run exposes the collector, so the finalizers run here, without
  // waiting for the library.
  globalThis.gc?.();
  await using runtime = new Runtime();
  await runtime.clearEventHandler();
});
