# Browser support

mln-rs runs in the browsers of [Baseline 2023](https://web.dev/baseline): those
that were current at the end of 2023, and every later one. The oldest are:

| Browser         | Version |
| --------------- | ------- |
| Chrome and Edge | 120     |
| Firefox         | 121     |
| Safari          | 17.2    |

This holds for the Rust crates built for `wasm32-unknown-unknown`, the C
library's browser packages, and the [demo](../examples/web/README.md).

WebGPU isn't part of any Baseline yet. An app that supports all these browsers
also ships the WebGL2 backend, for the ones without WebGPU.

## Newer features

mln-rs uses a browser feature newer than Baseline 2023 only where it detects the
feature and works without it. A browser refuses a whole WebAssembly module for
one instruction that it doesn't know, so the modules use only the Baseline 2023
features of WebAssembly.

CI checks this in three ways:

- Every browser build validates its modules against the WebAssembly features
  that `tools/web-build.sh` lists.
- `mise run check:baseline`, part of `mise run check`, lints the JavaScript that
  the packages ship. The lint doesn't know every feature, and doesn't see the
  ones that Rust calls.
- The demo's check and the C library's run with WebGL2 in browsers from 2023
  (`--baseline`,
  [examples/web/check/baseline.mjs](../examples/web/check/baseline.mjs)).
