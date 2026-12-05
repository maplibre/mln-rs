// Process exit: the host exits with the library's objects, streams and
// promises live, once nothing that it waits for is pending, and a pending
// promise keeps it running until it settles.

import { spawn } from "node:child_process";
import { once } from "node:events";
import { writeFileSync } from "node:fs";
import { join } from "node:path";

import * as assert from "../assert.ts";
import { test } from "../harness.ts";
import { files } from "../host.ts";
import { corruptCache } from "../support.ts";
import { scriptArguments } from "./host.ts";

const ENTRY = new URL("../../src/node.ts", import.meta.url).href;

/** A script that runs in a process of its own, and what it prints. */
interface Exit {
  readonly body: string;
  readonly output: string;
}

const EXITS: Record<string, Exit> = {
  "live objects, and a stream and a signal that nobody waits on": {
    body: `
      log.messages({ platformSeverities: LogSeverities.ALL });
      const signal = new Signal();
      const runtimes = Array.from({ length: 8 }, () => new Runtime({ cachePath: cache }));
    `,
    output: "",
  },
  "a pending promise, until it settles": {
    body: `
      const runtime = new Runtime({ cachePath: cache });
      runtime.runCacheDatabaseOperation("pack").then(() => console.log("settled"));
    `,
    output: "settled\n",
  },
  "a consumer's wait, until it ends with its stream": {
    body: `
      const messages = log.messages({ platformSeverities: 0 });
      (async () => {
        for await (const _message of messages);
        console.log("ended");
      })();
      new Runtime({ cachePath: cache }).runCacheDatabaseOperation("pack").then(() => {
        log.clearCallback();
      });
    `,
    output: "ended\n",
  },
  "logs from the library's threads as it exits": {
    body: `
      log.setAsyncSeverityMask(LogSeverities.ALL);
      log.messages({ platformSeverities: 0 });
      for (let index = 0; index < 8; index += 1) {
        new Runtime({ cachePath: cache }).dispose();
      }
    `,
    output: "",
  },
  "an exit while promises and waits are pending": {
    body: `
      log.messages({ platformSeverities: 0 }).next().then(() => console.log("woke"));
      new Runtime({ cachePath: cache }).runCacheDatabaseOperation("pack").then(() => console.log("settled"));
      process.exit(0);
    `,
    output: "",
  },
};

/** Runs `script` in a process of its own, and returns its outcome. */
async function runScript(script: string): Promise<{
  readonly code: number | null;
  readonly signal: string | null;
  readonly stdout: string;
  readonly stderr: string;
}> {
  const file = join(files().directory(), "exit.mjs");
  writeFileSync(file, script);
  const child = spawn(process.execPath, scriptArguments(file), {
    stdio: ["ignore", "pipe", "pipe"],
  });
  let stdout = "";
  let stderr = "";
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", (chunk: string) => {
    stdout += chunk;
  });
  child.stderr.setEncoding("utf8");
  child.stderr.on("data", (chunk: string) => {
    stderr += chunk;
  });
  const [code, signal] = (await once(child, "close")) as [
    number | null,
    string | null,
  ];
  return { code, signal, stdout, stderr };
}

test("the process exits with the library live", async () => {
  const cache = corruptCache();
  for (const [what, { body, output }] of Object.entries(EXITS)) {
    writeFileSync(cache, "not a database".repeat(100));
    const { code, signal, stdout, stderr } = await runScript(
      [
        `import { log, LogSeverities, Runtime, Signal } from ${JSON.stringify(ENTRY)};`,
        `const cache = ${JSON.stringify(cache)};`,
        body,
      ].join("\n"),
    );
    assert.deepEqual([code, signal], [0, null], `${what}: ${stderr}`);
    assert.equal(stdout, output, what);
    assert.doesNotMatch(stderr, /Uncaught|panicked|FATAL/, what);
  }
});
