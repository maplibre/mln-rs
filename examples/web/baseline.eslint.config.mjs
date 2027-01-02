// Lints the JavaScript that the browser packages ship for features newer than
// the Baseline that docs/browser-support.md promises (`mise run
// check:baseline`). It knows only some features: the wasm modules, and what
// Rust calls through wasm-bindgen, are checked elsewhere.

import baseline from "eslint-plugin-baseline-js";

export default [
  {
    files: ["**/*.js"],
    plugins: { "baseline-js": baseline },
    languageOptions: { ecmaVersion: "latest", sourceType: "module" },
    linterOptions: { reportUnusedDisableDirectives: "error" },
    rules: {
      "baseline-js/use-baseline": [
        "error",
        {
          available: 2023,
          includeWebApis: { preset: "auto" },
          includeJsBuiltins: { preset: "auto" },
          // Only the WebGPU backend uses it: browsers without it need the
          // WebGL2 one.
          ignoreFeatures: ["webgpu"],
        },
      ],
    },
  },
];
