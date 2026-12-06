// The bridge to WebAssembly plugin modules, which the native module calls to
// load a `RegistryBuilder.loadPlugin` "web-module" and to call its plugin.
// Each plugin is an instance of its own module, with a memory of its own,
// whose calls follow the plugin ABI's WebAssembly contract
// (ffi/c/include/maplibre_plugin_abi.h): the bridge copies bytes between the
// two memories, allocates the plugin's buffers through its exports, and
// forwards its `mln_plugin_host.host_call` import to the native module.

/** The plugin ABI's statuses that the bridge returns of its own. */
const OK = 0;
const INVALID_ARGUMENT = -1;
const INVALID_STATE = -2;
const NATIVE_ERROR = -5;

/** The alignment of every buffer that the bridge allocates in a plugin. */
const ALIGN = 8;
/**
 * The size of a call's output record in the plugin's memory: the pointer
 * and length of its reply, its payload and its diagnostic, each a `u32`.
 */
const OUTPUT_SIZE = 24;

const EMPTY = new Uint8Array(0);
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** What the native module answers a plugin's host call with. */
export interface HostCallResult {
  readonly status: number;
  readonly reply: Uint8Array | null;
  readonly payload: Uint8Array | null;
  readonly diagnostic: string | null;
}

/** The native module's side of a plugin's host call. */
export type HostCall = (
  opcode: number,
  handle: bigint,
  request: Uint8Array,
  payload: Uint8Array,
) => HostCallResult;

/** What the native module calls a load's and an entry's outcome. */
export interface Outcome {
  readonly status: number;
  readonly diagnostic: string | null;
}

/**
 * The native module's commit of what its latest uncommitted host call
 * registered, once the plugin has the call's reply, or its abandonment for
 * `false`, when the bridge couldn't write the reply.
 */
export type HostCommit = (commit: boolean) => Outcome;

/** What a plugin's call returns, with its outcome. */
interface Invoked extends Outcome {
  readonly reply: Uint8Array | null;
  readonly payload: Uint8Array | null;
}

/** The bridge, as the native module calls it. */
export interface PluginBridge {
  loadModule(
    instanceId: number,
    module: unknown,
    abiVersion: number,
    config: Uint8Array,
  ): Outcome;
  invoke(
    instanceId: number,
    opcode: number,
    handle: bigint,
    request: Uint8Array,
    payload: Uint8Array,
  ): Invoked;
  dropInstance(instanceId: number): void;
}

/** The plugin ABI's exports of a plugin's instance. */
interface PluginExports {
  readonly memory: WebAssembly.Memory;
  mln_plugin_alloc(size: number, align: number): number;
  mln_plugin_free(pointer: number, size: number, align: number): void;
  mln_plugin_entry(
    abiVersion: number,
    configPointer: number,
    configLength: number,
    output: number,
  ): number;
  mln_plugin_invoke(
    opcode: number,
    handle: bigint,
    requestPointer: number,
    requestLength: number,
    payloadPointer: number,
    payloadLength: number,
    output: number,
  ): number;
}

/** A buffer in a plugin's memory. */
interface Buffer {
  readonly pointer: number;
  readonly length: number;
}

const NO_BUFFER: Buffer = { pointer: 0, length: 0 };

/** What a call left in its output record, copied out of the plugin. */
interface Output {
  readonly reply: Uint8Array | null;
  readonly payload: Uint8Array | null;
  readonly diagnostic: string | null;
  /** The plugin's buffers, which the bridge frees once it has copied them. */
  readonly buffers: readonly Buffer[];
}

/** Whether a panic aborted the native module, which nothing may call now. */
function panicked(): boolean {
  return (globalThis as { mlnPanic?: unknown }).mlnPanic != null;
}

/** Why `exports` aren't the plugin ABI's, or `undefined` when they are. */
function missingExport(exports: WebAssembly.Exports): string | undefined {
  if (!(exports["memory"] instanceof WebAssembly.Memory)) {
    return "the WebAssembly plugin module exports no memory `memory`";
  }
  for (const name of [
    "mln_plugin_alloc",
    "mln_plugin_free",
    "mln_plugin_entry",
    "mln_plugin_invoke",
  ]) {
    if (typeof exports[name] !== "function") {
      return `the WebAssembly plugin module exports no function \`${name}\``;
    }
  }
  return undefined;
}

/** A buffer of `length` bytes in the plugin, or none for 0. */
function allocate(plugin: PluginExports, length: number): Buffer {
  if (length === 0) {
    return NO_BUFFER;
  }
  const pointer = plugin.mln_plugin_alloc(length, ALIGN) >>> 0;
  if (pointer === 0) {
    throw new Error(`the plugin allocated no ${String(length)} bytes`);
  }
  return { pointer, length };
}

