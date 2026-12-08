// The browser build's module: one of its two builds, WebGPU's or WebGL2's,
// each wasm-bindgen's output beside the package's scripts, which an
// instance loads once and binds as its native module.

import { MapLibreError } from "../generated/errors.ts";
import { bind, type Module, native } from "../runtime/native.ts";
import { create } from "../runtime/object.ts";
import { createPluginBridge } from "./plugin_bridge.ts";

/** The backend that the browser build draws with: WebGPU, or WebGL2. */
export type Backend = "webgpu" | "webgl2";

/** What a build's wasm-bindgen output exports. */
interface Build {
  default(input: {
    module_or_path?: WebAssembly.Module | URL | string;
  }): Promise<unknown>;
  native(): Module;
  mlnWebSetPanicHook(): void;
  mlnWebConfigureTileWorkers(
    count: number | undefined,
    spawn: (() => Worker) | undefined,
    dataCacheBytes?: number,
  ): void;
  mlnWebSetShaperLoader(loader: () => Promise<unknown>): void;
}

/** Each backend's build, beside the package's scripts. */
const BUILDS: Readonly<Record<Backend, string>> = {
  webgpu: "../webgpu/mln_js.js",
  webgl2: "../gl/mln_js.js",
};

/** The instance's build, once it loads one. */
let loaded: { backend: Backend; build: Promise<Build> } | undefined;

/**
 * Loads the build of `backend`, from `module` or the file beside its
 * bindings, binds it as the native module, and points it at the font-face
 * shaper module that the package ships. Loads once: a later call gets the
 * same build, and fails for another backend.
 */
export async function load(
  backend: Backend,
  module?: WebAssembly.Module | URL | string,
): Promise<Build> {
  if (loaded === undefined) {
    loaded = { backend, build: instantiate(backend, module) };
  } else if (loaded.backend !== backend) {
    throw new Error(
      `the ${loaded.backend} build is loaded already, so the ${backend} one can't be`,
    );
  }
  return loaded.build;
}

async function instantiate(
  backend: Backend,
  module: WebAssembly.Module | URL | string | undefined,
): Promise<Build> {
  const url = new URL(BUILDS[backend], import.meta.url).href;
  const build = (await import(url)) as Build;
  await build.default(module === undefined ? {} : { module_or_path: module });
  // A panic aborts the instance: the hook logs its message first, and leaves
  // it in `mlnPanic` for the tile workers' script.
  build.mlnWebSetPanicHook();
  build.mlnWebSetShaperLoader(async () => {
    const shaper = (await import(
      new URL("../mln_web_shaper.js", import.meta.url).href
    )) as { default(): Promise<unknown> };
    await shaper.default();
    return shaper;
  });
  bind(build.native(), create, MapLibreError);
  // WebAssembly plugin modules load on the instance that a runtime runs on
  // and on each of its tile workers' Web Workers, which this load serves too.
  native.setPluginBridge(
    createPluginBridge(
      (opcode, handle, request, payload) =>
        native.pluginHostCall(opcode, handle, request, payload),
      (commit) => native.pluginHostCommit(commit),
    ),
  );
  return build;
}
