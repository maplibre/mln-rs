// The scripts that test/hermes/exit.ts runs in a host of their own, each of
// which leaves the library live as it ends, and what each prints.

import { log, LogSeverities, Runtime, Signal } from "../../src/hermes.ts";

/** A script, which runs with a cache that isn't a database, and its output. */
export interface Exit {
  readonly run: (cache: string, exit: () => void) => void;
  readonly output: string;
}

export const EXITS: Record<string, Exit> = {
  "live objects, and a stream and a signal that nobody waits on": {
    run: (cache) => {
      log.messages({ platformSeverities: LogSeverities.ALL });
      void new Signal();
      for (let index = 0; index < 8; index += 1) {
        void new Runtime({ cachePath: cache });
      }
    },
    output: "",
  },
  "a pending promise, until it settles": {
    run: (cache) => {
      void new Runtime({ cachePath: cache })
        .runCacheDatabaseOperation("pack")
        .then(() => {
          console.log("settled");
        });
    },
    output: "settled\n",
  },
  "a consumer's wait, until it ends with its stream": {
    run: (cache) => {
      const messages = log.messages({ platformSeverities: 0 });
      void (async () => {
        for await (const _message of messages);
        console.log("ended");
      })();
      void new Runtime({ cachePath: cache })
        .runCacheDatabaseOperation("pack")
        .then(() => {
          log.clearCallback();
        });
    },
    output: "ended\n",
  },
  "logs from the library's threads as it exits": {
    run: (cache) => {
      log.setAsyncSeverityMask(LogSeverities.ALL);
      log.messages({ platformSeverities: 0 });
      for (let index = 0; index < 8; index += 1) {
        new Runtime({ cachePath: cache }).dispose();
      }
    },
    output: "",
  },
  "an exit while promises and waits are pending": {
    run: (cache, exit) => {
      void log
        .messages({ platformSeverities: 0 })
        .next()
        .then(() => {
          console.log("woke");
        });
      void new Runtime({ cachePath: cache })
        .runCacheDatabaseOperation("pack")
        .then(() => {
          console.log("settled");
        });
      exit();
    },
    output: "",
  },
};
