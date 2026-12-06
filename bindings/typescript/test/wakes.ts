// Wakes: a wake is an async iterator of the wakes that come.

import { Wake } from "../src/index.ts";
import { native } from "../src/runtime/native.ts";
import * as assert from "./assert.ts";
import { rejectsKind, test, turn, watch } from "./harness.ts";

test("a wake yields once for the wakes before its consumer waits, and again for one while it waits", async () => {
  const wake = new Wake();
  native.testingWake(wake, 3);
  assert.deepEqual(await wake.next(), { value: undefined, done: false });
  const waiting = watch(wake.next());
  await turn();
  assert.equal(waiting.settled, false);
  native.testingWake(wake, 1);
  assert.deepEqual(await waiting.promise, { value: undefined, done: false });
  await wake.return();
});

test("a wake settles the wait that came first, while a later call in its turn is refused", async () => {
  const wake = new Wake();
  const first = wake.next();
  native.testingWake(wake, 1);
  // The first call still waits for the wake's delivery, so the second can't
  // take the wake before it.
  await rejectsKind(wake.next(), "invalid-state");
  assert.deepEqual(await first, { value: undefined, done: false });
  native.testingWake(wake, 1);
  assert.deepEqual(await wake.next(), { value: undefined, done: false });
  await wake.return();
});

test("an ended wake drops later wakes", async () => {
  let escaped: Wake;
  {
    await using wake = new Wake();
    escaped = wake;
  }
  native.testingWake(escaped, 1);
  assert.deepEqual(await escaped.next(), { value: undefined, done: true });
});

test("a single-use wake ends once the library drops the wake that it took, and goes in no other field", async () => {
  const wake = Object.create(Wake.prototype) as Wake;
  native.wakeCreate(wake, true);
  native.testingWake(wake, 1);
  assert.deepEqual(await wake.next(), { value: undefined, done: false });
  assert.deepEqual(await wake.next(), { value: undefined, done: true });
  assert.throws(
    () => {
      native.testingWake(wake, 1);
    },
    (error: unknown) =>
      error instanceof TypeError && /Wake/.test(error.message),
  );
});

test("undefined turns a wake off, and anything else is a type error", () => {
  native.testingWake(undefined as never, 1);
  assert.throws(
    () => {
      native.testingWake((() => undefined) as never, 1);
    },
    (error: unknown) =>
      error instanceof TypeError && /Wake/.test(error.message),
  );
});
