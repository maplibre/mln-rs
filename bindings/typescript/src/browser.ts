// The package's entry in a browser: the binding's API, over the browser
// build of the native module, which `init()` loads. Load the package in a
// dedicated Web Worker, so that the map's work doesn't delay the page.

import type { Registry } from "./generated/registry.ts";
import { native } from "./runtime/native.ts";
import { type Backend, load } from "./web/module.ts";

export * from "./index.ts";
export type { Backend } from "./web/module.ts";

/** How {@link init} loads the library. */
export interface InitOptions {
  /**
   * The backend that the library draws with. By default WebGPU where the
   * browser has it, and WebGL2 elsewhere.
   */
  readonly backend?: Backend | undefined;
  /**
   * The backend's WebAssembly module, or where to fetch it from, when it
   * isn't beside the package's scripts, as a bundler may move it.
   */
  readonly module?: WebAssembly.Module | URL | string | undefined;
  /**
   * How many Web Workers lay out the maps' tiles: by default one fewer than
   * the browser's logical processors, from one to four. With 0, the tiles
   * load on the library's own thread.
   */
  readonly tileWorkers?: number | undefined;
}

/** Whether the browser has WebGPU. */
function hasWebGpu(): boolean {
  return "gpu" in globalThis.navigator;
}

/**
 * Loads the library, which the package's other calls need, once. A later
 * call resolves once the first's load does, and rejects for another
 * backend.
 */
export async function init(options: InitOptions = {}): Promise<void> {
  const backend = options.backend ?? (hasWebGpu() ? "webgpu" : "webgl2");
  const build = await load(backend, options.module);
  // The tile workers' script loads the same backend's build, which its name
  // says.
  build.mlnWebConfigureTileWorkers(
    options.tileWorkers,
    () =>
      new Worker(new URL("./web/tile_worker.js", import.meta.url), {
        type: "module",
        name: backend,
      }),
  );
}

/**
 * The native module's functions, once {@link init} has loaded them: the table
 * that the package's classes call, which a binding of another language over
 * the package calls in their place, as Kotlin's does in a browser.
 * tools/binding-gen generates the table and its callers from one model, so
 * such a binding comes from the same checkout as the package.
 */
export function nativeModule(): object {
  return native;
}

/**
 * Serves the tile workers of the map at the other end of `port`, in a Web
 * Worker of your own that lays out the map's tiles with `registry`, which
 * the same calls as the map's registry built. Without one, the tiles lay out
 * with the default registry, as the package's own tile workers do.
 */
export function serveTileWorker(port: MessagePort, registry?: Registry): void {
  native.serveTileWorker(port, registry);
}
