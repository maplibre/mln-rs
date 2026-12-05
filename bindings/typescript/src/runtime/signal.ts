// A host's wake as a signal: an async iterator of the library's wakes.

import { native } from "./native.ts";

/**
 * The wakes that the library sends you, as an async iterator: its one
 * item stands for every wake that came since you took the last. Give it
 * where an options field takes a signal.
 */
export class Signal
  implements AsyncIterableIterator<void, undefined>, AsyncDisposable
{
  constructor() {
    native.signalCreate(this);
  }

  async next(): Promise<IteratorResult<void, undefined>> {
    return native.streamNext<void>(this);
  }

  /** Ends the signal: later wakes are dropped. */
  async return(): Promise<IteratorResult<void, undefined>> {
    return native.streamReturn<void>(this);
  }

  [Symbol.asyncIterator](): this {
    return this;
  }

  /** Ends the signal, as {@link Signal.return} does. */
  async [Symbol.asyncDispose](): Promise<void> {
    await this.return();
  }
}
