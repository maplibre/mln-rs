// Drives the browser client and graphics ABI in a module Web Worker.
// Creates a runtime, a map with a GeoJSON style, and sessions one
// after another, each on a new OffscreenCanvas and a device of its own, that
// render until the canvas shows the style. The sessions run on a core worker,
// or with `?driver=caller` on this thread's services of their driver work. A
// session that fails reports its failure. With WebGL2, a session also loses
// its context and must fail, and a new session on its canvas must render
// once the browser restores the context. Graphics structs use clang's wasm32
// layout. Posts the outcome to the page.

const params = new URL(self.location.href).searchParams;
// The page logs what this worker logs, and the check prints it.
const log = (...args) => postMessage({ log: args.map(String) });
const pkg = params.get("pkg");
const driver = params.get("driver") ?? "core";

// Tracks the tile workers' Web Workers that the library starts and terminates,
// and wraps each module worker script with a test-only channel tracker so the
// `closed-ports` case can close every tile worker's local pump MessageChannel
// as well as this worker's own.
let spawned = 0;
let tileWorkerReplies = 0;
const liveWorkers = new Set();
const workerChannelCloseResolvers = new WeakMap();
const workerPatchUrl = URL.createObjectURL(
  new Blob(
    [
      `const channels = new Set();
const NativeMC = globalThis.MessageChannel;
globalThis.MessageChannel = class extends NativeMC {
  constructor() {
    super();
    channels.add(this);
  }
};
addEventListener("message", (event) => {
  if (event.data && event.data.__testCloseChannels) {
    event.stopImmediatePropagation();
    const count = channels.size;
    for (const ch of channels) {
      ch.port1.close();
      ch.port2.close();
    }
    channels.clear();
    postMessage({ __testChannelsClosed: count });
  }
});
`,
    ],
    { type: "text/javascript" },
  ),
);
const NativeWorker = globalThis.Worker;
globalThis.Worker = class extends NativeWorker {
  constructor(url, options) {
    const resolved = new URL(url, self.location.href).href;
    let wrapperUrl = null;
    if (options?.type === "module") {
      wrapperUrl = URL.createObjectURL(
        new Blob(
          [
            `import ${JSON.stringify(workerPatchUrl)};\nimport ${JSON.stringify(resolved)};\n`,
          ],
          { type: "text/javascript" },
        ),
      );
      super(wrapperUrl, options);
    } else {
      super(url, options);
    }
    this._wrapperUrl = wrapperUrl;
    this.addEventListener("message", (event) => {
      if (
        event.data &&
        typeof event.data === "object" &&
        "__testChannelsClosed" in event.data
      ) {
        event.stopImmediatePropagation();
        const resolve = workerChannelCloseResolvers.get(this);
        if (resolve) {
          workerChannelCloseResolvers.delete(this);
          resolve(event.data.__testChannelsClosed);
        }
        return;
      }
      if (Array.isArray(event.data) && Array.isArray(event.data[1])) {
        tileWorkerReplies += event.data[1].length;
      }
    });
    spawned++;
    liveWorkers.add(this);
  }
  terminate() {
    liveWorkers.delete(this);
    if (this._wrapperUrl) {
      URL.revokeObjectURL(this._wrapperUrl);
      this._wrapperUrl = null;
    }
    return super.terminate();
  }
};
function closeWorkerChannels(worker) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error("timed out closing tile worker MessageChannels")),
      10000,
    );
    workerChannelCloseResolvers.set(worker, (count) => {
      clearTimeout(timer);
      resolve(count);
    });
    worker.postMessage({ __testCloseChannels: true });
  });
}

// Tracks MessageChannels created by this worker (the pump's local channel) so
// tests can simulate WebKit closing every MessagePort on Networking restart.
const activeChannels = new Set();
const NativeMessageChannel = globalThis.MessageChannel;
globalThis.MessageChannel = class extends NativeMessageChannel {
  constructor() {
    super();
    activeChannels.add(this);
  }
};

const glue = await import(`${pkg}/index.js`);
const wasm = await glue.default();
// A panic logs its message before it aborts the instance, which fails the
// check.
glue.mlnWebSetPanicHook();

const client = glue.createClient(wasm);
try {
  if (!client.capabilities().renderBackends)
    throw new Error("Missing render backend");
  const { mode } = client.networkState();
  try {
    client.setNetworkMode("offline");
    if (client.networkState().status !== "offline")
      throw new Error("Network mode did not take effect");
  } finally {
    client.setNetworkMode(mode);
  }
  const expression = client.createExpression(
    ["step", ["zoom"], "low", 1, "high"],
    { kind: "string", array: false, count: 0 },
  );
  try {
    const info = expression.info();
    if (info.isZoomConstant || !info.isFeatureConstant)
      throw new Error("Wrong expression dependencies");
    const result = expression.evaluate({
      zoom: 1.5,
      availableImages: ["⭐"],
    });
    if (result !== "high") throw new Error("Wrong expression result");
    try {
      client.createExpression(1, undefined, expression.id + (1n << 64n));
      throw new Error("Out-of-range handle aliased a live expression");
    } catch (error) {
      if (!(error instanceof RangeError)) throw error;
    }
  } finally {
    expression.dispose();
  }
  try {
    expression.info();
    throw new Error("Disposed expression remains live");
  } catch (error) {
    if (!expression.disposed || !/consumed/.test(error.message)) throw error;
  }
} finally {
  client.close();
}

const SIZE = 256;
const view = () => new DataView(wasm.memory.buffer);
function alloc(size, align = 8) {
  const pointer = wasm.mln_web_alloc(size, align);
  new Uint8Array(wasm.memory.buffer, pointer, size).fill(0);
  return pointer;
}
/** A mln_buffer_view of `text`'s UTF-8, by address. */
function text(string) {
  const bytes = new TextEncoder().encode(string);
  const data = alloc(bytes.length, 1);
  new Uint8Array(wasm.memory.buffer, data, bytes.length).set(bytes);
  const pointer = alloc(8, 4);
  view().setUint32(pointer, data, true);
  view().setUint32(pointer + 4, bytes.length, true);
  return pointer;
}
const encodeStyle = (style) => new TextEncoder().encode(JSON.stringify(style));
// A mln_diagnostic for each call, whose message a failure reports.
const DIAGNOSTIC_SIZE = 4 + 4096;
const diagnostic = alloc(DIAGNOSTIC_SIZE, 4);
function check(status, what) {
  if (status === 0) return;
  const bytes = new Uint8Array(
    wasm.memory.buffer,
    diagnostic + 4,
    DIAGNOSTIC_SIZE - 4,
  );
  const message = new TextDecoder().decode(bytes.subarray(0, bytes.indexOf(0)));
  throw new Error(`${what} failed with status ${status}: ${message}`);
}
function prepare() {
  view().setUint32(diagnostic, DIAGNOSTIC_SIZE, true);
  return diagnostic;
}

// Settles the check once the canvas shows the layer, or the check fails.
let settled = null;

// Callbacks, by the key in their user data.
const handlers = new Map();
let nextKey = 1;
// A wake can run inside submission. Wait until the client's buffers are free.
glue.mlnWebSetUpcallDispatcher((name, userData, ...args) => {
  queueMicrotask(() => {
    try {
      handlers.get(userData)?.(name, ...args);
    } catch (error) {
      console.error(`${name}: ${error}`);
      settled?.reject(error);
    }
  });
});
function callback(handler) {
  const key = nextKey++;
  handlers.set(key, handler);
  return key;
}
const logs = glue.createClient(wasm);
const logEnd = Promise.withResolvers();
logs.onNotice = ({ kind, value }) => {
  if (kind === "logsReleased") logEnd.resolve(value);
};
await logs.setLogging({
  subscription: 7n,
  platform: { info: true, warning: true, error: true },
});
await logs.setLogging(null);
if ((await logEnd.promise) !== 7n)
  throw new Error("Wrong log subscription released");
logs.close();

