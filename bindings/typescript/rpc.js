import {
  compatibilityId,
  noticeReceiver,
  cancel,
  readEnvelopes,
  readNotice,
  status as codes,
} from "./api.js";
import { createGraphics } from "./graphics.js";
import { Owner, discard } from "./owner.js";
import { mlnWebCreateMailbox } from "./raw/index.js";
import { Reader, Writer, decoder, jsonWire, u32, u64 } from "./wire.js";

// wasm32 scratch space for reply buffers, a returned handle,
// the pair of graphics descriptor pointers and a diagnostic.
const replyOffset = 0;
const handleOffset = replyOffset + 24;
const graphicsOffset = handleOffset + 8;
const diagnosticOffset = graphicsOffset + 8;
const diagnosticSize = 4 + 4096;
const frameSize = diagnosticOffset + diagnosticSize;
export class MaplibreError extends Error {
  constructor(
    status,
    diagnostic,
    generation = 0n,
    renderUpdateGeneration = 0n,
  ) {
    const name =
      Object.keys(codes).find((key) => codes[key] === status) ?? "unknown";
    super(diagnostic ? name + ": " + diagnostic : name);
    this.name = "MaplibreError";
    this.status = status;
    this.statusName = name;
    this.diagnostic = diagnostic;
    this.generation = generation;
    this.renderUpdateGeneration = renderUpdateGeneration;
  }
}

