// Compile the closed direct-call graph after Rust LTO and wasm-opt. The only
// trusted edges are the release-specific entry points audited in seams.patch.
import { execFileSync } from "node:child_process";
import { readFileSync as read, writeFileSync as write } from "node:fs";
import { join } from "node:path";

import { parse } from "./measure.mjs";
import { linkerOwnership, assignData } from "./relocations.mjs";

const groups = ["primary", "faces", "mlt", "geojson"];
export function graph(path, rawInput = false) {
  const { functions } = parse(read(path));
  const raw = execFileSync(
    "cargo",
    [
      "+" + process.env.MLN_NIGHTLY,
      "-Zscript",
      join(import.meta.dirname, "graph.rs"),
      path,
      ...(rawInput ? ["--symbols"] : []),
    ],
    {
      encoding: "utf8",
      input: rawInput
        ? functions.map((f) => f.symbol + "\n").join("")
        : undefined,
      maxBuffer: 16 << 20,
      env: { ...process.env, RUSTC_WRAPPER: "" },
    },
  );
  const roots = new Set(),
    table = new Set(),
    edges = [],
    external = new Set();
  for (const line of raw.trim().split(/\r?\n/)) {
    const [kind, index, ...args] = line.split(" ");
    const id = Number(index);
    if (kind === "symbol") {
      functions[id].demangled = args.join(" ");
      functions[id].name = functions[id].demangled.replace(
        /(?<=\w)\[[0-9a-fA-F]+\]/g,
        "",
      );
    } else if (kind === "body") {
      if (edges.length !== id) throw Error("inconsistent function indices");
      edges.push(args.map(Number));
    } else {
      roots.add(id);
      if (kind === "table") table.add(id);
      else external.add(id);
    }
  }
  if (
    edges.length !== functions.length ||
    (!rawInput &&
      (functions.some((f) => !f.symbol) ||
        new Set(functions.map((f) => f.symbol)).size !== functions.length))
  )
    throw Error("need unique function names");
  return { functions, edges, roots, table, external };
}

export function partition(
  { edges, roots, functions, table, seeds = [] },
  gates,
  receivers,
) {
  const seen = new Uint8Array(edges.length);
  const visit = (id, group, work) => {
    const mask = 1 << group;
    if (seen[id] & mask) return;
    seen[id] |= mask;
    work.push(id);
  };
  // Trace each capability in isolation. All address-taken functions, including
  // every vtable slot, stay callable. Only a LoadedFace can call its methods.
  for (let group = 0; group < groups.length; group++) {
    const work = [];
    if (group === 0) for (const id of roots) visit(id, 0, work);
    for (const [id, g] of seeds) if (g === group) visit(id, g, work);
    for (const [id, g] of gates) if (g === group) visit(id, g, work);
    for (const [id, g] of receivers)
      if (g === group) for (const to of edges[id]) visit(to, g, work);
    while (work.length) {
      const id = work.pop();
      if (receivers.has(id)) continue;
      for (const to of edges[id]) if (!gates.has(to)) visit(to, group, work);
    }
  }
  const owner = Array.from(seen, (mask) =>
    mask && !(mask & (mask - 1)) ? Math.log2(mask) : 0,
  );
  // Check the final partition independently of graph traversal. Loading any
  // one chunk must be sufficient even when all the others are absent.
  for (const id of roots)
    if (owner[id]) throw Error("deferred address-taken function");
  const crossings = [];
  for (const [id, calls] of edges.entries())
    for (const to of calls) {
      if (!owner[to] || owner[id] === owner[to]) continue;
      if (gates.get(to) !== owner[to] && receivers.get(id) !== owner[to])
        throw Error(
          "unguarded edge " + functions[id].name + " -> " + functions[to].name,
        );
      crossings.push([
        groups[owner[to]],
        functions[id].name,
        functions[to].name,
      ]);
    }
  const stats = groups.map((name, g) => {
    const members = functions.filter((_, i) => owner[i] === g);
    return {
      name,
      count: members.length,
      bodyBytes: members.reduce((n, f) => n + f.body.length, 0),
    };
  });
  return { owner, stats, crossings, table: table.size, roots: roots.size };
}

