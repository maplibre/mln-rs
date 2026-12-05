// The script of the library's tile worker Web Workers in the browser package
// (`mise run c-web:build`), beside the module's bindings. Each message is
// `{module, port}` (or `{module, port, plugins}` when the runtime loaded
// WebAssembly plugins) from a map's instance: the first instantiates the
// module, and each port gets tile workers of its own.
//
// A panic aborts the instance, and nothing may call into it after that: the
// Web Worker sends {fatal: message} over each port instead.

import init, {
  mlnWebServeTileWorker,
  mlnWebSetPluginBridge,
} from "./maplibre_native_c.js";
import * as bindings from "./maplibre_native_c.js";
import { createPluginBridge, loadWebPlugin } from "./plugin_bridge.js";

const DIAGNOSTIC_SIZE = 4 + 4096;
const decoder = new TextDecoder();

const ports = [];
let ready = null;
let dead = false;

function fatal(error) {
  if (dead) return;
  dead = true;
  for (const port of ports)
    port.postMessage({ fatal: self.mlnPanic ?? String(error) });
}

addEventListener("error", (event) => fatal(event.error ?? event.message));
addEventListener("unhandledrejection", (event) => fatal(event.reason));

function buildPluginRegistry(wasm, plugins) {
  let outHandle = 0;
  let diagnostic = 0;
  let builder = 0n;
  try {
    outHandle = wasm.mln_web_alloc(8, 8) >>> 0;
    diagnostic = wasm.mln_web_alloc(DIAGNOSTIC_SIZE, 4) >>> 0;
    if (outHandle === 0 || diagnostic === 0) {
      throw new Error("tile worker mln_web_alloc failed");
    }

    const prepare = () => {
      new DataView(wasm.memory.buffer).setUint32(
        diagnostic,
        DIAGNOSTIC_SIZE,
        true,
      );
      return diagnostic;
    };
    const check = (status, what) => {
      if (status === 0) return;
      const bytes = new Uint8Array(
        wasm.memory.buffer,
        diagnostic + 4,
        DIAGNOSTIC_SIZE - 4,
      );
      const nul = bytes.indexOf(0);
      const message = decoder.decode(
        nul === -1 ? bytes : bytes.subarray(0, nul),
      );
      throw new Error(`${what} failed with status ${status}: ${message}`);
    };

    new DataView(wasm.memory.buffer).setBigUint64(outHandle, 0n, true);
    check(
      wasm.mln_registry_builder_create(outHandle, prepare()),
      "tile worker mln_registry_builder_create",
    );
    builder = new DataView(wasm.memory.buffer).getBigUint64(outHandle, true);

    check(
      wasm.mln_registry_builder_register_builtins(builder, prepare()),
      "tile worker mln_registry_builder_register_builtins",
    );
    for (const plugin of plugins) {
      check(
        loadWebPlugin(
          bindings,
          wasm,
          builder,
          plugin.module,
          plugin.config,
          prepare(),
        ),
        "tile worker mln_registry_builder_load_plugin",
      );
    }

    new DataView(wasm.memory.buffer).setBigUint64(outHandle, 0n, true);
    check(
      wasm.mln_registry_builder_build(builder, outHandle, prepare()),
      "tile worker mln_registry_builder_build",
    );
    return new DataView(wasm.memory.buffer).getBigUint64(outHandle, true);
  } finally {
    if (builder !== 0n) wasm.mln_registry_builder_release(builder);
    if (diagnostic !== 0) wasm.mln_web_free(diagnostic, DIAGNOSTIC_SIZE, 4);
    if (outHandle !== 0) wasm.mln_web_free(outHandle, 8, 8);
  }
}

onmessage = ({ data }) => {
  ports.push(data.port);
  ready ??= init({ module_or_path: data.module }).then((wasm) => {
    mlnWebSetPluginBridge(createPluginBridge(bindings));
    return wasm;
  });
  ready.then((wasm) => {
    if (dead) return;
    try {
      if (!data.plugins || data.plugins.length === 0) {
        mlnWebServeTileWorker(data.port);
        return;
      }
      const registry = buildPluginRegistry(wasm, data.plugins);
      try {
        mlnWebServeTileWorker(data.port, registry);
      } finally {
        wasm.mln_registry_release(registry);
      }
    } catch (error) {
      fatal(error);
    }
  }, fatal);
};
