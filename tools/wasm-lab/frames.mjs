// Compare warmed end-to-end frame throughput on the same web-check scene.
// Use fresh workers to avoid carrying the map's state across the two builds.
import { execFileSync } from "node:child_process";
import { cpSync, readFileSync, writeFileSync, mkdtempSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, constants } from "node:zlib";

import { parse } from "./measure.mjs";

const [base, split, plugin, ...args] = process.argv.slice(2);
const dir = mkdtempSync("target/wasm-frames-");
const pkg = join(dir, "base"),
  check = join(dir, "web-check");
cpSync(join(split, "web-check"), check, { recursive: true });
cpSync(base, pkg, { recursive: true });
cpSync("ffi/c/web-package", pkg, { recursive: true });
for (const f of ["maplibre_native_c_bg.wasm", "mln_web_shaper_bg.wasm"])
  writeFileSync(join(pkg, f), parse(readFileSync(join(pkg, f))).build());

const worker = join(check, "worker.js");
let src = readFileSync(worker, "utf8").replaceAll("\r\n", "\n");
const start = src.indexOf('if (label==="the first session")');
const end = src.indexOf('log(label, "shown;', start);
if (start < 0 || end < 0) throw Error("expected split.mjs fixture");
src =
  src.slice(0, start) +
  `
  const first=performance.now();
  await glue.loadRest?.(wasm,liveWorkers);
  const linked=performance.now();
  async function run(n) {
    for(let i=0;i<n;i++){
      const frame=new Promise((resolve,reject)=>settled={resolve,reject});
      view().setUint32(demand+4,1,true); // MLN_FRAME_DEMAND_FORCE
      view().setBigUint64(demand+8,42n,true);
      demandFrame();
      await frame;
    }
  }
  await run(50);
  const t=performance.now();
  await run(250);
  postMessage({ok:true,spawned,first,link:linked-first,frame:(performance.now()-t)/250});
  await new Promise(()=>{});
` +
  src.slice(end);
// Only read pixels to check the first frame. GPU readback would dominate
// repeated measurements. Drain a frame result before requesting the next.
src = src
  .replace(
    '  let seen = "no frame";',
    '  let measuring = false; let seen = "no frame";',
  )
  .replace("  await run(50);", "  measuring=true; await run(50);")
  .replace(
    "        rendered ||= disposition === 0;",
    "        rendered ||= disposition === 0 && (!measuring || view().getBigUint64(first+i*stride+8,true)===42n);",
  )
  .replace(
    "      frames++;",
    "      frames++; if(measuring){settled.resolve();return;}",
  );
writeFileSync(worker, src);
// A controlled bottleneck on the Wasm payload only. The fixture serves JS,
// tiles and font data over loopback. Precompress outside the timed run.
const slow = !!process.env.SLOW_WASM;
if (slow) {
  const server = join(check, "check.mjs");
  const before = readFileSync(server, "utf8").replaceAll("\r\n", "\n");
  const after = before
    .replace(
      "const server = createServer",
      "let freeAt=0;\nconst server = createServer",
    )
    .replace(
      "const body = await readFile(file);",
      `
    if (url.pathname.startsWith("/pkg/") && file.endsWith(".wasm")) {
      const br=await readFile(file+".br");
      console.log("Wasm request",url.pathname,br.length);
      response.writeHead(200,{"content-type":"application/wasm","content-encoding":"br","content-length":br.length});
      for(let offset=0;offset<br.length;offset+=4096) {
        const chunk=br.subarray(offset,offset+4096);
        if(!offset)freeAt=Math.max(freeAt,performance.now());
        freeAt+=chunk.length/125;
        await new Promise(r=>setTimeout(r,Math.max(1,freeAt-performance.now())));
        if(response.destroyed) return;
        response.write(chunk);
      }
      response.end();
      return;
    }
    const body = await readFile(file);`,
    );
  if (!after.includes("Wasm request"))
    throw Error("unexpected web-check server");
  writeFileSync(server, after);
  cpSync(join(split, "pkg"), join(dir, "split"), { recursive: true });
  for (const name of ["base", "split"]) {
    const files = ["maplibre_native_c_bg.wasm", "mln_web_shaper_bg.wasm"];
    if (name === "split") files.push("map.cold.wasm", "font.cold.wasm");
    for (const f of files) {
      const file = join(dir, name, f);
      writeFileSync(
        file + ".br",
        brotliCompressSync(readFileSync(file), {
          params: {
            [constants.BROTLI_PARAM_QUALITY]: 11,
            [constants.BROTLI_PARAM_LGWIN]: 24,
          },
        }),
      );
    }
  }
}
const samples = {};
const rounds = slow ? 1 : 5;
for (let i = 0; i < rounds; i++) {
  for (const kind of i % 2 ? ["split", "base"] : ["base", "split"]) {
    const out = execFileSync(
      process.execPath,
      [
        join(check, "check.mjs"),
        kind === "base" ? pkg : slow ? join(dir, "split") : join(split, "pkg"),
        "webgpu",
        plugin,
        ...args,
      ],
      { encoding: "utf8", timeout: 90000 },
    );
    console.log(kind, out.trim());
    for (const [, driver, row] of out.matchAll(/(core|caller) driver: (.+)/g)) {
      (samples[kind + "-" + driver] ??= []).push(JSON.parse(row));
    }
  }
}
for (const [name, rows] of Object.entries(samples)) {
  console.log(
    name,
    Object.fromEntries(
      ["first", "link", "frame"].map((k) => [
        k,
        rows.map((r) => r[k]).sort((a, b) => a - b)[Math.floor(rounds / 2)],
      ]),
    ),
  );
}
