// Plugins that a registry builder loads: shared libraries, where the host
// loads them, and a browser's WebAssembly plugin modules, each an instance of
// its own in the library's instance and in each of its tile workers' Web
// Workers.

import {
  log,
  type ErrorKind,
  type LogMessage,
  type PluginModule,
  type Registry,
  RegistryBuilder,
  Runtime,
  StyleExpression,
} from "../src/index.ts";
import * as assert from "./assert.ts";
import { skip, test, throwsKind } from "./harness.ts";
import { host } from "./host.ts";
import { attach, BLUE, pixel, readBack, stillTarget } from "./support.ts";

/** What the test plugin's entry function reads: its layer's color and tag. */
const CONFIG = new TextEncoder().encode(
  JSON.stringify({ color: [0, 1, 0, 1], tag: "wasm-ok" }),
);

const GREEN: readonly number[] = [0, 255, 0, 255];

/**
 * A red background under the test plugin's layer, which covers each tile
 * that has a feature with a quad of its configured color.
 */
const PLUGIN_STYLE = {
  version: 8,
  sources: {
    world: {
      type: "geojson",
      data: {
        type: "Polygon",
        coordinates: [
          [
            [-180, -85],
            [180, -85],
            [180, 85],
            [-180, 85],
            [-180, -85],
          ],
        ],
      },
    },
  },
  layers: [
    { id: "bg", type: "background", paint: { "background-color": "red" } },
    { id: "quad", type: "test.dynamic-layer", source: "world" },
  ],
};

/** The test plugin's shared library, in a host whose suite loads one. */
function pluginLibrary(): string {
  const { name, pluginLibrary: path } = host();
  if (path === undefined) {
    skip(`${name} loads no plugin library in the suite`);
  }
  return path();
}

/** A registry of the built-ins and the test plugin's library. */
function loadLibrary(
  path: string,
  config: Uint8Array,
  symbol?: string,
): Registry {
  const builder = new RegistryBuilder();
  builder.registerBuiltins();
  builder.loadPlugin({
    kind: "library-path",
    path,
    ...(symbol === undefined ? {} : { symbol }),
    config,
  });
  return builder.build();
}

/** The test plugin's module, in a host that loads WebAssembly plugins. */
async function webPlugin(): Promise<object> {
  const { name, webPlugin: load } = host();
  if (name !== "browser") {
    skip(`${name} loads no WebAssembly plugin modules`);
  }
  if (load === undefined) {
    return assert.fail("the browser's runner gave the suite no test plugin");
  }
  return load();
}

/** What a test's log messages say, until `body` returns. */
async function logged(body: () => Promise<void>): Promise<LogMessage[]> {
  const messages = log.messages({ platformSeverities: 0 });
  try {
    await body();
  } finally {
    log.clearCallback();
  }
  const received: LogMessage[] = [];
  for await (const message of messages) {
    received.push(message);
  }
  return received;
}

test("a WebAssembly plugin module's layer draws from its tile workers", async () => {
  const module = await webPlugin();
  const builder = new RegistryBuilder();
  builder.registerBuiltins();
  builder.loadPlugin({ kind: "web-module", module, config: CONFIG });
  const registry = builder.build();

  // Its expression functions evaluate, with its configuration.
  const doubled = new StyleExpression(["test.double", 21], { registry });
  assert.equal(doubled.evaluate(), 42);
  const tag = new StyleExpression(["test.config-tag"], { registry });
  assert.equal(tag.evaluate(), "wasm-ok");

  // The runtime's tile workers lay its tiles out with a registry that each
  // builds by the same steps, whose failure the library logs as an error.
  // Were the tiles laid out on the map's own thread instead, the library
  // would say so, in a warning when the workers didn't start.
  const messages = await logged(async () => {
    await using runtime = new Runtime({ registry });
    await using map = await runtime.createMap({
      initialExtent: { width: 64, height: 32, scaleFactor: 1 },
      mapMode: "static",
    });
    await map.setStyleJson(PLUGIN_STYLE);
    const target = stillTarget(64, 32);
    await using session = await attach(map, target);
    await map.requestStillImage();
    const image = await readBack(session, target);
    assert.deepEqual(pixel(image, 32, 16), GREEN);
  });
  const failures = messages.filter(
    (message) =>
      message.severity !== "info" || message.message.includes("on this thread"),
  );
  assert.deepEqual(
    failures.map((message) => message.message),
    [],
  );
});

