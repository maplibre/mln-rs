# WPF example

A WPF app in C# that shows a continuous map through the .NET binding
(bindings/dotnet), on Windows: a map that fills the window, a style picker of
the styles in examples/styles.json, and the gestures of a desktop map with a
mouse, a pen, touch or a keyboard.

## Run it

```sh
mise run wpf:run     # on Windows
mise run wpf:build   # on any platform: builds the app and checks its format
```

The app references the binding's project, whose build generates the binding and
builds this checkout's C library with Cargo (bindings/dotnet/README.md). Other
platforms build the app with `EnableWindowsTargeting`, which checks it without
running it.

## How it fits together

- `MapView.cs` is an `HwndHost` that holds the map's window, a Win32 child
  window. Input to a hosted window skips WPF's input system, so the view reads
  the window's mouse, touch, pen, wheel and key messages, and passes them to the
  map's gesture recognizer, which moves the camera and keeps it gliding after a
  flick.
- `MapController.cs` owns the runtime, the map and its render session, which it
  attaches to the view's window with a Win32 window target. The session renders
  on a library thread with a device that the library makes on the platform's
  default backend, and presents to the window itself. It can't pace its own
  frames on Windows, so its redraw wake asks for a frame, which the controller
  demands at WPF's next frame, from `CompositionTarget.Rendering`, which the
  desktop compositor paces to the display. WPF renders frames only while
  something subscribes to that event, so an idle map costs nothing. The
  controller follows the wakes and the runtime's events with loops on the UI
  thread that await them.
- The window's client size, in pixels, sets the session's size, which the map's
  scale factor turns into logical pixels; the map keeps the scale factor of the
  display where it started. When the view's window goes, the controller releases
  the session's target and waits for the release, so the session never presents
  to a destroyed window, and gives a later window to the same session. Before
  the main window closes, it releases the session, the map and the runtime.
- `StyleCatalog.cs` reads the shared catalog, sets a style by URL or as JSON,
  and adds a style's 3D terrain once it loads. It leaves out the styles in a
  projection that a plugin registers, such as EPSG:4326, which the binding has
  no plugins for.

WPF can't draw over a hosted window, so the style picker sits in a toolbar above
the map and the status in a status bar below it.
