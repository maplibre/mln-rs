// The wakes that a host takes from the library, as an async iterator.

import { native } from "./native.ts";

/**
 * The wakes that the library sends you, as an async iterator: its one
 * item stands for every wake that came since you took the last. Give it
 * where an options field takes a wake.
 */
export class Wake
  implements AsyncIterableIterator<void, undefined>, AsyncDisposable
{
  constructor() {
    native.wakeCreate(this);
  }

  async next(): Promise<IteratorResult<void, undefined>> {
    return native.streamNext<void>(this);
  }

  /** Ends it: later wakes are dropped. */
  async return(): Promise<IteratorResult<void, undefined>> {
    return native.streamReturn<void>(this);
  }

  [Symbol.asyncIterator](): this {
    return this;
  }

  /** Ends the wake, as {@link Wake.return} does. */
  async [Symbol.asyncDispose](): Promise<void> {
    await this.return();
  }
}
