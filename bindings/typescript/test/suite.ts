// How every host's runner runs the suite's tests.

import { log, LogSeverities } from "../src/index.ts";
import { run } from "./harness.ts";

/**
 * Runs the tests whose names `filter` matches, and returns how many failed.
 * Each test's logs reach its callback on the thread that logs them, so that
 * a callback has them by the time the call that logs them returns, and no
 * test leaves its callback to the next.
 */
export async function runSuite(filter: RegExp | undefined): Promise<number> {
  return run(filter, async (body) => {
    log.setAsyncSeverityMask(0);
    try {
      await body();
    } finally {
      log.clearCallback();
      log.setAsyncSeverityMask(LogSeverities.DEFAULT);
    }
  });
}
