# mln-rs-plugin

Safe, host-agnostic Rust SDK for writing MapLibre layer, source, expression
function, projection, sprite, and style extension plugins (`LayerPlugin`,
`LayerInstance`, `SourcePlugin`, `ExpressionPlugin`, `ProjectionPlugin`,
`SpritePlugin`, `StyleMember`, `FeatureTransform`).

A plugin crate written against `mln_plugin` has zero dependencies on
`mln_engine`, `mln_style`, `mln_gfx`, or `mln_c`, and can be used either:

- directly in-process with `mln_engine::RegistryBuilder` (`add_layer_plugin`,
  `add_expression_plugin`, `add_projection_plugin`, `add_sprite_plugin`) on
  native and Wasm targets, or
- compiled into a standalone plugin module via `mln_plugin_c::export_plugin!`
  and loaded over the MapLibre Plugin ABI with
  `mln_registry_builder_load_plugin()`:
  - native shared or static libraries (`.so`, `.dylib`, `.dll`, `.a`) loaded via
    `MLN_PLUGIN_MODULE_KIND_LIBRARY_PATH` or
    `MLN_PLUGIN_MODULE_KIND_ENTRY_POINT`, and
  - standalone `wasm32-unknown-unknown` `.wasm` modules loaded in the browser
    via `MLN_PLUGIN_MODULE_KIND_WEB_MODULE`.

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

## Sprite plugins

Register a `SpritePlugin` with `add_sprite_plugin` and enable experimental style
extensions on the registry builder. A sprite array entry selects its provider by
`org.maplibre.mlnrs:type`. Its `id` is the prefix in `icon-image`, so
`"marks:station"` asks the `marks` collection for `station`. Unqualified names
use the `default` collection.

The provider parses the entry into a `SpriteCatalog`. A named asset takes
precedence over the optional URL template. The host substitutes the
percent-encoded name for `{name}`, loads the file through the map's file source
and passes the bytes and the asset's parameters to `rasterize` on a worker. An
empty URL lets the plugin draw from parameters alone. The renderer can request a
higher scale using the same bytes. Return the actual pixel ratio with the
premultiplied RGBA8 pixels. A distance field keeps its original scale.

An image added by the app takes precedence. A failed or absent asset follows the
usual missing-image path. The host drops pending requests when a collection is
replaced and discards late replies. A plugin must tolerate concurrent calls.

A catalog can also map names to `SpriteGlyph` values. The host shapes each
mapping's text with its named style font and uses the resulting single glyph as
an image. The provider needs no font access or rasterizer for these entries.
