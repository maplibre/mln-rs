// Run from the workspace root. All changes to the ABI fixture and generated
// bindings live in a scratch directory. See README.md for the scope of the test.
import { execFileSync } from "node:child_process";
import {
  cpSync,
  readFileSync,
  writeFileSync,
  readdirSync,
  mkdtempSync,
} from "node:fs";
import { join } from "node:path";

import { parse } from "./measure.mjs";

const [base, plugin, ...args] = process.argv.slice(2);
if (!base || !plugin)
  throw new Error("expected named package directory and plugin wasm");
const fonts = process.env.SCENE === "vector";
const root = mkdtempSync("target/wasm-lab-");
console.log(root);
const primary = "maplibre_native_c_bg.wasm",
  shaper = "mln_web_shaper_bg.wasm";
const pkg = join(root, "pkg"),
  check = join(root, "web-check");
cpSync(base, pkg, { recursive: true });
cpSync("ffi/c/web-package", pkg, { recursive: true });
cpSync("ffi/c/web-check", check, { recursive: true });
function patch(path, from, to) {
  const text = readFileSync(path, "utf8").replaceAll("\r\n", "\n");
  if (text.split(from).length !== 2)
    throw new Error("fixture changed: " + from);
  writeFileSync(
    path,
    text.replace(from, () => to),
  );
}
const worker = join(check, "worker.js"),
  tile = join(pkg, "tile_worker.js"),
  entry = join(pkg, "index.js"),
  runner = join(check, "check.mjs");
const flags =
  "--enable-simd --enable-reference-types --enable-bulk-memory --enable-mutable-globals --enable-nontrapping-float-to-int --enable-sign-ext --enable-multivalue --enable-extended-const".split(
    " ",
  );
function split(...params) {
  execFileSync("wasm-split", params, { stdio: "inherit" });
}
function test() {
  execFileSync(process.execPath, [runner, pkg, "webgpu", plugin, ...args], {
    stdio: "inherit",
    timeout: 150000,
  });
}
if (fonts) {
  cpSync(
    "examples/web/node_modules/@fontsource/ibm-plex-sans/files/ibm-plex-sans-latin-400-normal.woff2",
    join(check, "font.woff2"),
  );
  cpSync(
    "tools/render-test/testdata/style-spec/assets/tiles/0-0-0.mvt",
    join(check, "0-0-0.mvt"),
  );
  patch(
    worker,
    "const styled = completion();",
    `
delete style.glyphs;
style["font-faces"] = { Plex: location.origin + "/font.woff2" };
Object.assign(style.layers.at(-1).layout, {"text-field":"San Francisco","text-font":["Plex"]});
style.sources.world = {type:"vector",tiles:[location.origin+"/{z}-{x}-{y}.mvt"],maxzoom:0};
style.layers.splice(2,0,{
  id:"borders",type:"line",source:"world","source-layer":"admin",
  paint:{"line-width":2,"line-color":"#00ff00"}
});
const styled = completion();`,
  );
  patch(
    worker,
    "return white > 20;",
    `let green = 0;
  for(let i=0;i<pixels.length;i+=4)
    if(pixels[i]<50 && pixels[i+1]>200 && pixels[i+2]<50) green++;
  return green > 20 && white > 20;`,
  );
  patch(
    entry,
    "await shaper.default();",
    "globalThis.fontWasm = await shaper.default();",
  );
}
const clean = [worker, tile, runner].map((f) => [f, readFileSync(f)]);
for (const f of fonts ? [primary, shaper] : [primary])
  split(
    ...flags,
    "--instrument",
    "--strip-debug",
    join(base, f),
    "-o",
    join(pkg, f),
  );

