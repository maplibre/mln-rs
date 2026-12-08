# MapLibre Native in the browser

A web page that shows a map with the TypeScript binding's browser entry,
[`@maplibre/native`](../../bindings/typescript): a continuous map on a full-page
canvas that the pointer, the wheel and the keys move, with a picker of the
styles in [examples/styles.json](../styles.json). It draws with WebGPU where the
browser has an adapter for it, and with WebGL2 elsewhere.

It's a small app of the binding's API, as a page of your own would use it.
[examples/web](../web) is the full demo, over mln-rs's Rust crates.

## Run it

rust-toolchain.toml adds Rust's wasm32 target, and .config/mise/config.toml pins
wasm-bindgen for the binding's browser package, and Node and pnpm for the page.

```sh
mise run browser:dev    # serve the page at http://localhost:5173/, with live reload
mise run browser:build  # build it into dist/
mise run browser:check  # build it, and check that it draws in headless Chromium
```

Each builds the binding's browser package first
(`mise run typescript:web-build`). The page takes `?style=<key>`, a style of
examples/styles.json, and `?backend=webgpu` or `?backend=webgl2`.

`browser:check` opens the built page offline, once per backend, in the Chromium
that its playwright-core pins, the same as examples/web's
(`pnpm -C examples/browser exec playwright-core install --no-shell chromium`):
the default style's URL answers with a style of one color, which the canvas must
show (check/smoke.ts).

## How it fits together

The library runs on the thread that loads it, so the page runs it in a Web
Worker, `src/map.worker.ts`. The page (`src/main.ts`) transfers its canvas to
the worker with `transferControlToOffscreen()`, and posts it the user's input
(`src/protocol.ts`). The worker:

- loads the library with `init()`, makes a `Runtime` and a continuous `Map`, and
  attaches a render session to the canvas, a `web-canvas` target, which draws in
  the library's own tasks on the worker's thread;
- demands a frame at the browser's next animation frame each time the session's
  redraw `Wake` says that the map changed;
- feeds the page's pointer, wheel and key events (`src/gestures.ts`) to the
  map's `GestureRecognizer`, which moves the camera, and ticks it while the map
  glides;
- reads the runtime's events, as a `Stream`, for the style's loading, its
  failures and its sources' attributions, and adds the terrain of a style that
  examples/styles.json gives terrain once the style loads.

The browser package loads its WebAssembly modules and starts its tile workers by
URLs relative to its own scripts, so Vite doesn't bundle it: the page serves the
package's `build/web` as it is, at `/maplibre-native/`, and the worker imports
it from there (vite.config.ts).
