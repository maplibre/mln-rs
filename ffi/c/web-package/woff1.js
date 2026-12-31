// Lazy WOFF 1.0 unpacker backed by the browser's DecompressionStream("deflate").
// Imported only when a `.woff` font falls back to a Wasm shaper or color module
// (simple monochrome `.woff` fonts decode natively via `new FontFace`).

const MAX_DEFLATE_RATIO = 1032;
const CHUNK_SIZE = 16384;

async function inflateBounded(compressed, expected) {
  let offset = 0;
  const source = new ReadableStream({
    pull(controller) {
      if (offset >= compressed.byteLength) {
        controller.close();
        return;
      }
      const end = Math.min(offset + CHUNK_SIZE, compressed.byteLength);
      controller.enqueue(compressed.subarray(offset, end));
      offset = end;
    },
  });
  const reader = source
    .pipeThrough(new DecompressionStream("deflate"))
    .getReader();
  const out = new Uint8Array(expected);
  let written = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (written + value.byteLength > expected) {
        await reader.cancel();
        return undefined;
      }
      out.set(value, written);
      written += value.byteLength;
    }
  } catch {
    return undefined;
  }
  return written === expected ? out : undefined;
}

/**
 * Unpacks a WOFF 1.0 (`wOFF`) font buffer into raw SFNT bytes, or returns
 * `undefined` if the header, directory, or zlib streams are malformed.
 * @param {Uint8Array} data
 * @returns {Promise<Uint8Array | undefined>}
 */
export async function decompressWoff1(data) {
  const len = data.byteLength;
  if (len < 44) return undefined;
  const view = new DataView(data.buffer, data.byteOffset, len);
  if (view.getUint32(0) !== 0x774f4646) return undefined; // "wOFF"

  const flavor = view.getUint32(4);
  const length = view.getUint32(8);
  const numTables = view.getUint16(12);
  const reserved = view.getUint16(14);
  const metaOffset = view.getUint32(24);
  const metaLength = view.getUint32(28);
  const privOffset = view.getUint32(36);
  const privLength = view.getUint32(40);
  if (length !== len || numTables === 0 || reserved !== 0) return undefined;
  if (metaOffset !== 0 && (metaOffset >= len || len - metaOffset < metaLength))
    return undefined;
  if (privOffset !== 0 && (privOffset >= len || len - privOffset < privLength))
    return undefined;

  const dirEnd = 44 + numTables * 20;
  if (dirEnd > len) return undefined;

  const tables = [];
  let sfntSize = 12 + numTables * 16;
  for (let i = 0; i < numTables; i++) {
    const off = 44 + i * 20;
    const tag = view.getUint32(off);
    const woffOffset = view.getUint32(off + 4);
    const compLength = view.getUint32(off + 8);
    const origLength = view.getUint32(off + 12);
    const origChecksum = view.getUint32(off + 16);
    if (
      woffOffset + compLength > len ||
      (compLength > 0 && woffOffset < dirEnd) ||
      compLength > origLength ||
      (compLength < origLength && origLength > compLength * MAX_DEFLATE_RATIO)
    ) {
      return undefined;
    }
    const padded = (origLength + 3) & ~3;
    if (padded < origLength) return undefined;
    sfntSize += padded;
    if (sfntSize > 0x7fffffff) return undefined;
    tables.push({
      tag,
      woffOffset,
      compLength,
      origLength,
      origChecksum,
      dirIndex: 0,
    });
  }

  tables.sort((a, b) => a.tag - b.tag);
  for (let i = 0; i < tables.length; i++) tables[i].dirIndex = i;

  tables.sort(
    (a, b) => a.woffOffset - b.woffOffset || a.compLength - b.compLength,
  );
  for (let i = 1; i < tables.length; i++) {
    if (
      tables[i - 1].woffOffset + tables[i - 1].compLength >
      tables[i].woffOffset
    )
      return undefined;
  }

  const out = new Uint8Array(sfntSize);
  const outView = new DataView(out.buffer);
  const entrySelector = 31 - Math.clz32(numTables);
  const searchRange = (1 << entrySelector) << 4;
  const rangeShift = (numTables << 4) - searchRange;
  outView.setUint32(0, flavor);
  outView.setUint16(4, numTables);
  outView.setUint16(6, searchRange);
  outView.setUint16(8, entrySelector);
  outView.setUint16(10, rangeShift);

  let writePos = 12 + numTables * 16;
  for (const t of tables) {
    const slice = data.subarray(t.woffOffset, t.woffOffset + t.compLength);
    const bytes =
      t.compLength < t.origLength
        ? await inflateBounded(slice, t.origLength)
        : slice;
    if (!bytes || bytes.byteLength !== t.origLength) return undefined;

    const dirEntry = 12 + t.dirIndex * 16;
    outView.setUint32(dirEntry, t.tag);
    outView.setUint32(dirEntry + 4, t.origChecksum);
    outView.setUint32(dirEntry + 8, writePos);
    outView.setUint32(dirEntry + 12, t.origLength);
    out.set(bytes, writePos);
    writePos += (t.origLength + 3) & ~3;
  }
  return out;
}
