# SVG and font sprites

Register either `mln_vector_sprites::Svg` or `mln_vector_sprites::Font` with
`add_sprite_plugin`, or register both together. In Rust, before building the
registry, use

```rust
builder.enable_experimental_style();
mln_vector_sprites::register(&mut builder)?;
```

For a C or browser host, build the
[example module](../../../ffi/plugin-c/examples/vector_sprites.rs) and load it
with `mln_registry_builder_load_plugin`. Enable experimental style extensions on
the registry builder as well.

```sh
cargo build --release -p mln-rs-plugin-c --example vector_sprites
cargo build --release -p mln-rs-plugin-c --example vector_sprites --target wasm32-unknown-unknown
```

## Style

Use a collection id and asset name in the existing `icon-image` property. A
data-driven value such as `["concat", "places:", ["get", "kind"]]` picks the
icon for each feature. The `default` collection accepts unqualified names.

```json
{
  "font-faces": {
    "Map Symbols": "https://example.org/symbols.woff2"
  },
  "sprite": [
    {
      "id": "places",
      "org.maplibre.mlnrs:type": "svg",
      "url": "https://example.org/icons/{name}.svg",
      "org.maplibre.mlnrs:assets": {
        "bank": "https://example.org/landmarks/bank.svg",
        "park": {
          "url": "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24'><circle cx='12' cy='12' r='8'/></svg>",
          "sdf": true
        }
      }
    },
    {
      "id": "signs",
      "org.maplibre.mlnrs:type": "font",
      "org.maplibre.mlnrs:font": "Map Symbols",
      "org.maplibre.mlnrs:assets": { "train": "\ue001", "airport": "flight" }
    }
  ]
}
```

An [inline image](render-tests/tests/inline-fields/style.json) in a formatted
`text-field` keeps its intrinsic size at the tile zoom. Distance fields use
`text-color` and the text halo. Full-color images keep their own colors.

### SVG

`places:bank` loads its named URL. `places:school` substitutes `school` in the
template. An asset can also contain inline SVG or a percent-encoded or base64
`data:image/svg+xml` URI. Color icons use the SVG's intrinsic dimensions and
rasterize at 1, 2, 4 or 8 times their logical size as display density and
`icon-size` increase. When `icon-text-fit` stretches an icon, the renderer uses
the [fitted bounds](render-tests/tests/fitted-raster/style.json) to request more
pixels if needed. Larger requests reuse the downloaded file. The provider
reduces the sampling density if either side would exceed 1024 pixels.

For tint and halo paint, set `org.maplibre.mlnrs:sdf` on the collection or `sdf`
on an asset. The provider measures the distance to a single opaque filled
outline at two texels per logical pixel. For larger viewports, strokes, masks
and composited paths it measures the rendered silhouette. Keep room for halos
inside the SVG viewport. Convert text to paths and embed geometry directly. The
provider disables image references and font loading. It accepts up to 1 MiB of
UTF-8 input and a raster up to 1024 pixels on each side.

### Font

Map a name to a character or a string that the named style font shapes to one
drawable glyph. For example, `signs:airport` requires a font with a `flight`
ligature. A missing glyph or multi-glyph result follows the missing-image path.
Use a text label for longer runs.

Icons share the text shaper and glyph cache. At `icon-size: 1`, the nominal em
is 24 logical pixels. Monochrome outlines use a 32 px/em distance field with
`icon-color` and halo paint. Color glyphs preserve the face's palette and
literal overrides. The image uses opaque black for foreground and dynamic text
paint slots. Use a symbol's text paint for animated or feature-dependent palette
colors.

See the [render styles](render-tests/tests) for complete examples.
