// Loads ffi/c's browser package (`mise run c-web:build <backend>`) in
// a headless browser and drives its raw C ABI from a module Web Worker (worker.js), as
// a JavaScript host does: a runtime, a map whose GeoJSON layer the tile
// workers lay out, and sessions one after another, each on a new
// OffscreenCanvas and a device of its own, that render until the canvas
// shows the layer and then end, once with the sessions on a core worker and
// once driven by the worker's own services. With WebGL2, a session also
// loses its context, and a session attached to the same canvas while the
// context is lost renders once the browser restores it. Fails when a canvas
// never shows the layer or a session fails, unless it lost its context, or
// the library starts no tile worker, or the page or a worker logs an error.
//
// Usage: node ffi/c/web-check/check.mjs <package dir> <backend>
// [<test-plugin.wasm>] [--browser <name>] [--baseline] [--executable <path>],
// the browser as for examples/web/check/check.mjs, whose Playwright launches
// it.

import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import path from "node:path";
import { parseArgs } from "node:util";

import { launch } from "../../../examples/web/check/browser.mjs";

const { values: options, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    browser: { type: "string", default: "chromium" },
    baseline: { type: "boolean", default: false },
    executable: { type: "string" },
  },
});
const [pkg, backend, testPluginWasm] = positionals;
if (!pkg || !backend)
  throw new Error(
    "usage: check.mjs <package dir> <backend> [test-plugin.wasm]",
  );
const here = import.meta.dirname;
const fontFixtures = path.resolve(
  here,
  "../../../crates/core/engine/tests/fixtures",
);
const wasmFetches = [];
const fontFetches = [];

const types = {
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".html": "text/html",
  ".ttf": "font/ttf",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
};
const server = createServer(async (request, response) => {
  const url = new URL(request.url, "http://localhost");
  if (url.pathname === "/__wasm_fetches") {
    response.writeHead(200, { "content-type": "application/json" });
    response.end(JSON.stringify({ wasm: wasmFetches, fonts: fontFetches }));
    return;
  }
  if (/^\/pkg\/mln_web_.*\.wasm$/.test(url.pathname)) {
    wasmFetches.push(path.basename(url.pathname));
  }
  if (url.pathname.startsWith("/fonts/")) {
    fontFetches.push(path.basename(url.pathname));
  }
  const file =
    url.pathname === "/test-plugin.wasm"
      ? testPluginWasm
      : url.pathname.startsWith("/fonts/")
        ? path.join(fontFixtures, path.basename(url.pathname))
        : url.pathname.startsWith("/pkg/")
          ? path.join(pkg, url.pathname.slice("/pkg/".length))
          : path.join(here, url.pathname.slice(1) || "index.html");
  if (!file) {
    response.writeHead(404);
    response.end();
    return;
  }
  try {
    const body = await readFile(file);
    response.writeHead(200, {
      "content-type": types[path.extname(file)] ?? "application/octet-stream",
    });
    response.end(body);
  } catch {
    response.writeHead(404);
    response.end();
  }
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;

const browser = await launch({
  ...options,
  onGpu: process.platform !== "linux",
});
console.log(browser.name);
let failed = false;
try {
  for (const driver of ["core", "caller"]) {
    wasmFetches.length = 0;
    fontFetches.length = 0;
    const session = await browser.open(
      `${origin}/index.html?pkg=/pkg&backend=${backend}&driver=${driver}`,
    );
    const result = await session.evaluate(
      `Promise.race([
        window.result,
        new Promise((resolve) => setTimeout(() => resolve({ ok: false, error: 'no result after 120 s' }), 120000)),
      ])`,
    );
    const label = `${backend}, ${driver} driver`;
    console.log(`${label}: ${JSON.stringify(result)}`);
    if (!result.ok) failed = true;
    else if (result.spawned === 0) {
      console.log(`${label}: the library started no tile worker`);
      failed = true;
    }
    if (session.errors.length) {
      console.log(
        `${label}: errors in the page or its workers:\n  ${session.errors.join("\n  ")}`,
      );
      failed = true;
    }
    await session.close();
  }
} finally {
  await browser.close();
  server.close();
}
process.exit(failed ? 1 : 0);