// One transport owns the instance buffers and pending correlations for a client.
export function transport(wasm) {
  const id = wasm.mln_web_compatibility_id?.();
  if (id == null || BigInt.asUintN(64, id) !== compatibilityId)
    throw new Error("Incompatible renderer ABI");
  const alloc = (size) => {
    const ptr = wasm.mln_web_alloc(size, 4) >>> 0;
    if (!ptr) throw new Error("Failed to allocate RPC storage");
    return ptr;
  };
  const frame = alloc(frameSize);
  new Uint8Array(wasm.memory.buffer, frame, frameSize).fill(0);
  const reply = frame + replyOffset;
  const diagnostic = frame + diagnosticOffset;
  const writer = new Writer();
  const bytes = writer.bytes;
  let request = 0;
  let capacity = 0;
  let busy = false;
  let closed = false;

  function check(status) {
    if (status !== codes.ok) {
      const view = new DataView(wasm.memory.buffer);
      const message = new Uint8Array(
        view.buffer,
        diagnostic + 4,
        diagnosticSize - 4,
      );
      const end = message.indexOf(0);
      throw new MaplibreError(
        status,
        decoder.decode(message.subarray(0, end < 0 ? message.length : end)),
      );
    }
  }

  const client = {
    sync: invoke,
    submit,
    ...createGraphics(
      wasm,
      diagnostic,
      check,
      u32,
      () => closed,
      () => {
        if (closed || busy) throw new Error("RPC client is closed or in use");
      },
    ),
    finalizeHandle: wasm.mln_web_finalize,
    jsonWire,
    handlers: new Map(),
    subscriptions: new Map(),
  };
  const reader = new Reader(new Uint8Array(wasm.memory.buffer), client);
  let view = reader.view;
  view.setUint32(diagnostic, diagnosticSize, true);

  // Allocation and dispatch can grow memory, detaching views or leaving a
  // shared view with its old length. One reader is safe while busy is set.
  function refreshMemory() {
    const buffer = wasm.memory.buffer;
    if (buffer !== view.buffer) {
      reader.view = new DataView(buffer);
      view = reader.view;
      reader.bytes = new Uint8Array(buffer);
    }
  }

  function readReply(read, parent) {
    refreshMemory();
    reader.offset = view.getUint32(reply, true);
    reader.end = reader.offset + view.getUint32(reply + 4, true);
    if (reader.end > reader.bytes.length)
      throw new Error("Invalid reply range");
    return reader.finish(read, parent);
  }

  const pending = new Map();
  let mailbox = 0n;
  let next = 1n;

  function rejectPending(error) {
    for (const call of pending.values()) {
      call.cleanup();
      call.reject(error);
    }
    pending.clear();
  }

  function drain() {
    if (closed) return;
    busy = true;
    try {
      check(wasm.mln_mailbox_drain(mailbox, reply, diagnostic));
      const messages = readReply(readEnvelopes);
      let offset = view.getUint32(reply + 12, true);
      const end = offset + view.getUint32(reply + 16, true);
      if (end > reader.bytes.length) throw new Error("Invalid payload range");
      for (const message of messages) {
        const start = offset;
        offset += Number(message.payloadSize);
        if (offset > end) throw new Error("Truncated payload");
        if (message.correlation === 0n) {
          if (message.opcode || message.status)
            throw new Error("Invalid mailbox notice");
          const received = [];
          const notice = new Reader(message.message, client, received).finish(
            readNotice,
          );
          const bulk =
            offset === start ? undefined : reader.bytes.slice(start, offset);
          // Earlier acknowledgements can switch handlers before this delivery.
          queueMicrotask(() => {
            const specific =
              client.subscriptions
                .get(noticeReceiver(notice))
                ?.deref()
                ?.handlers.get(notice.kind) ?? client.handlers.get(notice.kind);
            const handler = specific ?? client.onNotice;
            if (closed || !handler) {
              for (const owner of received) owner.dispose();
              return;
            }
            function failed(error) {
              for (const owner of received) owner.dispose();
              throw error;
            }
            try {
              const result = handler(specific ? notice.value : notice, bulk);
              if (received.length && result !== undefined)
                Promise.resolve(result).catch(failed);
            } catch (error) {
              failed(error);
            }
          });
          continue;
        }
        const call = pending.get(message.correlation);
        if (!call || call.opcode !== message.opcode)
          throw new Error("Unexpected mailbox reply");
        pending.delete(message.correlation);
        call.cleanup();
        if (call.retiring) queueMicrotask(() => call.retiring.retired());
        try {
          if (message.status !== codes.ok) {
            throw new MaplibreError(
              message.status,
              message.diagnostic,
              message.generation,
              message.renderUpdateGeneration,
            );
          }
          const value = new Reader(message.message, client).finish(call.read);
          if (call.replyPayload) {
            if (value === null && offset !== start)
              throw new Error("Unexpected payload for absent result");
            call.resolve(
              value === null
                ? null
                : {
                    ...value,
                    [call.replyPayload]: reader.bytes.slice(start, offset),
                  },
            );
          } else {
            if (offset !== start) throw new Error("Unexpected payload");
            call.resolve(
              call.query
                ? value
                : {
                    value,
                    generation: message.generation,
                    renderUpdateGeneration: message.renderUpdateGeneration,
                  },
            );
          }
        } catch (error) {
          call.reject(error);
        }
      }
      if (offset !== end) throw new Error("Trailing payload bytes");
    } catch (error) {
      rejectPending(error);
    } finally {
      busy = false;
    }
  }

  function submit(
    opcode,
    handle,
    write,
    input,
    read,
    payload,
    signal,
    graphics,
    creates,
    replyPayload,
    query,
  ) {
    if (signal === discard)
      return invoke(
        opcode,
        handle,
        write,
        input,
        read,
        payload,
        undefined,
        0n,
        graphics,
        false,
      );
    // A creator must report submission errors synchronously because its
    // handle is usable before the readiness promise settles.
    const start = () => {
      if (closed || busy) throw new Error("RPC client is closed or in use");
      signal?.throwIfAborted();
      if (!mailbox) mailbox = mlnWebCreateMailbox(() => queueMicrotask(drain));
      const id = u64(next++);
      // Keep owner callbacks reachable through the last notice before release.
      const retiring = handle instanceof Owner ? handle : undefined;
      const abort = () => {
        if (!pending.has(id)) return;
        if (busy) return queueMicrotask(abort);
        // The actual release reply is the barrier after terminal notices.
        if (retiring !== undefined)
          pending
            .get(id)
            .reject(
              new MaplibreError(codes.cancelled, "Release wait cancelled"),
            );
        else cancel(client, mailbox, id);
      };
      const cleanup = () => signal?.removeEventListener("abort", abort);
      signal?.addEventListener("abort", abort, { once: true });
      const done = new Promise((resolve, reject) => {
        pending.set(id, {
          opcode,
          read,
          replyPayload,
          query,
          resolve,
          reject,
          cleanup,
          retiring,
        });
      });
      try {
        const created = invoke(
          opcode,
          handle,
          write,
          input,
          read,
          payload,
          undefined,
          id,
          graphics,
          creates,
        );
        return creates ? { handle: created, done } : done;
      } catch (error) {
        pending.delete(id);
        cleanup();
        throw error;
      }
    };
    if (creates) return start();
    try {
      return start();
    } catch (error) {
      return Promise.reject(error);
    }
  }

  function invoke(
    opcode,
    handle,
    write,
    input,
    read,
    payload,
    parent,
    correlation,
    graphics,
    creates,
  ) {
    if (closed || busy) throw new Error("RPC client is closed or in use");
    busy = true;
    let canvas;
    let accepted = false;
    const owner = handle instanceof Owner ? handle : null;

    try {
      if (owner) handle = owner.id;
      let message = 0;
      let bulk = 0;
      if (write || payload !== null) {
        if (payload !== null && !(payload instanceof Uint8Array))
          throw new TypeError("Expected a Uint8Array payload");
        bytes.length = 0;
        if (write) write(writer, input);
        // A caller may have borrowed the payload from this instance. Copy
        // that view before allocation can detach its backing buffer.
        if (payload?.buffer === wasm.memory.buffer) payload = payload.slice();
        const length = payload?.byteLength ?? 0;
        const required = bytes.length + length;
        if (required > 0xffffffff) throw new RangeError("RPC input too large");
        if (capacity < required) {
          const size = Math.max(64, required);
          const next = alloc(size);
          wasm.mln_web_free(request, capacity, 4);
          request = next;
          capacity = size;
        }
        refreshMemory();
        reader.bytes.set(bytes, request);
        message = bytes.length;
        bulk = length;
        if (bulk) reader.bytes.set(payload, request + message);
      }
      if (correlation !== undefined) {
        let native = 0;
        if (graphics?.canvasTarget) {
          canvas = client.prepareCanvas(graphics, client, handle);
          native = canvas.descriptor;
        } else if (graphics !== null) {
          native = frame + graphicsOffset;
          const { target, options = 0 } = graphics;
          refreshMemory();
          view.setUint32(native, u32(target), true);
          view.setUint32(native + 4, u32(options), true);
        }
        const submitted = wasm.mln_web_submit(
          opcode,
          u64(handle),
          request,
          message,
          bulk,
          native,
          correlation ? mailbox : 0n,
          correlation,
          creates ? frame + handleOffset : 0,
          diagnostic,
        );
        for (const moved of writer.transfers) {
          if (submitted !== codes.ok) wasm.mln_handle_dispose(moved.id, 0);
          moved.consumed(submitted === codes.ok ? "transfer" : "dispose");
        }
        check(submitted);
        accepted = true;
        owner?.consumed("release");
        if (creates) {
          refreshMemory();
          return view.getBigUint64(frame + handleOffset, true);
        }
        return;
      }
      const status = wasm.mln_web_call(
        opcode,
        u64(handle),
        request,
        message,
        bulk,
        reply,
        diagnostic,
      );
      // A well-formed answer consumes its request even on a semantic error.
      if (owner) {
        // A transport refusal may predate decoding. Retiring a handle twice is safe.
        if (status !== codes.ok) wasm.mln_handle_dispose(handle, 0);
        owner.consumed();
      }
      check(status);
      return readReply(read, parent);
    } finally {
      if (writer.transfers.length) writer.transfers.length = 0;
      canvas?.close(accepted);
      busy = false;
    }
  }

  Object.assign(client, {
    dispose(handle) {
      if (closed) {
        if (wasm.mln_handle_dispose(u64(handle), 0) !== codes.ok)
          throw new Error("Handle disposal failed");
        return;
      }
      if (busy) throw new Error("RPC client is closed or in use");
      busy = true;
      try {
        check(wasm.mln_handle_dispose(u64(handle), diagnostic));
      } finally {
        busy = false;
      }
    },
    close() {
      if (closed) return;
      if (busy) throw new Error("RPC client is in use");
      closed = true;
      client.handlers.clear();
      for (const ref of client.subscriptions.values())
        ref.deref()?.handlers.clear();
      client.subscriptions.clear();
      client.onNotice = undefined;
      if (mailbox) {
        wasm.mln_handle_dispose(mailbox, 0);
        rejectPending(new Error("RPC client closed"));
      }
      wasm.mln_reply_free(reply);
      wasm.mln_web_free(request, capacity, 4);
      wasm.mln_web_free(frame, frameSize, 4);
    },
  });
  return client;
}