// Binaryen keeps counters per instance. Pair each tile worker's cumulative
// profile with its reply, before the session can tear down that worker.
function profile(wasm) {
  const size = wasm.__write_profile(0, 0);
  const p = wasm.mln_web_alloc
    ? wasm.mln_web_alloc(size, 4)
    : wasm.__wbindgen_malloc(size, 4);
  wasm.__write_profile(p, size);
  const result = new Uint8Array(wasm.memory.buffer, p, size).slice();
  if (wasm.mln_web_free) wasm.mln_web_free(p, size, 4);
  else wasm.__wbindgen_free(p, size, 4);
  return result;
}
patch(
  tile,
  "let ready = null;",
  `${profile}
const send = self.postMessage.bind(self);
self.postMessage = (...args) => {
  if (wasmInstance) send({profile:profile(wasmInstance)});
  send(...args);
};
let ready = null;`,
);
patch(
  worker,
  "let spawned = 0;",
  `${profile}
const profiles=new Map();
let spawned = 0;`,
);
patch(
  worker,
  'this.addEventListener("message", (event) => {',
  `this.addEventListener("message", (event) => {
  if(event.data?.profile) {
    profiles.set(this,event.data.profile);
    event.stopImmediatePropagation();
    return;
  }`,
);
patch(
  worker,
  'log(label, "shown; ending it with", end);',
  `// Exercise render bundle reuse regardless of how many frames happened
  // before the last resource arrived.
  view().setUint32(demand+4,1,true);
  for(let i=0;i<16;i++){
    const done=new Promise((resolve,reject)=>settled={resolve,reject});
    demandFrame();
    await done;
  }`,
);
patch(
  worker,
  "const spawnedAfterFirst = spawned;",
  `
  postMessage({ok:true,spawned,frames,
    map:[profile(wasm),...profiles.values()].map(p=>p.toBase64()),
    font:globalThis.fontWasm && profile(globalThis.fontWasm).toBase64()});
  await new Promise(()=>{});`,
);
patch(runner, "import { existsSync }", "import { existsSync, writeFileSync }");
patch(
  runner,
  "const label = `${backend}, ${driver} driver`;",
  `
  if(result?.map) {
    result.map.forEach((s,i)=>writeFileSync(pkg+'/map-'+driver+i+'.prof',Buffer.from(s,'base64')));
    result.map=result.map.length;
    if(result.font) {
      writeFileSync(pkg+'/font-'+driver+'.prof',Buffer.from(result.font,'base64'));
      result.font=true;
    }
  }
  const label=driver;`,
);
test();
if (fonts) {
  // Exercise tile delivery while the shaper is still in flight. Keep both
  // profiles since network order affects which callbacks the renderer runs.
  patch(runner, "pkg+'/map-'+driver", "pkg+'/map-late-'+driver");
  patch(runner, "pkg+'/font-'+driver", "pkg+'/font-late-'+driver");
  // A scheduled repaint can run while the secondary modules download.
  // Keep servicing the map for a simulated 1.5 MB transfer at 1 Mbit/s.
  patch(
    worker,
    "  view().setUint32(demand+4,1,true);",
    `
  await (await fetch("/deferred-probe")).arrayBuffer();
  view().setUint32(demand+4,1,true);`,
  );
  writeFileSync(join(check, "deferred-probe"), Buffer.alloc(1_500_000));
  patch(
    runner,
    "    response.end(body);",
    `
    if (url.pathname.endsWith("mln_web_shaper_bg.wasm") || url.pathname==="/deferred-probe") {
      const duration=url.pathname==="/deferred-probe"?12000:2000;
      const start=performance.now();
      for(let offset=0;offset<body.length;offset+=32768){
        const chunk=body.subarray(offset,offset+32768);
        const deadline=start+duration*(offset+chunk.length)/body.length;
        await new Promise(r=>setTimeout(r,Math.max(0,deadline-performance.now())));
        response.write(chunk);
      }
      response.end();
    } else response.end(body);`,
  );
  test();
}
for (const [f, data] of clean) writeFileSync(f, data);
for (const [name, f] of [
  ["map", primary],
  ...(fonts ? [["font", shaper]] : []),
]) {
  const profiles = readdirSync(pkg)
    .filter((s) => s.startsWith(name + "-") && s.endsWith(".prof"))
    .map((s) => join(pkg, s));
  const merged = join(root, name + ".prof");
  split("--merge-profiles", ...profiles, "-o", merged);
  // The watchdog can run during the download even if it never fired during
  // training. Keep the pump in every primary instance.
  const keep = [];
  if (name === "map") {
    const file = join(root, "pump.txt");
    const pump = parse(readFileSync(join(base, f))).functions.filter((f) =>
      f.symbol.includes("::web::pump::"),
    );
    if (!pump.length) throw Error("expected a named release module");
    writeFileSync(file, pump.map((f) => f.symbol).join("\n"));
    keep.push("--keep-funcs", "@" + file);
  }
  split(
    ...flags,
    ...keep,
    "--profile",
    merged,
    "--no-placeholders",
    "--strip-debug",
    join(base, f),
    "-o1",
    join(pkg, f),
    "-o2",
    join(pkg, name + ".cold.wasm"),
  );
  for (const file of [f, name + ".cold.wasm"]) {
    const bytes = readFileSync(join(pkg, file));
    console.log(file, bytes.length, parse(bytes).functions.length, "functions");
  }
}

// The first frame has to work with just the primary. Load the rest at an
// explicit boundary, before changing the scene or calling the plugin API.
patch(
  worker,
  'log(label, "shown; ending it with", end);',
  `
  if (label==="the first session") {
    log("first frame checked, requesting deferred modules");
    await glue.loadRest(wasm,liveWorkers);
  }
  log(label, "shown; ending it with", end);`,
);
patch(
  entry,
  'new Worker(new URL("./tile_worker.js", import.meta.url), {\n        type: "module",\n      })',
  `newTileWorker()`,
);
patch(
  entry,
  "let configured = false;",
  `
let configured=false, deferred;
function newTileWorker() {
  const worker = new Worker(new URL("./tile_worker.js", import.meta.url), {type:"module"});
  if (deferred) worker.postMessage({preload:deferred});
  return worker;
}
export async function loadRest(primary,workers) {
  const compile=name=>WebAssembly.compileStreaming(fetch(new URL(name+".cold.wasm",import.meta.url)));
  const [cold,font]=await Promise.all([compile("map"),globalThis.fontWasm && compile("font")]);
  await WebAssembly.instantiate(cold,{primary});
  if(font) await WebAssembly.instantiate(font,{primary:globalThis.fontWasm});
  deferred=cold;
  await Promise.all([...workers].map(worker=>new Promise(resolve=>{
    const {port1,port2}=new MessageChannel();
    port1.onmessage=()=>{port1.close();resolve()};
    worker.postMessage({cold,port:port2},[port2]);
  })));
}`,
);
patch(tile, "let ready = null;", "let ready = null, preload;");
patch(
  tile,
  ".then((wasm) => {",
  `.then(async (wasm) => {
        if(preload) await WebAssembly.instantiate(preload,{primary:wasm});`,
);
patch(
  tile,
  "if (wasmInstance !== null) {",
  `if(data.preload) {
    preload=data.preload;
    return;
  }
  if (data.cold) {
    ready.then(()=>WebAssembly.instantiate(data.cold,{primary:wasmInstance})).then(()=>data.port.postMessage(true)).catch(fatal);
    return;
  }
  if (wasmInstance !== null) {`,
);
test();
