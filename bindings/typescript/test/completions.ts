// Completions: a function whose result comes later returns a promise of it.

import assert from "node:assert/strict";
import { once } from "node:events";
import { join } from "node:path";
import { Worker } from "node:worker_threads";

import { type CacheDatabaseOperation, Runtime } from "../src/node.ts";
import { native } from "../src/runtime/native.ts";
import { rejectsKind, test, watch } from "./harness.ts";
import { directory } from "./support.ts";

test("a completion resolves its promise with its value", async () => {
  assert.equal(await native.testingReady("value"), "value");
  await rejectsKind(native.testingFailed("no luck"), "failed");
});

test("completions run together", async () => {
  await using runtime = new Runtime({
    cachePath: join(directory(), "cache.db"),
  });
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
  const aborted = AbortSignal.abort(new Error("before"));
  await assert.rejects(
    runtime.runCacheDatabaseOperation("clear", { signal: aborted }),
    { message: "before" },
  );
  const controller = new AbortController();
  const operation = watch(
    runtime.runCacheDatabaseOperation("clear", { signal: controller.signal }),
  );
  controller.abort(new Error("during"));
  await assert.rejects(operation.promise, { message: "during" });
  // The runtime stays usable, and its release waits for the operation.
  await runtime.release();
});

test("each worker thread settles its promises on its own loop", async () => {
  const entry = new URL("../src/node.ts", import.meta.url).href;
  const script = `
    Promise.all([import(${JSON.stringify(entry)}), import("node:worker_threads")])
      .then(async ([{ Runtime }, { parentPort }]) => {
        const runtime = new Runtime();
        await runtime.clearEventHandler();
        await runtime.release();
        parentPort.postMessage("released");
      });
  `;
  const workers = Array.from(
    { length: 4 },
    () => new Worker(script, { eval: true }),
  );
  const messages = await Promise.all(
    workers.map(async (worker) => {
      const [message] = (await once(worker, "message")) as [string];
      await once(worker, "exit");
      return message;
    }),
  );
  assert.deepEqual(messages, ["released", "released", "released", "released"]);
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
