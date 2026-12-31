// Package the whole WebGPU engine with no style, fixture or browser input.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync,
  mkdirSync,
  readFileSync as read,
  writeFileSync as write,
} from "node:fs";
import { join } from "node:path";

import { staticSplit } from "./static-split.mjs";
const flags =
  "--enable-simd --enable-reference-types --enable-bulk-memory --enable-mutable-globals --enable-nontrapping-float-to-int --enable-sign-ext --enable-multivalue --enable-extended-const".split(
    " ",
  );
export const split = (...params) =>
  execFileSync("wasm-split", [...flags, ...params], { stdio: "inherit" });
export const source = (file) => read(file, "utf8").replaceAll("\r\n", "\n");
export const lab = (file) => source(join(import.meta.dirname, file));
export function edit(file, from, to) {
  const before = source(file);
  if (!(from instanceof RegExp ? from.test(before) : before.includes(from)))
    throw Error("fixture changed " + from);
  write(
    file,
    before.replace(from, () => to),
  );
}

export function buildStatic(base, pkg, check) {
  mkdirSync(check, { recursive: true });
  const primary = "maplibre_native_c_bg.wasm";
  const input = join(base, primary);
  cpSync(base, pkg, { recursive: true });
  cpSync("ffi/c/web-package", pkg, { recursive: true });
  const entry = join(pkg, "index.js"),
    tile = join(pkg, "tile_worker.js");
  edit(entry, /  mlnWebSetShaperLoader\(async[\s\S]*?\n  }\);/, "");
  edit(entry, "  mlnWebSetShaperLoader,", "");
  staticSplit({ input, check, pkg, primary, split });
  edit(
    entry,
    /new Worker\(new URL\("\.\/tile_worker.js"[\s\S]*?}\)/,
    "newTileWorker()",
  );
  edit(entry, "function configure() {", "function configure(primary) {");
  edit(
    entry,
    "configured = true;",
    "configured = true; bindings.mlnSetCapabilityLoader(id=>ensure(primary,id));",
  );
  const integrity = Object.fromEntries(
    ["faces", "mlt", "geojson"].map((file) => [
      file,
      "sha256-" +
        createHash("sha256")
          .update(read(join(pkg, file + ".wasm")))
          .digest("base64"),
    ]),
  );
  write(
    entry,
    source(entry).replaceAll("  configure();", "  configure(exports);") +
      "\nconst integrity=" +
      JSON.stringify(integrity) +
      ";\n" +
      lab("static-loader.js"),
  );
  edit(
    tile,
    "let ready = null;",
    `let ready=null;
  const preload=[];
  async function install(primary,{id,module}){
    await WebAssembly.instantiate(module,{primary});
    bindings.mlnCapabilityLinked(id);
  }`,
  );
  edit(
    tile,
    ".then((wasm) => {",
    `.then(async (wasm) => {
    for(const chunk of preload)await install(wasm,chunk);`,
  );
  edit(
    tile,
    "if (wasmInstance !== null) {",
    `if(data.preload){preload.push(data.preload);return;}
    if(data.extension){
      if(!ready){preload.push(data.extension);data.port.postMessage(null);return;}
      ready.then(()=>install(wasmInstance,data.extension)).then(()=>data.port.postMessage(null),e=>data.port.postMessage(String(e)));
      return;
    }
    if (wasmInstance !== null) {`,
  );
}

if (import.meta.main) {
  const [base, root] = process.argv.slice(2);
  if (!base || !root)
    throw Error("expected named package and output directory");
  buildStatic(base, join(root, "static-pkg"), join(root, "static"));
}
