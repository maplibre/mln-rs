// The browser suites' page: headless Chromium, with the TypeScript binding's browser package
// served beside the tests as it is, and loaded with the backend of the run before the first test.
//
// `mise run kotlin:js-test` and `kotlin:wasm-test` pass the package's directory
// (bindings/typescript/build/web) in MLN_KOTLIN_WEB_PACKAGE, the backend in MLN_KOTLIN_WEB_BACKEND,
// and the Chromium that examples/web's playwright-core installs in CHROME_BIN.
const fs = require("fs");
const path = require("path");

const packageDir = process.env.MLN_KOTLIN_WEB_PACKAGE;
const backend = process.env.MLN_KOTLIN_WEB_BACKEND;
if (!packageDir || !["webgpu", "webgl2"].includes(backend)) {
  throw new Error(
    "MLN_KOTLIN_WEB_PACKAGE and MLN_KOTLIN_WEB_BACKEND name no package and backend: run mise run kotlin:js-test",
  );
}

// The package loads its builds, its tile workers' script and its shaper by URLs relative to its
// own, so Karma serves it as its files, at the URL of its directory, which Karma serves files
// outside its base path under, and webpack leaves it out of the bundle: the tests'
// `@maplibre/native` is a module that imports the served package at run time. It awaits nothing
// at its top level, which would register the tests only after Mocha starts.
config.files.push({
  pattern: `${packageDir}/**/*`,
  included: false,
  served: true,
  watched: false,
  nocache: true,
});
config.mime = { ...config.mime, "application/wasm": ["wasm"] };
const entry = JSON.stringify(`/absolute${packageDir}/browser.js`);
const served = path.join(config.basePath, "maplibre-native.mjs");
fs.writeFileSync(
  served,
  `let loaded;
const loading = import(/* webpackIgnore: true */ ${entry}).then((module) => {
  loaded = module;
  return module;
});
export async function init(options) {
  return (await loading).init(options);
}
export function nativeModule() {
  return loaded === undefined ? {} : loaded.nativeModule();
}
`,
);
config.webpack = {
  ...config.webpack,
  resolve: {
    ...config.webpack?.resolve,
    alias: { ...config.webpack?.resolve?.alias, "@maplibre/native$": served },
  },
};

// On the loopback interface alone, which a firewall leaves open.
config.listenAddress = "127.0.0.1";
config.hostname = "127.0.0.1";

// The library loads once, before the first test, with the run's backend.
const setup = path.join(config.basePath, "maplibre-setup.js");
fs.writeFileSync(
  setup,
  `before(async function () {
  this.timeout(120000);
  const loaded = await import(${entry});
  await loaded.init({ backend: ${JSON.stringify(backend)} });
});
`,
);
config.files.unshift({
  pattern: setup,
  included: true,
  served: true,
  watched: false,
});

// A render waits for tiles that Web Workers lay out, which takes longer than Mocha's 2 s, and Karma
// ends a run whose page reports nothing for 30 s by default.
config.client = {
  ...config.client,
  mocha: { ...config.client?.mocha, timeout: 60000 },
};
config.browserNoActivityTimeout = 300000;

// Chromium as the TypeScript binding's browser suite runs it (bindings/typescript/test/web/run.ts),
// with the flags that Playwright launches it with there: on Linux, WebGPU on the SwiftShader that
// it bundles and WebGL2 on ANGLE's Vulkan on it, without the sandbox, which a runner's restricted
// user namespaces deny; macOS's has no SwiftShader for WebGPU, so there it draws on the GPU.
// ChromeHeadless adds --disable-gpu, under which Chromium can't back a WebGPU canvas, so the
// launcher is Chrome with --headless.
const graphics =
  process.platform === "darwin"
    ? ["--enable-unsafe-webgpu", "--ignore-gpu-blocklist"]
    : [
        "--no-sandbox",
        "--enable-unsafe-webgpu",
        "--enable-features=Vulkan",
        "--use-angle=swiftshader",
        "--use-vulkan=swiftshader",
        "--use-webgpu-adapter=swiftshader",
      ];
config.customLaunchers = {
  ...config.customLaunchers,
  MapLibreChromium: {
    base: "Chrome",
    flags: [
      "--headless",
      "--use-mock-keychain",
      ...graphics,
      "--js-flags=--expose-gc",
    ],
  },
};
config.browsers = ["MapLibreChromium"];
// A machine that builds at once can take a while to start it.
config.captureTimeout = 180000;
