// The ArkTS host, for the suite: its collector, where the runtime exposes
// it, and files in the app's temporary directory.

import fs from "@ohos.file.fs";

import type { Host } from "../host.ts";

/** Ark's tools, which a debuggable app's runtime has. */
const tools = (globalThis as { ArkTools?: { forceFullGC(): void } }).ArkTools;

/** This host, for the suite, with its files in `tempDir`. */
export function arktsHost(tempDir: string): Host {
  return {
    name: "arkts",
    ...(tools === undefined ? {} : { collect: () => tools.forceFullGC() }),
    files: {
      directory: () => fs.mkdtempSync(`${tempDir}/mln-js-test-XXXXXX`),
      join: (directory, name) => `${directory}/${name}`,
      write: (path, text) => {
        const { CREATE, TRUNC, WRITE_ONLY } = fs.OpenMode;
        const file = fs.openSync(path, CREATE | TRUNC | WRITE_ONLY);
        try {
          fs.writeSync(file.fd, text);
        } finally {
          fs.closeSync(file);
        }
      },
    },
  };
}