const styles = glue.createClient(wasm);
try {
  styles.createRuntime({ workerThreadCount: 2 });
  throw new Error("Browser accepted a native worker count");
} catch (error) {
  if (!(error instanceof TypeError)) throw error;
}
const runtime = styles.createRuntime({});
log("runtime", runtime.id);

const options = {
  initialExtent: { width: SIZE, height: SIZE, scaleFactor: 1 },
  mapMode: "continuous",
  eventMask: glue.eventMask.mapStyleLoaded,
};
const map = runtime.createMap(options);
const firstQuery = map.styleUrl();
await map.ready;
if ((await firstQuery) !== null)
  throw new Error("Unexpected initial style URL");
log("map", map.id);

// Respond from the notice handler. The server only serves the rewritten URL
// with the supplied header, and the map retains the original URL.
const requested = new URL("/original.json", self.location.href).href;
const transformed = Promise.withResolvers();
styles.onNotice = ({ kind, value }) => {
  if (kind === "transformRequest") {
    const { request: handle } = value;

    if (
      value.input.runtime !== runtime.id ||
      value.input.resourceType !== "style" ||
      value.input.url !== requested
    ) {
      handle.dispose();
      transformed.reject(new Error("Unexpected transform request"));
      return;
    }
    handle.answerTransform({
      kind: "send",
      value: {
        url: new URL("/transformed.json", requested).href,
        headers: [{ name: "X-Test-Token", value: "host" }],
      },
    });
  } else if (
    kind === "runtimeEvents" &&
    value.events.some(
      (event) => event.source === map.id && event.payload === "mapStyleLoaded",
    )
  ) {
    transformed.resolve();
  }
};
await runtime.setRuntimeEvents(true);
await runtime.setResourceTransform(true);
await map.setStyleUrl(requested);
await transformed.promise;
await runtime.setResourceTransform(false);
if ((await map.styleUrl()) !== requested)
  throw new Error("Transform changed the map's style URL");

const provided = Promise.withResolvers();
const resourceUrl = "host://style.json";
styles.onNotice = ({ kind, value }, bulk) => {
  if (kind === "resourceRequest") {
    const { request: handle } = value;

    if (
      value.input.runtime !== runtime.id ||
      value.input.resourceType !== "style" ||
      value.input.url !== resourceUrl ||
      bulk ||
      handle.resourceCancelled()
    ) {
      handle.dispose();
      provided.reject(new Error("Unexpected resource request"));
      return;
    }
    handle.answerResource(
      {
        outcome: "data",
        mustRevalidate: false,
        noStore: true,
        etag: "",
      },
      encodeStyle({ version: 8, sources: {}, layers: [] }),
    );
  } else if (
    kind === "runtimeEvents" &&
    value.events.some(
      (event) => event.source === map.id && event.payload === "mapStyleLoaded",
    )
  ) {
    provided.resolve();
  }
};
await runtime.setResourceProvider({
  routes: [{ kinds: ["style"], urlPrefix: "host://" }],
});
await map.setStyleUrl(resourceUrl);
await provided.promise;
await runtime.setResourceProvider(null);
await runtime.setRuntimeEvents(false);
styles.onNotice = undefined;

const original = map.mapSnapshot();
const patch = await map.setMapSettings({
  northOrientation: "left",
  lodZoomShift: -1.25,
  notches: {
    zoom: [{ spacing: 1, offset: 0.5, kind: 7 }],
    pitch: [],
    bearing: [],
  },
});
const changed = map.mapSnapshot();
if (
  changed.generation < patch.generation ||
  changed.view.viewport.northOrientation !== "left" ||
  changed.tile.lodZoomShift !== -1.25 ||
  changed.cameraSettings.notches.zoom[0]?.kind !== 7 ||
  changed.tile.prefetchZoomDelta !== original.tile.prefetchZoomDelta
)
  throw new Error("Map settings did not round-trip");
try {
  await map.setMapSettings({
    lodZoomShift: 2,
    prefetchZoomDelta: 256,
  });
  throw new Error("Accepted an out-of-range prefetch delta");
} catch (error) {
  if (error.status !== -1) throw error;
}
if (map.mapSnapshot().tile.lodZoomShift !== -1.25)
  throw new Error("A rejected patch partially changed the map");
await map.setMapSettings({
  northOrientation: original.view.viewport.northOrientation,
  lodZoomShift: original.tile.lodZoomShift,
  notches: original.cameraSettings.notches,
});

const savedView = map.mapView();
const { center } = savedView.camera;
const coordinates = [center, { latitude: 10, longitude: 20 }];
const projected = map.pixelsForLatLngs({
  view: savedView,
  coordinates,
});
if (
  projected.length !== 2 ||
  projected[0].occluded ||
  Math.abs(projected[0].point.x - SIZE / 2) > 1e-6
)
  throw new Error("Unexpected coordinate projection");
const roundTrip = map.latLngsForPixels({
  view: savedView,
  points: projected.map(({ point }) => point),
  wrapped: true,
});
if (
  Math.abs(roundTrip[1].latitude - 10) > 1e-6 ||
  Math.abs(roundTrip[1].longitude - 20) > 1e-6
)
  throw new Error("Screen coordinates did not round-trip");
const info = map.locationInfo({
  occluded: false,
  terrainElevation: true,
  metersPerPixel: true,
  northDirection: false,
});
if (info.elevationMeters !== null || !(info.metersPerPixel > 0))
  throw new Error("Unexpected location properties");

const ends = [];
styles.onNotice = ({ kind, value }) => {
  if (kind === "transitionEnd") ends.push(value);
};
const area = { kind: "coordinates", value: coordinates };
const fit = await map.cameraForArea({ area });
const applied = await map.fitCamera({
  mode: "jump",
  fit: { area },
  animation: {},
  endToken: 42n,
});
const moved = await map.camera();
if (
  ends.length !== 1 ||
  ends[0].token !== 42n ||
  ends[0].map !== map.id ||
  ends[0].outcome !== "completed" ||
  ends[0].generation !== applied.generation ||
  Math.abs(moved.camera.zoom - fit.zoom) > 1e-6
)
  throw new Error("Camera fit and transition result disagree");
const bounds = await map.latLngBoundsForCamera(fit);
if (bounds.southwest.latitude > 1e-6 || bounds.northeast.latitude < 10 - 1e-6)
  throw new Error("Camera fit lost coordinates");
await map.updateCamera({
  mode: "jump",
  camera: savedView.camera,
  animation: {},
});
styles.onNotice = undefined;

const recognizer = map.createGestureRecognizer({
  metrics: { longPressMs: 400 },
});
try {
  recognizer.setGestureOptions({ axes: { zoom: false } });
  const pointer = { id: 1, position: { x: 12, y: 24 } };
  const down = recognizer.handleGesture({
    timeMs: 10,
    input: {
      kind: "pointerDown",
      value: {
        ...pointer,
        kind: "mouse",
        dragAction: "pan",
        allowPinch: false,
        allowTapDrag: false,
        zoomOut: false,
      },
    },
  });
  if (down.nextTick.kind !== "at" || down.nextTick.value !== 410)
    throw new Error("Gesture update lost the long press deadline");
  const up = recognizer.handleGesture({
    timeMs: 60,
    input: { kind: "pointerUp", value: pointer },
  });
  const confirmed = recognizer.handleGesture({
    timeMs: up.nextTick.value,
    input: "tick",
  });
  if (
    up.events.length !== 1 ||
    up.events[0].kind !== "tap" ||
    confirmed.events.length !== 1 ||
    confirmed.events[0].kind !== "singleTap" ||
    confirmed.events[0].value.position.y !== 24 ||
    confirmed.nextTick !== "none"
  )
    throw new Error("Tap events did not match the input and tick");
} finally {
  recognizer.dispose();
}

{
  if (map.discarding.beginCommandGroup() !== undefined)
    throw new Error("Discarding a command allocated a promise");
  await map.endCommandGroup();
  const [begin, end] = await Promise.all([
    map.beginCommandGroup(),
    map.endCommandGroup(),
  ]);
  if (end.generation < begin.generation)
    throw new Error("Out-of-order command generations");
  try {
    await map.endCommandGroup();
    throw new Error("Unmatched command group accepted");
  } catch (error) {
    if (
      !(error instanceof glue.MaplibreError) ||
      error.statusName !== "invalidState" ||
      typeof error.generation !== "bigint"
    )
      throw error;
  }
  const controller = new AbortController();
  controller.abort();
  try {
    await map.beginCommandGroup(controller.signal);
    throw new Error("Aborted command submitted");
  } catch (error) {
    if (error.name !== "AbortError") throw error;
  }
}

