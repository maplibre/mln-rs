// Exercise the published browser API against the Wasm instance.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";

const pkg = pathToFileURL(path.resolve(process.argv[2]) + path.sep);
const { createClient, encodeJsonWire, initSync } = await import(
  new URL("index.js", pkg)
);
const wasm = initSync({
  module: readFileSync(new URL("raw/mln_wasm_bg.wasm", pkg)),
});

test("invalid inputs leave the client usable", async () => {
  const client = createClient(wasm);
  try {
    const state = client.networkState();
    assert.throws(() => client.setNetworkMode("unknown"), TypeError);
    assert.throws(
      () => client.createExpression(1, undefined, 1n << 64n),
      RangeError,
    );
    assert.throws(() => client.adoptGpuDevice(0n), RangeError);
    assert.deepEqual(client.networkState(), state);
  } finally {
    client.close();
  }
});

test("scoped expression ownership survives closing the creating client", async () => {
  const creator = createClient(wasm);
  const expression = creator.createExpression(["+", 1, 2]);
  assert.equal(expression.evaluate(), 3);
  assert.ok(encodeJsonWire({ version: 8 }) instanceof Uint8Array);
  creator.close();
  assert.throws(() => expression.info(), /closed/);
  await expression[Symbol.asyncDispose]();
  assert.throws(() => expression.info(), /consumed/);
  expression.dispose();
});

test("optional JSON distinguishes absence from an explicit null", () => {
  const inputs = [];
  using client = createClient({
    ...wasm,
    mln_web_call(opcode, handle, ptr, size, ...rest) {
      inputs.push(new Uint8Array(wasm.memory.buffer, ptr, size).slice());
      return wasm.mln_web_call(opcode, handle, ptr, size, ...rest);
    },
  });
  using expression = client.createExpression(1);
  expression.evaluate();
  const absent = inputs.at(-1);
  // The renderer may reject JSON null as a state object. It must receive it.
  try {
    expression.evaluate({ featureState: null });
  } catch (error) {
    assert.equal(error.name, "MaplibreError");
  }
  assert.notDeepEqual(inputs.at(-1), absent);
});

test("a mismatched renderer fails before creating a client", () => {
  assert.throws(
    () =>
      createClient({
        mln_web_compatibility_id: () => wasm.mln_web_compatibility_id() ^ 1n,
      }),
    /Incompatible renderer ABI/,
  );
});

test("a malformed reply retires owners decoded before the error", async () => {
  const { Reader } = await import(new URL("wire.js", pkg));
  const { Owner } = await import(new URL("owner.js", pkg));
  const retired = [];
  const reader = new Reader(Uint8Array.of(42, 2), {
    subscriptions: new Map(),
    finalizeHandle(id) {
      retired.push(id);
    },
  });
  assert.throws(
    () => reader.finish((r) => [r.owned(Owner), r.bool()]),
    /Invalid bool/,
  );
  assert.deepEqual(retired, [42n]);
});
