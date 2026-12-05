// The suite's assertions, which every host runs: strict equality, deep
// equality of the values that the package gives (primitives, bigints, plain
// objects, arrays and byte arrays), and errors that a call throws or a
// promise rejects with.

/** An assertion that failed. */
export class AssertionError extends Error {
  override name = "AssertionError";
}

/** What a thrown error must be: a check that returns true, or a class. */
type Expected =
  | ((error: unknown) => boolean)
  | (abstract new (...args: never[]) => unknown)
  | { readonly message: string | RegExp };

function show(value: unknown): string {
  if (typeof value === "bigint") {
    return `${value}n`;
  }
  try {
    return (
      JSON.stringify(value, (_, item: unknown) =>
        typeof item === "bigint" ? `${item}n` : item,
      ) ?? String(value)
    );
  } catch {
    return String(value);
  }
}

function failWith(message: string | undefined, fallback: string): never {
  throw new AssertionError(message ?? fallback);
}

/** Fails the test. */
export function fail(message: string): never {
  throw new AssertionError(message);
}

/** Asserts that `value` is truthy. */
export function ok(value: unknown, message?: string): asserts value {
  if (!value) {
    failWith(message, `${show(value)} isn't truthy`);
  }
}

/** Asserts that `actual` is `expected`, as `Object.is` compares them. */
export function equal<T>(
  actual: unknown,
  expected: T,
  message?: string,
): asserts actual is T {
  if (!Object.is(actual, expected)) {
    failWith(message, `${show(actual)} isn't ${show(expected)}`);
  }
}

/** Asserts that `actual` isn't `expected`. */
export function notEqual(
  actual: unknown,
  expected: unknown,
  message?: string,
): void {
  if (Object.is(actual, expected)) {
    failWith(message, `${show(actual)} is ${show(expected)}`);
  }
}

function deepEquals(actual: unknown, expected: unknown): boolean {
  if (Object.is(actual, expected)) {
    return true;
  }
  if (
    typeof actual !== "object" ||
    typeof expected !== "object" ||
    actual === null ||
    expected === null ||
    Object.getPrototypeOf(actual) !== Object.getPrototypeOf(expected)
  ) {
    return false;
  }
  if (actual instanceof Uint8Array && expected instanceof Uint8Array) {
    return (
      actual.length === expected.length &&
      actual.every((byte, index) => byte === expected[index])
    );
  }
  const actualKeys = Object.keys(actual);
  const expectedKeys = Object.keys(expected);
  return (
    actualKeys.length === expectedKeys.length &&
    expectedKeys.every(
      (key) =>
        Object.hasOwn(actual, key) &&
        deepEquals(
          (actual as Record<string, unknown>)[key],
          (expected as Record<string, unknown>)[key],
        ),
    )
  );
}

/**
 * Asserts that `actual` and `expected` are equal values: the same
 * primitives, or objects of the same prototype with equal own properties.
 */
export function deepEqual<T>(
  actual: unknown,
  expected: T,
  message?: string,
): asserts actual is T {
  if (!deepEquals(actual, expected)) {
    failWith(message, `${show(actual)} doesn't equal ${show(expected)}`);
  }
}

/** Asserts that `text` matches `pattern`. */
export function match(text: string, pattern: RegExp, message?: string): void {
  if (!pattern.test(text)) {
    failWith(message, `${show(text)} doesn't match ${String(pattern)}`);
  }
}

/** Asserts that `text` doesn't match `pattern`. */
export function doesNotMatch(
  text: string,
  pattern: RegExp,
  message?: string,
): void {
  if (pattern.test(text)) {
    failWith(message, `${show(text)} matches ${String(pattern)}`);
  }
}

function check(
  error: unknown,
  expected: Expected,
  message: string | undefined,
): void {
  if ("message" in expected) {
    ok(error instanceof Error, `${String(error)} isn't an Error`);
    if (typeof expected.message === "string") {
      equal(error.message, expected.message);
    } else {
      match(error.message, expected.message);
    }
  } else if (expected.prototype !== undefined) {
    ok(
      error instanceof (expected as abstract new () => unknown),
      `${String(error)} isn't a ${expected.name}`,
    );
  } else {
    ok(
      (expected as (error: unknown) => boolean)(error),
      message === undefined ? String(error) : `${message}: ${String(error)}`,
    );
  }
}

/** Asserts that `call` throws an error that `expected` accepts. */
export function throws(
  call: () => unknown,
  expected: Expected,
  message?: string,
): void {
  try {
    call();
  } catch (error) {
    check(error, expected, message);
    return;
  }
  failWith(message, "the call didn't throw");
}

/** Asserts that `promise` rejects with an error that `expected` accepts. */
export async function rejects(
  promise: Promise<unknown>,
  expected: Expected,
  message?: string,
): Promise<void> {
  try {
    await promise;
  } catch (error) {
    check(error, expected, message);
    return;
  }
  failWith(message, "the promise didn't reject");
}
