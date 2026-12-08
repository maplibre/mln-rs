# SDL example

An SDL 3 app in Zig that shows a continuous map with the Zig binding
(`bindings/zig`), on Linux under Wayland or X11 and on macOS. The library
renders to the window's own surface, on a device that its render session
creates: Metal on macOS, and on Linux a backend of the library's that renders to
Wayland or X11 windows, such as Vulkan.

## Run it

From the repository root:

```sh
mise run sdl:run
mise run sdl:run --style dark
```

`[` and `]` switch to the previous and next style of
[`examples/styles.json`](../styles.json), and `--style <key>` picks the one to
start with. A drag pans, a right or Ctrl drag rotates and pitches, the wheel and
a touchpad pinch zoom about the pointer, a double click zooms in, or out with
Shift, two fingers on a touch screen pan, zoom, rotate and pitch, the arrow keys
pan, and plus and minus zoom. The window's title names the style, and says while
it loads or after the map fails.

`mise run sdl:build` builds the app into `examples/sdl/zig-out` without running
it, and passes its arguments to `zig build`.

## How it fits together

The app is a Zig package of its own. It depends on the binding in this checkout
by path, which builds against the native archive that the task packs with
Cargo's dev profile (`-Dnative`), and on
[castholm/SDL](https://github.com/castholm/SDL), which builds SDL from source
with Zig, so the build needs no SDL, Wayland or X11 packages from the system.
SDL loads the system's Wayland or X11 libraries at run time.

- `src/main.zig` runs the app with SDL's main callbacks, which iterate only
  after events arrive, so an idle map costs nothing.
- `src/MapView.zig` creates the runtime and the map, and attaches a render
  session to the window's surface once the map is ready: its `wl_surface` as a
  `wayland_surface`, its X11 window as an `xlib_window`, or the `CAMetalLayer`
  of SDL's Metal view as a `metal_layer`. The completions and the runtime's
  event handler run in a `DeliveryQueue` that the main thread dispatches, and
  whose wake, like the session's frame and redraw wakes, pushes an SDL event
  that wakes the loop.
- On macOS, the library paces the session's frames to the window's display. On
  Linux, it has no source of display refreshes, so the redraw wake asks for a
  frame and `src/Pacer.zig` demands at most one each refresh period.
- `src/Gestures.zig` passes mouse, touch, pinch, wheel and key input to the
  map's `GestureRecognizer`, and an SDL timer wakes the loop when the recognizer
  asks for a tick. SDL can't tell a touchpad's scrolling from a wheel's, so both
  zoom.
- `src/StyleCatalog.zig` reads `styles.json`, which the build embeds, and the
  view adds a style's 3D terrain once the style loads. The styles that need
  plugins, such as a projection's, are left out: the binding's default registry
  has none.
