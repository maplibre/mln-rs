// Process exit on the desktop Hermes host: the host exits with the library's
// objects, streams and promises live, once nothing that it waits for is
// pending, and a pending promise keeps it running until it settles.

import * as assert from "../assert.ts";
import { test } from "../harness.ts";
import { corruptCache } from "../support.ts";
import { EXITS } from "./exits.ts";
import { hermes } from "./host.ts";

test("the process exits with the library live", () => {
  const [bundle] = hermes.args;
  if (bundle === undefined) {
    throw new Error("the suite's first argument is the exit scripts' bundle");
  }
  const cache = corruptCache();
  for (const [what, { output }] of Object.entries(EXITS)) {
    hermes.writeFile(cache, "not a database".repeat(100));
    const { code, signal, stdout, stderr } = hermes.spawn([
      hermes.executable,
      bundle,
      what,
      cache,
    ]);
    assert.deepEqual([code, signal], [0, null], `${what}: ${stderr}`);
    assert.equal(stdout, output, what);
    assert.doesNotMatch(stderr, /Uncaught|panicked|FATAL/, what);
  }
});
