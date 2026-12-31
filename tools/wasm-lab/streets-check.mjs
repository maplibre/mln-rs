import { deepStrictEqual, ok } from "node:assert/strict";
// Rerun the generated packages without retraining or changing the split.
import { execFileSync } from "node:child_process";
import {
  readFileSync as read,
  readdirSync,
  writeFileSync as write,
  cpSync,
} from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, brotliDecompressSync, constants } from "node:zlib";
const [root, ...args] = process.argv.slice(2);
const slow = !!process.env.SLOW_WASM;
const direct = !!process.env.FACES_FIRST;
const verify = !!process.env.VERIFY;
const reverse = verify && !!process.env.REVERSE;
const only = process.env.ISOLATE;
if (only)
  ok(
    process.env.SPLIT === "static" &&
      !direct &&
      ["mlt", "faces", "geojson"].includes(only),
  );
const suffix =
  (only ? "-" + only : "") +
  (slow ? "-slow" : "") +
  (direct ? "-direct" : "") +
  (verify ? "-verify" : "") +
  (reverse ? "-reverse" : "");
function compress(bytes, path) {
  try {
    const cached = read(path + ".br");
    if (brotliDecompressSync(cached).equals(bytes)) return cached;
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
  }
  return brotliCompressSync(bytes, {
    params: {
      [constants.BROTLI_PARAM_QUALITY]: 11,
      [constants.BROTLI_PARAM_LGWIN]: 24,
    },
  });
}
const ref = "reference",
  split = process.env.SPLIT || "dynamic";
const map = "maplibre_native_c_bg.wasm";
const directory = (mode) => join(root, mode + suffix);
const sizes = {};
for (const mode of reverse ? [split, ref] : [ref, split]) {
  const pkg = join(root, mode + "-pkg"),
    check = directory(mode);
  const original = join(root, mode);
  const scene = JSON.parse(read(join(original, "scenario.json")));
  if (suffix)
    scene.hold =
      mode === "static" && !!process.env.HOLD && (!only || only === "faces");
  if (only === "geojson") {
    const { street, overlay } = scene.styles;
    street.sources.pin = overlay.sources.pin;
    street.layers.push(overlay.layers.at(-1));
    scene.styles = { overlay: street };
  } else if (only) scene.styles = { [only]: scene.styles[only] };
  if (direct)
    scene.styles = { faces: scene.styles.faces, overlay: scene.styles.overlay };
  if (verify) {
    scene.route = [
      [-122.403, 37.789, 13.7, 27, 18],
      [-122.393, 37.795, 16.3, 65, 39],
      [-122.443, 37.772, 14.3, 2, 30],
      [-122.42, 37.755, 12.3],
      [-122.407, 37.782, 15, 10, 15],
    ];
    scene.benchmark = true;
  }
  if (suffix) {
    cpSync(original, check, {
      recursive: true,
      filter: (file) => !/\.(rgba|png|profiles)$|result\.json$/.test(file),
    });
    write(join(check, "scenario.json"), JSON.stringify(scene));
  }
  for (const f of readdirSync(pkg, { recursive: true })) {
    if (!/\.(wasm|js)$/.test(f)) continue;
    const path = join(pkg, f),
      bytes = read(path),
      br = compress(bytes, path);
    sizes[mode + "/" + f] = [bytes.length, br.length];
    if (f.endsWith(".wasm")) write(path + ".br", br);
  }
  console.log(mode, sizes);
  if (suffix)
    execFileSync(
      process.execPath,
      [join(check, "check.mjs"), pkg, "webgpu", ...args],
      {
        stdio: "inherit",
        timeout: 160000,
        env: { ...process.env, ASSETS: read(join(root, "assets.txt"), "utf8") },
      },
    );
}
write(join(root, split + "-sizes.json"), JSON.stringify(sizes, null, 2));
function load(mode) {
  const { samples, checkpoints, during } = JSON.parse(
    read(join(directory(mode), "result.json")),
  );
  const font = mode === split ? "faces.wasm" : "mln_web_shaper_bg.wasm";
  const scene = JSON.parse(read(join(directory(mode), "scenario.json")));
  deepStrictEqual(
    samples.map((s) => s.name),
    Object.keys(scene.styles).flatMap((key) =>
      scene.route.map((_, i) => key + i),
    ),
  );
  if (scene.hold) {
    deepStrictEqual(
      during.map((s) => s.camera),
      scene.route.slice(0, 3),
    );
    ok(
      new Set(during.map((s) => s.hash)).size === 3 &&
        during.every((s) => s.colors >= 500 && s.frames >= 10),
    );
  }
  if (only) {
    const extra =
      mode === split ? [only + ".wasm"] : only === "faces" ? [font] : [];
    deepStrictEqual(
      Object.values(checkpoints).map((c) => c.requests),
      [[map, ...extra]],
    );
  } else {
    if (!direct) {
      deepStrictEqual(checkpoints.street.requests, [map]);
      for (const ext of [".pmtiles", ".pbf", ".png", ".json"])
        ok(checkpoints.street.resources[ext] > 0);
    }
    deepStrictEqual(checkpoints.faces.requests, [map, font]);
    ok(checkpoints.faces.resources[".ttf"] > 0);
    const extra = split === "static" ? "geojson.wasm" : "rest.wasm";
    deepStrictEqual(
      checkpoints.overlay.requests,
      mode === split ? [map, font, extra] : [map, font],
    );
    if (split === "static" && !direct)
      deepStrictEqual(
        checkpoints.mlt.requests,
        mode === split ? [map, font, extra, "mlt.wasm"] : [map, font],
      );
  }
  const frames = {};
  for (const { name } of samples)
    frames[name] = read(join(directory(mode), name + ".rgba"));
  const center = (512 * 256 + 256) * 4;
  if (frames.overlay0)
    deepStrictEqual(
      [...frames.overlay0.subarray(center, center + 4)],
      [255, 0, 119, 255],
    );
  if (frames.street0 && frames.faces0)
    ok(!frames.street0.equals(frames.faces0));
  return frames;
}
const a = load(ref),
  b = load(split);
deepStrictEqual(Object.keys(a), Object.keys(b));
for (const [name, bytes] of Object.entries(a)) {
  ok(bytes.length === 512 * 512 * 4 && bytes.length === b[name].length);
  let changed = 0,
    worst = 0;
  for (let i = 0; i < bytes.length; i += 4) {
    let peak = 0;
    for (let j = i; j < i + 4; j++)
      peak = Math.max(peak, Math.abs(bytes[j] - b[name][j]));
    if (peak) changed++;
    worst = Math.max(worst, peak);
  }
  console.log(name, { changed, worst });
  ok(changed < 512 * 512 * 0.001, "more than 0.1% of pixels differ");
}
