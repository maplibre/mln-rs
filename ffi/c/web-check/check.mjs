// Loads ffi/c's browser package (`mise run c-web:build <backend>`) in
// headless Chromium and drives its raw C ABI from a module Web Worker (worker.js), as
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
// [<test-plugin.wasm>] [--chromium <path>]. Node 24 with no packages. The
// default Chromium is the build that examples/web's playwright-core pins
// (`pnpm -C examples/web exec playwright-core install --no-shell chromium`):
// keep chromium-1228 below in step with it.

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { parseArgs } from "node:util";
import { deflateSync } from "node:zlib";

const defaultChromium =
  process.platform === "darwin"
    ? path.join(
        process.env.PLAYWRIGHT_BROWSERS_PATH ??
          path.join(homedir(), "Library/Caches/ms-playwright"),
        "chromium-1228",
        process.arch === "arm64" ? "chrome-mac-arm64" : "chrome-mac-x64",
        "Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
      )
    : path.join(
        process.env.PLAYWRIGHT_BROWSERS_PATH ??
          path.join(homedir(), ".cache/ms-playwright"),
        "chromium-1228",
        "chrome-linux64/chrome",
      );

const { values: options, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    chromium: {
      type: "string",
      default: defaultChromium,
    },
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
const mltFixtures = path.resolve(
  here,
  "../../../crates/core/engine/testdata/test/fixtures/map/issue12432",
);
const pmtilesFixtures = path.resolve(
  here,
  "../../../crates/core/engine/testdata/test/fixtures/storage/pmtiles",
);
const wasmFetches = [];
const fontFetches = [];

function makeDemPng() {
  const width = 16;
  const height = 16;
  const raw = Buffer.alloc(height * (1 + width * 3));
  for (let y = 0; y < height; y++) {
    const row = y * (1 + width * 3);
    raw[row] = 0;
    for (let x = 0; x < width; x++) {
      // Terrarium encoding: height = (R * 256 + G + B / 256) - 32768.
      // Ramp from 0 m to 3000 m across x so hillshade has a clear slope and
      // color-relief spans distinct elevation stops.
      const v = Math.round((32768 + (x * 3000) / (width - 1)) * 256);
      raw[row + 1 + x * 3] = (v >> 16) & 0xff;
      raw[row + 2 + x * 3] = (v >> 8) & 0xff;
      raw[row + 3 + x * 3] = v & 0xff;
    }
  }
  const crcTable = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    crcTable[n] = c >>> 0;
  }
  const crc32 = (buf) => {
    let c = 0xffffffff;
    for (const byte of buf) c = crcTable[(c ^ byte) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
  };
  const chunk = (type, data) => {
    const head = Buffer.alloc(8);
    head.writeUInt32BE(data.length, 0);
    head.write(type, 4, 4, "ascii");
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0);
    return Buffer.concat([head, data, crc]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 2; // RGB
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}
const demPng = makeDemPng();

const types = {
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".html": "text/html",
  ".ttf": "font/ttf",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
  ".mlt": "application/vnd.maplibre-tile",
  ".pmtiles": "application/octet-stream",
};
const server = createServer(async (request, response) => {
  const url = new URL(request.url, "http://localhost");
  if (url.pathname === "/__wasm_fetches") {
    response.writeHead(200, { "content-type": "application/json" });
    response.end(JSON.stringify({ wasm: wasmFetches, fonts: fontFetches }));
    return;
  }
  if (/^\/pkg\/(?:mln_web_|split_|chunk_).*\.wasm$/.test(url.pathname)) {
    wasmFetches.push(path.basename(url.pathname));
  }
  if (url.pathname.startsWith("/fonts/")) {
    fontFetches.push(path.basename(url.pathname));
  }
  if (url.pathname === "/tiles/dem.png") {
    response.writeHead(200, { "content-type": "image/png" });
    response.end(demPng);
    return;
  }
  const file =
    url.pathname === "/test-plugin.wasm"
      ? testPluginWasm
      : url.pathname.startsWith("/fonts/")
        ? path.join(fontFixtures, path.basename(url.pathname))
        : url.pathname.startsWith("/tiles/")
          ? path.join(mltFixtures, path.basename(url.pathname))
          : url.pathname.startsWith("/pmtiles/")
            ? path.join(pmtilesFixtures, path.basename(url.pathname))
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
    const contentType = types[path.extname(file)] ?? "application/octet-stream";
    const range = request.headers.range;
    if (range) {
      const match = /^bytes=(\d+)-(\d*)$/.exec(range);
      if (match) {
        const start = Number(match[1]);
        const end = match[2]
          ? Math.min(Number(match[2]), body.length - 1)
          : body.length - 1;
        const slice = body.subarray(start, end + 1);
        response.writeHead(206, {
          "content-type": contentType,
          "content-length": slice.length,
          "content-range": `bytes ${start}-${end}/${body.length}`,
          "accept-ranges": "bytes",
        });
        response.end(slice);
        return;
      }
    }
    response.writeHead(200, {
      "content-type": contentType,
      "accept-ranges": "bytes",
    });
    response.end(body);
  } catch {
    response.writeHead(404);
    response.end();
  }
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;

const profile = await mkdtemp(path.join(tmpdir(), "mln-c-web-check-"));
const gpuArgs =
  process.platform === "linux"
    ? [
        "--enable-unsafe-webgpu",
        "--enable-features=Vulkan",
        "--use-angle=vulkan",
        "--use-vulkan=swiftshader",
        "--use-webgpu-adapter=swiftshader",
      ]
    : [
        "--enable-unsafe-webgpu",
        "--ignore-gpu-blocklist",
        "--use-mock-keychain",
        "--password-store=basic",
      ];
const chromium = spawn(
  options.chromium,
  [
    "--headless=new",
    "--no-sandbox",
    "--no-first-run",
    "--disable-dev-shm-usage",
    ...gpuArgs,
    "--remote-debugging-port=0",
    `--user-data-dir=${profile}`,
    "about:blank",
  ],
  { stdio: ["ignore", "ignore", "pipe"] },
);
const exited = new Promise((resolve) => chromium.on("exit", resolve));
let log = "";
const endpoint = await new Promise((resolve, reject) => {
  chromium.stderr.on("data", (chunk) => {
    log += chunk;
    const match = /DevTools listening on (ws:\/\/\S+)/.exec(log);
    if (match) resolve(match[1]);
  });
  exited.then((code) =>
    reject(new Error(`chromium exited with ${code}\n${log}`)),
  );
});
const socket = new WebSocket(endpoint);
await new Promise((resolve, reject) => {
  socket.onopen = resolve;
  socket.onerror = reject;
});
let next = 1;
const pending = new Map();
const errors = [];
const sessions = new Set();
const send = (method, params = {}, sessionId = undefined) =>
  new Promise((resolve, reject) => {
    const id = next++;
    pending.set(id, { resolve, reject });
    socket.send(JSON.stringify({ id, method, params, sessionId }));
  });
const text = (args) =>
  args.map((arg) => arg.value ?? arg.description).join(" ");
socket.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.id !== undefined) {
    const entry = pending.get(message.id);
    pending.delete(message.id);
    if (message.error) entry.reject(new Error(JSON.stringify(message.error)));
    else entry.resolve(message.result);
    return;
  }
  if (message.method === "Target.attachedToTarget") {
    const worker = message.params.sessionId;
    sessions.add(worker);
    send(
      "Target.setAutoAttach",
      { autoAttach: true, waitForDebuggerOnStart: false, flatten: true },
      worker,
    )
      .then(() => send("Runtime.enable", {}, worker))
      .then(() => send("Runtime.runIfWaitingForDebugger", {}, worker))
      .catch((error) => errors.push(`attaching to a worker: ${error.message}`));
  } else if (message.method === "Runtime.consoleAPICalled") {
    if (process.env.MLN_WEB_CHECK_LOG) console.error(text(message.params.args));
    if (message.params.type === "error") errors.push(text(message.params.args));
  } else if (message.method === "Runtime.exceptionThrown") {
    const details = message.params.exceptionDetails;
    errors.push(details.exception?.description ?? details.text);
  }
};

let failed = false;
try {
  for (const driver of ["core", "caller"]) {
    wasmFetches.length = 0;
    fontFetches.length = 0;
    const { targetId } = await send("Target.createTarget", {
      url: "about:blank",
    });
    const { sessionId } = await send("Target.attachToTarget", {
      targetId,
      flatten: true,
    });
    await send(
      "Target.setAutoAttach",
      { autoAttach: true, waitForDebuggerOnStart: false, flatten: true },
      sessionId,
    );
    await send("Runtime.enable", {}, sessionId);
    await send(
      "Page.navigate",
      {
        url: `${origin}/index.html?pkg=/pkg&backend=${backend}&driver=${driver}`,
      },
      sessionId,
    );
    let result;
    for (const deadline = Date.now() + 120000; Date.now() < deadline;) {
      const evaluated = await send(
        "Runtime.evaluate",
        {
          expression: "window.result",
          awaitPromise: true,
          returnByValue: true,
        },
        sessionId,
      );
      result = evaluated.result.value;
      if (result !== undefined) break;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    const label = `${backend}, ${driver} driver`;
    console.log(`${label}: ${JSON.stringify(result)}`);
    if (!result?.ok) failed = true;
    else if (result.spawned === 0) {
      console.log(`${label}: the library started no tile worker`);
      failed = true;
    }
    if (errors.length) {
      console.log(
        `${label}: errors in the page or its workers:\n  ${errors.join("\n  ")}`,
      );
      errors.length = 0;
      failed = true;
    }
    await send("Target.closeTarget", { targetId });
  }
} finally {
  socket.close();
  chromium.kill();
  await exited;
  server.close();
  await rm(profile, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failed ? 1 : 0);
