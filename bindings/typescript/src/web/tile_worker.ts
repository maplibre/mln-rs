// The script of the library's tile workers' Web Workers, which
// `init()` starts, each named for the backend whose build it loads. Each
// message is `{ module, port }` from a map's instance: the first loads the
// instance's module, and each port gets tile workers of its own.
//
// A panic aborts the instance, and nothing may call into it after that: the
// Web Worker sends `{ fatal: message }` over each port instead.

import { native } from "../runtime/native.ts";
import { type Backend, load } from "./module.ts";

interface Connect {
  readonly module: WebAssembly.Module;
  readonly port: MessagePort;
}

const backend = self.name as Backend;
const ports: MessagePort[] = [];
let ready: Promise<unknown> | undefined;
let dead = false;

function fatal(error: unknown): void {
  if (dead) {
    return;
  }
  dead = true;
  const panic = (globalThis as { mlnPanic?: unknown }).mlnPanic;
  for (const port of ports) {
    port.postMessage({ fatal: String(panic ?? error) });
  }
}

addEventListener("error", (event) => {
  fatal(event.error ?? event.message);
});
addEventListener("unhandledrejection", (event) => {
  fatal(event.reason);
});
addEventListener("message", (event: MessageEvent<Connect>) => {
  const { module, port } = event.data;
  ports.push(port);
  ready ??= load(backend, module);
  ready.then(() => {
    if (dead) {
      return;
    }
    try {
      native.serveTileWorker(port);
    } catch (error) {
      fatal(error);
    }
  }, fatal);
});
