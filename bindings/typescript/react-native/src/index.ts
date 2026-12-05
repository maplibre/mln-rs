// @maplibre/native in a React Native app: loading the TurboModule installs
// the binding's native module as `globalThis.__mlnNative`, which the
// package's React Native entry (its `react-native` condition) binds, before
// that entry loads. Import the binding from here.

import "./NativeMapLibreNative";

export * from "@maplibre/native";
