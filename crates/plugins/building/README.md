# mln-rs-building

The `org.maplibre.building` layer plugin for
[mln-rs](https://crates.io/crates/mln-rs): a 3D roofed buildings layer that
draws walls and OSM `roof:shape` roofs from polygon geometry sources, with
`fill-extrusion` lighting parity, terrain elevation, globe projection, opacity
compositing without internal faces, and depth-sorted 3D hit testing.

An app adds it to the registry it starts its runtime with
(`mln_rs::Runtime::with_registry`):

```rust,ignore
let mut builder = mln_rs::mln_engine::RegistryBuilder::new();
mln_rs::mln_builtins::register_builtins(&mut builder)?;
builder.add_layer_plugin(mln_building::BuildingPlugin::new())?;
let registry = builder.build();
```

and a style draws it:

```json
{
  "id": "buildings",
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
    "building-color": "#e4dccf",
    "building-roof-color": "#b35a3c"
  }
}
```

## Properties

### Layout (data-driven per feature)

| property                    | default | meaning                                                                                                                                                                                                                            |
| --------------------------- | ------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `building-roof-shape`       | `flat`  | OSM roof shape: `flat`, `many`, `gabled`, `hipped`, `half-hipped`, `pyramidal`, `skillion`, `gambrel`, `round`, `round_gabled`, `saltbox`, `double_saltbox`, `quadruple_saltbox`, `mansard`, `dome`, `onion`, `cone`, or `complex` |
| `building-roof-orientation` | `along` | `along` or `across` the footprint's minimum-area bounding rectangle                                                                                                                                                                |
| `building-roof-direction`   | `-1`    | downslope compass direction in degrees clockwise from north; negative defers to orientation                                                                                                                                        |
| `building-roof-lines`       | `""`    | JSON roof graph `{"vertices":[[lon,lat,n],...],"edges":[[a,b],...]}` for `complex` roofs                                                                                                                                           |

### Paint

| property                     | default  | meaning                                                                            |
| ---------------------------- | -------- | ---------------------------------------------------------------------------------- |
| `building-height`            | `0`      | top of the roof in meters above ground (data-driven)                               |
| `building-base`              | `0`      | bottom of the walls in meters above ground (data-driven)                           |
| `building-roof-height`       | `3`      | height from eaves to ridge in meters, clamped to fit `height - base` (data-driven) |
| `building-roof-angle`        | `0`      | roof slope in degrees `(0..89]`; when `> 0`, overrides `building-roof-height`      |
| `building-color`             | black    | wall color (data-driven)                                                           |
| `building-roof-color`        | black    | roof color (data-driven)                                                           |
| `building-opacity`           | `1`      | layer-wide opacity composited after depth so internal faces never show through     |
| `building-translate`         | `[0, 0]` | horizontal offset `[x, y]` in logical pixels                                       |
| `building-translate-anchor`  | `map`    | `map` or `viewport` frame for `building-translate`                                 |
| `building-vertical-gradient` | `true`   | whether walls darken toward the ground (data-driven bool)                          |

## Roof geometry

- **Frame roofs** (`gabled`, `half-hipped`, `skillion`, `gambrel`, `saltbox`,
  `double_saltbox`, `quadruple_saltbox`, `round`, `round_gabled`) compute a
  minimum-area bounding rectangle in a footprint-anchored local frame so
  translated tile copies produce identical geometry. Courtyards remain open and
  wall tops split cleanly along roof break lines.
- **Straight-skeleton roofs** (`hipped`, `mansard`, and arm/courtyard variants
  of gable-family shapes) trace a kinetic inward wavefront over exterior and
  courtyard rings, verifying closure and falling back cleanly when over budget
  (192 vertices) or degenerate.
- **Radial roofs** (`pyramidal`, `cone`, `dome`, `onion`) rise directly from
  near-round footprints or from a deterministic 32-sided inscribed circle above
  a flat eave terrace on irregular and courtyard footprints.
- **Complex roofs** (`complex`) parse `building-roof-lines`, insert graph
  vertices into the footprint triangulation, recover constrained
  ridge/hip/valley edges, and fall back to flat on invalid or non-closed graphs.
- **Tile-cut copies** hold tile-cut edges as stationary cut planes in the
  straight skeleton so roofs stay sloped across tile seams; pure buffer
  fragments outside the tile bounds fall back to eaves (`n = 0`).

Its code is under the root license ([LICENSE.md](LICENSE.md)).

Part of [mln-rs](https://github.com/maplibre/mln-rs), a MapLibre map renderer
written in Rust. All its crates are released together, at the same version.
