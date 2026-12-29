# Standalone Rust plugins

Use the [plugin SDK](../../crates/plugin-sdk/) to implement a plugin. To
distribute it independently, build a `cdylib` that registers the implementation
with `mln_plugin_guest::export_plugin!`. The
[example](examples/dynamic_test_plugin.rs) builds as a native shared library or
with `--target wasm32-unknown-unknown` as a WebAssembly module.

The guest implements the [plugin protocol](../../ffi/rpc/src/plugin/). The
renderer supplies the host callbacks when it loads the module. An in-process
plugin can register the same implementation directly with the renderer and omit
this binding.
