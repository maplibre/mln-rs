// Runs the suite on the host that runs this module, Node, Bun or Deno, from
// the package's directory, after `mise run typescript:build`:
//
//     node --expose-gc test/run.ts [pattern]
//     bun test/run.ts [pattern]
//     deno run --allow-ffi --allow-read --allow-write --allow-env \
//       --allow-run --allow-net=127.0.0.1 --v8-flags=--expose-gc \
//       test/run.ts [pattern]
//
// A pattern selects the tests whose names it matches.
//
// The run ends by itself once its tests have: a promise or wait that the
// library left holding the event loop keeps it from ending.

import "./completions.ts";
import "./errors.ts";
import "./exit.ts";
import "./objects.ts";
import "./plugin_sources.ts";
import "./render.ts";
import "./services.ts";
import "./streams.ts";
import "./values.ts";
import "./wakes.ts";
import { log, LogSeverities } from "../src/node.ts";
import { run } from "./harness.ts";

const pattern = process.argv[2];
const failed = await run(
  pattern === undefined ? undefined : new RegExp(pattern),
  async (body) => {
    // Each test's logs reach its callback on the thread that logs them, so
    // that a callback has them by the time the call that logs them returns,
    // and no test leaves its callback to the next.
    log.setAsyncSeverityMask(0);
    try {
      await body();
    } finally {
      log.clearCallback();
      log.setAsyncSeverityMask(LogSeverities.DEFAULT);
    }
  },
);
process.exitCode = failed === 0 ? 0 : 1;
