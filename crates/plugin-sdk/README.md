# mln-rs-plugin

Safe, host-agnostic Rust SDK for writing MapLibre layer, source, expression
function, projection, and style extension plugins (`LayerPlugin`,
`LayerInstance`, `SourcePlugin`, `ExpressionPlugin`, `ProjectionPlugin`,
`StyleMember`, `FeatureTransform`).

A plugin crate written against `mln_plugin` has zero dependencies on
`mln_engine`, `mln_style`, `mln_gfx`, or `mln_c`, and can be used either:

- directly in-process with `mln_engine::RegistryBuilder` (`add_layer_plugin`,
  `add_expression_plugin`, `add_projection_plugin`) on native and Wasm targets,
  or
- compiled into a standalone plugin module via
  `mln_plugin_guest::export_plugin!` and loaded over the MapLibre Plugin ABI.
  Use the `load_plugin` RPC for native shared libraries and standalone
  WebAssembly modules. For a linked native entry point, use
  `mln_registry_load_entry()`.

Both paths use the same layer callbacks and tile builder. Direct calls pass Rust
values. The standalone adapter enables the SDK's `wire` feature to encode those
values and batches feature reads, geometry and draw commands across the plugin
boundary.

A layer plugin loads files, such as 3D models, through the map's file source by
declaring a resource property (`PropertyDesc::resource` or
`PropertyDesc::paint_resource`): the engine loads each URL once, decodes it once
on a worker (worker thread natively, Web Worker in the browser) with
`LayerPlugin::decode_resource`, and hands the decoded buffers and images to
every tile or layer that draws with it.

Fragment shaders that read the frame's paint parameters can call `mln_fog` to
fade their colors toward the horizon on flat maps and 3D terrain. See
`mln_plugin::shaders` for the depth convention and the helpers for ground
visibility and shadows.
