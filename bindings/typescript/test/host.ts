// The host that runs the suite, Node, Bun or Deno, and what the suite does
// differently on each: how it collects garbage, and how it runs a script in
// a process of its own.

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
 * Collects the garbage now, which runs the finalizers of what nothing
 * reaches. Node and Deno expose their collector to the suite's runs as
 * `gc`; Bun always has its own.
 */
export function collect(): void {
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
 * The arguments that run `script`, a module's file, on this host, with what
 * the package needs: Deno's permissions to load the native module, read its
 * files and its environment.
 */
export function scriptArguments(script: string): string[] {
  return HOST === "deno"
    ? ["run", "--allow-ffi", "--allow-read", "--allow-env", script]
    : [script];
}
