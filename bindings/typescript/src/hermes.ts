// The package's entry on React Native (package.json's `react-native`
// condition): the binding's API, over the native module that the package's
// TurboModule installs into Hermes as `globalThis.__mlnNative`
// (react-native/README.md). React Native's own hosts, and the suite's
// desktop Hermes host, run it.

import "./runtime/dispose.ts";
// The class of the streams that the native module makes registers as its
// module loads, which Metro's inlined requires would put off until the app
// names `Stream`.
import "./runtime/stream.ts";
import { MapLibreError } from "./generated/errors.ts";
import { bind, type Module } from "./runtime/native.ts";
import { create } from "./runtime/object.ts";

export * from "./index.ts";

const module = (globalThis as { __mlnNative?: Module }).__mlnNative;
if (module === undefined) {
  throw new Error(
    "the native module isn't installed: link @maplibre/native's TurboModule, which installs it",
  );
}
bind(module, create, MapLibreError);
