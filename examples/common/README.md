# mln-rs-example-common

The desktop and browser hosts read the same Rust gallery once. It lists the
demos, orders the toolbar buttons and groups the shared style catalog by
provider. The app sends changing controls, the active demo ID and map tools in a
separate snapshot. The Wasm build generates TypeScript types for both.

The app loads styles and decides when to keep a demo running, restore the
catalog view or use a style's opening camera. Hosts supply the platform UI,
input, network and media services. The browser restores a shared view from typed
camera, tool and tile settings independently of which panels are open.

## Adding a demo

Write a module under `src/app/demos/`. Implement `Default` and `Demo`, then add
the module and an `Entry::of::<your_module::YourDemo>()` to `gallery()` in
`src/app/demos/mod.rs`. Use `--probe=your-id` on desktop or `?probe=your-id` on
the web to go straight to it.

Each visit starts with fresh state. Choose `Base::Current` to work on the
current map, `Base::Catalog(key)` to start with a specific style, or
`Base::Standalone` to call `cx.load_json` with your own style in `open`. Use
`open` for the initial camera, `setup` to install layers whenever a base style
becomes ready, and `close` to remove overlays and release resources. Animated
demos opt in with `needs_tick` and `tick`.

Declare each control and handle its edits together in `ui`. For example, the
Weather demo updates all its particle layers when the wind direction changes.

```rust
if let Some(cx) = ui.slider("wind_dir", "Wind direction", &mut self.wind_dir, 0.0..=360.0, 5.0, "°") {
    Self::set_all(cx, "particle-direction", &format!("{:.1}", self.wind_dir));
}
```

For a fixed list of choices, `ui.choice` binds a string key to a list of key and
label pairs. Use `ui.select` when the demo stores a typed value such as an enum.
Both accept only the choices the panel currently offers.

The app runs `ui` to describe the panel and again to apply an edit. Use a
stable, unique key per control. Only the edited control returns a scene. Keep
map changes inside that branch so reading the panel has no side effects.
