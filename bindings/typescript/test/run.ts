// Runs the suite on the host that runs this module, Node, Bun or Deno, from
// the package's directory, after `mise run typescript:build`:
//
//     node --expose-gc test/run.ts [pattern]
//     bun test/run.ts [pattern]
//     deno run --allow-ffi --allow-read --allow-write --allow-env \
//       --allow-run --allow-net=127.0.0.1 --v8-flags=--expose-gc \
//       test/run.ts [pattern]
//
// A pattern selects the tests whose names it matches. test/web runs the
// suite in a browser.
//
// The run ends by itself once its tests have: a promise or wait that the
// library left holding the event loop keeps it from ending.

import "../src/node.ts";
import "./suites.ts";
import "./node/exit.ts";
import "./node/http.ts";
import "./node/threads.ts";
import { install } from "./host.ts";
import { NODE_HOST } from "./node/host.ts";
import { runSuite } from "./suite.ts";

install(NODE_HOST);
const pattern = process.argv[2];
const failed = await runSuite(
  pattern === undefined ? undefined : new RegExp(pattern),
);
process.exitCode = failed === 0 ? 0 : 1;
