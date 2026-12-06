# @maplibre/native for ArkTS

mln-rs's TypeScript binding on OpenHarmony and HarmonyOS: the `@maplibre/native`
package's API, over its native module, `libmln_js.so`, for the arm64-v8a and
x86_64 ABIs.

```sh
ohpm install @maplibre/native
```

```ts
import { Runtime } from "@maplibre/native";

const runtime = new Runtime();
const map = await runtime.createMap({
  initialExtent: { width: 512, height: 512, scaleFactor: 2 },
  mapMode: "continuous",
});
```

The package is ES modules, which an ArkTS app imports through its JavaScript
interop, as it imports any `.ts` or `.js` module of a HAR. The library works on
threads of its own, and its results reach ArkTS as promises and async iterators
on the thread that called it. See the binding's README in the mln-rs repository
for the API's shape.
