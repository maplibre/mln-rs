// Opens the built page (dist/) in headless Chromium, once per backend, and
// checks that the map draws its style on the canvas:
//
//     node check/smoke.ts [--backend webgpu|webgl2] [--screenshot <file>]
//
// The run is offline: the default style's URL answers with a style of one
// background color, and every other request off this machine fails. The
// Chromium is the one that playwright-core pins (`pnpm exec playwright-core
// install --no-shell chromium`). On Linux it draws WebGPU on the SwiftShader
// that it bundles, and WebGL2 on ANGLE over it; on macOS it draws on the GPU.
// The run fails when the page or its worker reports an error, or the canvas
// doesn't show the color.

import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { inflateSync } from "node:zlib";

import { chromium, type Page } from "playwright-core";

import catalog from "../../styles.json" with { type: "json" };

const DIST = fileURLToPath(new URL("../dist", import.meta.url));
const { values: options } = parseArgs({
  options: {
    backend: { type: "string", multiple: true },
    screenshot: { type: "string" },
  },
});
const backends = options.backend ?? ["webgpu", "webgl2"];

/** The color that the map draws, which the canvas's center shows. */
const COLOR: readonly [number, number, number] = [0x2a, 0x6f, 0x97];
const STYLE = {
  version: 8,
  sources: {},
  layers: [
    {
      id: "background",
      type: "background",
      paint: { "background-color": `rgb(${COLOR.join(", ")})` },
    },
  ],
};
const defaultStyle = catalog.styles.find(
  (style) => style.key === catalog.default,
);
if (defaultStyle?.url === undefined) {
  throw new Error("the default style of examples/styles.json has no URL");
}

const TYPES: Readonly<Record<string, string>> = {
  ".html": "text/html",
  ".css": "text/css",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
};

const server = createServer((request, response) => {
  const path = normalize(new URL(request.url ?? "/", "http://host").pathname);
  const file = join(DIST, path === "/" ? "index.html" : path);
  readFile(file).then(
    (body) => {
      response.writeHead(200, {
        "content-type": TYPES[extname(file)] ?? "application/octet-stream",
      });
      response.end(body);
    },
    () => {
      response.writeHead(404);
      response.end();
    },
  );
});
await new Promise<void>((resolve) => {
  server.listen(0, "127.0.0.1", resolve);
});
const { port } = server.address() as AddressInfo;
const origin = `http://127.0.0.1:${port}`;

const graphics =
  process.platform === "darwin"
    ? ["--enable-unsafe-webgpu", "--ignore-gpu-blocklist"]
    : [
        "--enable-unsafe-webgpu",
        "--enable-features=Vulkan",
        "--use-angle=swiftshader",
        "--use-vulkan=swiftshader",
        "--use-webgpu-adapter=swiftshader",
      ];
const browser = await chromium.launch({ channel: "chromium", args: graphics });
const context = await browser.newContext({
  viewport: { width: 800, height: 600 },
});
// Requests from the page and its workers: the default style is the one
// above, and nothing else leaves this machine.
await context.route("**/*", async (route) => {
  const url = route.request().url();
  if (url === defaultStyle.url) {
    await route.fulfill({ json: STYLE });
  } else if (url.startsWith(origin)) {
    await route.continue();
  } else {
    await route.abort("internetdisconnected");
  }
});

/** The color of the pixel at (`x`, `y`) of a screenshot of the page. */
async function pixelAt(
  page: Page,
  x: number,
  y: number,
): Promise<[number, number, number]> {
  const image = await page.screenshot({
    clip: { x, y, width: 1, height: 1 },
    type: "png",
  });
  // A PNG of one pixel: its one row, after the row's filter byte, is the
  // pixel as it is, whatever the filter.
  const data: Buffer[] = [];
  for (let offset = 8; offset < image.length;) {
    const length = image.readUInt32BE(offset);
    const type = image.toString("latin1", offset + 4, offset + 8);
    if (type === "IDAT") {
      data.push(image.subarray(offset + 8, offset + 8 + length));
    }
    offset += 12 + length;
  }
  const row = inflateSync(Buffer.concat(data));
  return [row[1]!, row[2]!, row[3]!];
}

function near(actual: readonly number[], expected: readonly number[]): boolean {
  return actual.every((value, i) => Math.abs(value - expected[i]!) <= 6);
}

let failures = 0;
try {
  for (const backend of backends) {
    const page = await context.newPage();
    const errors: string[] = [];
    page.on("console", (message) => {
      console.log(`[${backend}] ${message.text()}`);
      if (message.type() === "error") errors.push(message.text());
    });
    page.on("pageerror", (error) => errors.push(String(error.stack ?? error)));
    await page.goto(`${origin}/?backend=${backend}`);
    let color: [number, number, number] = [0, 0, 0];
    try {
      // The page's scripts mark the root element with the backend once the
      // map is on the canvas, and with the style once it loads.
      await page.waitForFunction(
        `document.documentElement.dataset.loaded !== undefined ||
          document.querySelector("#status[data-kind=error]") !== null`,
        undefined,
        { timeout: 60_000 },
      );
      const drawn = await page.evaluate(
        "document.documentElement.dataset.backend",
      );
      if (drawn !== backend) errors.push(`the page drew with ${drawn}`);
      // The first frames can show the canvas before the style draws.
      for (let attempt = 0; attempt < 50; attempt++) {
        color = await pixelAt(page, 600, 400);
        if (near(color, COLOR)) break;
        await page.waitForTimeout(100);
      }
      if (!near(color, COLOR)) {
        errors.push(`the canvas shows rgb(${color.join(", ")})`);
      }
      if (options.screenshot !== undefined) {
        const [name, extension] = options.screenshot.split(/(?=\.[^.]+$)/);
        await page.screenshot({ path: `${name}-${backend}${extension ?? ""}` });
      }
    } catch (error) {
      errors.push(String(error));
    }
    const status = await page.locator("#status").textContent();
    for (const error of errors) console.log(`[${backend}] error: ${error}`);
    if (errors.length > 0) {
      console.log(`[${backend}] failed; the page's status: ${status?.trim()}`);
      failures += 1;
    } else {
      console.log(`[${backend}] the map drew rgb(${color.join(", ")})`);
    }
    await page.close();
  }
} finally {
  await browser.close();
  server.close();
}
process.exitCode = failures === 0 ? 0 : 1;
