import { createClient, encodeJsonWire, type InitOutput } from "./index.js";

export async function render(wasm: InitOutput, canvas: OffscreenCanvas) {
  using client = createClient(wasm);
  client.onNotice = (notice) => {
    if (notice.kind === "resourceRequest") {
      const { request, input } = notice.value;
      if (input.url) request.resourceCancelled();
      // @ts-expect-error Only tile requests accept tile answers.
      request.answerTile({ outcome: "geoJson" }, new Uint8Array());
    }
  };
  using expression = client.createExpression(["+", 1, 2]);
  using builder = client.createRegistryBuilder(true);
  using registry = builder.buildRegistry();
  // @ts-expect-error Native worker pools are unavailable in the browser.
  client.createRuntime({ workerThreadCount: 1 });
  await using runtime = client.createRuntime({ registry: registry.id });
  await using map = runtime.createMap({
    initialExtent: { width: 256, height: 256, scaleFactor: 1 },
    mapMode: "continuous",
  });
  expression.evaluate();
  await map.ready;
  const zoom: number = (await map.camera()).camera.zoom;
  map.discarding.setStyleLayerProperty("roads", "line-color", "red");
  map.discarding.setStyleJson({ version: 8, sources: {}, layers: [] });
  map.discarding.setStyleWire(
    encodeJsonWire({ version: 8, sources: {}, layers: [] }),
  );
  client.on("transformRequest", ({ request }) => request.dispose());
  // @ts-expect-error Queries always need a reply.
  map.discarding.camera();
  await map.attachTarget(
    { canvas, width: 256, height: 256 },
    { driver: "caller", onDriverWork: () => map.serviceDriverWork() },
  );
  const lease = map.acquireFrame();
  if (lease) {
    lease.handle.releaseFrame("cpuComplete");
    // @ts-expect-error Native objects cannot be sent as completion values.
    lease.handle.releaseFrame(lease.producerSync);
  }
  await map.detachTarget();
  using device = client.wrapGpuDevice({ webGl: canvas.getContext("webgl2")! });
  const size = { width: 16, height: 16 };
  await map.attachTarget({ offscreen: true, ...size }, { device: device.id });
  // @ts-expect-error Browser devices cannot export IOSurfaces.
  device.createGpuTexture({ ...size, exportMode: "ioSurface" });
  using texture = device.createGpuTexture({ ...size, exportMode: "none" });
  using image = client.importGpuImage({ texture: texture.id });
  texture.dispose();
  const pixels: Uint8Array = (await map.readTexture()).pixels;
  // @ts-expect-error A runtime has no expression operations.
  runtime.info();
  // @ts-expect-error Handles are not interchangeable.
  client.createRuntime({ registry: expression.id });
  // @ts-expect-error An image transfer needs a mailbox for the release notice.
  map.discarding.updateDynamicImages;
  // @ts-expect-error Only an imported GPU image can be transferred.
  await map.updateDynamicImages({ image: runtime, regions: [] });
  // @ts-expect-error A Wasm address is not a canvas.
  await map.setTarget({ canvas: 1, width: 256, height: 256 });
}
