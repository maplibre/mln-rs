// The script of the library's tile worker Web Workers in the browser package
// (`mise run wasm:build`), beside the module's bindings. Sessions multiplex
// over `Worker.postMessage` (no transferred `MessagePort`s): each map sends
// `{session, module, dataCacheBytes}` (with optional `registrySteps`), then
// `[session, frame]` requests and `[session, null]` disconnects, plus `{ping}`
// liveness checks.
//
// A panic aborts the instance, and nothing may call into it after that: the
// Web Worker sends `{fatal: message}` instead.

import init, {
  mlnWebBuildWorkerRegistry,
  mlnWebServeTileWorker,
  mlnWebSetPanicHook,
  mlnWebSetPluginBridge,
  mlnWebTileWorkerMessage,
} from "./mln_wasm.js";
import * as bindings from "./mln_wasm.js";
import { createPluginBridge } from "./plugin_bridge.js";

let ready = null;
let wasmInstance = null;
let dead = false;
const pending = [];

function fatal(error) {
  if (dead) return;
  dead = true;
  pending.length = 0;
  const activeJob = self.mlnActiveJob;
  self.mlnActiveJob = undefined;
  const message = self.mlnPanic ?? String(error);
  postMessage(
    activeJob !== undefined
      ? { fatal: message, activeJob }
      : { fatal: message },
  );
}

addEventListener("error", (event) => fatal(event.error ?? event.message));
addEventListener("unhandledrejection", (event) => fatal(event.reason));

function openSession(wasm, { session, dataCacheBytes, registrySteps }) {
  if (dead) return;
  let registry;
  try {
    if (Array.isArray(registrySteps)) {
      registry = mlnWebBuildWorkerRegistry(
        registrySteps.some((step) => step.kind === "builtins"),
        registrySteps,
      );
    }
    mlnWebServeTileWorker(session, registry, dataCacheBytes);
  } catch (error) {
    fatal(error);
  } finally {
    if (!dead && registry) wasm.mln_handle_dispose(registry, 0);
  }
}

function handleMessage(data) {
  if (dead) return;
  if (Array.isArray(data) || data?.ping !== undefined) {
    mlnWebTileWorkerMessage(data);
  } else if (data?.session !== undefined) {
    openSession(wasmInstance, data);
  }
}

onmessage = ({ data }) => {
  if (dead) {
    postMessage({ fatal: self.mlnPanic ?? "tile worker died" });
    return;
  }
  if (wasmInstance !== null) {
    handleMessage(data);
    return;
  }
  pending.push(data);
  if (ready === null && data?.module) {
    ready = init({ module_or_path: data.module })
      .then((wasm) => {
        if (dead) return;
        mlnWebSetPanicHook();
        mlnWebSetPluginBridge(createPluginBridge(bindings));
        wasmInstance = wasm;
        for (const queued of pending.splice(0)) handleMessage(queued);
      })
      .catch(fatal);
  }
};
