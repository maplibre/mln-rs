# GTK example

A GTK 4 app in Python that shows a continuous map through the GObject binding
(bindings/gobject), with PyGObject: a map that fills the window, a style picker
of the styles in examples/styles.json in its header bar, and the gestures of a
desktop map. It runs on Linux and macOS.

## Run it

```sh
mise run gtk:run
mise run gtk:run --style positron
mise run gtk:run --screenshot map.png  # saves the window once the map loads, then quits
```

The task builds the GObject binding's library and typelib
(`mise run gobject:build`), makes the app's environment from `uv.lock`, and runs
the app. The app needs GTK 4.20 or later and its typelib, besides what the
binding's build needs (bindings/gobject/README.md): on macOS,
`mise bootstrap packages apply` installs GTK from Homebrew; on Debian and
Ubuntu, install `gir1.2-gtk-4.0`.

## How it fits together

- `map_view.py` is a widget that owns a runtime, a map and a render session. The
  session renders offscreen on a library thread, with Metal on macOS and Vulkan
  elsewhere. A render loop waits for the session's redraw wake or a new size,
  demands a frame at the next tick of the widget's frame clock, waits for the
  frame wake, reads the frame back and shows it as a `GdkMemoryTexture`. The
  frame clock stops while the window is hidden, and so does the loop. The
  widget's `status` property follows the map's runtime events.
- `gestures.py` feeds the widget's raw input to the map's gesture recognizer:
  mouse buttons, touches, wheel and touchpad scrolling, touchpad pinches and
  keys, in logical pixels from the widget's top-left corner. The recognizer
  moves the camera itself, and keeps it gliding after a release. It asks for its
  next tick, at the next frame or at a time.
- `styles.py` reads the shared catalog, sets a style by URL or as JSON, and adds
  a style's 3D terrain once it loads. It leaves out the styles in a projection
  that a plugin registers, such as EPSG:4326, which the binding has no plugins
  for.
- `app.py` is the `Gtk.Application`, its window and its command line.

Every call to the binding runs on the main thread. A call that completes later
is a coroutine on the asyncio event loop that PyGObject runs on GLib's main
loop, and the library's streams and wakes are signals on that loop.
