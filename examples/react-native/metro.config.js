const path = require("node:path");

const { getDefaultConfig, mergeConfig } = require("@react-native/metro-config");

// The app's packages of the binding are links into bindings/typescript, and
// its style catalog is examples/styles.json, so Metro watches both. It skips
// what they hold besides: the binding's tools, builds and tests, and the other
// examples' packages and builds.
const examples = path.resolve(__dirname, "..");
const binding = path.resolve(__dirname, "../../bindings/typescript");

/** A regular expression that matches the files under `dir`. */
const under = (dir) =>
  new RegExp(`^${dir.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}/.*`);

/** @type {import('@react-native/metro-config').MetroConfig} */
module.exports = mergeConfig(getDefaultConfig(__dirname), {
  watchFolders: [examples, binding],
  resolver: {
    // What the binding's packages import, such as React Native, resolves
    // from the app.
    nodeModulesPaths: [path.join(__dirname, "node_modules")],
    blockList: [
      under(path.join(binding, "node_modules")),
      under(path.join(binding, "build")),
      under(path.join(binding, "test")),
      under(path.join(binding, "react-native/android")),
      under(path.join(binding, "react-native/ios")),
      /\/examples\/(?!react-native\/)[^/]+\/(node_modules|dist|build)\/.*/,
      /\/(android|ios)\/(build|Pods)\/.*/,
    ],
  },
});
