// The suite's harness: suites register their tests, and test/run.ts runs
// them one at a time, as the library's log callback is global.

import assert from "node:assert/strict";

import { type ErrorKind, MapLibreError } from "../src/node.ts";

type Body = () => void | Promise<void>;

interface Test {
  readonly name: string;
  readonly body: Body;
}

const tests: Test[] = [];

/** Registers a test, named for the behavior that it checks. */
export function test(name: string, body: Body): void {
  tests.push({ name, body });
}

/** Thrown by {@link skip}: a test that this machine can't run. */
class Skipped extends Error {}

/** Ends a test that this machine can't run, with the reason. */
export function skip(reason: string): never {
  throw new Skipped(reason);
}

/**
 * Runs the tests whose names `filter` matches, each inside `around`, and
 * reports them. Returns how many failed.
 */
export async function run(
  filter: RegExp | undefined,
  around: (body: Body) => Promise<void>,
): Promise<number> {
  let passed = 0;
  let skipped = 0;
  const failed: string[] = [];
  for (const { name, body } of tests) {
    if (filter !== undefined && !filter.test(name)) {
      continue;
    }
    try {
      await around(body);
      passed += 1;
      console.log(`pass  ${name}`);
    } catch (error) {
      if (error instanceof Skipped) {
        skipped += 1;
        console.log(`skip  ${name}: ${error.message}`);
      } else {
        failed.push(name);
        console.log(`FAIL  ${name}`);
        console.log(error);
      }
    }
  }
  console.log(
    `\n${passed} passed, ${failed.length} failed, ${skipped} skipped`,
  );
  for (const name of failed) {
    console.log(`  failed: ${name}`);
  }
  return failed.length;
}

/** Asserts that `error` is the library's error of `kind`. */
export function assertKind(error: unknown, kind: ErrorKind): void {
  assert.ok(
    error instanceof MapLibreError,
    `${String(error)} isn't a MapLibreError`,
  );
  assert.equal(error.kind, kind, error.message);
}

/** Asserts that `call` throws the library's error of `kind`. */
export function throwsKind(call: () => unknown, kind: ErrorKind): void {
  assert.throws(call, (error: unknown) => {
    assertKind(error, kind);
    return true;
  });
}

/** Asserts that `promise` rejects with the library's error of `kind`. */
export async function rejectsKind(
  promise: Promise<unknown>,
  kind: ErrorKind,
): Promise<void> {
  await assert.rejects(promise, (error: unknown) => {
    assertKind(error, kind);
    return true;
  });
}

/** A promise, and whether it settled, which a test checks without waiting. */
export interface Watched<T> {
  readonly promise: Promise<T>;
  readonly settled: boolean;
}

/** Watches `promise` for its settlement. */
export function watch<T>(promise: Promise<T>): Watched<T> {
  const watched = { promise, settled: false };
  const settle = (): void => {
    watched.settled = true;
  };
  promise.then(settle, settle);
  return watched;
}

/** Lets the event loop run the work that waits for it once. */
export async function turn(): Promise<void> {
  await new Promise<void>((resolve) => {
    setImmediate(resolve);
  });
}
