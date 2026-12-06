// Runs the suite in headless Chromium, in a Web Worker of a page that this
// script serves (page.ts), once for each backend of the browser build, after
// `mise run typescript:web-build`:
//
//     node test/web/run.ts --plugin <dynamic_test_plugin.wasm>
//         [--backend webgpu|webgl2] [pattern]
//
// The plugin is the plugin-c crate's dynamic_test_plugin example, built for
// wasm32-unknown-unknown, which the suite loads as a WebAssembly plugin
// module.
//
// The Chromium is the one that examples/web's playwright-core pins
// (`pnpm -C examples/web exec playwright-core install --no-shell
// chromium`), offline, with its collector exposed. On Linux it draws WebGPU
// on the SwiftShader that it bundles, and WebGL2 on ANGLE's Vulkan on it;
// macOS's has no SwiftShader for WebGPU, so there it draws on the GPU. The
// run fails when a test does, or the page or a worker reports an error.

import { execFileSync } from "node:child_process";
import { access, readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import type { AddressInfo } from "node:net";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

/** What the run uses of playwright-core. */
interface Playwright {
  readonly chromium: {
    launch(options: { channel: string; args: string[] }): Promise<Browser>;
  };
}

interface Browser {
  newPage(): Promise<Page>;
  close(): Promise<void>;
}

interface ConsoleMessage {
  type(): string;
  text(): string;
}

interface Page {
  on(event: "console", listener: (message: ConsoleMessage) => void): void;
  on(event: "pageerror", listener: (error: Error) => void): void;
  goto(url: string): Promise<unknown>;
  waitForFunction(
    expression: string,
    argument: undefined,
    options: { timeout: number },
  ): Promise<{ jsonValue(): Promise<unknown> }>;
  close(): Promise<void>;
}

const PACKAGE = fileURLToPath(new URL("../..", import.meta.url));
const { values: options, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    backend: { type: "string", multiple: true },
    plugin: { type: "string" },
  },
});
if (options.plugin === undefined) {
  throw new Error(
    "--plugin names no dynamic_test_plugin.wasm: build the plugin-c crate's example for wasm32-unknown-unknown",
  );
}
const plugin = options.plugin;
// Fails here, rather than as a test's 404.
await access(plugin);
const backends = options.backend ?? ["webgpu", "webgl2"];
const pattern = positionals[0];

// The tests, compiled beside the package's own build.
execFileSync(
  join(PACKAGE, "node_modules/.bin/tsc"),
  ["-p", join(PACKAGE, "tsconfig.web-test.json")],
  { stdio: "inherit" },
);

const TYPES: Readonly<Record<string, string>> = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
};
const PAGE = `<!doctype html>
<meta charset="utf-8">
<link rel="icon" href="data:,">
<script type="module" src="/test/web/page.js"></script>
`;

// The package at /src, as the compiled tests import it, the tests at /test,
// and the test plugin at /plugin.
const server = createServer((request, response) => {
  const path = normalize(new URL(request.url ?? "/", "http://host").pathname);
  const file = path.startsWith("/src/")
    ? join(PACKAGE, "build/web", path.slice("/src/".length))
    : path.startsWith("/test/")
      ? join(PACKAGE, "build/web-test", path)
      : path === "/plugin/dynamic_test_plugin.wasm"
        ? plugin
        : undefined;
  if (path === "/") {
    response.writeHead(200, { "content-type": "text/html" });
    response.end(PAGE);
    return;
  }
  if (file === undefined) {
    console.log(`404 ${path}`);
    response.writeHead(404);
    response.end();
    return;
  }
  readFile(file).then(
    (body) => {
      response.writeHead(200, {
        "content-type": TYPES[extname(file)] ?? "application/octet-stream",
      });
      response.end(body);
    },
    () => {
      console.log(`404 ${path}`);
      response.writeHead(404);
      response.end();
    },
  );
});
await new Promise<void>((resolve) => {
  server.listen(0, "127.0.0.1", resolve);
});
const { port } = server.address() as AddressInfo;

const require = createRequire(join(PACKAGE, "../../examples/web/package.json"));
const { chromium } = require("playwright-core") as Playwright;
// On Linux, ANGLE runs on the SwiftShader too, rather than on the device
// that the Vulkan loader finds, which a machine may lack or a native run's
// VK_DRIVER_FILES may name. Without a device for ANGLE, Chromium's GPU
// process falls back to one that can't hand a WebGPU canvas's frame to a 2D
// context, and crashes when a test reads one.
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
const browser = await chromium.launch({
  channel: "chromium",
  args: [
    ...graphics,
    "--js-flags=--expose-gc",
    "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1",
  ],
});

let failures = 0;
try {
  for (const backend of backends) {
    console.log(`\n# ${backend}\n`);
    const page = await browser.newPage();
    const errors: string[] = [];
    page.on("console", (message) => {
      console.log(message.text());
    });
    page.on("pageerror", (error) => {
      errors.push(String(error.stack ?? error));
    });
    const query = new URLSearchParams({ backend });
    if (pattern !== undefined) {
      query.set("pattern", pattern);
    }
    await page.goto(`http://127.0.0.1:${port}/?${query.toString()}`);
    const handle = await page.waitForFunction("globalThis.result", undefined, {
      timeout: 15 * 60 * 1000,
    });
    const result = (await handle.jsonValue()) as {
      failed: number;
      errors: string[];
    };
    errors.push(...result.errors);
    for (const error of errors) {
      console.log(`error: ${error}`);
    }
    if (result.failed !== 0 || errors.length > 0) {
      failures += 1;
    }
    await page.close();
  }
} finally {
  await browser.close();
  server.close();
}
process.exitCode = failures === 0 ? 0 : 1;
