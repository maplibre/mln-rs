import type { Client } from "./api.js";
import type { InitOutput } from "./raw/index.js";

export { default } from "./raw/index.js";
export * from "./raw/index.js";
export type * from "./api.js";
export { eventMask, platform, status } from "./api.js";
export function createClient(wasm: InitOutput): Client;

export class MaplibreError extends Error {
  readonly status: number;
  readonly statusName: string;
  readonly diagnostic: string;
  readonly generation: bigint;
  readonly renderUpdateGeneration: bigint;
  constructor(
    status: number,
    diagnostic: string,
    generation?: bigint,
    renderUpdateGeneration?: bigint,
  );
}