export function audit(data) {
  const gates = new Map(),
    receivers = new Map();
  const entries = [
    "mln_engine::text::font_face_engine::in_process::split_font_open",
    "mln_engine::tile::mlt::split_mlt_decode",
    "mln_builtins::sources::geojson::split_geojson_describe",
  ];
  data.functions.forEach(({ name }, id) => {
    const group = entries.indexOf(name) + 1;
    if (group) {
      if (data.roots.has(id)) throw Error("gate is address-taken " + name);
      gates.set(id, group);
    }
    if (
      /^<mln_engine::text::font_face_engine::in_process::LoadedFace as mln_engine::text::font_face_engine::FontFaceShaper>::(shape|shape_batch|glyph_of|is_color_glyph|color_glyphs|rasterize_(sdf|color|palette)_batch)$/.test(
        name,
      )
    )
      receivers.set(id, 1);
  });
  if (
    gates.size !== 3 ||
    new Set(gates.values()).size !== 3 ||
    receivers.size !== 8
  )
    throw Error(
      "check gate names: " +
        data.functions
          .filter((f) =>
            /::split_(font|mlt|geojson)|LoadedFace as/.test(f.name),
          )
          .map((f) => f.name.slice(0, 160)),
    );
  const describe =
    "<mln_builtins::sources::geojson::GeoJsonSource as mln_engine::source::SourceType>::describe";
  const expected = new Map([
    ["mln_engine::text::font_face_engine::in_process::open", 1],
    [
      "<std::sys::sync::once::no_threads::Once>::call::<<std::sync::once::Once>::call_once_force<<std::sync::once_lock::OnceLock<core::option::Option<mln_engine::tile::mlt::Layer>>>::initialize<<std::sync::once_lock::OnceLock<core::option::Option<mln_engine::tile::mlt::Layer>>>::get_or_init<<mln_engine::tile::mlt::MltTile>::layer::{closure#1}>::{closure#0}, !>::{closure#0}>::{closure#0}>",
      2,
    ],
    [describe, 3],
    [describe + "::{closure#0}", 3],
  ]);
  for (const [id, calls] of data.edges.entries())
    for (const to of calls) {
      if (!gates.has(to)) continue;
      const caller = data.functions[id].name;
      if (expected.get(caller) !== gates.get(to))
        throw Error("unexpected gate caller " + caller);
      expected.delete(caller);
    }
  if (expected.size) throw Error("missing gate caller " + [...expected.keys()]);
  return { gates, receivers };
}

// A diagnostic for where to introduce another boundary. A function may have
// both an exported caller and a path from a vtable or callback.
function primaryReach(data, gates, receivers, owner) {
  const reach = new Uint8Array(owner.length);
  for (const root of data.roots) {
    const bit = data.external.has(root) ? 1 : 2;
    const work = [root];
    while (work.length) {
      const id = work.pop();
      if (reach[id] & bit || gates.has(id)) continue;
      reach[id] |= bit;
      if (!receivers.has(id)) work.push(...data.edges[id]);
    }
  }
  const totals = {
    sharedOrUnclassified: 0,
    externalOnly: 0,
    tableOnly: 0,
    both: 0,
  };
  const keys = Object.keys(totals);
  data.functions.forEach((f, id) => {
    if (!owner[id]) totals[keys[reach[id]]] += f.body.length;
  });
  return totals;
}

export function staticSplit({ input, check, pkg, primary, split }) {
  const data = graph(input);
  const { gates, receivers } = audit(data);
  const baseline = partition(data, gates, receivers);
  let ranges;
  if (process.env.RELOC) {
    ranges = linkerOwnership(
      graph(process.env.RELOC, true),
      process.env.RELOC,
      input,
      data,
      partition,
      audit,
    );
  }
  const result = partition(data, gates, receivers);
  const { owner, ...report } = result;
  report.primaryBodyBytes = primaryReach(data, gates, receivers, owner);
  console.log(
    report.roots,
    "primary roots,",
    report.table,
    "total indirect targets",
  );
  console.table(result.stats);
  write(
    join(check, "graph.json"),
    JSON.stringify({ baseline: baseline.stats, ...report }, null, 2),
  );
  const manifest = join(check, "manifest.txt");
  const lines = groups.slice(1).map((name, g) => {
    const body = data.functions
      .filter((_, i) => owner[i] === g + 1)
      .map((f) => f.symbol);
    if (!body.length) throw Error("empty chunk " + name);
    return [name, ...body].join("\n");
  });
  write(manifest, lines.join("\n\n") + "\n");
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
  if (ranges)
    assignData(
      pkg,
      [primary, "faces.wasm", "mlt.wasm", "geojson.wasm"],
      ranges,
    );
  for (const group of groups.slice(1)) {
    const module = new WebAssembly.Module(read(join(pkg, group + ".wasm")));
    if (WebAssembly.Module.imports(module).some((i) => i.module !== "primary"))
      throw Error("unexpected import in " + group);
  }
}
