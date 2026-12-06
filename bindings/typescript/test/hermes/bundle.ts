// Bundles the suite for the desktop Hermes host into one script per entry,
// lowered to what Hermes runs (async generators and `using` declarations
// among what it lacks), which hermesc then compiles:
//
//     node test/hermes/bundle.ts <out>
//
// writes <out>/suite.js (run.ts) and <out>/exit.js (exit_child.ts).

import { fileURLToPath } from "node:url";

import { build } from "vite";

const out = process.argv[2];
if (out === undefined) {
  throw new Error("usage: node test/hermes/bundle.ts <out>");
}
const entries = { suite: "run.ts", exit: "exit_child.ts" };
for (const [name, entry] of Object.entries(entries)) {
  await build({
    configFile: false,
    logLevel: "warn",
    build: {
      outDir: out,
      emptyOutDir: false,
      minify: false,
      target: "es2017",
      lib: {
        entry: fileURLToPath(new URL(entry, import.meta.url)),
        formats: ["iife"],
        name: "mln",
        fileName: () => `${name}.js`,
      },
      rolldownOptions: {
        // Hermes has BigInt, so its literals stay as they are.
        onLog(level, log, handler) {
          if (log.code !== "TOLERATED_TRANSFORM") {
            handler(level, log);
          }
        },
      },
    },
  });
}
