import { bind } from "./api.js";
import { transport } from "./rpc.js";
export { default } from "./raw/index.js";
export * from "./raw/index.js";
export { eventMask, platform, status } from "./api.js";

export function createClient(wasm) {
  const rpc = transport(wasm);
  return Object.assign(bind(rpc), rpc.deviceMethods);
}

export { MaplibreError } from "./rpc.js";
