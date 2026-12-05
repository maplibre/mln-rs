// Bundles the package's ArkTS entry (src/arkts.ts) into the HAR's one
// module, index.js, lowered to what ArkTS's engine runs, such as `using`
// declarations, which it lacks. The native module stays an import, which
// ArkTS resolves by its library's name:
//
//     vite build -c ohpm/vite.config.ts --outDir <dir>

import { fileURLToPath } from "node:url";

import { defineConfig } from "vite";

export default defineConfig({
  logLevel: "warn",
  build: {
    emptyOutDir: false,
    minify: false,
    target: "es2017",
    lib: {
      entry: fileURLToPath(new URL("../src/arkts.ts", import.meta.url)),
      formats: ["es"],
      fileName: () => "index.js",
    },
    rolldownOptions: {
      external: [/^lib\w+\.so$/],
      // ArkTS has BigInt, so its literals stay as they are.
      onLog(level, log, handler) {
        if (log.code !== "TOLERATED_TRANSFORM") {
          handler(level, log);
        }
      },
    },
  },
});
