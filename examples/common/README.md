# mln-rs-example-common

The desktop and browser galleries share one Rust app. It owns the active demo,
camera and map tools, and produces a snapshot for egui and React. The Wasm build
generates TypeScript types for the snapshot. Hosts render controls and handle
platform work such as fetching data, loading catalog styles and decoding images.

## Adding a demo

Write a module under `src/app/demos/`. Implement `Default` and `Demo`, then add
the module and an `Entry::of::<your_module::YourDemo>()` to `gallery()` in
`src/app/demos/mod.rs`. Use `--probe=your-id` on desktop or `?probe=your-id` on
the web to go straight to it.

Each visit starts with fresh state. Choose `Base::Current` to work on the
current map, `Base::Catalog(key)` to start with a specific style, or
`Base::Standalone` to load your own style in `open`. Use `open` for the initial
camera, `setup` to install layers whenever a base style becomes ready, and
`close` to remove overlays and release resources. Animated demos opt in with
`needs_tick` and `tick`.

Declare each control and handle its edits together in `ui`. For example, the
Weather demo updates all its particle layers when the wind direction changes.

```rust
if let Some(cx) = ui.slider("wind_dir", "Wind direction", &mut self.wind_dir, 0.0..=360.0, 5.0, "°") {
    Self::set_all(cx, "particle-direction", &format!("{:.1}", self.wind_dir));
}
```

The app runs `ui` to describe the panel and again to apply an edit. Use a
stable, unique key per control. Only the edited control returns a scene. Keep
map changes inside that branch so reading the panel has no side effects.