// The first character must survive both the layer lookup and the list reply.
const backgroundId = "\uFEFFbackground";

// Red, with a blue polygon over most of the world that tile workers lay out,
// and a white CJK label below the center, which the browser draws in its
// sans-serif font: the map has system fonts by default, and no glyph PBF is
// fetched for it. The label needs a CJK font on the system.
const style = {
  version: 8,
  glyphs: "https://glyphs.invalid/{fontstack}/{range}.pbf",
  sources: {
    label: {
      type: "geojson",
      data: { type: "Point", coordinates: [0, -40] },
    },
    shape: {
      type: "geojson",
      data: {
        type: "Polygon",
        coordinates: [
          [
            [-170, -80],
            [170, -80],
            [170, 80],
            [-170, 80],
            [-170, -80],
          ],
        ],
      },
    },
  },
  layers: [
    {
      id: backgroundId,
      type: "background",
      paint: { "background-color": "#ff0000" },
    },
    {
      id: "shape",
      type: "fill",
      source: "shape",
      paint: { "fill-color": "#0000ff" },
    },
    {
      id: "label",
      type: "symbol",
      source: "label",
      layout: {
        "text-field": "中文地图",
        "text-font": ["Noto Sans Regular"],
        "text-size": 24,
      },
      paint: { "text-color": "#ffffff" },
    },
  ],
};

/** Whether the scratch canvas shows the label: white pixels. */
function showsLabel() {
  const pixels = scratch.getImageData(0, 0, SIZE, SIZE).data;
  let white = 0;
  for (let i = 0; i < pixels.length; i += 4)
    if (pixels[i] > 200 && pixels[i + 1] > 200 && pixels[i + 2] > 200) white++;
  return white > 20;
}
let loaded;
styles.onNotice = ({ kind, value }) => {
  if (kind !== "runtimeEvents" || value.runtime !== runtime.id) return;
  for (const event of value.events) {
    if (event.source === map.id && event.payload !== "mapStyleLoaded")
      throw new Error("Received a masked event");
    if (event.source === map.id && event.payload === "mapStyleLoaded") {
      loaded = { generation: event.generation, url: map.styleUrl() };
    }
  }
};
await runtime.setRuntimeEvents(true);
const styled = map.setStyleJson(style).then(async (result) => {
  if (!loaded || loaded.generation !== result.generation)
    throw new Error("Style event must precede the matching reply");
  await runtime.setRuntimeEvents(false);
  const original = await map.loadedStyleJson();
  if ((await loaded.url) !== null || original.layers[1].id !== "shape")
    throw new Error("Incorrect loaded style");
  await map.setStyleLayerProperty("shape", "fill-opacity", 0.75);
  if ((await map.styleLayerProperty("shape", "fill-opacity")) !== 0.75)
    throw new Error("Layer property lost its JSON value");
  await map.setStyleLayerProperty("shape", "fill-opacity", 1);
});

const demand = { mode: "ifChanged", token: 0n };
const scratch = new OffscreenCanvas(SIZE, SIZE).getContext("2d", {
  willReadFrequently: true,
});
const wake = glue.mlnWebUpcallPointer("mln_wake_callback");
let frames = 0;

const MLN_STATUS_TARGET_LOST = -8;

/**
 * Attaches a target on a device of its own to `canvas`, renders until the
 * canvas shows the layer, and ends the target by `end`: "detach" detaches it,
 * "abandon" abandons it, and "lose" loses its WebGL2 context, waits for the
 * session to fail, and detaches it. "cancel" detaches it before its attach
 * completes, which must not wait for the attach. `attaching` runs once the
 * attach call returns, before the attach completes.
 */
