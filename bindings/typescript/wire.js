import { encodeJsonWire } from "./json_wire.js";

// A leading U+FEFF belongs to the value in a length-prefixed string.
export const decoder = new TextDecoder("utf-8", {
  fatal: true,
  ignoreBOM: true,
});
const encoder = new TextEncoder();
const floatBytes = new Uint8Array(8);
const floats = new DataView(floatBytes.buffer);

export function u32(n) {
  if (!Number.isInteger(n) || n < 0 || n > 0xffffffff) {
    throw new RangeError("Expected a u32");
  }
  return n;
}

function unsigned(bytes, n) {
  u32(n);
  while (n > 127) {
    bytes.push((n & 127) | 128);
    n >>>= 7;
  }
  bytes.push(n);
}

export function u64(value) {
  if (typeof value !== "bigint" || value < 0n || value > 0xffffffffffffffffn)
    throw new RangeError("Expected a u64 bigint");
  return value;
}

export function jsonWire(value) {
  if (value === null || typeof value !== "object")
    throw new TypeError("Expected an object or encoded JSON");
  return encodeJsonWire(value);
}

export class Writer {
  bytes = [];
  transfers = [];
  transfer(owner, Kind) {
    if (!(owner instanceof Kind)) throw new TypeError("Wrong owner type");
    if (this.transfers.some((other) => other.id === owner.id))
      throw new TypeError("Cannot transfer a handle twice");
    this.u64(owner.id);
    this.transfers.push(owner);
  }
  u32(value) {
    unsigned(this.bytes, value);
  }
  i32(value) {
    if (!Number.isInteger(value) || value < -0x80000000 || value > 0x7fffffff)
      throw new RangeError("Expected an i32");
    this.u32(((value << 1) ^ (value >> 31)) >>> 0);
  }
  i64(value) {
    if (typeof value !== "bigint" || BigInt.asIntN(64, value) !== value)
      throw new RangeError("Expected an i64 bigint");
    this.u64((value << 1n) ^ (value >> 63n));
  }
  u64(value) {
    let n = u64(value);
    while (n > 127n) {
      this.bytes.push(Number(n & 127n) | 128);
      n >>= 7n;
    }
    this.bytes.push(Number(n));
  }
  bool(value) {
    if (typeof value !== "boolean") throw new TypeError("Expected a boolean");
    this.bytes.push(Number(value));
  }
  f32(value) {
    if (typeof value !== "number") throw new TypeError("Expected a number");
    floats.setFloat32(0, value, true);
    for (let i = 0; i < 4; i++) this.bytes.push(floatBytes[i]);
  }
  f64(value) {
    if (typeof value !== "number") throw new TypeError("Expected a number");
    floats.setFloat64(0, value, true);
    for (let i = 0; i < 8; i++) this.bytes.push(floatBytes[i]);
  }
  buffer(value) {
    if (!(value instanceof Uint8Array))
      throw new TypeError("Expected a Uint8Array");
    this.u32(value.length);
    for (const byte of value) this.bytes.push(byte);
  }
  json(value) {
    this.text(JSON.stringify(value));
  }
  jsonInput(value) {
    this.bytes.push(1);
    this.buffer(encodeJsonWire(value));
  }
  text(value) {
    if (typeof value !== "string") throw new TypeError("Expected a string");
    this.buffer(encoder.encode(value));
  }
  tag(tags, value) {
    const tag = tags.indexOf(value);
    if (tag < 0) throw new TypeError("Unknown enum variant");
    this.u32(tag);
  }
  absent(value, key) {
    if (value !== undefined)
      throw new TypeError(key + " is unavailable in the browser");
    this.bytes.push(0);
  }
  optionalJson(value, write) {
    this.bytes.push(value === undefined ? 0 : 1);
    if (value !== undefined) write(this, value);
  }
  optional(value, write) {
    this.bytes.push(value == null ? 0 : 1);
    if (value != null) write(this, value);
  }
  sequence(value, write) {
    if (!Array.isArray(value)) throw new TypeError("Expected an array");
    this.u32(value.length);
    for (const item of value) write(this, item);
  }
}

