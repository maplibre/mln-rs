# Browser binding

Build with `mise run typescript:build --profile release webgpu` or replace
`webgpu` with `gl` for WebGL2. Serve `target/typescript/<backend>/` as one
directory. The entry point is `index.js`.

```ts
import init, { createClient } from "./index.js";

using client = createClient(await init());
using expression = client.createExpression(["+", 1, 2]);
const value = expression.evaluate(); // 3
```

Pass JSON values directly. For optional JSON, `undefined` means the value is
absent and `null` is a JSON value. Queries such as `await map.camera()` return
the typed value. Bulk queries return their metadata and named byte array
together. Await a command to receive its generation, or use `map.discarding` to
skip the reply. A trailing `AbortSignal` cancels a reply. A command already
applied keeps its effects. Renderer failures throw `MaplibreError` with status,
diagnostic and generation information.

Create a runtime before its maps. The map is available immediately for queued
commands. Wait for `ready` before reading snapshots. Keep the client alive until
the owners have finished releasing.

```ts
await using runtime = client.createRuntime();
await using map = runtime.createMap({
  initialExtent: { width: 800, height: 600, scaleFactor: 1 },
  mapMode: "continuous",
});
await map.ready;
await map.attachTarget(
  { canvas, width: 800, height: 600 },
  {
    onFrame: () => consume(map.drainFrameResults()),
    onRedraw: () => map.demandFrame({ mode: "ifChanged", token: 0n }),
  },
);
```

`await using` waits for orderly release. You can also call `release()` on maps
and runtimes or `dispose()` to relinquish a handle without waiting. A successful
release submission consumes the handle, even if you cancel its reply. Failed or
cancelled map readiness leaves the map with you. A client's `close()` abandons
pending replies and frees its own storage. Each owner has a typed `id` for
borrowed arguments and interoperation with the raw Wasm package.

Canvas callbacks run on microtasks. Set `driver: "caller"` for caller-driven
graphics. By default the binding services the driver through teardown. To
schedule graphics work within your own render loop, pass `onDriverWork` and call
`map.serviceDriverWork()` on each wake. Keep servicing wakes during release,
even if you cancel the wait. Only this method can use a map after release
begins, until teardown completes.

For a borrowed WebGL ring, wrap the context with
`client.wrapGpuDevice({ webGl: gl })`, pass `{ width, height, textures }` as the
target and `device.id` in the attach options. Keep the textures alive until the
outgoing ring retires. Use `setTarget` to replace a ring. For WebGL readback,
attach `{ offscreen: true, width, height }` with the core driver, then call
`readTexture()` after a rendered frame. Resize offscreen targets in place. Check
`gpuDeviceCapabilities()` for the targets supported by a device.

Use `client.importGpuImage({ texture: owner.id })` with a texture from
`device.createGpuTexture`. You can dispose the texture owner immediately after
import. For an external WebGL or WebGPU texture, keep the backing alive until
`gpuImageReleased` names the image. The [raw transport](../../ffi/c/README.md)
also accepts native descriptors borrowed during submission. Transfer an existing
device or imported image from the same Wasm instance to a single owner with
`client.adoptGpuDevice(id)` or `client.adoptGpuImage(id)`. Save the image ID
before submission. If `image.transferred` is true, wait for its release notice
even if the promise rejects. Otherwise dispose the image and expect no notice.

Use synchronous callbacks with `lease.handle.withTexture`,
`lease.handle.withProducerSync` and `texture.withInfo`. The view expires when
the callback returns. After reading an acquired texture, call
`lease.handle.releaseFrame("cpuComplete")`, or use `"queueOrder"` for reads
submitted on the same queue. A failed release leaves the lease with you. Close
outstanding views before retrying. Disposing the lease handle discards the frame
and prevents the ring from reusing its texture.

Use `runtime.on("resourceRequest", handler)` to receive a typed value and
optional payload for one runtime. A handler on an owner takes precedence over
`client.on(kind, handler)`. Call the returned function to unsubscribe. Assign
`client.onNotice` to handle other notices. For a `"resourceRequest"`,
`"transformRequest"` or `"tileRequest"` notice, read `value.input` and answer
once through `value.request` or dispose it. A malformed answer rejected during
encoding can be retried. If the handler throws or returns a promise that
rejects, the client disposes any unanswered request and propagates the error.

The [binding compiler](../compiler/) supplies the types and operations. The
TypeScript generator writes the module and declarations together. The `raw/`
package can be loaded independently. Run `mise run wasm:check webgpu` or
`mise run wasm:check gl` for type, transport and browser checks.
