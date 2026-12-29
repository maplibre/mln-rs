// Exercise the raw transport without loading a language binding.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";

const pkg = pathToFileURL(path.resolve(process.argv[2]) + path.sep);
const { initSync } = await import(new URL("index.js", pkg));
const wasm = initSync({
  module: readFileSync(new URL("mln_wasm_bg.wasm", pkg)),
});
const { methods, transport } = JSON.parse(
  readFileSync(new URL("../../../bindings/api.json", import.meta.url)),
);

test("invalid input lengths leave the reply reusable", () => {
  const { opcode } = methods.find((m) => m.name === "capabilities");
  const { invalidArgument, ok } = transport.statuses;
  const size = 24; // Two wasm32 reply buffers.
  const reply = wasm.mln_web_alloc(size, 4);
  assert.ok(reply);
  new Uint8Array(wasm.memory.buffer, reply, size).fill(0);
  const call = (message, payload) =>
    wasm.mln_web_call(opcode, 0n, 0, message, payload, reply, 0);
  try {
    assert.equal(call(0, 0), ok);
    assert.equal(call(1, 0), invalidArgument);
    assert.equal(call(0xffffffff, 1), invalidArgument);
    assert.equal(call(0, 0), ok);
    assert.ok(new DataView(wasm.memory.buffer).getUint32(reply + 4, true));
  } finally {
    wasm.mln_reply_free(reply);
    wasm.mln_web_free(reply, size, 4);
  }
});
