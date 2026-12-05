// Process exit: Node exits with the library's objects, streams and promises
// live, once nothing that it waits for is pending.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { writeFileSync } from "node:fs";

import { test } from "./harness.ts";
import { corruptCache } from "./support.ts";

const ENTRY = new URL("../src/node.ts", import.meta.url).href;

const EXITS: Record<string, string> = {
  "live objects and a stream nobody reads": `
    log.messages({ platformSeverities: LogSeverities.ALL });
    const runtimes = Array.from({ length: 8 }, () => new Runtime({ cachePath: cache }));
  `,
  "a promise left unawaited": `
    const runtime = new Runtime({ cachePath: cache });
    runtime.runCacheDatabaseOperation("pack");
  `,
  "a consumer whose wait ends with its stream": `
    const messages = log.messages({ platformSeverities: 0 });
    messages.next();
    new Runtime({ cachePath: cache }).runCacheDatabaseOperation("pack").then(() => {
      log.clearCallback();
    });
  `,
  "logs from the library's threads as it exits": `
    log.setAsyncSeverityMask(LogSeverities.ALL);
    log.messages({ platformSeverities: 0 });
    for (let index = 0; index < 8; index += 1) {
      new Runtime({ cachePath: cache }).dispose();
    }
  `,
  "an exit while promises and waits are pending": `
    log.messages({ platformSeverities: 0 }).next();
    new Runtime({ cachePath: cache }).runCacheDatabaseOperation("pack");
    process.exit(0);
  `,
};

test("the process exits with the library live", async () => {
  const cache = corruptCache();
  for (const [what, body] of Object.entries(EXITS)) {
    writeFileSync(cache, "not a database".repeat(100));
    const script = [
      `import { log, LogSeverities, Runtime } from ${JSON.stringify(ENTRY)};`,
      `const cache = ${JSON.stringify(cache)};`,
      body,
    ].join("\n");
    const child = spawn(
      process.execPath,
      ["--input-type=module", "-e", script],
      {
        stdio: ["ignore", "ignore", "pipe"],
      },
    );
    let stderr = "";
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", (chunk: string) => {
      stderr += chunk;
    });
    const [code, signal] = (await once(child, "close")) as [
      number | null,
      NodeJS.Signals | null,
    ];
    assert.deepEqual([code, signal], [0, null], `${what}: ${stderr}`);
    assert.doesNotMatch(stderr, /Uncaught|panicked|FATAL/, what);
  }
});
