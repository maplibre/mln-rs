// Completions: a function whose result comes later returns a promise of it.

import { type CacheDatabaseOperation, Runtime } from "../src/index.ts";
import { native } from "../src/runtime/native.ts";
import * as assert from "./assert.ts";
import { rejectsKind, test, watch } from "./harness.ts";
import { cachePath, EMPTY_STYLE } from "./support.ts";

test("a completion resolves its promise with its value", async () => {
  assert.equal(await native.testingReady("value"), "value");
  await rejectsKind(native.testingFailed("no luck"), "failed");
});

test("completions run together", async () => {
  await using runtime = new Runtime();
  await using map = await runtime.createMap({
    initialExtent: { width: 64, height: 64, scaleFactor: 1 },
    mapMode: "static",
  });
  await map.setStyleJson(EMPTY_STYLE);
  const [camera, layers, sources, style] = await Promise.all([
    map.getCamera(),
    map.listStyleLayers(),
    map.listStyleSources(),
    map.getLoadedStyleJson(),
  ]);
  assert.equal(camera.camera.zoom, 0);
  assert.deepEqual([layers, sources], [[], []]);
  assert.deepEqual((style as { layers?: unknown }).layers, []);
});

test("a database operation's promise settles with its completion", async () => {
  await using runtime = new Runtime({ cachePath: cachePath() });
  const operations: CacheDatabaseOperation[] = [
    "clear",
    "invalidate",
    "pack",
    "reset",
  ];
  const results = await Promise.all(
    operations.map(async (operation) =>
      runtime.runCacheDatabaseOperation(operation),
    ),
  );
  assert.deepEqual(
    results,
    operations.map(() => undefined),
  );
});

test("a command is sent before its promise is awaited", async () => {
  const runtime = new Runtime();
  const cleared = runtime.clearEventHandler();
  // The release follows the command, which ran first.
  await runtime.release();
  await cleared;
});

test("a call that fails to start rejects its promise", async () => {
  const runtime = new Runtime();
  await runtime.release();
  await rejectsKind(runtime.clearEventHandler(), "invalid-state");
  await rejectsKind(
    runtime.runCacheDatabaseOperation("clear"),
    "invalid-state",
  );
});

test("an aborted signal rejects with its reason, and the work goes on", async () => {
  const runtime = new Runtime();
  const map = await runtime.createMap({
    initialExtent: { width: 64, height: 64, scaleFactor: 1 },
    mapMode: "static",
  });
  const aborted = AbortSignal.abort(new Error("before"));
  await assert.rejects(map.getCamera({ signal: aborted }), {
    message: "before",
  });
  const controller = new AbortController();
  const query = watch(map.getCamera({ signal: controller.signal }));
  controller.abort(new Error("during"));
  await assert.rejects(query.promise, { message: "during" });
  // The map stays usable, and its release waits for the query.
  assert.equal((await map.getCamera()).camera.zoom, 0);
  await map.release();
  await runtime.release();
});

test("a started object is its promise's value once it's ready", async () => {
  await using runtime = new Runtime();
  const map = await runtime.createMap({
    initialExtent: { width: 64, height: 64, scaleFactor: 1 },
    mapMode: "static",
  });
  // The map holds its runtime until it's released.
  await rejectsKind(runtime.release(), "invalid-state");
  await map.release();
});
