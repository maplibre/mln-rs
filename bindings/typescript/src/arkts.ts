// The package's entry on OpenHarmony and HarmonyOS, in the HAR that
// `mise -E target-ohos run typescript:ohpm` packs (ohpm/): the binding's API,
// over the native module that the HAR carries for each ABI, which ArkTS
// loads by its name.

import "./runtime/dispose.ts";
import module from "libmln_js.so";

import { MapLibreError } from "./generated/errors.ts";
import { bind, type Module } from "./runtime/native.ts";
import { create } from "./runtime/object.ts";

export * from "./index.ts";

bind(module as Module, create, MapLibreError);
