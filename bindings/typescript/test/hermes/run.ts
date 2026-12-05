// Runs the suite on the desktop Hermes host (host.cpp), as `mise run
// typescript:hermes-test` does: this module, bundled for Hermes
// (bundle.ts) and compiled to bytecode, with the exit scripts' bundle
// (exit_child.ts) and a pattern of the tests' names as its arguments:
//
//     mln-hermes-host suite.hbc exit.hbc [pattern]

import "../polyfills.ts";
import "../../src/hermes.ts";
import "../suites.ts";
import "./exit.ts";
import { install } from "../host.ts";
import { runSuite } from "../suite.ts";
import { HERMES_HOST, hermes } from "./host.ts";

install(HERMES_HOST);
const pattern = hermes.args[1];
void runSuite(pattern === undefined ? undefined : new RegExp(pattern)).then(
  (failed) => {
    hermes.setExitCode(failed === 0 ? 0 : 1);
  },
);
