import { deepStrictEqual, ok } from "node:assert/strict";
// Experimental attribution only. An equal byte range is evidence of shared
// font constants, never proof of exclusive ownership or immutability.
import { readFileSync as read, writeFileSync as write } from "node:fs";
import { join } from "node:path";

import { cursor, parse, uint } from "./measure.mjs";

export function segments(module) {
  const data = module.sections.find((s) => s.id === 11);
  if (!data) return [];
  const r = cursor(data.payload);
  const result = Array.from({ length: r.uint() }, () => {
    // These builds use only active memory-zero segments with positive offsets.
    ok(r.uint() === 0 && r.uint() === 65);
    const at = r.uint();
    ok(r.uint() === 11);
    return { at, bytes: r.blob() };
  });
  ok(r.at === data.payload.length);
  return result;
}
function section(id, bytes) {
  return Buffer.concat([Buffer.from([id]), uint(bytes.length), bytes]);
}
export function encode(module, parts) {
  const count = uint(parts.length);
  const payload = [count];
  for (const { at, bytes } of parts) {
    const offset = uint(at);
    // Offsets in i32.const are signed.
    if (offset.at(-1) & 64) offset[offset.length - 1] |= 128;
    payload.push(
      Buffer.from([0, 65]),
      offset,
      Buffer.from(offset.at(-1) & 128 ? [0, 11] : [11]),
      uint(bytes.length),
      bytes,
    );
  }
  return Buffer.concat([
    module.build().subarray(0, 8),
    ...module.sections
      .filter((s) => s.id !== 11)
      .map((s) => (s.id === 12 ? section(12, count) : s.raw)),
    section(11, Buffer.concat(payload)),
  ]);
}
export function memory(parts) {
  const image = Buffer.alloc(
    Math.max(...parts.map(({ at, bytes }) => at + bytes.length)),
  );
  for (const { at, bytes } of parts) bytes.copy(image, at);
  return image;
}
export function moveTables(pkg, reference) {
  const primary = "maplibre_native_c_bg.wasm",
    faces = "faces.wasm";
  const load = (dir, file) => parse(read(join(dir, file)));
  const map = load(pkg, primary),
    font = load(pkg, faces);
  ok(segments(font).length === 0);
  const engine = memory(segments(load(reference, primary)));
  const shaper = memory(segments(load(reference, "mln_web_shaper_bg.wasm")));
  // Match complete 256-byte windows using a short candidate index. Compare
  // whole windows on both sides to exclude duplicates in the original engine.
  const index = new Set();
  for (let i = 0; i + 256 <= shaper.length; i += 4)
    index.add(shaper.readUInt32LE(i));
  const parts = segments(map),
    stay = [],
    move = [];
  for (const { at, bytes } of parts) {
    let start = 0,
      last;
    for (let i = 0; i < bytes.length; i += 256) {
      const window = bytes.subarray(i, i + 256);
      const target =
        window.length === 256 &&
        index.has(window.readUInt32LE()) &&
        shaper.includes(window) &&
        !engine.includes(window)
          ? move
          : stay;
      if (last && last !== target) {
        last.push({ at: at + start, bytes: bytes.subarray(start, i) });
        start = i;
      }
      last = target;
    }
    last?.push({ at: at + start, bytes: bytes.subarray(start) });
  }
  console.log(
    "deferred data",
    move.length,
    move.reduce((n, s) => n + s.bytes.length, 0),
  );
  const hot = encode(map, stay),
    deferred = encode(font, move);
  deepStrictEqual(
    memory([...segments(parse(hot)), ...segments(parse(deferred))]),
    memory(parts),
  );
  write(join(pkg, primary), hot);
  write(join(pkg, faces), deferred);
}
