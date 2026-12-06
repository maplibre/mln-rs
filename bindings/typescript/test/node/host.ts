// The hosts that run the package's Node-API module, Node, Bun and Deno, and
// what the suite does differently on each: how it collects garbage, and how
// it runs a script in a process of its own.

import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { Host } from "../host.ts";

/** Bun's global, which only Bun has. */
interface BunGlobal {
  gc(force: boolean): void;
}

const bun = (globalThis as { Bun?: BunGlobal }).Bun;
const deno = (globalThis as { Deno?: unknown }).Deno;

/** The host that runs the suite. */
export const HOST: "node" | "bun" | "deno" =
  bun !== undefined ? "bun" : deno !== undefined ? "deno" : "node";

/**
 * Collects the garbage now. Node and Deno expose their collector to the
 * suite's runs as `gc`; Bun always has its own.
 */
function collect(): void {
  if (bun !== undefined) {
    bun.gc(true);
    return;
  }
  const gc = (globalThis as { gc?: () => void }).gc;
  if (gc === undefined) {
    throw new Error("the run doesn't expose the collector");
  }
  gc();
}

/**
 * The test plugin's shared library, whose path `mise run typescript:test`
 * passes in MLN_DYNAMIC_TEST_PLUGIN.
 */
function pluginLibrary(): string {
  const path = process.env["MLN_DYNAMIC_TEST_PLUGIN"];
  if (path === undefined || path === "") {
    throw new Error(
      "MLN_DYNAMIC_TEST_PLUGIN names no dynamic_test_plugin library: run the suite with `mise run typescript:test`",
    );
  }
  return path;
}

/** This host, for the suite. */
export const NODE_HOST: Host = {
  name: HOST,
  collect,
  pluginLibrary,
  files: {
    directory: () => mkdtempSync(join(tmpdir(), "mln-js-test-")),
    join,
    write: (path, text) => {
      writeFileSync(path, text);
    },
  },
};

/**
 * The arguments that run `script`, a module's file, on this host, with what
 * the package needs: Deno's permissions to load the native module, read its
 * files and its environment.
 */
export function scriptArguments(script: string): string[] {
  return HOST === "deno"
    ? ["run", "--allow-ffi", "--allow-read", "--allow-env", script]
    : [script];
}