async function show(
  label,
  end,
  canvas = new OffscreenCanvas(SIZE, SIZE),
  attaching = () => {},
) {
  const handle = glue.mlnWebObjectInsert(canvas);
  const target = alloc(64);
  view().setUint32(target, 64, true);
  view().setUint32(target + 4, 17, true); // MLN_RENDER_TARGET_KIND_WEB_CANVAS
  view().setUint32(target + 8, SIZE, true);
  view().setUint32(target + 12, SIZE, true);
  view().setUint32(target + 16, handle, true);

  let detaching = false;
  let released = false;
  let isShown = (r, g, b) => b > 200 && r < 50 && showsLabel();
  const demandFrame = () => {
    if (!released && !detaching) map.demandFrame(demand);
  };
  // What the last frame showed. A map that is done drawing renders no more
  // frames, so a timer, not a frame, fails the check.
  let seen = "no frame";
  const outcome = new Promise(
    (resolve, reject) => (settled = { resolve, reject }),
  );
  const timer = setTimeout(
    () => settled.reject(new Error(`${label}: after 60 s, ${seen}`)),
    60000,
  );
  outcome.finally(() => clearTimeout(timer)).catch(() => {});
  const attach = alloc(96);
  view().setUint32(attach, 96, true);
  // MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD or MLN_RENDER_DRIVER_CORE_WORKER.
  view().setUint32(attach + 4, driver === "caller" ? 2 : 1, true);
  // The frame wake runs in the task that rendered, while the canvas still has
  // the frame.
  view().setUint32(attach + 16, wake, true);
  view().setUint32(
    attach + 20,
    callback(() => {
      if (released || detaching) return;
      const results = map.drainFrameResults();
      const rendered = results.some((r) => r.disposition === "rendered");
      const failed = results.some((r) => r.disposition === "failed");
      if (failed)
        settled.reject(
          new Error(`${label} failed: ${map.renderSnapshot().failureMessage}`),
        );
      if (!rendered) return;
      frames++;
      scratch.clearRect(0, 0, SIZE, SIZE);
      scratch.drawImage(canvas, 0, 0);
      const [r, g, b] = scratch.getImageData(SIZE / 2, SIZE / 2, 1, 1).data;
      if (isShown(r, g, b)) settled.resolve();
      seen = `the center ${[r, g, b]}`;
    }),
    true,
  );
  view().setUint32(attach + 40, wake, true);
  view().setUint32(attach + 44, callback(demandFrame), true);
  if (driver === "caller") {
    // The driver-work wake can run inside a library call, so the service runs
    // in a microtask of its own.
    let queued = false;
    view().setUint32(attach + 64, wake, true);
    view().setUint32(
      attach + 68,
      callback(() => {
        if (queued) return;
        queued = true;
        queueMicrotask(() => {
          queued = false;
          if (!released) map.serviceDriverWork();
        });
      }),
      true,
    );
  }
  const attached = map.attachTarget({ target, options: attach });
  attaching();
  if (end === "cancel") {
    const detached = map.detachTarget();
    await Promise.race([
      Promise.all([
        detached,
        attached.catch((error) => {
          if (error.status !== MLN_STATUS_TARGET_LOST) throw error;
        }),
      ]),
      outcome,
    ]).finally(() => clearTimeout(timer));
    released = true;
    wasm.mln_web_object_release(handle);
    log(label, "detached before its attach completed");
    return;
  }
  // The session's timer also ends an attach that never completes.
  await Promise.race([attached, outcome]);
  const capabilities = map.renderCapabilities();
  if (
    capabilities.driver !==
      (driver === "caller" ? "callerThread" : "coreWorker") ||
    !capabilities.presentation ||
    !map.renderSnapshot().hasTarget
  )
    throw new Error(`${label}: incorrect attached target capabilities`);
  log(label, "attached");
  await styled;
  demandFrame();
  await outcome;
  await map.renderBarrier();
  {
    const [rendered, source] = await Promise.all([
      map.queryRenderedFeatures({
        geometry: {
          kind: "box",
          value: { min: { x: 0, y: 0 }, max: { x: SIZE, y: SIZE } },
        },
        options: { layerIds: ["shape"] },
      }),
      map.querySourceFeatures({ sourceId: "shape", options: {} }),
    ]);
    if (
      !rendered.some((f) => f.layerId === "shape" && f.sourceId === "shape") ||
      !source.some((f) => f.featureJson.geometry)
    )
      throw new Error("Missing shape in feature queries");
    const [layer, missing, sources, layers] = await Promise.all([
      map.styleLayerJson(backgroundId),
      map.styleLayerJson("missing"),
      map.styleSourcesJson(),
      map.styleLayers(),
    ]);
    if (
      layers[0]?.id !== backgroundId ||
      layers[0].sourceId !== null ||
      layers[0].visible !== true ||
      layer.type !== "background" ||
      missing !== undefined ||
      !sources.shape
    )
      throw new Error("Style queries returned unexpected values");
    await map.setStyleSourceOptions({
      sourceId: "shape",
      synchronousTiling: true,
    });
    for (const [kind, value] of [
      ["i64", -(1n << 63n)],
      ["u64", (1n << 64n) - 1n],
      ["f64", 0.1],
    ]) {
      const selector = { sourceId: "shape", featureId: { kind, value } };
      await map.setFeatureState(selector, { selected: true });
      const result = await map.featureState({
        sourceId: "shape",
        featureId: { kind: "string", value: String(value) },
      });
      if (!result.selected) throw new Error("Feature ID lost precision");
      await map.removeFeatureState(selector);
    }
    const frame = { id: "badge", width: 1, height: 1, stride: 4 };
    const options = {
      pixelRatio: 1.5,
      sdf: false,
      keepUnused: true,
      stretchX: [{ from: 0.25, to: 1 }],
      stretchY: [],
    };
    const pixels = new Uint8Array([1, 2, 3, 4]);
    const put = map.setStyleImage({ frame, options }, pixels);
    pixels.fill(0);
    await put;
    const [badge, absent] = await Promise.all([
      map.styleImage(frame.id),
      map.styleImage("missing"),
    ]);
    await map.removeStyleImage(frame.id);
    if (
      badge?.options.pixelRatio !== 1.5 ||
      badge.options.stretchX[0]?.from !== 0.25 ||
      badge.pixels.join() !== "1,2,3,4" ||
      absent !== null
    )
      throw new Error("Image metadata or pixel ownership changed");
    const data = new TextEncoder().encode(
      JSON.stringify(style.sources.shape.data),
    );
    const installed = map.setGeoJsonSourceData("shape", data);
    data.fill(0); // Pending work owns its copy after submission.
    await installed;
    const [_, state] = await Promise.all([
      map.setGlobalStateProperty("language", "中文"),
      map.globalState(),
    ]);
    if (state.language !== "中文")
      throw new Error("Style commands ran out of order");
  }
  log(label, "shown; ending it with", end);

  if (end === "lose") {
    // The library's context on the canvas.
    lostContext = canvas
      .getContext("webgl2")
      .getExtension("WEBGL_lose_context");
    const failed = new Promise(
      (resolve) => (settled = { resolve: () => {}, reject: resolve }),
    );
    const timer = setTimeout(
      () =>
        settled.reject(
          new Error(`${label}: no failure 60 s after losing its context`),
        ),
      60000,
    );
    lostContext.loseContext();
    demandFrame();
    const error = await failed.finally(() => clearTimeout(timer));
    if (map.renderSnapshot().failureStatus !== MLN_STATUS_TARGET_LOST)
      throw error;
    log(label, "failed with its context lost");
  }
  if (end === "preempt" || end === "closed-ports") {
    const preempted = [...liveWorkers];
    if (preempted.length === 0)
      throw new Error(`${label}: expected live tile workers`);
    const spawnedBefore = spawned;
    let repliesBefore = tileWorkerReplies;
    if (end === "preempt") {
      for (const w of preempted) NativeWorker.prototype.terminate.call(w);
    } else {
      // Simulate WebKit Networking process restart: close every MessagePort in
      // this worker AND in every tile worker (each context's local pump
      // MessageChannel). Tile workers multiplex over Worker.postMessage, so
      // both pumps self-heal without respawning any worker.
      const workerClosed = await Promise.all(
        preempted.map((w) => closeWorkerChannels(w)),
      );
      if (workerClosed.some((count) => count === 0)) {
        throw new Error(
          `${label}: expected active MessageChannels in every tile worker (${workerClosed.join(", ")})`,
        );
      }
      const channels = [...activeChannels];
      activeChannels.clear();
      if (channels.length === 0)
        throw new Error(`${label}: expected active MessageChannels`);
      for (const ch of channels) {
        ch.port1.close();
        ch.port2.close();
      }
      repliesBefore = tileWorkerReplies;
    }
    isShown = (r, g, b) => g > 200 && r < 50 && b < 50;
    const recovered = new Promise(
      (resolve, reject) => (settled = { resolve, reject }),
    );
    const recoveryTimer = setTimeout(
      () => settled.reject(new Error(`${label}: after 60 s, ${seen}`)),
      60000,
    );
    const greenStyle = {
      ...style,
      sources: { recovered: style.sources.shape },
      layers: [
        {
          id: "recovered",
          type: "fill",
          source: "recovered",
          paint: { "fill-color": "#00ff00" },
        },
      ],
    };
    if (end === "preempt") {
      await glue.mlnWebEnsureTileWorkers(150);
      if (spawned <= spawnedBefore)
        throw new Error(
          `${label}: expected replacement workers (${spawnedBefore} -> ${spawned})`,
        );
    }
    await map.setStyleJson(greenStyle);
    demandFrame();
    await recovered.finally(() => clearTimeout(recoveryTimer));
    if (end === "preempt") {
      if (preempted.some((w) => liveWorkers.has(w)))
        throw new Error(`${label}: preempted worker was not terminated`);
    } else {
      if (spawned !== spawnedBefore)
        throw new Error(
          `${label}: tile workers should not respawn on closed MessagePorts (${spawnedBefore} -> ${spawned})`,
        );
      if (!preempted.every((w) => liveWorkers.has(w)))
        throw new Error(`${label}: tile worker unexpectedly terminated`);
      if (tileWorkerReplies <= repliesBefore)
        throw new Error(
          `${label}: expected fresh tile worker replies after closing MessageChannels (${repliesBefore} -> ${tileWorkerReplies})`,
        );
    }
    await map.setStyleJson(style);
    log(label, "recovered");
  }
  detaching = true;

  if (
    end === "detach" ||
    end === "lose" ||
    end === "preempt" ||
    end === "closed-ports"
  ) {
    await map.detachTarget();
  } else {
    map.abandonTarget("releaseIfSafe");
  }
  released = true;
  wasm.mln_web_object_release(handle);
}

// The `WEBGL_lose_context` of the context that a "lose" session lost.
let lostContext = null;

/**
 * A session whose WebGL2 context the browser loses fails. A session attached
 * to the canvas while the context is lost detaches without waiting for it,
 * and another renders once the browser restores it.
 */
async function showAfterContextLoss() {
  const canvas = new OffscreenCanvas(SIZE, SIZE);
  await show("the session that loses its context", "lose", canvas);
  if (!canvas.getContext("webgl2").isContextLost())
    throw new Error("the lost context was restored before a session asked");
  await show("a session detached while its context is lost", "cancel", canvas);
  await show("the session after the restore", "detach", canvas, () =>
    setTimeout(() => lostContext.restoreContext()),
  );
}

// Each session asks the browser for a device of its own, which must render
// after the sessions before it ended either way.
/**
 * Wraps a host WebGL2RenderingContext, attaches a borrowed WebGLTexture ring
 * (with depth textures and QueueOrder sync), dirties host GL state before each
 * service/frame, checks that the map renders into the borrowed texture without
 * clearing the host canvas's default framebuffer, and replaces the ring once.
 */
