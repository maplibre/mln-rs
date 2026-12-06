// The bundle that test/hermes/exit.ts runs in a host of its own: the script
// of EXITS that its arguments name, with their cache.

import { EXITS } from "./exits.ts";
import { hermes } from "./host.ts";

const [name, cache] = hermes.args;
const exit = name === undefined ? undefined : EXITS[name];
if (exit === undefined || cache === undefined) {
  throw new Error(`no exit script ${String(name)}`);
}
exit.run(cache, () => {
  hermes.exit(0);
});
