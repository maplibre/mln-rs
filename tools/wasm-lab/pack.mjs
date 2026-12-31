// Reversible transport experiment. Group instruction operands before Brotli.
// This parser handles the release build's instructions, not arbitrary Wasm.
import { readFileSync } from "node:fs";

import { parse, size } from "./measure.mjs";

function transform(input, decode = false) {
  const streams = decode ? null : Array.from({ length: 7 }, () => []);
  const bytes = decode ? new Uint8Array(input.length - 28) : input;
  const at = decode
    ? new Uint32Array(input.buffer, input.byteOffset, 7).slice()
    : null;
  const peek = (channel = 0) => (decode ? input[at[channel]] : bytes[pos]);
  let pos = 0;
  function copy(channel = 0, n = 1) {
    if (pos + n > bytes.length) throw Error("unexpected end");
    if (decode) {
      while (n--) bytes[pos++] = input[at[channel]++];
    } else while (n--) streams[channel].push(bytes[pos++]);
  }
  function leb(channel = 0) {
    let x = 0,
      shift = 0;
    do {
      x |= (peek(channel) & 127) << shift;
      shift += 7;
      copy(channel);
    } while (bytes[pos - 1] & 128);
    return x;
  }
  function address() {
    leb();
    leb(3);
  }
  function op() {
    const b = peek();
    copy();
    if (b === 16) leb(1);
    else if (b === 65 || b === 66) leb(b === 65 ? 2 : 4);
    else if (b === 67 || b === 68) copy(5, b === 67 ? 4 : 8);
    else if (b >= 40 && b <= 62) address();
    else if (b === 17) {
      leb();
      leb();
    } else if (b === 14) {
      for (let n = leb() + 1; n; n--) leb();
    } else if (b === 28) copy(0, leb());
    else if (
      (b >= 2 && b <= 4) ||
      b === 12 ||
      b === 13 ||
      (b >= 32 && b <= 38) ||
      b === 63 ||
      b === 64 ||
      b === 208 ||
      b === 210
    )
      leb();
    else if (b === 252) {
      const sub = leb();
      if ([8, 10, 12, 14].includes(sub)) {
        leb();
        leb();
      } else if (sub >= 8 && sub <= 17) leb();
      else if (sub > 17) throw Error("misc " + sub);
    } else if (b === 253) {
      const sub = leb();
      if (sub <= 11 || sub === 92 || sub === 93) address();
      else if (sub === 12 || sub === 13) copy(5, 16);
      else if (sub >= 21 && sub <= 34) copy();
      else if (sub >= 84 && sub <= 91) {
        address();
        copy();
      }
    } else if (!(
      [0, 1, 5, 11, 15, 26, 27, 209].includes(b) ||
      (b >= 69 && b <= 196)
    ))
      throw Error("opcode " + b);
  }
  copy(0, 8);
  while (pos < bytes.length) {
    const id = peek();
    copy();
    const len = leb();
    if (id !== 10) {
      copy(0, len);
      continue;
    }
    const end = pos + len;
    for (let n = leb(); n; n--) {
      const length = leb(6),
        limit = pos + length;
      for (let i = leb(); i; i--) {
        leb();
        copy();
      }
      while (pos < limit) op();
      if (pos !== limit || bytes[pos - 1] !== 11) throw Error("bad body");
    }
    if (pos !== end) throw Error("bad section");
  }
  if (decode) return bytes;
  const index = Buffer.alloc(28);
  let offset = index.length;
  for (const [i, a] of streams.entries()) {
    index.writeUInt32LE(offset, i * 4);
    offset += a.length;
  }
  return Buffer.concat([index, ...streams.map((a) => Buffer.from(a))]);
}

if (import.meta.main) {
  console.log("decoder", size(Buffer.from(transform.toString())));
  for (const path of process.argv.slice(2)) {
    const bytes = parse(readFileSync(path)).build();
    const packed = transform(bytes);
    const ms = [];
    for (let i = 0; i < 12; i++) {
      const t = performance.now(),
        out = transform(packed, true);
      ms.push(performance.now() - t);
      if (!bytes.equals(out)) throw Error("round trip failed");
    }
    console.log(path, ms.slice(3).sort((a, b) => a - b)[4], size(packed));
  }
}