async function showBorrowedWebGl() {
  const canvas = new OffscreenCanvas(SIZE, SIZE);
  const gl = canvas.getContext("webgl2", {
    alpha: true,
    premultipliedAlpha: true,
    preserveDrawingBuffer: true,
  });
  if (!gl) throw new Error("borrowed WebGL: no webgl2 context");

  // Paint the host canvas's default framebuffer pure green so we can verify
  // mln-rs never clobbers FBO 0.
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  gl.viewport(0, 0, SIZE, SIZE);
  gl.clearColor(0, 1, 0, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);

  // Cover both paths across the driver matrix: `caller` uses QueueOrder with
  // host-provided depth textures (matching maplibre-compose/Skiko), and `core`
  // uses CpuComplete with a color-only ring (target-owned depth texture).
  const withHostDepth = driver === "caller";
  const expectedSyncKind = withHostDepth ? 2 : 0; // QueueOrder vs CpuComplete
  const producerSyncFlag = withHostDepth ? 1 << 2 : 1 << 0;

  const makeRing = () => {
    const colors = [];
    const depths = [];
    for (let i = 0; i < 2; i++) {
      const color = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, color);
      gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, SIZE, SIZE);
      colors.push(color);

      if (withHostDepth) {
        const depth = gl.createTexture();
        gl.bindTexture(gl.TEXTURE_2D, depth);
        gl.texStorage2D(gl.TEXTURE_2D, 1, gl.DEPTH24_STENCIL8, SIZE, SIZE);
        depths.push(depth);
      }
    }
    gl.bindTexture(gl.TEXTURE_2D, null);
    return { colors, depths };
  };

  // A dummy PBO and FBO to dirty host WebGL2 state like Skiko does.
  const pbo = gl.createBuffer();
  gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, pbo);
  gl.bufferData(gl.PIXEL_UNPACK_BUFFER, 64, gl.STATIC_DRAW);
  gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, null);
  const readFbo = gl.createFramebuffer();
  const dirtyHostState = () => {
    gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, pbo);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, 1);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, 1);
    gl.pixelStorei(gl.UNPACK_ROW_LENGTH, 17);
    gl.enable(gl.POLYGON_OFFSET_FILL);
    gl.bindFramebuffer(gl.FRAMEBUFFER, readFbo);
  };

  using client = glue.createClient(wasm);
  using device = client.wrapGpuDevice({ webGl: gl });

  const {
    targetKinds,
    syncKinds,
    depthStencilFormats: depthFormats,
  } = device.gpuDeviceCapabilities();
  if ((targetKinds & (1 << 19)) === 0)
    throw new Error(`borrowed WebGL: missing target kind (${targetKinds})`);
  if ((syncKinds & (1 << 2)) === 0)
    throw new Error(`borrowed WebGL: missing QueueOrder sync (${syncKinds})`);
  if (depthFormats === 0)
    throw new Error("borrowed WebGL: missing depth formats");

  const makeTarget = (ring) => ({
    width: SIZE,
    height: SIZE,
    textures: ring.colors,
    depthTextures: ring.depths,
  });

  let activeRing = makeRing();
  const initialTarget = makeTarget(activeRing);

  let detaching = false;
  let released = false;
  let swapping = false;
  let replaced = false;
  let seen = "no borrowed frame";
  const outcome = new Promise(
    (resolve, reject) => (settled = { resolve, reject }),
  );
  const timer = setTimeout(
    () => settled.reject(new Error(`borrowed WebGL: after 60 s, ${seen}`)),
    60000,
  );
  outcome.finally(() => clearTimeout(timer)).catch(() => {});

  const demandFrame = () => {
    if (!released && !detaching) {
      dirtyHostState();
      map.demandFrame(demand);
    }
  };

  const pixels = new Uint8Array(SIZE * SIZE * 4);
  const hostPixel = new Uint8Array(4);

  const onFrame = () => {
    if (released || detaching) return;
    const results = map.drainFrameResults();
    const rendered = results.some((r) => r.disposition === "rendered");
    const failed = results.some((r) => r.disposition === "failed");
    if (failed)
      settled.reject(
        new Error(
          `borrowed WebGL failed: ${map.renderSnapshot().failureMessage}`,
        ),
      );
    if (!rendered) return;

    const lease = map.acquireFrame();
    if (!lease) return;
    const {
      handle: frame,
      info: { slot },
    } = lease;
    const acquired = frame.acquiredFrameResult();
    if (
      acquired.frameGeneration !== lease.frameGeneration ||
      !acquired.view ||
      !acquired.transform ||
      !results.some((r) => r.frameGeneration === acquired.frameGeneration)
    )
      throw new Error("Acquired frame does not match a drained result");

    const producerSync = lease.producerSync.kind;
    if (producerSync !== expectedSyncKind)
      throw new Error(`expected sync ${expectedSyncKind}, got ${producerSync}`);

    let expired;
    const completion = withHostDepth ? "queueOrder" : "cpuComplete";
    frame.withTexture((view) => {
      expired = view;
      const { texture: colorTexture, target: glTarget, depthTexture } = view;
      if (glTarget !== gl.TEXTURE_2D)
        throw new Error(`unexpected target ${glTarget}`);
      if (!swapping) {
        if (colorTexture !== activeRing.colors[slot])
          throw new Error("color texture mismatch");
        if (withHostDepth) {
          if (depthTexture !== activeRing.depths[slot])
            throw new Error("depth texture mismatch");
        } else if (depthTexture !== null) {
          throw new Error("unexpected depth texture");
        }
      }

      // Read back the borrowed texture through our own FBO.
      gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
      gl.bindFramebuffer(gl.FRAMEBUFFER, readFbo);
      gl.framebufferTexture2D(
        gl.FRAMEBUFFER,
        gl.COLOR_ATTACHMENT0,
        gl.TEXTURE_2D,
        colorTexture,
        0,
      );
      gl.readPixels(0, 0, SIZE, SIZE, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      gl.framebufferTexture2D(
        gl.FRAMEBUFFER,
        gl.COLOR_ATTACHMENT0,
        gl.TEXTURE_2D,
        null,
        0,
      );

      // Verify host default framebuffer (FBO 0) stayed green.
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, hostPixel);
      if (hostPixel[0] !== 0 || hostPixel[1] !== 255 || hostPixel[2] !== 0)
        throw new Error(`host FBO 0 was clobbered: [${hostPixel}]`);

      if (!swapping) {
        frame.withProducerSync((sync) => {
          if (sync.kind !== producerSync)
            throw new Error("Unexpected sync kind");
        });
        try {
          frame.releaseFrame(completion);
          throw new Error("Released a frame with an open view");
        } catch (error) {
          if (
            !(error instanceof glue.MaplibreError) ||
            error.statusName !== "busy" ||
            frame.disposed
          )
            throw error;
        }
      }
    });
    try {
      void expired.texture;
      throw new Error("A retained view still exposes the texture");
    } catch (error) {
      if (!/expired/.test(error.message)) throw error;
    }
    frame.releaseFrame(completion);
    if (!frame.disposed) throw new Error("Released frame remains live");

    frames++;
    const center = ((SIZE / 2) * SIZE + SIZE / 2) * 4;
    const [r, g, b] = [pixels[center], pixels[center + 1], pixels[center + 2]];
    let white = 0;
    for (let i = 0; i < pixels.length; i += 4)
      if (pixels[i] > 200 && pixels[i + 1] > 200 && pixels[i + 2] > 200)
        white++;
    seen = `borrowed center ${[r, g, b]}, white=${white}, replaced=${replaced}`;
    if (b > 200 && r < 50 && white > 20) {
      if (!swapping && !replaced) {
        swapping = true;
        const nextRing = makeRing();
        const nextTarget = makeTarget(nextRing);
        dirtyHostState();
        const swapDone = map.setTarget(nextTarget);
        swapDone
          .then((value) => {
            if (!value) throw new Error("Missing WebGL replacement sync");
            activeRing = nextRing;
            swapping = false;
            replaced = true;
            demandFrame();
          })
          .catch((error) => settled.reject(error));
      } else if (replaced) {
        settled.resolve();
      }
    }
  };
  dirtyHostState();
  const attached = map.attachTarget(initialTarget, {
    device: device.id,
    driver,
    producerSyncKinds: producerSyncFlag,
    onFrame,
    onRedraw: demandFrame,
  });
  await attached;
  log("borrowed WebGL attached");
  await styled;
  demandFrame();
  await outcome;
  detaching = true;
  log("borrowed WebGL shown and replaced; detaching");

  await map.detachTarget();
  released = true;
}

