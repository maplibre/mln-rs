# mln-rs-building

The `org.maplibre.building` layer plugin for
[mln-rs](https://crates.io/crates/mln-rs): a 3D volume layer for polygon
geometry sources that renders roofed buildings supporting the OpenStreetMap
Simple 3D Buildings (S3DB) roof shapes.

Buildings share `fill-extrusion`-parity directional lighting, vertical wall
gradients, 3D depth compositing with depth pre-pass fallback for translucent
layers, terrain standing (`TerrainMode::Stands`), globe projection, and 3D
roof-aware hit testing.

An app registers the plugin on the registry it starts its runtime with
(`mln_rs::Runtime::with_registry`):

```rust,ignore
let mut builder = mln_rs::mln_engine::RegistryBuilder::new();
mln_rs::mln_builtins::register_builtins(&mut builder)?;
builder.add_layer_plugin(mln_building::BuildingPlugin::new())?;
let registry = builder.build();
```

and a style draws 3D roofed buildings on a polygon source:

```json
{
  "id": "buildings-3d",
  "type": "org.maplibre.building",
  "source": "buildings",
  "layout": {
    "building-roof-shape": ["coalesce", ["get", "roof:shape"], "flat"],
    "building-roof-orientation": [
      "coalesce",
      ["get", "roof:orientation"],
      "along"
    ],
    "building-roof-direction": ["coalesce", ["get", "roof:direction"], -1]
  },
  "paint": {
    "building-height": ["coalesce", ["get", "height"], 12],
    "building-base": ["coalesce", ["get", "min_height"], 0],
    "building-roof-height": ["coalesce", ["get", "roof:height"], 3],
    "building-color": "#d8d0c4",
    "building-roof-color": "#b85c38"
  }
}
```

## Properties

| property                     | scope  | data-driven | default     |                                                                                                                        |
| ---------------------------- | ------ | ----------- | ----------- | ---------------------------------------------------------------------------------------------------------------------- |
| `building-roof-shape`        | layout | yes         | `"flat"`    | roof shape (see below)                                                                                                 |
| `building-roof-orientation`  | layout | yes         | `"along"`   | `"along"` or `"across"` the footprint's longest axis                                                                   |
| `building-roof-direction`    | layout | yes         | `-1`        | compass bearing in degrees clockwise from north; negative values derive direction from orientation                     |
| `building-height`            | paint  | yes         | `0`         | total height from ground to roof apex, in meters                                                                       |
| `building-base`              | paint  | yes         | `0`         | base height above ground, in meters                                                                                    |
| `building-roof-height`       | paint  | yes         | `3`         | roof height in meters, clamped to `max(height - base, 0)`                                                              |
| `building-roof-angle`        | paint  | yes         | `0`         | roof pitch in degrees; when `> 0`, derives roof height from angle and horizontal run instead of `building-roof-height` |
| `building-color`             | paint  | yes         | black       | wall surface color                                                                                                     |
| `building-roof-color`        | paint  | yes         | transparent | roof surface color; when omitted or alpha is `0`, roofs inherit `building-color`                                       |
| `building-opacity`           | paint  | no          | `1`         | layer opacity in `[0, 1]`                                                                                              |
| `building-translate`         | paint  | no          | `[0, 0]`    | horizontal offset in pixels                                                                                            |
| `building-translate-anchor`  | paint  | no          | `"map"`     | `"map"` or `"viewport"`                                                                                                |
| `building-vertical-gradient` | paint  | yes         | `true`      | applies vertical shading gradient to building walls                                                                    |

## Supported roof shapes

All 13 OpenStreetMap Simple 3D Buildings roof shapes (plus the `half_hipped`
underscore alias for `half-hipped`) are supported:

- `flat` — horizontal top cap
- `gabled` — two opposing slopes meeting at a ridge with triangular gable walls
- `hipped` — straight-skeleton hipped roof sloping inward from every eave
- `half-hipped` (alias `half_hipped`) — gabled lower walls topped by a hipped
  cap
- `pyramidal` — triangular faces converging to a central apex
- `skillion` — single mono-pitch tilted plane with sloped side walls
- `gambrel` — two-slope barn profile with steeper lower pitches and gentler
  upper pitches
- `mansard` — straight-skeleton two-tier hipped roof with a flat or gently
  sloped upper deck
- `round` — cylindrical barrel vault along the ridge axis
- `dome` — hemispherical dome over the footprint (with smooth profile rings)
- `onion` — ogee-profiled onion dome
- `saltbox` — asymmetric gabled roof with an off-center ridge
- `cone` — circular/conical roof converging to a peak

## Roof geometry

Footprint polygons (outer rings and interior courtyard holes) are cleaned and
triangulated in footprint-anchored local coordinates on tile workers, so
unclipped buildings straddling a tile seam inside the tile buffer emit
bit-identical roofs in adjacent tiles while omitting duplicate out-of-tile
walls. Footprints larger than the source tile buffer are clipped per tile by the
tile source before reaching the plugin. Each vertex stores `(x, y, run)` and
`(n, kind, gx, gy)` where `n` is the normalized elevation within the roof (`0`
at eaves, `1` at apex) and `(gx, gy)` encodes the outward wall normal or roof
elevation gradient. This allows `building-height`, `building-base`,
`building-roof-height`, and `building-roof-angle` to animate or update
dynamically on the GPU without rebuilding tile geometry.

Its code is under the root license ([LICENSE.md](LICENSE.md)).

Part of [mln-rs](https://github.com/maplibre/mln-rs), a MapLibre map renderer
written in Rust. All its crates are released together, at the same version.
