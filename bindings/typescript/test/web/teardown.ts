// A Web Worker that the page terminates with the library live: a runtime, a
// map whose style is loading, a stream whose consumer waits, a signal, and a
// pending promise. It posts once they are.

import { init, log, Runtime, Signal } from "../../src/browser.ts";

const query = new URL(self.location.href).searchParams;
await init({
  backend: query.get("backend") === "webgl2" ? "webgl2" : "webgpu",
});

const messages = log.messages({ platformSeverities: 0 });
void messages.next();
const signal = new Signal();
void signal.next();
const runtime = new Runtime();
const map = await runtime.createMap({
  initialExtent: { width: 64, height: 64, scaleFactor: 1 },
  mapMode: "continuous",
});
void map.setStyleJson({ version: 8, sources: {}, layers: [] });
void runtime.clearEventHandler();
postMessage("live");