/**
 * Registers a mailbox-backed GeoJSON source and loads the separately
 * compiled WebAssembly test plugin (`/test-plugin.wasm`) into a custom
 * a registry via the application protocol using the stock
 * `tile_worker.js`. Verifies invalid `WEB_MODULE` error handling, expression
 * evaluation (`test.double`, `test.config-tag`), projection propagation
 * (`test:dynamic-planar`), two-memory `GEOMETRY_TILES` layout & rendering
 * (`test.dynamic-layer` painting green over red), and clean teardown.
 */
async function showPluginSourceAndLayer() {
  const bytesView = (bytes) => {
    const data = alloc(bytes.length, 4);
    new Uint8Array(wasm.memory.buffer, data, bytes.length).set(bytes);
    const pointer = alloc(8, 4);
    view().setUint32(pointer, data, true);
    view().setUint32(pointer + 4, bytes.length, true);
    return { pointer, data, size: bytes.length };
  };
  const strView = (s) => bytesView(new TextEncoder().encode(s));
  const readDiagnostic = () => {
    const bytes = new Uint8Array(
      wasm.memory.buffer,
      diagnostic + 4,
      DIAGNOSTIC_SIZE - 4,
    );
    const nul = bytes.indexOf(0);
    return new TextDecoder().decode(
      nul === -1 ? bytes : bytes.subarray(0, nul),
    );
  };

  const pluginResponse = await fetch("/test-plugin.wasm");
  if (!pluginResponse.ok)
    throw new Error(
      `plugin: failed to fetch /test-plugin.wasm (${pluginResponse.status})`,
    );
  const pluginModule = await WebAssembly.compileStreaming(pluginResponse);

  const errBuilder = styles.createRegistryBuilder(false);
  try {
    const empty = await WebAssembly.compile(
      new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]),
    );
    for (const attempt of [
      () => errBuilder.loadModule({ notAModule: true }),
      () => errBuilder.loadModule(empty),
      () =>
        errBuilder.loadPlugin({
          module: { kind: "web", value: 0 },
          config: new Uint8Array(),
        }),
    ]) {
      try {
        attempt();
      } catch (error) {
        if (error.status && error.message) continue;
        throw error;
      }
      throw new Error("Invalid plugin module unexpectedly loaded");
    }
  } finally {
    errBuilder.dispose();
  }

  // Plugin source: asynchronously delivers a GeoJSON feature for every requested tile
  // encoded directly from a JS object via `encodeJsonWire` (no `JSON.stringify`).
  const tileGeoJsonWire = glue.encodeJsonWire({
    type: "FeatureCollection",
    features: [
      {
        type: "Feature",
        properties: {},
        geometry: { type: "Point", coordinates: [0, 0] },
      },
    ],
  });
  let fetchCount = 0;
  let seenProjection = "";
  const sourceReleased = Promise.withResolvers();
  const source = glue.createClient(wasm);
  source.onNotice = ({ kind, value }) => {
    if (kind === "tileRequest") {
      const { request: handle } = value;

      if (value.input.tile.subscription !== 1n) {
        handle.dispose();
        throw new Error("Unexpected tile request");
      }
      seenProjection = value.input.projectionName;
      ++fetchCount;
      queueMicrotask(() =>
        handle.answerTile({ outcome: "geoJsonWire" }, tileGeoJsonWire),
      );
    } else if (kind === "tileSourceReleased" && value === 1n) {
      sourceReleased.resolve();
    }
  };

  const pluginConfig = new TextEncoder().encode(
    JSON.stringify({ color: [0, 1, 0, 1], tag: "wasm-ok" }),
  );

  const builder = source.createRegistryBuilder(true);
  await builder.registerTileSource({
    subscription: 1n,
    name: "test.web-plugin-source",
    kind: { kind: "geometry", value: {} },
  });
  builder.loadModule(pluginModule, pluginConfig);
  const registry = builder.buildRegistry();
  builder.dispose();

  // Verify expression plugins and config propagation via standalone expression evaluation.
  const expressions = glue.createClient(wasm);
  const evalExpr = (json) => {
    const expr = expressions.createExpression(json, undefined, registry.id);
    try {
      return expr.evaluate();
    } finally {
      expr.dispose();
    }
  };

  let doubled, configTag;
  try {
    doubled = evalExpr(["test.double", 21]);
    configTag = evalExpr(["test.config-tag"]);
  } finally {
    expressions.close();
  }
  if (doubled !== 42)
    throw new Error(
      `plugin expr test.double(21) returned ${JSON.stringify(doubled)}, expected 42`,
    );
  if (configTag !== "wasm-ok")
    throw new Error(
      `plugin expr test.config-tag() returned ${JSON.stringify(configTag)}, expected "wasm-ok"`,
    );
  log("plugin expressions evaluated", { doubled, configTag });

  const pluginRuntime = styles.createRuntime({ registry: registry.id });
  registry.dispose();

  const pluginMap = pluginRuntime.createMap(options);
  await pluginMap.ready;

  const pluginStyle = {
    version: 8,
    projection: { type: "test:dynamic-planar" },
    sprite: [
      {
        id: "marker",
        "org.maplibre.mlnrs:type": "test.pulse",
        "org.maplibre.mlnrs:assets": { gpu: {}, cpu: {} },
      },
      {
        id: "art",
        "org.maplibre.mlnrs:type": "svg",
        "org.maplibre.mlnrs:assets": {
          dot: {
            inline:
              '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><circle cx="12" cy="12" r="11" fill="yellow"/></svg>',
          },
        },
      },
    ],
    sources: {
      "plugin-src": { type: "test.web-plugin-source" },
    },
    layers: [
      {
        id: "bg",
        type: "background",
        paint: {
          "background-color": [
            "case",
            ["==", ["test.config-tag"], "wasm-ok"],
            "#ff0000",
            "#0000ff",
          ],
          "background-opacity": ["test.double", 0.5],
        },
      },
      {
        id: "plugin-quad",
        type: "test.dynamic-layer",
        source: "plugin-src",
      },
      ...["marker:cpu", "marker:gpu", "art:dot"].map((name, index) => ({
        id: name,
        type: "symbol",
        source: "plugin-src",
        layout: {
          "icon-image": name,
          "icon-allow-overlap": true,
          "icon-offset": [
            [-40, 0],
            [40, 0],
            [0, 40],
          ][index],
        },
      })),
    ],
  };
  const pluginStyled = pluginMap.setStyleJson(encodeStyle(pluginStyle));

  const canvas = new OffscreenCanvas(SIZE, SIZE);
  const handle = glue.mlnWebObjectInsert(canvas);
  const target = alloc(64);
  view().setUint32(target, 64, true);
  view().setUint32(target + 4, 17, true); // MLN_RENDER_TARGET_KIND_WEB_CANVAS
  view().setUint32(target + 8, SIZE, true);
  view().setUint32(target + 12, SIZE, true);
  view().setUint32(target + 16, handle, true);

  let detaching = false;
  let released = false;
  let seen = "no plugin frame";
  const outcome = new Promise(
    (resolve, reject) => (settled = { resolve, reject }),
  );
  const timer = setTimeout(
    () => settled.reject(new Error(`plugin: after 60 s, ${seen}`)),
    60000,
  );
  outcome.finally(() => clearTimeout(timer)).catch(() => {});

  const demandFrame = () => {
    if (!released && !detaching) pluginMap.demandFrame(demand);
  };

  const attach = alloc(96);
  view().setUint32(attach, 96, true);
  view().setUint32(attach + 4, driver === "caller" ? 2 : 1, true);
  view().setUint32(attach + 16, wake, true);
  view().setUint32(
    attach + 20,
    callback(() => {
      if (released || detaching) return;
      const results = pluginMap.drainFrameResults();
      const rendered = results.some((r) => r.disposition === "rendered");
      const failed = results.some((r) => r.disposition === "failed");
      if (failed)
        settled.reject(
          new Error(
            `plugin failed: ${pluginMap.renderSnapshot().failureMessage}`,
          ),
        );
      if (!rendered) return;
      frames++;
      scratch.clearRect(0, 0, SIZE, SIZE);
      scratch.drawImage(canvas, 0, 0);
      const [r, g, b] = scratch.getImageData(SIZE / 2, SIZE / 2, 1, 1).data;
      const svg = scratch.getImageData(SIZE / 2, SIZE / 2 + 40, 1, 1).data;
      const cpu = scratch.getImageData(SIZE / 2 - 40, SIZE / 2, 1, 1).data;
      const gpu = scratch.getImageData(SIZE / 2 + 40, SIZE / 2 - 9, 1, 1).data;
      seen = `plugin center ${[r, g, b]}, svg=${svg}, cpu=${cpu}, gpu=${gpu}, fetches=${fetchCount}, projection=${seenProjection}`;
      if (
        g > 200 &&
        r < 50 &&
        b < 50 &&
        svg[0] > 200 &&
        svg[1] > 200 &&
        svg[2] < 50 &&
        cpu[2] > 100 &&
        cpu[1] < 50 &&
        gpu[1] > 100 &&
        gpu[2] > 100 &&
        fetchCount > 0 &&
        seenProjection === "test:dynamic-planar"
      )
        settled.resolve();
    }),
    true,
  );
  view().setUint32(attach + 40, wake, true);
  view().setUint32(attach + 44, callback(demandFrame), true);
  if (driver === "caller") {
    let queued = false;
    view().setUint32(attach + 64, wake, true);
    view().setUint32(
      attach + 68,
      callback(() => {
        if (queued) return;
        queued = true;
        queueMicrotask(() => {
          queued = false;
          if (!released) pluginMap.serviceDriverWork();
        });
      }),
      true,
    );
  }

  await pluginMap.attachTarget({ target, options: attach });
  await pluginStyled;
  demandFrame();
  await outcome;
  detaching = true;
  log("plugin source + wasm dynamic layer rendered", seen);

  await pluginMap.detachTarget();
  released = true;
  wasm.mln_web_object_release(handle);

  await pluginMap.release();
  await pluginRuntime.release();

  await sourceReleased.promise;
  source.close();
}

