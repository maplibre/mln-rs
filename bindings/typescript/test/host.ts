// What the suite needs of the host that runs it, which differs between
// hosts: its runner installs it before the tests run. A test that needs what
// a host lacks, such as files in a browser, skips there.

import { skip } from "./harness.ts";

/** A host's files, for the suite's caches and scripts. */
export interface Files {
  /** A new directory of the suite's own. */
  directory(): string;
  /** The path of `name` in `directory`. */
  join(directory: string, name: string): string;
  /** Writes `text` to the file at `path`. */
  write(path: string, text: string): void;
}

/** The host that runs the suite. */
export interface Host {
  readonly name: "node" | "bun" | "deno" | "browser" | "hermes" | "arkts";
  /**
   * Collects the garbage now, which runs the finalizers of what nothing
   * reaches, where the host exposes its collector.
   */
  readonly collect?: () => void;
  /** The host's files, where it has them. */
  readonly files?: Files;
  /**
   * A new `OffscreenCanvas` of `width` by `height` pixels, where the
   * package's module renders into one.
   */
  readonly canvas?: (width: number, height: number) => object;
  /**
   * The compiled WebAssembly module of the plugin-c crate's
   * dynamic_test_plugin example, where the host loads WebAssembly plugin
   * modules, as a browser does.
   */
  readonly webPlugin?: () => Promise<object>;
  /**
   * The path of the plugin-c crate's dynamic_test_plugin example, a shared
   * library, where the host's suite loads plugin libraries. It throws where
   * the run names none.
   */
  readonly pluginLibrary?: () => string;
}

let installed: Host | undefined;

/** Makes `runner` the host that runs the suite. */
export function install(runner: Host): void {
  installed = runner;
}

/** The host that runs the suite. */
export function host(): Host {
  if (installed === undefined) {
    throw new Error("the suite's runner installed no host");
  }
  return installed;
}

/** Collects the garbage now; the test skips where the host can't. */
export function collect(): void {
  const { collect: collectNow } = host();
  if (collectNow === undefined) {
    skip(`${host().name} doesn't expose its collector`);
  }
  collectNow();
}

/** The host's files; the test skips where it has none. */
export function files(): Files {
  const { files: hostFiles } = host();
  if (hostFiles === undefined) {
    skip(`${host().name} has no files`);
  }
  return hostFiles;
}
