# mln-rs-binding-gen

Extracts the binding surface of mln-rs's FFI runtime (`ffi/runtime/src/api`)
into `ffi/runtime/api.json`, the language-neutral model that the language
bindings are generated from, with the C API's names, and generates the bindings
from that model:

- C: the C library's exports (`ffi/c/src/exports`), committed, and its headers
  (`emit c --headers <dir>`).
- Python: the `mln` package's extension module (`bindings/python/src/generated`)
  and its public API dump (`bindings/python/api.pyi`), committed, and its Python
  modules and stubs (`emit python --out <dir>`), which each build writes.
- Zig: the binding's public API dump (`bindings/zig/api.txt`), committed, and
  its source (`emit zig --out <dir>`), which each build writes.

`mise run generate:bindings` writes the committed files. The tests compare the
model of the fixture surface (`tests/fixtures/surface/expected.json`) and each
emitter's output for it with snapshots; `BINDING_GEN_BLESS=1` rewrites them.

Part of [mln-rs](https://github.com/maplibre/mln-rs), a MapLibre map renderer
written in Rust.
