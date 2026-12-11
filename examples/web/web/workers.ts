// The tile workers' Web Workers (tile-worker.ts), which the page starts for
// the map's Web Worker (main.ts) and for the style picker's previews'
// (picker.ts).

import type { Backend, StartTileWorker } from "./protocol.ts";

/**
 * A tile workers' Web Worker on `backend`'s build of the module. It loads its
 * script at once, and waits for `startTileWorker`.
 */
export function tileWorker(backend: Backend): Worker {
  return backend === "webgl2"
    ? new Worker(new URL("./worker-webgl.ts", import.meta.url), {
        type: "module",
      })
    : new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
}

/**
 * Starts `worker` on `module`. Returns its control port, for the Web Worker
 * whose maps it serves. `panic` is a message to panic with once its instance
 * starts, for check/check.mjs.
 */
export function startTileWorker(
  worker: Worker,
  module: WebAssembly.Module,
  panic?: string,
): MessagePort {
  const channel = new MessageChannel();
  const start: StartTileWorker = { module, control: channel.port2, panic };
  worker.postMessage(start, [channel.port2]);
  return channel.port1;
}

/**
 * Pings a Web Worker over a one-shot MessageChannel and resolves `false` only
 * on silence (e.g., after iOS Safari preempts background workers).
 */
export function pingWorker(worker: Worker, timeoutMs = 500): Promise<boolean> {
  const { port1, port2 } = new MessageChannel();
  return new Promise((resolve) => {
    let settled = false;
    const finish = (alive: boolean) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      port1.onmessage = null;
      port1.close();
      resolve(alive);
    };
    const timer = setTimeout(() => finish(false), timeoutMs);
    port1.onmessage = () => finish(true);
    try {
      worker.postMessage({ type: "ping", ping: port2 }, [port2]);
    } catch {
      finish(false);
    }
  });
}

/**
 * Watches `document` `visibilitychange` for an owner Web Worker and its
 * page-owned tile workers, replacing silent tile workers in place and invoking
 * `onOwnerLost` if the owner worker itself was terminated. Returns an
 * unsubscribe function.
 */
export function watchWorkers(options: {
  backend: Backend;
  owner: Worker;
  tileWorkers: Worker[];
  getModule: () => WebAssembly.Module | null;
  isActive: () => boolean;
  onOwnerLost: () => void;
  onTileWorkerReplaced: (index: number, control: MessagePort) => void;
  onTileWorkersChanged: () => void;
}): () => void {
  let generation = 0;
  const check = () => {
    const module = options.getModule();
    if (!options.isActive() || module === null) return;
    const gen = ++generation;
    const current = () =>
      gen === generation &&
      options.isActive() &&
      document.visibilityState === "visible";
    void (async () => {
      const snapshot = options.tileWorkers.slice();
      const [ownerAlive, ...tilesAlive] = await Promise.all([
        pingWorker(options.owner),
        ...snapshot.map((tw) => pingWorker(tw)),
      ]);
      if (!current()) return;
      if (!ownerAlive) {
        // Confirm with a longer timeout before reloading/stopping in case a
        // live owner was busy rendering a heavy frame on foreground resume.
        const confirmed = await pingWorker(options.owner, 1500);
        if (!current()) return;
        if (!confirmed) {
          options.onOwnerLost();
          return;
        }
      }
      let replaced = false;
      for (let i = 0; i < snapshot.length; i++) {
        if (tilesAlive[i] || options.tileWorkers[i] !== snapshot[i]) continue;
        snapshot[i]?.terminate();
        const fresh = tileWorker(options.backend);
        options.tileWorkers[i] = fresh;
        options.onTileWorkerReplaced(i, startTileWorker(fresh, module));
        replaced = true;
      }
      if (replaced) options.onTileWorkersChanged();
    })();
  };
  const onVisibilityChange = () => {
    if (document.visibilityState === "visible") check();
    else generation++;
  };
  document.addEventListener("visibilitychange", onVisibilityChange);
  return () =>
    document.removeEventListener("visibilitychange", onVisibilityChange);
}
