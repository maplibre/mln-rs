// Wakes: a signal is an async iterator of the wakes that come.

import { Signal } from "../src/index.ts";
import { native } from "../src/runtime/native.ts";
import * as assert from "./assert.ts";
import { rejectsKind, test, turn, watch } from "./harness.ts";

test("a signal yields once for the wakes before its consumer waits, and again for one while it waits", async () => {
  const signal = new Signal();
  native.testingWake(signal, 3);
  assert.deepEqual(await signal.next(), { value: undefined, done: false });
  const waiting = watch(signal.next());
  await turn();
  assert.equal(waiting.settled, false);
  native.testingWake(signal, 1);
  assert.deepEqual(await waiting.promise, { value: undefined, done: false });
  await signal.return();
});

test("a wake settles the wait that came first, while a later call in its turn is refused", async () => {
  const signal = new Signal();
  const first = signal.next();
  native.testingWake(signal, 1);
  // The first call still waits for the wake's delivery, so the second can't
  // take the wake before it.
  await rejectsKind(signal.next(), "invalid-state");
  assert.deepEqual(await first, { value: undefined, done: false });
  native.testingWake(signal, 1);
  assert.deepEqual(await signal.next(), { value: undefined, done: false });
  await signal.return();
});

test("an ended signal drops later wakes", async () => {
  let escaped: Signal;
  {
    await using signal = new Signal();
    escaped = signal;
  }
  native.testingWake(escaped, 1);
  assert.deepEqual(await escaped.next(), { value: undefined, done: true });
});

test("undefined turns a wake off, and anything else is a type error", () => {
  native.testingWake(undefined as never, 1);
  assert.throws(
    () => {
      native.testingWake((() => undefined) as never, 1);
    },
    (error: unknown) =>
      error instanceof TypeError && /Signal/.test(error.message),
  );
});
