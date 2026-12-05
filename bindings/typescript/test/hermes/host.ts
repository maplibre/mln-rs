// The desktop Hermes host (host.cpp), which gives the suite `__mlnHost`: its
// arguments, its executable, files, a child process of its own and its exit.

import type { Host } from "../host.ts";

/** What a process that `spawn` ran did. */
export interface Spawned {
  readonly code: number | null;
  readonly signal: number | null;
  readonly stdout: string;
  readonly stderr: string;
}

/** `globalThis.__mlnHost`. */
interface HermesHost {
  readonly args: readonly string[];
  readonly executable: string;
  exit(code: number): void;
  setExitCode(code: number): void;
  makeDirectory(): string;
  writeFile(path: string, text: string): void;
  spawn(args: readonly string[]): Spawned;
}

const installed = (globalThis as { __mlnHost?: HermesHost }).__mlnHost;
if (installed === undefined) {
  throw new Error("run the bundle with the desktop Hermes host");
}

/** The desktop Hermes host. */
export const hermes: HermesHost = installed;

/** This host, for the suite. */
export const HERMES_HOST: Host = {
  name: "hermes",
  collect: () => {
    (globalThis as unknown as { gc: () => void }).gc();
  },
  files: {
    directory: () => hermes.makeDirectory(),
    join: (directory, name) => `${directory}/${name}`,
    write: (path, text) => {
      hermes.writeFile(path, text);
    },
  },
};
