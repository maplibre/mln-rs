<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://github.com/user-attachments/assets/cee8376b-9812-40ff-91c6-2d53f9581b83">
    <img src="https://github.com/user-attachments/assets/7ff2cda8-f564-4e70-a971-d34152f969f0" alt="MapLibre Logo" width="200">
  </picture>
</p>

# mln-rs

[![CI](https://github.com/maplibre/mln-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/maplibre/mln-rs/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/mln-rs)](https://crates.io/crates/mln-rs)
[![docs.rs](https://img.shields.io/docsrs/mln-rs)](https://docs.rs/mln-rs)
[![Codecov](https://img.shields.io/codecov/c/github/maplibre/mln-rs)](https://app.codecov.io/gh/maplibre/mln-rs)
[![](https://img.shields.io/badge/Slack-%23maplibre--native--rust--port-2EB67D?logo=slack)](https://slack.openstreetmap.us/)

An experimental [MapLibre](https://maplibre.org) map renderer written in Rust
([demo](https://maplibre.org/mln-rs)). It implements the
[MapLibre Style Spec](https://maplibre.org/maplibre-style-spec/) across native
platforms and the browser, usable as a Rust crate or through its
[C API](ffi/c/README.md).

## Getting Started

You need [rustup](https://rustup.rs) and [mise](https://mise.jdx.dev), which
installs the other tools and runs the dev tasks:

```sh
mise install       # the tools that .config/mise/config.toml pins
mise run desktop   # run the desktop demo app
mise run web:dev   # serve the browser demo at http://localhost:5173/
mise run test      # every test, including the render suite
```

`mise run desktop` and `mise run web:dev` default to the optimized `dev-opt`
profile with incremental compilation and debug checks. Use `--profile dev` for
unoptimized debugging or `--profile release` for shipping optimizations.

`mise tasks` lists every task.

## Experimental style features

To opt in for all maps on a runtime, call
`RegistryBuilder::enable_experimental_style()` or
`mln_registry_builder_enable_experimental_style()` before building its registry.
Experimental features can change or disappear. Registering plugins is
independent of this setting.

With the default registry, loading a style warns and skips experimental
properties. Adding a layer or setting a property explicitly returns an error.

- In a `font-faces` file entry, `org.maplibre.mlnrs:font-feature-settings` sets
  OpenType features by case-sensitive four-character tag. For example,
  `{"tnum": 1, "zero": 1}` requests equal-width digits and a slashed zero. Use
  `0` to disable a feature. Omitted features keep their defaults.
- In a `font-faces` file entry, `org.maplibre.mlnrs:font-variation-settings`
  sets a variable font's axes, for example `{"wght": 550, "FILL": 1}`. Axis tags
  are case-sensitive. The renderer ignores unsupported axes and clamps values to
  the font's range.
- In a `font-faces` file entry, `org.maplibre.mlnrs:base-palette` selects a
  color font's palette by zero-based index, or by background (`"light"` or
  `"dark"`). The first palette is the default.
  `org.maplibre.mlnrs:override-colors` replaces individual colors by entry
  index, for example `{"0": "#ff8800"}`. The font's foreground uses
  `text-color`.
- `org.maplibre.mlnrs:line-pitch-alignment` in a line layer's layout controls
  the width direction of lines with GeoJSON or MLT heights. The default `"map"`
  keeps the width in the map plane. Use `"viewport"` to face the screen, for
  example on steep tracks and vertical climbs.
- `org.maplibre.mlnrs:symbol-collision-groups` in a symbol layer's layout lists
  the groups it belongs to (or computes them with `zoom` and `global-state`
  expressions). Symbols collide with those in any group they share. Omitting the
  property defaults to `["default"]`, so layers can include `"default"`
  alongside named groups to collide with unmodified layers too. An empty list
  disables collisions.
- `fill-extrusion-roof-shape` also accepts `side_hipped`, `side_half_hipped`,
  `double_saltbox`, `quadruple_saltbox`, `cone` and `onion`. These values work
  directly with `["get", "roof_shape"]`. The default registry treats them as
  unknown shapes. For a one-ended hip, `fill-extrusion-roof-direction` points
  toward the hip. Without a direction, both ends are hipped or half-hipped.
- `org.maplibre.mlnrs:fill-extrusion-roof-orientation` in a fill-extrusion
  layer's layout accepts `"along"` (default) or `"across"`, including from a
  feature expression, to orient directional roof shapes relative to the
  footprint when `fill-extrusion-roof-direction` is omitted. `"along"` matches
  the default behavior (following each wing on non-rectangular gabled and
  gambrel footprints, and the longest axis of the minimum-area bounding
  rectangle otherwise); `"across"` aligns the ridge with the shorter axis.
  Unknown values fall back to `"along"` (or a legacy function's default), and an
  explicit numeric `fill-extrusion-roof-direction` takes precedence.
- `org.maplibre.mlnrs:targets` at the style root declares shared render targets.
  A layer's `org.maplibre.mlnrs:destination-target` names the target it draws
  into. Plugins can read these targets, as in the
  [image processing example](crates/plugins/image-process/README.md).
- `org.maplibre.mlnrs:ground-lighting-mix` in the root `light` object controls
  how much light reaches ground layers, from `0` (off, the default) to `1`
  (fully lit). Background, fill, line, raster, hillshade and color relief layers
  inherit this value. Circle, heatmap and symbol layers default to `0`. Set
  `org.maplibre.mlnrs:<type>-lighting-mix` on a layer to override its default.
  Terrain uses the DEM slope and the globe uses the surface normal. When a
  non-normal blend requires terrain layers with different mixes to share a
  texture, each layer receives flat lighting before blending.
- `org.maplibre.mlnrs:planet` as `light.anchor` fixes the directional light in
  Earth's 3D planetary frame (referenced at 0°N, 0°E), independent of camera
  position and bearing, so panning the globe spins continents through day and
  night while Mercator zooms smoothly receive the matching local sun direction.
- `org.maplibre.mlnrs:atmosphere-rim-blend`,
  `org.maplibre.mlnrs:atmosphere-halo-color`, and
  `org.maplibre.mlnrs:atmosphere-halo-size` in the root `sky` object decouple
  the globe's limb and outer halo glow from interior atmospheric haze.
  `atmosphere-rim-blend` overrides the physical Rayleigh scattering strength at
  the horizon and outer shell (defaulting to `atmosphere-blend`).
  `atmosphere-halo-color` (default transparent) and `atmosphere-halo-size`
  (default `0.08` planet radii) add a soft atmospheric halo around the globe's
  edge.