/** A copy of `bytes` in the plugin. */
function copyIn(plugin: PluginExports, bytes: Uint8Array): Buffer {
  const buffer = allocate(plugin, bytes.byteLength);
  if (buffer.length !== 0) {
    // The allocation can grow the memory, which detaches its old buffer.
    new Uint8Array(plugin.memory.buffer, buffer.pointer, buffer.length).set(
      bytes,
    );
  }
  return buffer;
}

/** A copy of the plugin's bytes at `pointer`. */
function copyOut(
  plugin: PluginExports,
  pointer: number,
  length: number,
): Uint8Array {
  return pointer === 0 || length === 0
    ? EMPTY
    : new Uint8Array(plugin.memory.buffer, pointer, length).slice();
}

/** Frees `buffer` in the plugin, ignoring a trap after a first failure. */
function free(plugin: PluginExports, buffer: Buffer): void {
  if (buffer.pointer === 0 || buffer.length === 0) {
    return;
  }
  try {
    plugin.mln_plugin_free(buffer.pointer, buffer.length, ALIGN);
  } catch {
    // The call's own error, if any, is the one to report.
  }
}

/** A zeroed output record in the plugin. */
function outputRecord(plugin: PluginExports): Buffer {
  const record = allocate(plugin, OUTPUT_SIZE);
  new Uint8Array(plugin.memory.buffer, record.pointer, OUTPUT_SIZE).fill(0);
  return record;
}

/** What the plugin wrote to its output record at `pointer`. */
function readOutput(plugin: PluginExports, pointer: number): Output {
  const view = new DataView(plugin.memory.buffer, pointer, OUTPUT_SIZE);
  const field = (index: number): Buffer => ({
    pointer: view.getUint32(index * 8, true),
    length: view.getUint32(index * 8 + 4, true),
  });
  const [reply, payload, diagnostic] = [field(0), field(1), field(2)];
  const bytes = (buffer: Buffer): Uint8Array | null =>
    buffer.pointer === 0 || buffer.length === 0
      ? null
      : copyOut(plugin, buffer.pointer, buffer.length);
  const text = bytes(diagnostic);
  return {
    reply: bytes(reply),
    payload: bytes(payload),
    diagnostic: text === null ? null : decoder.decode(text),
    buffers: [reply, payload, diagnostic],
  };
}

/**
 * Writes a host call's reply, payload and diagnostic to the plugin's output
 * record at `pointer`, in buffers of the plugin's that it frees.
 */
function writeOutput(
  plugin: PluginExports,
  pointer: number,
  reply: Uint8Array,
  payload: Uint8Array,
  diagnostic: string | null,
): void {
  const buffers: Buffer[] = [];
  try {
    for (const bytes of [
      reply,
      payload,
      diagnostic === null ? EMPTY : encoder.encode(diagnostic),
    ]) {
      buffers.push(copyIn(plugin, bytes));
    }
  } catch (error) {
    for (const buffer of buffers) {
      free(plugin, buffer);
    }
    throw error;
  }
  const view = new DataView(plugin.memory.buffer, pointer, OUTPUT_SIZE);
  buffers.forEach((buffer, index) => {
    view.setUint32(index * 8, buffer.pointer, true);
    view.setUint32(index * 8 + 4, buffer.length, true);
  });
}

/**
 * Sets the diagnostic of the output record at `pointer`, whose reply the
 * bridge wrote with none.
 */
function writeDiagnostic(
  plugin: PluginExports,
  pointer: number,
  diagnostic: string,
): void {
  const buffer = copyIn(plugin, encoder.encode(diagnostic));
  const view = new DataView(plugin.memory.buffer, pointer, OUTPUT_SIZE);
  view.setUint32(16, buffer.pointer, true);
  view.setUint32(20, buffer.length, true);
}

/** The bytes of a host call's result field, which can be missing. */
function bytesOf(value: Uint8Array | null | undefined): Uint8Array {
  return value ?? EMPTY;
}

/**
 * A bridge that loads plugins into instances of their own, and forwards
 * their host calls to `hostCall`, the native module's `pluginHostCall`,
 * whose registrations `hostCommit`, its `pluginHostCommit`, commits.
 */
