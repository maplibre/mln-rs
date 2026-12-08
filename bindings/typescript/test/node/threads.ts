// Node's worker threads: each environment that loads the module has its own
// dispatcher, which settles its promises on its own loop.

import { once } from "node:events";
import { Worker } from "node:worker_threads";

import * as assert from "../assert.ts";
import { test } from "../harness.ts";

test("each worker thread settles its promises on its own loop", async () => {
  const entry = new URL("../../src/node.ts", import.meta.url).href;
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
  // Both waits start before the worker can end: a worker that ends right
  // after it posts can deliver its message and its exit in one turn, before
  // a wait started after the message would see the exit.
  const ends = await Promise.all(
    workers.map(async (worker) => {
      const [[message], [code]] = (await Promise.all([
        once(worker, "message"),
        once(worker, "exit"),
      ])) as [[string], [number]];
      return { message, code };
    }),
  );
  const released = { message: "released", code: 0 };
  assert.deepEqual(ends, [released, released, released, released]);
});
