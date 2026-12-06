# mln-rs-particles

GPU particle effect layer plugins for [mln-rs](https://crates.io/crates/mln-rs):

- `org.maplibre.particles`: a geometry-source layer that emits particles from
  point, line, and polygon features in screen, ground, or 3D world space, with
  data-driven `particle-density`, `particle-color`, `particle-size`, and
  `particle-blur`.
- `org.maplibre.particle-volume`: a source-free layer that fills a
  camera-attached dual-octave world-locked 3D volume (or 2D screen viewport) for
  ambient effects such as snow, rain, dust, embers, or starfields.

Both layer types share one stateless closed-form analytical particle model, GPU
instancing, host frame-clock timing (`EvaluateCx::time_point_ns`) with zero idle
repaints when hidden or frozen, composable `particle-blur`, `particle-stretch`,
`particle-pitch-alignment`, optional RGBA/SDF style images (`particle-image`),
world copies, globe projection, and 3D terrain elevation and occlusion.

Register both layer types on an `mln_engine::RegistryBuilder` (or
`mln_plugin_c::RegistryBuilder`):

```rust,ignore
let mut builder = mln_rs::mln_engine::RegistryBuilder::new();
mln_rs::mln_builtins::register_builtins(&mut builder)?;
mln_particles::register(&mut builder)?;
let registry = builder.build();
```

## Examples

World-locked snow around the camera:

```json
{
  "id": "snow",
  "type": "org.maplibre.particle-volume",
  "paint": {
    "particle-count": 2000,
    "particle-lifetime": [6, 10],
    "particle-direction": [0, -90],
    "particle-spread": [25, 0],
    "particle-speed": [35, 80],
    "particle-wind": [20, 8],
    "particle-wander": [16, 0.3],
    "particle-blur": 0.65,
    "particle-size": [5, 10],
    "particle-color": "rgba(240, 248, 255, 0.95)",
    "particle-fade": [0.2, 0.2],
    "particle-center-thinning": 0.35
  }
}
```

Feature-driven particles over GeoJSON or vector-tile points:

```json
{
  "id": "poi-particles",
  "type": "org.maplibre.particles",
  "source": "pois",
  "paint": {
    "particle-density": [
      "interpolate",
      ["linear"],
      ["get", "rank"],
      1,
      24,
      40,
      6
    ],
    "particle-color": ["match", ["get", "class"], "cafe", "#ff5a3c", "#ffb400"],
    "particle-blur": ["match", ["get", "class"], "cafe", 0.8, 0.2],
    "particle-size": [10, 18],
    "particle-lifetime": [0.8, 1.6],
    "particle-speed": [4, 12],
    "particle-spread": [70, 0],
    "particle-gravity": 6,
    "particle-wander": [3, 1],
    "particle-additive": [0.3, 0.3],
    "particle-twinkle": [0.5, 3]
  }
}
```

## Properties

### Shared paint properties

| Property                   | Type   | Default               | Notes                                                                                                  |
| -------------------------- | ------ | --------------------- | ------------------------------------------------------------------------------------------------------ |
| `particle-scale`           | float  | `1`                   | Global multiplier for lengths and speeds                                                               |
| `particle-space`           | enum   | `"ground"`            | `"screen"`, `"ground"`, or `"world"` (meters) (no transition)                                          |
| `particle-height`          | vec2   | `[0, 0]`              | `[min, max]` spawn altitude (features) or altitude band `[floor, ceiling]` (volumes), in space units   |
| `particle-lifetime`        | vec2   | `[1, 2]`              | `[min, max]` lifetime in seconds (no transition)                                                       |
| `particle-explosiveness`   | float  | `0`                   | `0` spreads births evenly; `1` releases bursts simultaneously (no transition)                          |
| `particle-burst-interval`  | vec2   | `[0, 0]`              | `[seconds, jitter_fraction]` between bursts (no transition)                                            |
| `particle-seed`            | float  | `0`                   | Deterministic PRNG seed in `[0, 65535]` (no transition)                                                |
| `particle-time`            | float  | `-1`                  | `< 0`: host frame clock (`0` in still mode); `>= 0`: frozen simulation time in seconds (no transition) |
| `particle-speed`           | vec2   | `[20, 40]`            | `[min, max]` launch speed in space units/s                                                             |
| `particle-direction`       | vec2   | `[0, 90]`             | `[azimuth_deg, elevation_deg]`; azimuth clockwise from north (or line tangent on line features)        |
| `particle-spread`          | vec2   | `[15, 0]`             | `[cone_half_angle_deg, flatness]`                                                                      |
| `particle-gravity`         | float  | `0`                   | Downward acceleration in space units/s² (negative rises)                                               |
| `particle-drag`            | float  | `0`                   | Exponential air drag in 1/s                                                                            |
| `particle-wind`            | vec2   | `[0, 0]`              | `[east, north]` wind velocity in space units/s                                                         |
| `particle-wander`          | vec2   | `[0, 0.5]`            | `[amplitude, frequency_hz]` smooth 3-octave drift                                                      |
| `particle-spin`            | vec2   | `[0, 0]`              | `[min, max]` sprite spin rate in deg/s                                                                 |
| `particle-blur`            | float  | `0`                   | Radial softness in `[0, 1]` (`0` crisp disc/capsule, `1` smooth falloff; data-driven on `particles`)   |
| `particle-pitch-alignment` | enum   | `"viewport"`          | `"viewport"` (camera-facing billboard) or `"map"` (flat on the local ground plane) (no transition)     |
| `particle-image`           | string | `""`                  | Optional style image name (RGBA or SDF); overrides procedural disc/capsule when loaded (no transition) |
| `particle-size`            | vec2   | `[6, 10]`             | `[min, max]` birth diameter in space units (data-driven on `particles`)                                |
| `particle-growth`          | float  | `1`                   | Size multiplier at end of life                                                                         |
| `particle-size-clamp`      | vec2   | `[0.5, 128]`          | `[min_px, max_px]` screen-space diameter limits                                                        |
| `particle-stretch`         | float  | `0`                   | Velocity-aligned capsule trail length in seconds                                                       |
| `particle-color`           | color  | `rgba(255,230,153,1)` | Birth color (data-driven on `particles`)                                                               |
| `particle-color-end`       | color  | `transparent`         | End-of-life color composited over `particle-color`                                                     |
| `particle-color-variation` | vec2   | `[0, 0]`              | `[per_particle_hue_deg, per_burst_hue_deg]`                                                            |
| `particle-opacity`         | float  | `1`                   | Global layer opacity (`0` skips drawing and repaints)                                                  |
| `particle-fade`            | vec2   | `[0.1, 0.3]`          | `[fade_in, fade_out]` fractions of lifetime                                                            |
| `particle-additive`        | vec2   | `[0, 0]`              | `[start, end]` premultiplied alpha (`0`) to additive light (`1`) blend                                 |
| `particle-twinkle`         | vec2   | `[0, 2]`              | `[amount, frequency_hz]` brightness flicker                                                            |

### `org.maplibre.particles` properties

| Property               | Type  | Default | Notes                                                                                     |
| ---------------------- | ----- | ------- | ----------------------------------------------------------------------------------------- |
| `particle-density`     | float | `8`     | Data-driven slots per point (up to `256`), per `100 px` of line, or per `100×100 px` area |
| `particle-emit-radius` | float | `0`     | Optional disc spawn radius around point features in space units (`0` = point, `> 0` disc) |

### `org.maplibre.particle-volume` properties

| Property                   | Type  | Default | Notes                                             |
| -------------------------- | ----- | ------- | ------------------------------------------------- |
| `particle-count`           | float | `256`   | Particle slots per octave (up to `32768`)         |
| `particle-center-thinning` | float | `0`     | Vanishing-point thinning along motion in `[0, 1]` |

Its code is under the root license ([LICENSE.md](LICENSE.md)).

Part of [mln-rs](https://github.com/maplibre/mln-rs), a MapLibre map renderer
written in Rust. All its crates are released together, at the same version.
