import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync,
  readFileSync as read,
  writeFileSync as write,
  mkdirSync,
} from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

import { moveTables } from "./font-data.mjs";
import { parse } from "./measure.mjs";
import { buildStatic, edit, source, lab, split } from "./static-package.mjs";
const [mode, base, root, ...args] = process.argv.slice(2);
if (
  !root ||
  ![
    "reference",
    "train",
    "dynamic",
    "tables",
    "diagnose",
    "unified",
    "static",
  ].includes(mode)
)
  throw Error(
    "expected reference|train|dynamic|tables|diagnose|unified|static, named package and output directory",
  );
const hash = (data) => createHash("sha256").update(data).digest("hex");
const cache =
  process.platform === "win32"
    ? process.env.LOCALAPPDATA
    : process.platform === "darwin"
      ? join(homedir(), "Library/Caches")
      : process.env.XDG_CACHE_HOME || join(homedir(), ".cache");
const assets = join(
  process.env.MLN_BENCH_FIXTURES || join(cache, "mln-rs/bench-fixtures"),
  hash(read("tools/bench/fixtures.json")),
);
const street = JSON.parse(
  read(process.env.STYLE || join(assets, "styles/liberty.json")),
);
const faces = process.env.NEXT_STYLE
  ? JSON.parse(read(process.env.NEXT_STYLE))
  : structuredClone(street);
if (!process.env.NEXT_STYLE) {
  delete faces.glyphs;
  faces["font-faces"] = Object.fromEntries(
    ["Regular", "Italic", "Bold"].map((weight) => [
      "Noto Sans " + weight,
      "asset://fonts/NotoSans-Regular.ttf",
    ]),
  );
}
if (JSON.stringify(street) === JSON.stringify(faces))
  throw Error("expected two distinct styles");
const overlay = structuredClone(faces);
overlay.sources.pin = {
  type: "geojson",
  data: { type: "Point", coordinates: [-122.403, 37.789] },
};
overlay.layers.push({
  id: "pin",
  type: "circle",
  source: "pin",
  paint: { "circle-color": "#ff0077", "circle-radius": 20 },
});
const training = mode === "train" || mode === "diagnose";
const pkg = join(root, mode + "-pkg");
const check = join(root, mode);
const primary = "maplibre_native_c_bg.wasm";
const input = join(base, primary);
function profile(wasm) {
  const n = wasm.__write_profile(0, 0),
    p = wasm.mln_web_alloc(n, 4);
  wasm.__write_profile(p, n);
  const bytes = new Uint8Array(wasm.memory.buffer, p, n).slice();
  wasm.mln_web_free(p, n, 4);
  return bytes;
}
const trainRoute = [
  [-122.419, 37.775, 13],
  [-122.414, 37.781, 14, 15, 28],
  [-122.401, 37.792, 16, 40, 48],
  [-122.394, 37.79, 12.5],
  [-122.45, 37.765, 15],
  [-122.412, 37.75, 11],
  [-122.405, 37.785, 16.4, 75, 40],
];
const testRoute = [
  [-122.403, 37.789, 14],
  [-122.41, 37.783, 15.7, 32, 42],
  [-122.427, 37.763, 13.5],
  [-122.4, 37.78, 12, 10, 15],
];
const route = process.env.ROUTE
  ? JSON.parse(read(process.env.ROUTE))
  : mode === "train"
    ? trainRoute
    : testRoute;