async function showOffscreenWebGl() {
  using client = glue.createClient(wasm);
  const gl = new OffscreenCanvas(16, 16).getContext("webgl2");
  using device = client.wrapGpuDevice({ webGl: gl });
  await using runtime = client.createRuntime();
  await using map = runtime.createMap(options);
  await map.ready;
  await map.setStyleJson({
    version: 8,
    sources: {
      overlay: {
        type: "image",
        coordinates: [
          [-180, 85],
          [180, 85],
          [180, -85],
          [-180, -85],
        ],
      },
    },
    layers: [
      {
        id: "overlay",
        type: "raster",
        source: "overlay",
        paint: { "raster-fade-duration": 0 },
      },
    ],
  });
  const rendered = Promise.withResolvers();
  await map.attachTarget(
    { offscreen: true, width: 16, height: 16 },
    {
      device: device.id,
      onFrame() {
        for (const result of map.drainFrameResults()) {
          if (result.disposition === "failed")
            rendered.reject(new Error(map.renderSnapshot().failureMessage));
          if (result.disposition === "rendered") rendered.resolve();
        }
      },
    },
  );
  using owner = device.createGpuTexture({
    width: 2,
    height: 2,
    exportMode: "none",
  });
  owner.withInfo("webGl", ({ texture }) => {
    gl.bindTexture(gl.TEXTURE_2D, texture);
    const data = new Uint8Array(16);
    for (let i = 0; i < 16; i += 4) data.set([255, 0, 0, 255], i);
    gl.texSubImage2D(
      gl.TEXTURE_2D,
      0,
      0,
      0,
      2,
      2,
      gl.RGBA,
      gl.UNSIGNED_BYTE,
      data,
    );
    gl.bindTexture(gl.TEXTURE_2D, null);
  });
  const region = {
    target: { kind: "imageSource", value: "overlay" },
    x: 0,
    y: 0,
    width: 2,
    height: 2,
  };
  // Both fail with invalidArgument. Only duplicate regions reach the renderer.
  const rejected = Promise.withResolvers();
  client.on("gpuImageReleased", rejected.resolve);
  for (const regions of [[], [region, region]]) {
    using image = client.importGpuImage({ texture: owner.id }, "queueOrder");
    const id = image.id;
    try {
      await map.updateDynamicImages({ image, regions });
      throw new Error("Invalid image publication succeeded");
    } catch (error) {
      if (error.status !== glue.status.invalidArgument) throw error;
    }
    if (image.transferred !== Boolean(regions.length))
      throw new Error("Incorrect transfer state after rejection");
    if (image.transferred && (await rejected.promise) !== id)
      throw new Error("Incorrect release notice after rejection");
  }
  using image = client.importGpuImage({ texture: owner.id }, "queueOrder");
  owner.dispose();
  const retired = Promise.withResolvers();
  client.on("gpuImageReleased", retired.resolve);
  const id = image.id;
  await map.updateDynamicImages({ image, regions: [region] });
  map.demandFrame({ mode: "force", token: 1n });
  await rendered.promise;
  const { pixels, width, height, stride } = await map.readTexture();
  const center = 8 * stride + 8 * 4;
  if (
    width !== 16 ||
    height !== 16 ||
    pixels[center] !== 255 ||
    pixels[center + 3] !== 255
  )
    throw new Error(
      `Unexpected offscreen image ${width}x${height}: ${pixels.slice(center, center + 4)}`,
    );
  await map.detachTarget();
  if ((await retired.promise) !== id)
    throw new Error("Retired the wrong image");
}

// Use the public owner API without the raw graphics layout or dispatcher.
async function showOwnedCanvas() {
  using client = glue.createClient(wasm);
  await using runtime = client.createRuntime({});
  await using map = runtime.createMap(options);
  await map.ready;
  try {
    await map.setStyleJson(null);
    throw new Error("Accepted a missing style payload");
  } catch (error) {
    if (!(error instanceof TypeError)) throw error;
  }
  const aborted = new AbortController();
  aborted.abort();
  try {
    await map.release(aborted.signal);
    throw new Error("Aborted release succeeded");
  } catch (error) {
    if (error.name !== "AbortError" || map.disposed) throw error;
  }
  try {
    await map.updateDynamicImages({ image: runtime, regions: [] });
    throw new Error("Accepted a runtime as an imported image");
  } catch (error) {
    if (!(error instanceof TypeError) || runtime.disposed) throw error;
  }
  const answered = Promise.withResolvers();
  await runtime.setResourceProvider({ routes: [{ urlPrefix: "old://" }] });
  runtime.on("resourceRequest", ({ request }) => {
    request.dispose();
    answered.reject(new Error("Delivered a new request to the old provider"));
  });
  const answer = (value) => {
    const { request } = value;
    try {
      if (request.resourceCancelled())
        throw new Error("Unexpected owned request");
      try {
        request.answerResource({ outcome: "bogus" }, new Uint8Array());
        throw new Error("Unexpectedly encoded an invalid answer");
      } catch (error) {
        if (!(error instanceof TypeError) || request.disposed) throw error;
      }
      request.answerResource(
        { outcome: "data", mustRevalidate: false, noStore: true, etag: "" },
        encodeStyle(style),
      );
      if (!request.disposed) throw new Error("Answer did not consume request");
      answered.resolve();
    } catch (error) {
      request.dispose();
      answered.reject(error);
    }
  };
  const replacement = runtime
    .setResourceProvider({ routes: [{ urlPrefix: "host://" }] })
    .then(() => runtime.on("resourceRequest", answer));
  const [unsubscribe] = await Promise.all([
    replacement,
    map.setStyleUrl("host://owned/style.json"),
    answered.promise,
  ]);
  unsubscribe();
  const canvas = new OffscreenCanvas(SIZE, SIZE);
  const rendered = Promise.withResolvers();
  let drawing = true;
  let servicedRelease = false;
  function service() {
    map.serviceDriverWork();
    if (map.disposed) servicedRelease = true;
  }
  await map.attachTarget(
    { canvas, width: SIZE, height: SIZE },
    {
      onFrame() {
        if (!drawing) return;
        for (const result of map.drainFrameResults()) {
          if (result.disposition === "rendered") rendered.resolve();
          if (result.disposition === "failed")
            rendered.reject(new Error(map.renderSnapshot().failureMessage));
        }
      },
      onRedraw() {
        if (drawing) map.demandFrame(demand);
      },
      driver,
      onDriverWork: driver === "caller" ? service : undefined,
    },
  );
  map.demandFrame(demand);
  await rendered.promise;
  drawing = false;
  const terminal = [];
  map.on("transitionEnd", (event) => terminal.push(event.token));
  const move = map.updateCamera({
    mode: "jump",
    camera: { zoom: 3 },
    animation: {},
    endToken: 74n,
  });
  const released = map.release();
  if (!map.disposed) throw new Error("An accepted release left the map usable");
  await Promise.all([move, released]);
  if (driver === "caller" && !servicedRelease)
    throw new Error(
      "The host did not service the caller driver during release",
    );
  if (terminal.length !== 1 || terminal[0] !== 74n)
    throw new Error("Lost transition notification during release");
}

