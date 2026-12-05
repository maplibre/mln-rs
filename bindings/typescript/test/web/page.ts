// The page of the suite's browser run (test/web/run.ts): it terminates a Web
// Worker with the library live, and then runs the suite in another, which
// loads the library afresh, with the backend and the pattern of its own URL's
// query. It sets `result` once the suite has run.

/** What the page leaves for the runner. */
interface Result {
  readonly failed: number;
  readonly errors: readonly string[];
}

const query = new URL(location.href).searchParams;
const errors: string[] = [];

/** A module Web Worker of `script`, whose errors the page records. */
function start(script: string): Worker {
  const worker = new Worker(
    new URL(`${script}?${query.toString()}`, import.meta.url),
    { type: "module" },
  );
  worker.addEventListener("error", (event) => {
    errors.push(`${script}: ${event.message}`);
  });
  return worker;
}

/** The first message of `worker`, or its first error's. */
async function message(worker: Worker): Promise<unknown> {
  return new Promise((resolve) => {
    worker.addEventListener(
      "message",
      (event: MessageEvent) => {
        resolve(event.data);
      },
      { once: true },
    );
    worker.addEventListener(
      "error",
      (event) => {
        resolve({ error: event.message });
      },
      { once: true },
    );
  });
}

const live = start("./teardown.js");
const teardown = await message(live);
if (teardown !== "live") {
  errors.push(`the teardown worker posted ${String(teardown)}`);
}
live.terminate();

const suite = start("./worker.js");
const outcome = (await message(suite)) as { failed?: number };
const result: Result = { failed: outcome.failed ?? -1, errors };
(globalThis as { result?: Result }).result = result;