const styles = training ? { street, faces } : { street, faces, overlay };
if (mode === "static" || process.env.WITH_MLT) {
  const mlt = structuredClone(street);
  mlt.sources.openmaptiles.url = "pmtiles://asset://tiles/street-mlt.pmtiles";
  styles.mlt = mlt;
}
function partition(entry, tile) {
  const { functions } = parse(read(input));
  if (
    functions.some((f) => !f.symbol) ||
    new Set(functions.map((f) => f.symbol)).size !== functions.length
  )
    throw Error("expected a named release with unique symbols");
  const stride = 8 + 4 * functions.length;
  const trained = JSON.parse(read(join(root, "train/scenario.json")));
  if (
    JSON.stringify(trained.styles) !== JSON.stringify({ street, faces }) ||
    read(join(root, "train/build.txt"), "utf8") !== hash(read(input))
  )
    throw Error("retrain this module and style");
  let moduleId;
  function hits(name) {
    const bytes = read(join(root, "train", name + ".profiles"));
    if (!bytes.length || bytes.length % stride) throw Error("invalid profile");
    const seen = new Set();
    for (let at = 0; at < bytes.length; at += stride) {
      moduleId ??= bytes.readBigUInt64LE(at);
      if (bytes.readBigUInt64LE(at) !== moduleId)
        throw Error("profiles from different modules");
      for (let i = 0; i < functions.length; i++)
        if (bytes.readUInt32LE(at + 8 + 4 * i)) seen.add(i);
    }
    return seen;
  }
  const streets = hits("street"),
    fonts = hits("faces");
  const chunks = { faces: [], rest: [] };
  // Scheduling, cache growth and the last owner of a value vary by run.
  const keep = /::web::pump::|::reserve_rehash|::rehash_in_place|::drop_slow/;
  functions.forEach(({ symbol, name }, i) => {
    if (streets.has(i) || keep.test(name)) return;
    chunks[fonts.has(i) ? "faces" : "rest"].push(symbol);
  });
  const manifest = join(check, "manifest.txt");
  write(
    manifest,
    Object.entries(chunks)
      .map(([k, v]) => [k, ...v].join("\n"))
      .join("\n\n") + "\n",
  );
  console.log(
    functions.length,
    streets.size,
    chunks.faces.length,
    chunks.rest.length,
  );
  split(
    "--multi-split",
    "--manifest",
    manifest,
    "--no-placeholders",
    "--strip-debug",
    input,
    "-o",
    join(pkg, primary),
    "--out-prefix",
    pkg + "/",
  );
  const plans = {
    [hash(JSON.stringify(street))]: [],
    [hash(JSON.stringify(faces))]: ["faces"],
    other: ["faces", "rest"],
  };
  if (mode === "tables") moveTables(pkg, join(root, "reference-pkg"));
  edit(
    entry,
    /new Worker\(new URL\("\.\/tile_worker.js"[\s\S]*?}\)/,
    "newTileWorker()",
  );
  write(
    entry,
    source(entry) +
      "\nconst plans=" +
      JSON.stringify(plans) +
      ";\n" +
      lab("style-loader.js"),
  );
  edit(tile, "let ready = null;", "let ready = null; const preload=[];");
  edit(
    tile,
    ".then((wasm) => {",
    `.then(async (wasm) => {
    for(const module of preload)await WebAssembly.instantiate(module,{primary:wasm});`,
  );
  edit(
    tile,
    "if (wasmInstance !== null) {",
    `if(data.preload){preload.push(data.preload);return;}
    if(data.moduleToLink){
      if(!ready){preload.push(data.moduleToLink);data.port.postMessage(null);return;}
      ready.then(()=>WebAssembly.instantiate(data.moduleToLink,{primary:wasmInstance})).then(()=>data.port.postMessage(null),e=>data.port.postMessage(String(e)));
      return;
    }
    if (wasmInstance !== null) {`,
  );
  for (const file of [primary, "faces.wasm", "rest.wasm"]) {
    const bytes = read(join(pkg, file));
    const m = new WebAssembly.Module(bytes);
    console.log(file, bytes.length, WebAssembly.Module.imports(m).slice(0, 2));
  }
}
function fixture() {
  cpSync("ffi/c/web-check", check, { recursive: true });
  write(
    join(check, "scenario.json"),
    JSON.stringify({
      styles,
      route,
      training,
      hold: mode === "static" && !!process.env.HOLD,
    }),
  );
  const worker = join(check, "worker.js"),
    runner = join(check, "check.mjs");
  edit(
    runner,
    "const server = createServer",
    lab("streets-server.mjs") + "\nconst server = createServer",
  );
  edit(
    runner,
    '  const url = new URL(request.url, "http://localhost");',
    `  const url = new URL(request.url, "http://localhost");
    try {if(await sceneRequest(request,response,url))return;}
    catch(error){console.error(error);errors.push(String(error));response.writeHead(404);response.end();return;}
    `,
  );
  edit(runner, '["core", "caller"]', '["core"]');
  edit(runner, "const label =", "saveResult(result); const label =");
  edit(worker, "const SIZE = 256;", "const SIZE = 512;");
  edit(
    worker,
    /\/\/ Red, with a blue[\s\S]*?const demand = alloc/,
    "const demand = alloc",
  );
  edit(worker, /  let isShown = .*;/, "  let measuring=false,token=0n;");
  edit(
    worker,
    "      let rendered = false;",
    "      let rendered = false, repaint,generation;",
  );
  edit(
    worker,
    "rendered ||= disposition === 0;",
    `const ptr=first+i*stride;
    if(disposition===0 && view().getBigUint64(ptr+8,true)===token && token!==0n){
      rendered=true;
      repaint=view().getUint8(ptr+40);
      generation=view().getBigUint64(ptr+16,true);
    }`,
  );
  edit(
    worker,
    /      scratch.clearRect[\s\S]*?seen = .*?;/,
    `if(!measuring){
    scratch.clearRect(0,0,SIZE,SIZE);
    scratch.drawImage(canvas,0,0);
  }
  settled.resolve({repaint,generation});`,
  );
  edit(
    worker,
    /  check\(await styled.done,[\s\S]*/,
    `  clearTimeout(timer);
    ${profile}
    ${lab("streets-worker.js")}
  }
  try {await show("streets");}
  catch(error){postMessage({ok:false,error:String(error),stack:error.stack,frames,spawned});}`,
  );
}
function build() {
  if (mode === "static") return buildStatic(base, pkg, check);
  cpSync(base, pkg, { recursive: true });
  cpSync("ffi/c/web-package", pkg, { recursive: true });
  const entry = join(pkg, "index.js"),
    tile = join(pkg, "tile_worker.js");
  if (mode === "reference") {
    for (const f of [primary, "mln_web_shaper_bg.wasm"])
      write(join(pkg, f), parse(read(join(base, f))).build());
    return;
  }
  edit(entry, /  mlnWebSetShaperLoader\(async[\s\S]*?\n  }\);/, "");
  edit(entry, "  mlnWebSetShaperLoader,", "");
  if (training) {
    write(join(check, "build.txt"), hash(read(input)));
    split("--instrument", "--strip-debug", input, "-o", join(pkg, primary));
    edit(
      tile,
      "onmessage = ({ data }) => {",
      `${profile}
    onmessage = ({ data }) => {
      if(data.profile){data.profile.postMessage(profile(wasmInstance));return;}`,
    );
  } else if (mode === "unified")
    write(join(pkg, primary), parse(read(input)).build());
  else partition(entry, tile);
}
mkdirSync(root, { recursive: true });
write(join(root, "assets.txt"), assets);
fixture();
build();
execFileSync(
  process.execPath,
  [join(check, "check.mjs"), pkg, "webgpu", ...args],
  {
    stdio: "inherit",
    env: { ...process.env, ASSETS: assets, MLN_WEB_CHECK_LOG: "1" },
    timeout: 160000,
  },
);
