// The package's entry on Node, Bun and Deno: the binding's API, over the
// native module that `mise run typescript:build` puts in build/, or the one
// that MLN_JS_ADDON names. Each of the three loads a Node-API module through
// `require`, so the entry needs no host of its own; Deno lets it with
// --allow-ffi, --allow-read and --allow-env.

import { createRequire } from "node:module";

import { MapLibreError } from "./generated/errors.ts";
import { bind, type Module } from "./runtime/native.ts";
import { create } from "./runtime/object.ts";

export * from "./generated/index.ts";
export type { Abortable } from "./runtime/abort.ts";
export { Signal } from "./runtime/signal.ts";
export { Stream } from "./runtime/stream.ts";

const require = createRequire(import.meta.url);
const path = process.env["MLN_JS_ADDON"] ?? "../build/mln_js.node";
bind(require(path) as Module, create, MapLibreError);
