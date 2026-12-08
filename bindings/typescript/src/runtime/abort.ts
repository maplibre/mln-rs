// A query's or operation's `{ signal }`, whose abort rejects its promise and
// drops its value; the library's work goes on.

/** What a query or operation takes last, to stop waiting for it. */
export interface Abortable {
  /**
   * Rejects the promise with the signal's reason once it aborts, and drops
   * the value; the library's work goes on.
   */
  readonly signal?: AbortSignal | undefined;
}

/**
 * Why `signal` aborted: its reason, or an `AbortError` where the host's
 * signals have none, as React Native's polyfill's don't.
 */
function reasonOf(signal: AbortSignal): unknown {
  if (signal.reason !== undefined) {
    return signal.reason;
  }
  const error = new Error("This operation was aborted");
  error.name = "AbortError";
  return error;
}

/**
 * The promise that `start` returns, which rejects with `signal`'s reason
 * once it aborts. A signal that aborted already rejects at once, and
 * `start` doesn't run.
 */
export async function abortable<T>(
  signal: AbortSignal | undefined,
  start: () => Promise<T>,
): Promise<T> {
  if (signal === undefined) {
    return start();
  }
  if (signal.aborted) {
    throw reasonOf(signal);
  }
  const started = start();
  return new Promise<T>((resolve, reject) => {
    const abort = (): void => {
      reject(reasonOf(signal));
    };
    signal.addEventListener("abort", abort, { once: true });
    started.then(
      (value) => {
        signal.removeEventListener("abort", abort);
        resolve(value);
      },
      (error: unknown) => {
        signal.removeEventListener("abort", abort);
        reject(error);
      },
    );
  });
}
