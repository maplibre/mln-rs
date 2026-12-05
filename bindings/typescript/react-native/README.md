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
compiles and runs. Nothing yet compiles the rest of the package or runs it in an
app on a device: the TurboModule's glue (`cpp/install.cpp`,
`android/src/main/jni/OnLoad.cpp`, the Kotlin module and package,
`ios/MLNMapLibreNative.mm`), the podspec, `build.gradle` and
`android/CMakeLists.txt`. An example app that CI builds, which would also show
the package in use, is still to come.
