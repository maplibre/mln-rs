# MapLibre Native in ArkUI

An OpenHarmony app with one ArkUI page that shows a map with the TypeScript
binding's HAR, [`@maplibre/native`](../../bindings/typescript/ohpm): a
continuous map on an `XComponent`'s surface that touches move, with a menu of
the styles in [examples/styles.json](../styles.json). It draws with Vulkan where
the device has a Vulkan driver, and with OpenGL ES elsewhere, as on the
emulator.

## Run it

The tasks need the `target-ohos` environment, whose OpenHarmony SDK builds the
app:

```sh
mise -E target-ohos run arkui:build  # the HAP, into build/x86_64/entry.hap
mise -E target-ohos run arkui:run    # build it, then install and start it on this checkout's emulator
```

`arkui:build` packs the binding's HAR first (`typescript:ohpm`), unless
`--har <file>` names one, and builds for the emulator's x86_64 unless
`--abi arm64-v8a`.

## How it fits together

- `entry/src/main/ets/pages/Index.ets` shows the `XComponent`, the style menu
  and the map's status, and reports the component's surface and touches.
- `entry/src/main/ets/map/MapController.ets` makes a `Runtime` and a continuous
  `Map`. The library's OpenHarmony window target takes the surface's
  `OHNativeWindow`, which ArkTS can't reach, so the app's one native module,
  `entry/src/main/cpp/ohos_window.c`, gets the window from the surface's ID. A
  render target that takes the surface's ID is still to come in the TypeScript
  binding's HAR; until then, an app of the HAR carries this module. The
  controller attaches a render session to the window, gives the session each new
  window, and paces its frames to the display. It reads the runtime's events, as
  a `Stream`, for the style's loading and failures, and adds the terrain of a
  style that examples/styles.json gives terrain once the style loads.
- `entry/src/main/ets/map/gestures.ets` passes the component's touches to the
  map's `GestureRecognizer`, which moves the camera, and ticks it at the
  display's frames while the map glides.
- `entry/src/main/ets/map/styles.ets` reads the style catalog, which the app
  carries as its raw file `styles.json`.

DevEco Studio builds apps with hvigor, which needs its IDE's installation, so
`build-hap.sh` calls the OpenHarmony SDK's own tools instead, as the binding's
ArkTS suite does: CMake builds the native module with the SDK's toolchain file,
ets-loader compiles the pages with its webpack configuration (with the ArkTS
linter's findings as errors: `webpack.config.cjs` gives it the app's API level),
es2abc merges them with the HAR's module, restool compiles the resources, and
`tools/ohos-pack-hap.sh` packs and signs the HAP with the SDK's tools. That
pipeline of ets-loader rejects components that a `ForEach` builds, so the page
offers the styles in a `Select` menu rather than a list.
