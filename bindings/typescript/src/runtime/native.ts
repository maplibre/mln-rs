// The native module, which each host's entry binds: its functions of the
// binding surface (generated/native.ts) and the runtime's own.

import type { MapLibreError } from "../generated/errors.ts";
import type { Native } from "../generated/native.ts";
import type { Stream } from "./stream.ts";
import type { Wake } from "./wake.ts";

/** The runtime's own functions of the native table. */
export interface RuntimeNative {
  /**
   * Hands the module the package's hooks: what makes an instance of a class
   * by its id, without its constructor, and the class of its errors.
   */
  init(create: (id: string) => object, error: typeof MapLibreError): void;
  /** Whether a wrapped object still holds its object, stream or wake. */
  objectIsLive(object: object): boolean;
  /** Ends a wrapped object now, as a scope's `close` does. */
  objectClose(object: object): void;
  streamNext<T>(
    stream: Stream<T> | Wake,
  ): IteratorResult<T, undefined> | Promise<IteratorResult<T, undefined>>;
  streamReturn<T>(stream: Stream<T> | Wake): IteratorResult<T, undefined>;
  streamDropped(stream: Stream<unknown>): number;
  /**
   * Makes `wake` a wake. A single-use wake goes in one options field, and
   * ends once the library drops the wake that it took.
   */
  wakeCreate(wake: Wake, singleUse?: boolean): void;
  testingStream(
    capacity: number,
    overflow: "drop-oldest" | "drop-newest" | "fail",
    items: readonly string[],
  ): Stream<string>;
  testingRegistered(items: readonly string[], failure?: string): Stream<string>;
  testingWake(wake: Wake, count: number): void;
  testingReady(value: string): Promise<string>;
  testingFailed(message: string): Promise<void>;
  /**
   * Serves the tile workers of the map at the other end of `port`, a
   * `MessagePort`, in a tile worker's Web Worker, which lays out with
   * `registry`, a `Registry`, or the default one. Only in a browser. The
   * runtime names no generated type here, so that it type-checks with any
   * binding surface.
   */
  serveTileWorker(port: object, registry?: object): void;
}

/** Every function of the native table. */
export type Module = Native & RuntimeNative;

/** The native module, once a host's entry bound it. */
export let native: Module = new Proxy({} as Module, {
  get(): never {
    throw new Error(
      "the native module isn't loaded: import the package's entry",
    );
  },
});

/** Makes `module` the native module, with the package's hooks. */
export function bind(
  module: Module,
  create: (id: string) => object,
  error: typeof MapLibreError,
): void {
  module.init(create, error);
  native = module;
}
