// Experimental second analysis. Follow the linker's references before
// wasm-bindgen removes relocations. The original and optimized modules must
// come from the same link and preserve the Rust table slots and addresses.
import { ok } from "node:assert/strict";
import { readFileSync as read, writeFileSync as write } from "node:fs";
import { join } from "node:path";

import { segments, encode, memory } from "./font-data.mjs";
import { cursor, parse } from "./measure.mjs";

function layout(file) {
  const b = read(file),
    m = parse(b),
    imports = WebAssembly.Module.imports(new WebAssembly.Module(b)).filter(
      (i) => i.kind === "function",
    ).length;
  const sections = new Map(m.sections.map((s) => [s.id, s.payload]));
  const e = cursor(sections.get(9));
  ok(
    e.uint() === 1 &&
      e.uint() === 0 &&
      e.uint() === 65 &&
      e.uint() === 1 &&
      e.uint() === 11,
  );
  const slots = Array.from({ length: e.uint() }, () => e.uint() - imports);
  const custom = new Map();
  for (const s of m.sections.filter((s) => s.id === 0)) {
    const r = cursor(s.payload);
    custom.set(r.blob().toString(), { r, end: s.payload.length });
  }
  return { m, imports, slots, sections, custom, parts: segments(m) };
}

function symbols(raw) {
  const { r } = raw.custom.get("linking");
  ok(r.uint() === 2);
  const tables = new Map(
    Array.from(r.sections(), (s) => [s.id, cursor(s.payload)]),
  );
  const s = tables.get(8),
    info = tables.get(5);
  const ro = Array.from({ length: info.uint() }, () => {
    const name = info.blob().toString();
    info.uint();
    info.uint();
    return name.startsWith(".rodata.");
  });
  ok(ro.length === raw.parts.length);
  const symbols = Array.from({ length: s.uint() }, () => {
    const kind = s.uint(),
      flags = s.uint(),
      defined = !(flags & 16);
    if (kind === 1) {
      s.blob();
      if (!defined) return;
      const index = s.uint();
      s.uint();
      s.uint();
      return raw.m.functions.length + index;
    }
    const index = s.uint();
    if (kind !== 3 && (defined || flags & 64)) s.blob();
    if (kind === 0) return index - raw.imports;
  });
  return { symbols, ro };
}

function addRelocations(raw, edges) {
  const { symbols: refs, ro } = symbols(raw);
  const n = raw.m.functions.length;
  const tableUses = new Set();
  for (const data of [false, true]) {
    const payload = raw.sections.get(data ? 11 : 10);
    const spans = (
      data ? raw.parts.map((p) => p.bytes) : raw.m.functions.map((f) => f.body)
    ).map((bytes) => {
      const start = bytes.byteOffset - payload.byteOffset;
      return [start, start + bytes.length];
    });
    const { r, end } = raw.custom.get(data ? "reloc.DATA" : "reloc.CODE");
    r.uint();
    let j = 0;
    for (let count = r.uint(); count; count--) {
      const type = r.uint(),
        at = r.uint(),
        index = r.uint();
      ok([0, 1, 2, 3, 4, 5, 6, 7, 20].includes(type));
      if ([3, 4, 5].includes(type)) r.uint();
      if (type === 0 || type >= 6) continue; // direct calls already in the graph
      while (at >= spans[j][1]) j++;
      ok(at >= spans[j][0]);
      const target = refs[index];
      ok(Number.isInteger(target));
      if (type === 1 || type === 2) {
        const slot =
          type === 1 ? cursor(payload, at).uint() : payload.readUInt32LE(at);
        ok(raw.slots[slot - 1] === target);
        tableUses.add(target);
      } else ok(target >= n);
      if (target >= 0) edges[(data ? n : 0) + j].push(target);
    }
    ok(r.at === end);
  }
  return { ro, tableUses };
}

export function linkerOwnership(
  data,
  path,
  optimized,
  finalGraph,
  partition,
  audit,
) {
  const raw = layout(path),
    final = layout(optimized);
  ok(raw.slots.length === final.slots.length);
  const before = memory(raw.parts),
    after = memory(final.parts);
  ok(
    before.length >= after.length &&
      before.subarray(0, after.length).equals(after) &&
      !before.subarray(after.length).some(Boolean),
    "changed initial memory",
  );
  const n = data.functions.length;
  for (const { bytes, at } of raw.parts) {
    data.edges.push([]);
    data.functions.push({ name: "data at " + at, body: bytes });
  }
  const { ro, tableUses } = addRelocations(raw, data.edges);
  data.roots = new Set(data.external);
  for (const id of data.table) if (!tableUses.has(id)) data.roots.add(id);
  ro.forEach((readonly, i) => {
    if (!readonly) data.roots.add(n + i);
  });
  const { gates, receivers } = audit(data);
  const { owner, stats } = partition(data, gates, receivers);
  console.log("before bindgen incl data", stats);
  // Every surviving alias of a function must agree on its ownership.
  const candidates = new Map(),
    matched = new Set();
  final.slots.forEach((id, i) => {
    const g = owner[raw.slots[i]] ?? 0;
    // Binaryen can merge several identical table targets. At least one of
    // their original symbols must still identify the optimized body.
    if (
      g &&
      id >= 0 &&
      data.functions[raw.slots[i]].demangled ===
        finalGraph.functions[id].symbol.replace(/\[\d+\]$/, "")
    )
      matched.add(id);
    if (!candidates.has(id)) candidates.set(id, g);
    else if (candidates.get(id) !== g) candidates.set(id, 0);
  });
  finalGraph.seeds = [];
  for (const [id, g] of candidates) {
    if (!g || !finalGraph.table.has(id) || finalGraph.external.has(id))
      continue;
    ok(
      matched.has(id),
      "unverified table alias " + finalGraph.functions[id].name,
    );
    finalGraph.roots.delete(id);
    finalGraph.seeds.push([id, g]);
  }
  console.log("table targets with single owner", finalGraph.seeds.length);
  return raw.parts
    .map(({ at, bytes }, i) => ({
      at,
      end: at + bytes.length,
      group: owner[n + i],
    }))
    .filter((p) => p.group);
}

// A zero gap shorter than a segment header costs less than another offset.
// Never bridge an ownership boundary, even if every byte in it starts at zero.
export function compact(img, labels, count) {
  const chunks = Array.from({ length: count }, () => []);
  for (let i = 0; i < img.length;) {
    if (!img[i] && i !== img.length - 1) {
      i++;
      continue;
    }
    const start = i,
      group = labels[i];
    let end = ++i;
    while (i < img.length && labels[i] === group && i - end < 8) {
      if (img[i] || i === img.length - 1) end = i + 1;
      i++;
    }
    chunks[group].push({ at: start, bytes: img.subarray(start, end) });
  }
  return chunks;
}

export function assignData(pkg, files, ranges) {
  const modules = files.map((file) => parse(read(join(pkg, file))));
  const parts = segments(modules[0]),
    img = memory(parts),
    labels = new Uint8Array(img.length);
  for (const { at, end, group } of ranges) labels.fill(group, at, end);
  const chunks = compact(img, labels, files.length);
  const updated = modules.map((m, i) => {
    if (i) ok(segments(m).length === 0);
    console.log(
      files[i],
      "active data",
      chunks[i].reduce((n, p) => n + p.bytes.length, 0),
    );
    return chunks[i].length || !i ? encode(m, chunks[i]) : m.build();
  });
  ok(
    memory(updated.flatMap((b) => segments(parse(b)))).equals(img),
    "changed combined data",
  );
  updated.forEach((bytes, i) => write(join(pkg, files[i]), bytes));
}
