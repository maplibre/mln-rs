// The script of the library's tile workers' Web Workers, which
// `init()` starts, each named for the backend whose build it loads. Each
// message is `{ module, port, dataCacheBytes, registrySteps? }` from a map's
// instance: the first loads the instance's module, and each port gets tile
// workers of its own, whose data caches take `dataCacheBytes`, and which lay
// out with a registry that the module builds by the steps that built the
// map's, or the default registry without them. The module posts
// `{ setupError }` over a port whose steps fail, and closes it; the map's
// instance posts `null` over a port it's done with.
//
// A panic aborts the instance, and nothing may call into it after that: the
// Web Worker sends `{ fatal: message }` over each port instead.

import { native } from "../runtime/native.ts";
import { type Backend, load } from "./module.ts";

interface Connect {
  readonly module: WebAssembly.Module;
  readonly port: MessagePort;
  readonly dataCacheBytes?: number;
  readonly registrySteps?: readonly object[];
}

const backend = self.name as Backend;
/** The ports that the Web Worker serves, which a fatal message goes to. */
const ports = new Set<MessagePort>();
let ready: Promise<unknown> | undefined;
let dead = false;

function panic(error: unknown): string {
  const message = (globalThis as { mlnPanic?: unknown }).mlnPanic;
  return String(message ?? error);
}

function fatal(error: unknown): void {
  if (dead) {
    return;
  }
  dead = true;
  for (const port of ports) {
    port.postMessage({ fatal: panic(error) });
  }
  ports.clear();
}

addEventListener("error", (event) => {
  fatal(event.error ?? event.message);
});
addEventListener("unhandledrejection", (event) => {
  fatal(event.reason);
});
addEventListener("message", (event: MessageEvent<Connect>) => {
  const { module, port, dataCacheBytes, registrySteps } = event.data;
  if (dead) {
    port.postMessage({ fatal: panic("the tile worker died") });
    port.close();
    return;
  }
  ports.add(port);
  // The module takes the port's messages once it serves it, and this
  // listener sees them too: the map's `null` ends the port.
  const closed = (message: MessageEvent): void => {
    if (message.data === null) {
      ports.delete(port);
      port.removeEventListener("message", closed);
    }
  };
  port.addEventListener("message", closed);
  ready ??= load(backend, module);
  ready.then(() => {
    if (dead) {
      return;
    }
    try {
      if (!native.serveTileWorker(port, registrySteps, dataCacheBytes)) {
        ports.delete(port);
        port.removeEventListener("message", closed);
      }
    } catch (error) {
      fatal(error);
    }
  }, fatal);
});
