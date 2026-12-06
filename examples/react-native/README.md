# MapLibre Native in React Native

A React Native app, on Android and iOS, that shows a map with the TypeScript
binding's React Native package,
[`@maplibre/native-react-native`](../../bindings/typescript/react-native): a
continuous map on a native view that touches move, with a picker of the styles
in [examples/styles.json](../styles.json). It draws with Vulkan or OpenGL ES on
Android, and with Metal on iOS.

## Run it

The Android app needs the `target-android` environment, and the iOS app the
`target-apple` one, with Xcode and the CocoaPods that
`mise -E target-apple bootstrap packages apply` installs. Serve the app's
JavaScript with Metro, then build the app and run it on a device, an emulator or
a simulator in another terminal:

```sh
mise run react-native:start
mise -E target-android run react-native:run android -- --device <serial>
mise -E target-apple run react-native:run ios -- --udid <udid>
```

Each builds the binding's native module, mln_js, for the platform first
(`typescript:react-native-build`). `react-native:build <platform>` builds the
app without running it, with `--release` an app that bundles its JavaScript and
needs no Metro. On Android, `--abi` picks the ABIs to build, arm64-v8a or
x86_64.

## How it fits together

The app has no native code of its own: it imports the binding from
`@maplibre/native-react-native`, whose TurboModule installs the binding in the
app's Hermes runtime, and draws on its native view, `MapLibreSurfaceView`.

- `src/MapController.ts` makes a `Runtime` and a continuous `Map`. When the view
  lends its surface, the controller acquires it as a render target, an Android
  window or a Metal layer, attaches a render session to it, and paces the
  session's frames to the display. When the platform takes the surface away, as
  when the app goes to the background, the session lets go of it and keeps the
  map for the next one. It reads the runtime's events, as a `Stream`, for the
  style's loading and failures, and adds the terrain of a style that
  examples/styles.json gives terrain once the style loads.
- `src/gestures.ts` passes the view's touches to the map's `GestureRecognizer`,
  which moves the camera, and ticks it while the map glides.
- `src/App.tsx` lays out the map, the style picker, a sheet of the styles by
  provider, and the map's status.

The app's packages of the binding are links into bindings/typescript, which
metro.config.js watches, with the shared style catalog.
