// Builds the page into dist/. The map's Web Worker imports @maplibre/native,
// whose browser build loads its WebAssembly modules and starts its tile
// workers by URLs relative to its own scripts, so the page serves the
// package's build/web as it is, at /maplibre-native/, rather than bundling
// it: the worker imports it from there.

import { createReadStream } from "node:fs";
import { cp, stat } from "node:fs/promises";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

import { defineConfig, type Plugin } from "vite";

/** Where the page serves the package's browser build. */
const MOUNT = "maplibre-native";

/**
 * The package's browser build, which `mise run typescript:web-build` makes,
 * through the page's dependency on the package.
 */
const PACKAGE_BUILD = fileURLToPath(
  new URL("node_modules/@maplibre/native/build/web", import.meta.url),
);

const TYPES: Readonly<Record<string, string>> = {
  ".js": "text/javascript",
  ".wasm": "application/wasm",
};

/**
 * Resolves `@maplibre/native` to the package's browser build at
 * `/maplibre-native/browser.js`, which the dev server serves and the build
 * copies into dist/.
 */
function maplibreNative(): Plugin {
  return {
    name: "maplibre-native",
    // Before Vite's own resolver, which would bundle the package.
    enforce: "pre",
    resolveId(id) {
      if (id !== "@maplibre/native") return null;
      return { id: `/${MOUNT}/browser.js`, external: true };
    },
    configureServer(server) {
      server.middlewares.use(`/${MOUNT}`, (request, response, next) => {
        const path = normalize(
          new URL(request.url ?? "/", "http://host").pathname,
        );
        const file = join(PACKAGE_BUILD, path);
        stat(file).then(
          (stats) => {
            if (!stats.isFile()) return next();
            response.setHeader(
              "content-type",
              TYPES[extname(file)] ?? "application/octet-stream",
            );
            createReadStream(file).pipe(response);
          },
          () => next(),
        );
      });
    },
    async writeBundle({ dir }) {
      if (dir === undefined) return;
      await cp(PACKAGE_BUILD, join(dir, MOUNT), {
        recursive: true,
        // The declarations are for the page's compiler only.
        filter: (source) => !source.endsWith(".d.ts"),
      });
    },
  };
}

export default defineConfig({
  plugins: [maplibreNative()],
  optimizeDeps: { exclude: ["@maplibre/native"] },
  server: {
    // The style catalog, examples/styles.json, which the examples share.
    fs: { allow: [".", "../styles.json"] },
  },
  build: { target: "es2024" },
  worker: { format: "es", plugins: () => [maplibreNative()] },
});