export function createPluginBridge(
  hostCall: HostCall,
  hostCommit: HostCommit,
): PluginBridge {
  const instances = new Map<number, PluginExports>();

  function loadModule(
    instanceId: number,
    module: unknown,
    abiVersion: number,
    config: Uint8Array,
  ): Outcome {
    if (!(module instanceof WebAssembly.Module)) {
      return {
        status: INVALID_ARGUMENT,
        diagnostic: "the plugin's module is not a WebAssembly.Module",
      };
    }
    let plugin: PluginExports | undefined;
    const imports = {
      mln_plugin_host: {
        host_call(
          opcode: number,
          handle: bigint,
          requestPointer: number,
          requestLength: number,
          payloadPointer: number,
          payloadLength: number,
          output: number,
        ): number {
          if (plugin === undefined) {
            return INVALID_STATE;
          }
          const out = output >>> 0;
          try {
            const result = hostCall(
              opcode >>> 0,
              BigInt.asUintN(64, BigInt(handle)),
              copyOut(plugin, requestPointer >>> 0, requestLength >>> 0),
              copyOut(plugin, payloadPointer >>> 0, payloadLength >>> 0),
            );
            try {
              if (out !== 0) {
                writeOutput(
                  plugin,
                  out,
                  bytesOf(result.reply),
                  bytesOf(result.payload),
                  result.diagnostic,
                );
              }
            } catch (error) {
              // A plugin that never gets its reply keeps what the call
              // registered.
              hostCommit(false);
              throw error;
            }
            // The library takes what the call registered only once the
            // plugin has its reply.
            const committed = hostCommit(true);
            if (committed.status !== OK) {
              if (out !== 0 && committed.diagnostic !== null) {
                try {
                  writeDiagnostic(plugin, out, committed.diagnostic);
                } catch {
                  // The status reports the failure without its diagnostic.
                }
              }
              return committed.status | 0;
            }
            return result.status | 0;
          } catch (error) {
            if (panicked()) {
              throw error;
            }
            if (out !== 0) {
              try {
                new Uint8Array(plugin.memory.buffer, out, OUTPUT_SIZE).fill(0);
                writeOutput(plugin, out, EMPTY, EMPTY, String(error));
              } catch {
                // The status reports the failure without its diagnostic.
              }
            }
            return NATIVE_ERROR;
          }
        },
      },
    };
    let exports: WebAssembly.Exports;
    try {
      exports = new WebAssembly.Instance(module, imports).exports;
    } catch (error) {
      return {
        status: NATIVE_ERROR,
        diagnostic: `the WebAssembly plugin module didn't instantiate: ${String(error)}`,
      };
    }
    const missing = missingExport(exports);
    if (missing !== undefined) {
      return { status: INVALID_ARGUMENT, diagnostic: missing };
    }
    const loaded = exports as unknown as PluginExports;
    plugin = loaded;
    // The instance is known before its entry runs, whose registrations call
    // the native module, and stays known when the entry fails, so that the
    // native module can release what the entry registered before it drops
    // the instance.
    instances.set(instanceId, loaded);
    let input = NO_BUFFER;
    let record = NO_BUFFER;
    let output: Output | undefined;
    try {
      input = copyIn(loaded, config);
      record = outputRecord(loaded);
      const status =
        loaded.mln_plugin_entry(
          abiVersion >>> 0,
          input.pointer,
          input.length,
          record.pointer,
        ) | 0;
      output = readOutput(loaded, record.pointer);
      return { status, diagnostic: status === OK ? null : output.diagnostic };
    } catch (error) {
      if (panicked()) {
        throw error;
      }
      return { status: NATIVE_ERROR, diagnostic: String(error) };
    } finally {
      for (const buffer of output?.buffers ?? []) {
        free(loaded, buffer);
      }
      free(loaded, input);
      free(loaded, record);
    }
  }

  function invoke(
    instanceId: number,
    opcode: number,
    handle: bigint,
    request: Uint8Array,
    payload: Uint8Array,
  ): Invoked {
    const plugin = instances.get(instanceId);
    if (plugin === undefined) {
      return {
        status: INVALID_STATE,
        reply: null,
        payload: null,
        diagnostic: "no plugin instance has this ID",
      };
    }
    let requestBuffer = NO_BUFFER;
    let payloadBuffer = NO_BUFFER;
    let record = NO_BUFFER;
    let output: Output | undefined;
    try {
      requestBuffer = copyIn(plugin, request);
      payloadBuffer = copyIn(plugin, payload);
      record = outputRecord(plugin);
      const status =
        plugin.mln_plugin_invoke(
          opcode >>> 0,
          BigInt.asUintN(64, BigInt(handle)),
          requestBuffer.pointer,
          requestBuffer.length,
          payloadBuffer.pointer,
          payloadBuffer.length,
          record.pointer,
        ) | 0;
      output = readOutput(plugin, record.pointer);
      return {
        status,
        reply: output.reply,
        payload: output.payload,
        diagnostic: output.diagnostic,
      };
    } catch (error) {
      if (panicked()) {
        throw error;
      }
      return {
        status: NATIVE_ERROR,
        reply: null,
        payload: null,
        diagnostic: String(error),
      };
    } finally {
      for (const buffer of output?.buffers ?? []) {
        free(plugin, buffer);
      }
      free(plugin, requestBuffer);
      free(plugin, payloadBuffer);
      free(plugin, record);
    }
  }

  function dropInstance(instanceId: number): void {
    instances.delete(instanceId);
  }

  return { loadModule, invoke, dropInstance };
}