/**
 * Verifies the browser `font-faces` fast path and lazy `mln_web_shaper` upgrades:
 * 1. Simple monochrome LTR font (`fraction.ttf`, `"12"`): renders via browser
 *    `FontFace` + `OffscreenCanvas` without downloading `mln_web_shaper_bg.wasm`.
 * 2. Complex script (`khmer.woff2`, `"ខ្មែរ"`): upgrades lazily to shaper Wasm.
 * 3. Color font (`colr-mvg.ttf`, `"V"`): bypasses monochrome canvas for color.
 */
async function showFontFaces() {
  const origin = new URL(self.location.href).origin;
  const fetches = async () => (await fetch(`${origin}/__wasm_fetches`)).json();
  const countPixels = (data, pred) => {
    let n = 0;
    for (let i = 0; i < data.length; i += 4)
      if (pred(data[i], data[i + 1], data[i + 2])) n++;
    return n > 20;
  };
  const isWhite = (r, g, b) => r > 180 && g > 180 && b > 180;
  const isColored = (r, g, b) =>
    r > 80 && (Math.abs(r - g) > 40 || Math.abs(r - b) > 40);

  const cases = [
    {
      name: "canvas-monochrome",
      file: "fraction.ttf",
      bg: "#000000",
      text: "12",
      expectWasm: false,
      checkPixels: (d) =>
        d[0] < 10 && d[1] < 10 && d[2] < 10 && countPixels(d, isWhite),
    },
    {
      name: "lazy-complex-upgrade",
      file: "khmer.woff2",
      bg: "#002010",
      text: "ខ្មែរ",
      expectWasm: true,
      checkPixels: (d) =>
        d[0] < 10 && d[1] >= 20 && d[2] >= 10 && countPixels(d, isWhite),
    },
    {
      name: "lazy-color-font",
      file: "colr-mvg.ttf",
      bg: "#001830",
      text: "V",
      expectWasm: true,
      checkPixels: (d) =>
        d[0] < 10 &&
        d[1] >= 15 &&
        d[1] <= 35 &&
        d[2] >= 35 &&
        countPixels(d, isColored),
    },
  ];

  const canvas = new OffscreenCanvas(SIZE, SIZE);
  let drawing = true;
  let detached = false;
  let queued = false;
  let checkPixels = () => false;
  let seen = "no frame";
  let currentSettled = null;

  await map.attachTarget(
    { canvas, width: SIZE, height: SIZE },
    {
      onFrame() {
        if (!drawing) return;
        const results = map.drainFrameResults();
        if (results.some((r) => r.disposition === "failed")) {
          currentSettled?.reject(
            new Error(
              `font-faces failed: ${map.renderSnapshot().failureMessage}`,
            ),
          );
          return;
        }
        if (!results.some((r) => r.disposition === "rendered")) return;
        frames++;
        scratch.clearRect(0, 0, SIZE, SIZE);
        scratch.drawImage(canvas, 0, 0);
        const data = scratch.getImageData(0, 0, SIZE, SIZE).data;
        if (checkPixels(data)) currentSettled?.resolve();
        seen = `bg=${[data[0], data[1], data[2]]}`;
      },
      onRedraw() {
        if (drawing) map.demandFrame(demand);
      },
      driver,
      onDriverWork:
        driver === "caller"
          ? () => {
              if (queued) return;
              queued = true;
              queueMicrotask(() => {
                queued = false;
                if (!detached) map.serviceDriverWork();
              });
            }
          : undefined,
    },
  );

  try {
    for (const c of cases) {
      checkPixels = c.checkPixels;
      seen = "no frame";
      const outcome = new Promise(
        (resolve, reject) => (currentSettled = { resolve, reject }),
      );
      const timer = setTimeout(
        () =>
          currentSettled?.reject(new Error(`${c.name}: timed out (${seen})`)),
        15000,
      );
      await map.setStyleJson({
        version: 8,
        "font-faces": { [c.name]: `${origin}/fonts/${c.file}` },
        sources: {
          pt: {
            type: "geojson",
            data: { type: "Point", coordinates: [0, 0] },
          },
        },
        layers: [
          {
            id: "bg",
            type: "background",
            paint: { "background-color": c.bg },
          },
          {
            id: "lbl",
            type: "symbol",
            source: "pt",
            layout: {
              "text-field": c.text,
              "text-font": [c.name],
              "text-size": 48,
            },
            paint: { "text-color": "#ffffff" },
          },
        ],
      });
      map.demandFrame(demand);
      await outcome.finally(() => clearTimeout(timer));
      const { wasm: wasmList, fonts: fontList } = await fetches();
      if (!fontList.includes(c.file))
        throw new Error(
          `${c.name}: font ${c.file} not fetched (${fontList.join(", ")})`,
        );
      const loadedShaper = wasmList.includes("mln_web_shaper_bg.wasm");
      if (loadedShaper !== c.expectWasm)
        throw new Error(
          `${c.name}: expected mln_web_shaper_bg.wasm=${c.expectWasm}, got: ${wasmList.join(", ") || "none"}`,
        );
      log(c.name, "passed; wasm fetches:", wasmList.join(", ") || "(none)");
    }
  } finally {
    drawing = false;
    await map.detachTarget();
    detached = true;
    await map.setStyleJson(style);
  }
}

try {
  await showOwnedCanvas();
  await show("the first session", "detach");
  if (liveWorkers.size !== 0)
    throw new Error(`tile workers leaked after detach (${liveWorkers.size})`);
  const spawnedAfterFirst = spawned;
  await show("the second session", "abandon");
  if (spawned <= spawnedAfterFirst)
    throw new Error("expected fresh tile workers after pool drained");
  await show("the third session", "detach");
  if (liveWorkers.size !== 0)
    throw new Error(
      `tile workers leaked after abandon+detach (${liveWorkers.size})`,
    );
  if (params.get("backend") === "gl") {
    if (driver === "core") await showOffscreenWebGl();
    await showBorrowedWebGl();
    await showAfterContextLoss();
  }
  await show("after silent worker preemption", "preempt");
  await show("after closed MessagePorts", "closed-ports");
  await showPluginSourceAndLayer();
  await showFontFaces();
  await map.release();
  await runtime.release();
  if (liveWorkers.size !== 0)
    throw new Error(
      `tile workers leaked on exit (${liveWorkers.size} still live)`,
    );
  postMessage({
    ok: true,
    backend: params.get("backend"),
    sessions:
      params.get("backend") === "gl" ? (driver === "core" ? 13 : 12) : 8,
    frames,
    spawned,
  });
} catch (error) {
  postMessage({ ok: false, error: String(error), frames, spawned });
} finally {
  styles.close();
}
