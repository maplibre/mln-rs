// Read release modules with names kept by web_bind -g. Use the exact section
// bytes, since a round trip through wasm-opt can renumber functions.
import {
  readFileSync as read,
  writeFileSync as write,
  readdirSync,
} from "node:fs";
import { join } from "node:path";
import { brotliCompressSync as brotli, constants, gzipSync } from "node:zlib";

export function cursor(bytes, start = 0) {
  return {
    at: start,
    uint() {
      let n = 0;
      for (let i = 0; i < 35; i += 7) {
        const b = bytes.readUInt8(this.at++);
        n |= (b & 127) << i;
        if (b < 128) return n >>> 0;
      }
      throw new Error("invalid varuint32");
    },
    bytes(n) {
      const end = this.at + n;
      if (end > bytes.length) throw new Error("truncated");
      this.at = end;
      return bytes.subarray(end - n, end);
    },
    blob() {
      return this.bytes(this.uint());
    },
    *sections() {
      while (this.at < bytes.length) {
        const offset = this.at,
          id = this.bytes(1)[0],
          payload = this.blob();
        yield { id, payload, raw: bytes.subarray(offset, this.at) };
      }
    },
  };
}

export function uint(n) {
  const a = [];
  while (n >= 128) {
    a.push((n & 127) | 128);
    n >>>= 7;
  }
  return Buffer.from([...a, n]);
}

export function parse(bytes) {
  const module = new WebAssembly.Module(bytes);
  const names = new Map();
  const name = WebAssembly.Module.customSections(module, "name")[0];
  if (name)
    for (const { id, payload } of cursor(Buffer.from(name)).sections()) {
      if (id !== 1) continue;
      const r = cursor(payload);
      for (let n = r.uint(); n > 0; n--)
        names.set(r.uint(), r.blob().toString());
    }
  const sections = [...cursor(bytes, 8).sections()].filter(
    (s) => s.id !== 0 || cursor(s.payload).blob().toString() !== "name",
  );
  const header = bytes.subarray(0, 8);
  const code = sections.find((s) => s.id === 10);
  const r = cursor(code.payload);
  const imports = WebAssembly.Module.imports(module).filter(
    (i) => i.kind === "function",
  ).length;
  const functions = Array.from({ length: r.uint() }, (_, i) => {
    const symbol = names.get(i + imports) ?? "";
    return {
      symbol,
      name: symbol.replace(/(?<=\w)\[[0-9a-fA-F]+\]/g, ""),
      body: r.blob(),
    };
  });
  if (r.at !== code.payload.length) throw new Error("invalid code section");
  function build(bodies, omitData = false) {
    const parts = [header];
    for (const s of sections) {
      if (s === code && bodies) {
        const payload = Buffer.concat([
          uint(bodies.length),
          ...bodies.flatMap((b) => [uint(b.length), b]),
        ]);
        parts.push(Buffer.from([10]), uint(payload.length), payload);
      } else if (!omitData || s.id !== 11) parts.push(s.raw);
    }
    return Buffer.concat(parts);
  }
  return { functions, build, sections };
}
export function size(bytes) {
  return {
    raw: bytes.length,
    gzip: gzipSync(bytes, { level: 9 }).length,
    br: brotli(bytes, {
      params: {
        [constants.BROTLI_PARAM_QUALITY]: 11,
        [constants.BROTLI_PARAM_LGWIN]: 24,
      },
    }).length,
  };
}
function report(name, bytes, extra = {}) {
  console.log(name, JSON.stringify({ ...extra, ...size(bytes) }));
}
function reached(path, profile, snapshot) {
  const { functions } = parse(read(path));
  const counts = read(profile);
  // Binaryen 134 writes the module's 64-bit identifier followed by one
  // little-endian word per defined function. Only compare matching builds.
  if (counts.length !== 8 + functions.length * 4)
    throw Error("wrong profile length");
  const items = JSON.parse(read(snapshot)).items;
  const totals = new Map();
  const bodies = [];
  for (const [i, f] of functions.entries()) {
    if (!counts.readUInt32LE(8 + i * 4)) continue;
    const owner = f.name ? items[f.name].crate : "(unnamed)";
    totals.set(owner, (totals.get(owner) ?? 0) + f.body.length);
    bodies.push(f.body);
  }
  report("entered bodies only", Buffer.concat(bodies), {
    count: bodies.length,
    total: functions.length,
  });
  console.log([...totals].sort((a, b) => b[1] - a[1]).slice(0, 12));
}
function probe(path, snapshot) {
  const { functions, build } = parse(read(path));
  const items = JSON.parse(read(snapshot)).items;
  for (const f of functions)
    if (!items[f.name]) throw new Error("Unmatched function " + f.name);
  const groups = {
    engine: (s, c) => c === "mln_engine",
    style: (s, c) => c === "mln_style",
    external: (s, c) => !/^mln_|^maplibre_native_c$/.test(c),
    genericSyntax: (s) => s.includes("::<"),
    stdOwner: (s) => /^<?(alloc|core|std|hashbrown)::/.test(s),
    maps: (s) => /hashbrown|::btree::/.test(s),
    codec: (s) => /mln_wire|serde/.test(s),
    drop: (s) => s.includes("::drop_glue"),
    codecMapsDrop: (s) =>
      /mln_wire|serde|hashbrown|::btree::|::drop_glue/.test(s),
    data: () => false,
  };
  for (const [label, test] of Object.entries(groups)) {
    if (process.env.ONLY && !new RegExp(process.env.ONLY).test(label)) continue;
    let matched = 0,
      code = 0;
    const bodies = functions.map(({ name, body }) => {
      if (!test(name, items[name].crate)) return body;
      matched++;
      code += body.length;
      // No locals, unreachable, end. Only for sizing, never execute.
      return Buffer.from([0, 0, 11]);
    });
    report(label, build(bodies, label === "data"), { matched, code });
  }
}
if (import.meta.main) {
  const [mode, ...files] = process.argv.slice(2);
  if (mode === "probe") probe(...files);
  else if (mode === "reached") reached(...files);
  else if (mode === "strip") write(files[1], parse(read(files[0])).build());
  else if (mode === "size")
    for (const f of files)
      report(f, f.endsWith(".wasm") ? parse(read(f)).build() : read(f));
  else if (mode === "js")
    for (const dir of files) {
      const totals = { raw: 0, gzip: 0, br: 0 };
      for (const f of readdirSync(dir, { recursive: true }).filter(
        (f) => f.endsWith(".js") && !f.includes("shaper"),
      )) {
        const values = size(read(join(dir, f)));
        for (const k of Object.keys(totals)) totals[k] += values[k];
      }
      console.log(dir, totals);
    }
  else
    throw new Error(
      "Expected size <files...>, js <dirs...>, strip <named> <out> or probe <named> <snapshot>",
    );
}
