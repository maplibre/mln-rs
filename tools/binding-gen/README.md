# mln-rs-binding-gen

Extracts the binding surface of mln-rs's FFI runtime (`ffi/runtime/src/api`)
into `ffi/runtime/api.json`, the language-neutral model that the language
bindings are generated from, with the C API's names, and generates the C
library's exports (`ffi/c/src/exports`) and headers from that model, and the Zig
binding's source (bindings/zig) and its public API dump.

`mise run generate:bindings` runs it.

Part of [mln-rs](https://github.com/maplibre/mln-rs), a MapLibre map renderer
written in Rust.
