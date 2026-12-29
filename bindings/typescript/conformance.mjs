// Exercise the published method signatures with an independent wire corpus.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const dir = resolve(process.argv[2]);
const { Reader, Writer, jsonWire } = await import(
  pathToFileURL(resolve(dir, "wire.js"))
);
const api = await import(pathToFileURL(resolve(dir, "api.js")));
const rpc = {
  jsonWire,
  finalizeHandle() {},
  subscriptions: new Map(),
  graphics: (target) => target,
};
const vectors = JSON.parse(
  readFileSync(resolve(dir, "vectors.json")),
  (_, value) => {
    if (value?.$integer) return BigInt(value.$integer);
    if (value?.$owner)
      return new api[value.$owner + "Handle"](rpc, BigInt(value.id));
    if (value?.$bytes) return Uint8Array.from(value.$bytes);
    return value;
  },
);

function owners(value) {
  if (!value || typeof value !== "object" || value instanceof Uint8Array)
    return [];
  if (value.rpc === rpc) return [value.id];
  return Object.values(value).flatMap(owners);
}

for (const { method: m, defaults, input, request, reply, result } of vectors) {
  const receiver = m.receiver;
  const client = receiver === "Global" || receiver === "Mailbox";
  const owner = client ? api.bind(rpc) : new api[receiver + "Handle"](rpc, 42n);
  if (m.requires) {
    assert.equal(owner[m.member], undefined);
    continue;
  }
  const args = [];
  if (m.parameters.platform) {
    args.push("surface");
    if (m.input !== "unit") args.push({ device: input });
  } else if (m.parameters.positional) {
    args.push(...Object.values(input));
  } else if (m.input !== "unit" && !(defaults && m.parameters === "options")) {
    args.push(input);
  }
  if (m.payload) args.push(Uint8Array.of(123, 125));
  let calls = 0;
  rpc.sync = rpc.submit = undefined;
  rpc[m.execution === "sync" ? "sync" : "submit"] = (
    opcode,
    handle,
    write,
    value,
    read,
    payload,
    signal,
    graphics,
    creates,
    bulk,
    query,
  ) => {
    calls++;
    assert.equal(opcode, m.opcode, m.name);
    assert.equal(
      handle?.id ?? handle,
      receiver === "Global" ? 0n : 42n,
      m.name,
    );
    assert.equal(
      handle === owner,
      ["onDecode", "releaseOnAcceptance"].includes(m.consumes),
      m.name,
    );
    const writer = new Writer();
    write?.(writer, value);
    assert.deepEqual(writer.bytes, request, m.name);
    assert.deepEqual(
      writer.transfers.map((o) => o.id),
      owners(input),
      m.name,
    );
    assert.deepEqual(
      payload,
      m.payload ? Uint8Array.of(123, 125) : null,
      m.name,
    );
    const received = [];
    const decoded = new Reader(Uint8Array.from(reply), rpc, received).finish(
      read,
    );
    assert.deepEqual(
      received.map((o) => o.id),
      owners(result),
      m.name,
    );
    assert.deepEqual(decoded, m.output === "unit" ? undefined : result, m.name);
    if (m.execution !== "sync") {
      assert.equal(graphics, m.parameters.platform ? "surface" : null);
      assert.equal(creates, !!m.immediate);
      assert.equal(bulk, m.replyPayload);
      assert.equal(query, m.result === "value");
    }
    return creates ? { handle: 43n, done: Promise.resolve() } : decoded;
  };
  const value =
    receiver === "Mailbox"
      ? api[m.member](rpc, 42n, ...args)
      : owner[m.member](...args);
  if (m.immediate) assert.equal(value.id, 43n);
  if (m.consumes === "onSuccess") assert.ok(owner.disposed);
  if (m.execution === "command") owner.discarding[m.member](...args);
  assert.equal(calls, m.execution === "command" ? 2 : 1, m.name);
}
