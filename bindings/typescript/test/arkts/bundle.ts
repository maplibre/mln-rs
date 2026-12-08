// Bundles the ArkTS test HAP's modules: the suite's runner, with the
// package's ArkTS entry and the suites, and the ability that it runs beside,
// each one ES module lowered to what ArkTS's engine runs. OpenHarmony's
// system modules, hypium and the native module stay imports, which the HAP's
// build (tools/ohos-test-hap.sh) resolves to records:
//
//     node test/arkts/bundle.ts <out>

import { fileURLToPath } from "node:url";

import { build } from "vite";

const out = process.argv[2];
if (out === undefined) {
  throw new Error("usage: node test/arkts/bundle.ts <out>");
}
const here = (path: string): string =>
  fileURLToPath(new URL(path, import.meta.url));
await build({
  configFile: false,
  logLevel: "warn",
  build: {
    outDir: out,
    emptyOutDir: false,
    minify: false,
    target: "es2017",
    lib: {
      entry: {
        TestRunner: here("TestRunner.ts"),
        TestAbility: here("TestAbility.ts"),
      },
      formats: ["es"],
      fileName: (_format, name) => `${name}.js`,
    },
    rolldownOptions: {
      external: [/^@ohos[./]/, /^lib\w+\.so$/],
      // ArkTS has BigInt, so its literals stay as they are.
      onLog(level, log, handler) {
        if (log.code !== "TOLERATED_TRANSFORM") {
          handler(level, log);
        }
      },
    },
  },
});
