import { deepStrictEqual, equal, ok, throws } from "node:assert/strict";
import { readFileSync as read } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { memory, segments } from "./font-data.mjs";
import { parse } from "./measure.mjs";
import { compact } from "./relocations.mjs";
import { partition, audit, graph } from "./static-split.mjs";

function fixture(edges, roots, indirect = []) {
  return {
    edges,
    roots: new Set([...roots, ...indirect]),
    table: new Set(indirect),
    functions: edges.map((_, i) => ({
      name: String(i),
      body: Buffer.alloc(1),
    })),
  };
}

test("a cycle under one gate moves, shared helpers and indirect targets stay", () => {
  const data = fixture([[1, 2], [3, 5, 6], [5], [4], [3], [], []], [0], [6]);
  const gates = new Map([
    [1, 1],
    [2, 2],
  ]);
  deepStrictEqual(
    partition(data, gates, new Map()).owner,
    [0, 1, 2, 1, 1, 0, 0],
  );
});

test("an unaccounted call from a retained function fails the build", () => {
  const data = fixture([[1], [2], [], [2]], [0]);
  throws(() => partition(data, new Map([[1, 1]]), new Map()), /unguarded edge/);
});

test("a late write cannot touch intervening zero bytes owned by the primary", () => {
  const original = Buffer.from([1, 0, 2, 0, 0, 0, 3, 0, 4, 0]);
  const labels = [0, 0, 1, 1, 0, 1, 1, 0, 0, 0];
  const [main, late] = compact(original, labels, 2);
  const image = memory(main);
  image[4] = 42;
  for (const { at, bytes } of late) bytes.copy(image, at);
  const wanted = Buffer.from(original);
  wanted[4] = 42;
  deepStrictEqual(image, wanted);
});

const [named, pkg] = process.argv.slice(2);
if (!named || !pkg) throw Error("expected named and split package directories");
const file = "maplibre_native_c_bg.wasm";
test("the release audit rejects a new path into a gate", () => {
  const data = graph(join(named, file));
  const { gates } = audit(data);
  const gate = gates.keys().next().value;
  data.edges.push([gate]);
  data.functions.push({ name: "unprepared caller" });
  throws(() => audit(data), /unexpected gate caller/);
  data.roots.add(gate);
  throws(() => audit(data), /address-taken/);
});

test("any link order fills disjoint table slots and restores the original memory", () => {
  const load = (f) => new WebAssembly.Module(read(join(pkg, f)));
  const main = load(file);
  const imports = {};
  for (const i of WebAssembly.Module.imports(main)) {
    equal(i.kind, "function");
    (imports[i.module] ??= {})[i.name] = () => {
      throw Error("unexpected host call " + i.name);
    };
  }
  const chunks = ["faces", "mlt", "geojson"].map((f) => load(f + ".wasm"));
  const expected = memory(segments(parse(read(join(named, file)))));
  for (const a of chunks)
    for (const b of chunks) {
      if (a === b) continue;
      const c = chunks.find((m) => m !== a && m !== b);
      const primary = new WebAssembly.Instance(main, imports).exports;
      const tables = Object.values(primary).filter(
        (t) => t instanceof WebAssembly.Table,
      );
      const snapshot = () =>
        tables.flatMap((t) =>
          Array.from({ length: t.length }, (_, i) => t.get(i)),
        );
      for (const chunk of [a, b, c]) {
        const before = snapshot();
        new WebAssembly.Instance(chunk, { primary });
        const after = snapshot();
        equal(before.length, after.length);
        let changed = 0;
        before.forEach((v, i) => {
          if (v === after[i]) return;
          equal(v, null);
          equal(typeof after[i], "function");
          changed++;
        });
        ok(changed > 0);
      }
      ok(
        Buffer.from(primary.memory.buffer, 0, expected.length).equals(expected),
      );
    }
});
