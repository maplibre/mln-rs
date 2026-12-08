# @maplibre/native for React Native

mln-rs's TypeScript binding in a React Native app on Android and iOS: the
`@maplibre/native` package's API, over its native module, `mln_js`, linked into
a TurboModule. React Native's Hermes has no Node-API, so the module runs over
Node-API on JSI (`cpp/node_api_jsi.h`), a shim of the Node-API functions that
`mln_js` calls.

```ts
import { Runtime } from "@maplibre/native-react-native";

const runtime = new Runtime();
const map = await runtime.createMap({
  initialExtent: { width: 512, height: 512, scaleFactor: 2 },
  mapMode: "static",
});
// ...
await runtime.release();
```

The app depends on this package and `@maplibre/native`. Loading the package
loads the TurboModule, whose `install()` sets `globalThis.__mlnNative` to the
native module's exports, which `@maplibre/native`'s React Native entry
(`src/hermes.ts`, its `react-native` condition) binds. The library's threads
hand their results to the JavaScript thread through React Native's
`CallInvoker`. When React Native invalidates the module, as on a reload, the
module's environment is torn down before the runtime is: the library's objects
end, and it calls no callback after.

The package needs React Native's New Architecture, in React Native 0.80 or
later.

## Surfaces

`MapLibreSurfaceView` lends its native surface to JavaScript: a `CAMetalLayer`
on iOS, and a `SurfaceView`'s window on Android. It reports the surface's ID
with `onSurfaceAvailable` when the platform gives the view a surface, and with
`onSurfaceLost` when the platform takes it away, as when the app goes to the
background.

```tsx
<MapLibreSurfaceView
  style={StyleSheet.absoluteFill}
  onSurfaceAvailable={async ({ nativeEvent }) => {
    const target = surfaces.acquire(nativeEvent.surface, size);
    if (target !== undefined) session = await map.attach(target, options);
  }}
/>
```

`surfaces.acquire()` gives the surface as a render target, `"metal-layer"` or
`"android-window"`, at a logical size, to attach a session to or to give an
attached one with `setTarget()`. The package keeps a surface that JavaScript
acquired until `surfaces.release()`, even after its view lets go of it, so
release it once its session no longer draws on it (`cpp/surfaces.h`). A module's
teardown releases the surfaces that its runtime holds. examples/react-native is
an app over the package.

## Build

`mise run typescript:react-native-build <platform>` builds `mln_js`'s static
library into the package: for `android`, `android/libs/<abi>` for arm64-v8a and
x86_64 (with `mise -E target-android`), and for `ios`, `ios/MlnJs.xcframework`
for arm64 devices and simulators (with `mise -E target-apple`). The app's own
build compiles the TurboModule and the shim and links them with it. The
XCFramework has no x86_64 simulator slice, so a simulator build links only for
arm64, as a debug build for an Apple silicon Mac's simulator does; a build for
every simulator architecture sets `ARCHS=arm64`.

## What runs where

`mise run typescript:hermes-test` runs the binding's suite on Hermes in a
desktop host, over the same Node-API shim (`cpp/node_api_jsi.cpp`), which CI
compiles and runs. CI's react-native job builds examples/react-native, which
compiles the rest of the package for Android: the TurboModule's and the surface
view's glue, `build.gradle` and `android/CMakeLists.txt`. Its iOS half, the
podspec and the Objective-C++ in `ios/`, builds with the example's iOS app.
