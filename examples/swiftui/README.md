# SwiftUI example

A SwiftUI app for macOS and iOS that shows a continuous map with the Swift
binding (`bindings/swift`). It renders with Metal into a `CAMetalLayer`, moves
the camera with the library's gesture recognizer, and offers the styles of
[`examples/styles.json`](../styles.json) in a picker.

## Run it

From the repository root:

```sh
mise run swiftui:run macos
mise -E target-apple run swiftui:run ios-simulator
```

The iOS task runs the app in the simulator that devices-cli gives this checkout.
`mise run swiftui:build <platform>` builds the app without running it, into
`examples/swiftui/build/<platform>`. The tasks need Xcode, and the C library
builds for arm64 only.

To work on the app in Xcode, build it once with the task, which writes
`MapLibreExample.xcodeproj` with
[XcodeGen](https://github.com/yonaskolb/XcodeGen) from `project.yml`, and open
the project with the variables that the task sets:

```sh
native=target/swiftui-native/maplibre-native-c-<version>-macos-arm64
open -n -a Xcode --env PKG_CONFIG_PATH="$PWD/$native/lib/pkgconfig" \
  --env MLN_NATIVE="$PWD/$native" examples/swiftui/MapLibreExample.xcodeproj
```

## How it fits together

The app depends on the Swift binding as a local Swift package. The binding finds
the C library's headers and library through pkg-config, from the native archive
that the task packs for the platform, and the app embeds that archive's shared
library in its bundle.

- `MapController.swift` owns the runtime, the map and its render session. It
  attaches the session to the view's layer once the view is in a window, and has
  the library pace the session's frames to the display that shows the view. When
  the app goes to the background or the view leaves its window, the session lets
  go of the layer and keeps its tiles; a resize or a move to a display of
  another density resizes the session. The runtime's `events()` stream reports
  when the style loads or fails, and the session's frame wake, a `Signal`, when
  its frame results are ready.
- `MapSurface.swift` hosts the `CAMetalLayer`-backed view, and reports itself,
  its size and its scale factor.
- `MapGestures.swift` passes the view's touches, mouse, trackpad and keys to the
  map's `GestureRecognizer`, which pans, zooms, rotates and pitches the camera,
  and ticks it with a display link or a timer when it asks.
- `StyleCatalog.swift` reads `styles.json`, which the app bundles. The picker
  remembers its style for the next launch; `-style <key>` as a launch argument
  picks one. The map adds a style's 3D terrain once the style loads. The styles
  that need plugins, such as a projection's, are left out: the binding's default
  registry has none.
