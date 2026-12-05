// The items that the library sends, as an async iterator, which the native
// module makes.

import { native } from "./native.ts";
import { register } from "./object.ts";

/**
 * The items that the library sends, in order, as an async iterator. A
 * stream ends when the library stops sending, or once you end it, as a
 * `break` out of a `for await` loop or its disposal does, which revokes
 * what sends them. At most as many items wait as its function says, and a
 * full stream drops items, which {@link Stream.dropped} counts, or ends
 * with a {@link MapLibreError} with kind "stream-overflow".
 */
export class Stream<T>
  implements AsyncIterableIterator<T, undefined>, AsyncDisposable
{
  /** A stream comes only from the library. */
  private constructor() {}

  /** How many items the stream dropped because it was full. */
  get dropped(): number {
    return native.streamDropped(this);
  }

  async next(): Promise<IteratorResult<T, undefined>> {
    return native.streamNext<T>(this);
  }

  /** Ends the stream, and revokes what sends its items. */
  async return(): Promise<IteratorResult<T, undefined>> {
    return native.streamReturn<T>(this);
  }

  [Symbol.asyncIterator](): this {
    return this;
  }

  /** Ends the stream, as {@link Stream.return} does. */
  async [Symbol.asyncDispose](): Promise<void> {
    await this.return();
  }
}
register("stream", Stream);
