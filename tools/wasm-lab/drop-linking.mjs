// Keep the original for analysis. wasm-bindgen and Binaryen must not copy
// object metadata with stale offsets into the web package.
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { dirname } from "node:path";

import { cursor } from "./measure.mjs";
const [input, output] = process.argv.slice(2);
const b = readFileSync(input);
const parts = [b.subarray(0, 8)];
for (const { id, payload, raw } of cursor(b, 8).sections()) {
  if (!id && /^(linking|reloc\..*)$/.test(cursor(payload).blob().toString()))
    continue;
  parts.push(raw);
}
mkdirSync(dirname(output), { recursive: true });
writeFileSync(output, Buffer.concat(parts));
