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
import { gzipSync } from "node:zlib";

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
const pmtilesFixtures = path.resolve(
  here,
  "../../../crates/core/engine/testdata/test/fixtures/storage/pmtiles",
);
const wasmFetches = [];
const fontFetches = [];

function varint(value) {
  const out = [];
  let v = BigInt(value);
  while (v >= 0x80n) {
    out.push(Number((v & 0x7fn) | 0x80n));
    v >>= 7n;
  }
  out.push(Number(v));
  return out;
}

function pbBytes(field, bytes) {
  return [...varint((field << 3) | 2), ...varint(bytes.length), ...bytes];
}

function pbVarint(field, value) {
  return [...varint((field << 3) | 0), ...varint(value)];
}

/**
 * Builds a minimal PMTiles v3 archive with gzip-compressed internal metadata/
 * directory and a gzip-compressed z0/0/0 MVT tile containing a full-tile
 * polygon in layer `box`.
 */
function buildGzipMvtPmtiles() {
  const zz = (n) => (n << 1) ^ (n >> 31);
  // MoveTo(0, 0), LineTo(4096, 0), LineTo(0, 4096), LineTo(-4096, 0), ClosePath
  const geom = [
    9,
    zz(0),
    zz(0),
    26,
    zz(4096),
    zz(0),
    zz(0),
    zz(4096),
    zz(-4096),
    zz(0),
    15,
  ].flatMap(varint);
  const feature = [...pbVarint(3, 3), ...pbBytes(4, geom)];
  const layer = [
    ...pbVarint(15, 2),
    ...pbBytes(1, Buffer.from("box")),
    ...pbBytes(2, feature),
    ...pbVarint(5, 4096),
  ];
  const mvtTile = Buffer.from(pbBytes(3, layer));
  const tileGz = gzipSync(mvtTile);
  const metadataGz = gzipSync(
    Buffer.from(JSON.stringify({ vector_layers: [{ id: "box" }] })),
  );
  // 1-entry root directory: tile_id=0, run_length=1, length=tileGz.length, offset=0 (+1 encoded)
  const rootDirRaw = Buffer.from([
    ...varint(1),
    ...varint(0),
    ...varint(1),
    ...varint(tileGz.length),
    ...varint(1),
  ]);
  const rootDirGz = gzipSync(rootDirRaw);

  const header = Buffer.alloc(127);
  header.write("PMTiles", 0, "ascii");
  header[7] = 3;
  const rootOff = 127n;
  const metaOff = rootOff + BigInt(rootDirGz.length);
  const tileOff = metaOff + BigInt(metadataGz.length);
  header.writeBigUInt64LE(rootOff, 8);
  header.writeBigUInt64LE(BigInt(rootDirGz.length), 16);
  header.writeBigUInt64LE(metaOff, 24);
  header.writeBigUInt64LE(BigInt(metadataGz.length), 32);
  header.writeBigUInt64LE(0n, 40);
  header.writeBigUInt64LE(0n, 48);
  header.writeBigUInt64LE(tileOff, 56);
  header.writeBigUInt64LE(BigInt(tileGz.length), 64);
  header.writeBigUInt64LE(1n, 72);
  header.writeBigUInt64LE(1n, 80);
  header.writeBigUInt64LE(1n, 88);
  header[96] = 1; // clustered
  header[97] = 2; // internal_compression = gzip
  header[98] = 2; // tile_compression = gzip
  header[99] = 1; // tile_type = mvt
  header[100] = 0; // min_zoom
  header[101] = 0; // max_zoom
  header.writeInt32LE(-1800000000, 102);
  header.writeInt32LE(-850000000, 106);
  header.writeInt32LE(1800000000, 110);
  header.writeInt32LE(850000000, 114);
  header[118] = 0; // center_zoom
  header.writeInt32LE(0, 119);
  header.writeInt32LE(0, 123);
  return Buffer.concat([header, rootDirGz, metadataGz, tileGz]);
}

const gzipMvtPmtiles = buildGzipMvtPmtiles();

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
  const contentType =
    types[path.extname(url.pathname)] ?? "application/octet-stream";
  const sendBody = (body) => {
    const rangeHeader = request.headers.range;
    if (rangeHeader) {
      const match = /^bytes=(\d+)-(\d*)$/.exec(rangeHeader);
      if (!match) {
        response.writeHead(416, { "content-range": `bytes */${body.length}` });
        response.end();
        return;
      }
      const start = Number(match[1]);
      const end = match[2]
        ? Math.min(Number(match[2]), body.length - 1)
        : body.length - 1;
      if (start >= body.length || start > end) {
        response.writeHead(416, { "content-range": `bytes */${body.length}` });
        response.end();
        return;
      }
      const slice = body.subarray(start, end + 1);
      response.writeHead(206, {
        "accept-ranges": "bytes",
        "content-type": contentType,
        "content-length": String(slice.length),
        "content-range": `bytes ${start}-${end}/${body.length}`,
      });
      response.end(slice);
      return;
    }
    response.writeHead(200, {
      "accept-ranges": "bytes",
      "content-type": contentType,
      "content-length": String(body.length),
    });
    response.end(body);
  };
  if (url.pathname === "/pmtiles/gzip-mvt.pmtiles") {
    sendBody(gzipMvtPmtiles);
    return;
  }
  const file =
    url.pathname === "/test-plugin.wasm"
      ? testPluginWasm
      : url.pathname.startsWith("/pmtiles/")
        ? path.join(pmtilesFixtures, path.basename(url.pathname))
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
    sendBody(await readFile(file));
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
