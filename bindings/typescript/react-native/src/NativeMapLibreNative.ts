// The TurboModule, which has no methods: React Native's loading it installs
// the binding's native module in the runtime, on the JavaScript thread.

import { type TurboModule, TurboModuleRegistry } from "react-native";

export interface Spec extends TurboModule {}

export default TurboModuleRegistry.getEnforcing<Spec>("MapLibreNative");
