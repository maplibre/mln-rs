export { default } from "./mln_wasm.js";
export * from "./mln_wasm.js";
export function createPluginBridge(glue: typeof import("./mln_wasm.js")): {
  loadModule: Function;
  invoke: Function;
  dropInstance: Function;
};
export function encodeJsonWire(value: unknown): Uint8Array;