export class Reader {
  owned(Kind) {
    const owner = new Kind(this.rpc, this.u64());
    (this.received ??= []).push(owner);
    return owner;
  }
  constructor(bytes, rpc, received) {
    this.received = received;
    this.collect = received !== undefined;
    this.rpc = rpc;
    this.bytes = bytes;
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    this.offset = 0;
    this.end = bytes.length;
  }
  byte() {
    if (this.offset === this.end) throw new Error("Truncated reply");
    return this.bytes[this.offset++];
  }
  u32() {
    let value = 0;
    for (let shift = 0; shift <= 28; shift += 7) {
      const b = this.byte();
      if (shift === 28 && b > 15) throw new Error("Invalid u32");
      value |= (b & 127) << shift;
      if (b < 128) return value >>> 0;
    }
  }
  bool() {
    const b = this.byte();
    if (b > 1) throw new Error("Invalid bool");
    return b === 1;
  }
  finish(read, parent) {
    try {
      const result = read(this);
      if (this.offset !== this.end) throw new Error("Trailing reply bytes");
      if (parent && this.received)
        for (const owner of this.received) owner.parent = parent;
      return result;
    } catch (error) {
      // The transport is busy while decoding. Release incomplete results
      // directly, without borrowing the client's scratch storage again.
      if (this.received) {
        for (const owner of this.received) {
          this.rpc.finalizeHandle(owner.id);
          owner.consumed();
        }
        this.received.length = 0;
      }
      throw error;
    } finally {
      if (!this.collect && this.received) this.received.length = 0;
    }
  }
  u64() {
    const first = this.byte();
    if (first < 128) return BigInt(first);
    let value = BigInt(first & 127);
    for (let shift = 7n; shift <= 63n; shift += 7n) {
      const b = this.byte();
      if (shift === 63n && b > 1) throw new Error("Invalid u64");
      value |= BigInt(b & 127) << shift;
      if (b < 128) return value;
    }
  }
  i32() {
    const value = this.u32();
    return (value >>> 1) ^ -(value & 1);
  }
  float(size) {
    if (this.end - this.offset < size) throw new Error("Truncated float");
    const offset = this.offset;
    this.offset += size;
    return size === 4
      ? this.view.getFloat32(offset, true)
      : this.view.getFloat64(offset, true);
  }
  buffer() {
    const size = this.u32();
    const start = this.offset;
    this.offset += size;
    if (this.offset > this.end) throw new Error("Truncated buffer");
    return this.bytes.slice(start, this.offset);
  }
  json() {
    return JSON.parse(this.text());
  }
  text() {
    const size = this.u32();
    if (!size) return "";
    const start = this.offset;
    this.offset += size;
    if (this.offset > this.end) throw new Error("Truncated text");
    return decoder.decode(this.bytes.subarray(start, this.offset));
  }
  i64() {
    const value = this.u64();
    return (value >> 1n) ^ -(value & 1n);
  }
  f32() {
    return this.float(4);
  }
  f64() {
    return this.float(8);
  }
  tag(tags) {
    const tag = tags[this.u32()];
    if (tag === undefined) throw new Error("Unknown enum tag");
    return tag;
  }
  absent() {
    if (this.bool()) throw new Error("Unexpected platform field");
  }
  optionalJson(read) {
    return this.bool() ? read(this) : undefined;
  }
  optional(read) {
    return this.bool() ? read(this) : null;
  }
  sequence(read) {
    const count = this.u32();
    if (count > this.end - this.offset) throw new Error("Truncated sequence");
    const values = new Array(count);
    for (let i = 0; i < count; ++i) values[i] = read(this);
    return values;
  }
}
