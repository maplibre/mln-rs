// The suite's runner in the ArkTS test HAP, which `aa test` starts on the
// device (`mise -E target-ohos run typescript:arkts-test`): one hypium case
// that runs the suite with the package's ArkTS entry, and prints its
// report, which the task reads, through the test's delegator.

import "../polyfills.ts";
import "../../src/arkts.ts";
import "../suites.ts";
import AbilityDelegatorRegistry from "@ohos.app.ability.abilityDelegatorRegistry";
import { describe, expect, Hypium, it } from "@ohos/hypium";

import { install } from "../host.ts";
import { runSuite } from "../suite.ts";
import { arktsHost } from "./host.ts";

/** How long the suite may take on an emulator that renders in software. */
const TIMEOUT = 60 * 60 * 1000;

export default class TestRunner {
  onPrepare(): void {}

  onRun(): void {
    const delegator = AbilityDelegatorRegistry.getAbilityDelegator();
    const parameters = AbilityDelegatorRegistry.getArguments();
    const pattern = parameters.parameters["-s pattern"];
    // The harness reports through the console, which `aa test` prints
    // only through its delegator.
    console.log = (...items: unknown[]): void => {
      delegator.printSync(items.map(String).join(" "));
    };
    install(arktsHost(delegator.getAppContext().tempDir));
    Hypium.hypiumTest(delegator, parameters, () => {
      describe("typescript", () => {
        it(
          "the suite",
          0,
          async () => {
            const failed = await runSuite(
              pattern === undefined ? undefined : new RegExp(pattern),
            );
            expect(failed).assertEqual(0);
          },
          TIMEOUT,
        );
      });
    });
  }
}
