// Runs the suite in a Web Worker, where a browser's app runs the library:
// test/web/page.ts starts it, with the backend and the pattern in its URL's
// query, and it posts how many tests failed once they have run.

import { init } from "../../src/browser.ts";
import "../suites.ts";
import { install } from "../host.ts";
import { runSuite } from "../suite.ts";

const query = new URL(self.location.href).searchParams;
const backend = query.get("backend") === "webgl2" ? "webgl2" : "webgpu";
const pattern = query.get("pattern");

await init({ backend });
// Chromium exposes its collector with --js-flags=--expose-gc, as the runner
// launches it.
const gc = (globalThis as { gc?: () => void }).gc;
install({
  name: "browser",
  canvas: (width, height) => new OffscreenCanvas(width, height),
  // The runner serves the test plugin beside the suite.
  webPlugin: async () =>
    WebAssembly.compileStreaming(
      fetch(new URL("/plugin/dynamic_test_plugin.wasm", self.location.href)),
    ),
  ...(gc === undefined ? {} : { collect: gc }),
});
const failed = await runSuite(
  pattern === null ? undefined : new RegExp(pattern),
);
postMessage({ failed });