test("a plugin module that isn't one fails to load and leaves the builder as it was", async () => {
  const module = await webPlugin();
  const builder = new RegistryBuilder();
  builder.registerBuiltins();
  // The plugin ABI's exports are missing from an empty module. The suite's
  // types are every host's, which don't all have WebAssembly.
  const { WebAssembly: wasm } = globalThis as unknown as {
    WebAssembly: { Module: new (bytes: Uint8Array) => object };
  };
  const empty = new wasm.Module(
    new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]),
  );
  for (const notAPlugin of [{}, empty]) {
    throwsKind(() => {
      builder.loadPlugin({
        kind: "web-module",
        module: notAPlugin,
        config: CONFIG,
      });
    }, "invalid-argument");
  }
  // A shared library doesn't load in a browser, and its JavaScript can't
  // name an entry function in the library's module.
  const unsupported: PluginModule[] = [
    { kind: "library-path", path: "libdynamic_test_plugin.so", config: CONFIG },
    { kind: "entry-point", entry: 1n, config: CONFIG },
  ];
  for (const plugin of unsupported) {
    throwsKind(() => {
      builder.loadPlugin(plugin);
    }, "unsupported");
  }
  builder.loadPlugin({ kind: "web-module", module, config: CONFIG });
  const registry = builder.build();
  const doubled = new StyleExpression(["test.double", 2], { registry });
  assert.equal(doubled.evaluate(), 4);
});

test("a plugin library's layer draws in its configured color", async () => {
  const registry = loadLibrary(
    pluginLibrary(),
    new TextEncoder().encode(JSON.stringify({ color: [0, 0, 1, 1] })),
  );
  await using runtime = new Runtime({ registry });
  await using map = await runtime.createMap({
    initialExtent: { width: 64, height: 32, scaleFactor: 1 },
    mapMode: "static",
  });
  await map.setStyleJson(PLUGIN_STYLE);
  const target = stillTarget(64, 32);
  await using session = await attach(map, target);
  await map.requestStillImage();
  const image = await readBack(session, target);
  assert.deepEqual(pixel(image, 32, 16), BLUE);
});

test("a plugin library's expressions evaluate with its configuration", () => {
  const path = pluginLibrary();
  const cases: [string | undefined, Uint8Array, string][] = [
    [undefined, CONFIG, "wasm-ok"],
    ["mln_plugin_entry", new Uint8Array(), "default"],
  ];
  for (const [symbol, config, tag] of cases) {
    const registry = loadLibrary(path, config, symbol);
    const doubled = new StyleExpression(["test.double", 21], { registry });
    assert.equal(doubled.evaluate(), 42);
    const configTag = new StyleExpression(["test.config-tag"], { registry });
    assert.equal(configTag.evaluate(), tag);
  }
});

test("a plugin that fails to load outside a browser throws its error kind", () => {
  if (host().name === "browser") {
    skip("a browser loads only WebAssembly plugin modules");
  }
  const builder = new RegistryBuilder();
  const failures: [PluginModule, ErrorKind][] = [
    [{ kind: "library-path", path: "", config: CONFIG }, "invalid-argument"],
    [
      {
        kind: "library-path",
        path: "/no/such/dir/libno_such_plugin.so",
        config: CONFIG,
      },
      "not-found",
    ],
    // Only a browser loads a WebAssembly module.
    [{ kind: "web-module", module: {}, config: CONFIG }, "unsupported"],
  ];
  for (const [plugin, kind] of failures) {
    throwsKind(() => {
      builder.loadPlugin(plugin);
    }, kind);
  }
  // Where the host loads the test plugin's library, a missing entry function
  // isn't found, and the builder takes no plugin once it's built.
  const { pluginLibrary: library } = host();
  if (library === undefined) {
    return;
  }
  const path = library();
  throwsKind(() => {
    builder.loadPlugin({
      kind: "library-path",
      path,
      symbol: "no_such_entry",
      config: CONFIG,
    });
  }, "not-found");
  builder.loadPlugin({ kind: "library-path", path, config: CONFIG });
  builder.build();
  throwsKind(() => {
    builder.loadPlugin({ kind: "library-path", path, config: CONFIG });
  }, "invalid-state");
});
