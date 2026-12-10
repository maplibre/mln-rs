// The style picker's previews (previews.ts), in a Web Worker of their own:
// lazily creates one WebMap per visible style card as it enters the viewport,
// pauses off-screen cards, and frees maps when cards unmount. Terminating the
// worker when the Styles tab closes frees all remaining GPU and worker memory.
//
// The page names this worker `webgl2` where the maps draw with WebGL2: it
// then runs that build of the module (pkg/webgl). A browser gives a Web
// Worker only a few WebGL2 contexts (Chromium four), so there the maps all
// draw with the context of one canvas of the worker's own, a whole frame at
// a time, and each frame goes from it to its preview's canvas as a bitmap.
// With WebGPU, each map draws into its preview's canvas.

import type { WebMap } from "./pkg/mln_web.js";
import type {
  Bindings,
  Camera,
  FromPreviews,
  Preview,
  ProjectionType,
  StartPreviews,
  TileWorkerReport,
  ToPreviews,
} from "./protocol.ts";

const webgl2 = self.name === "webgl2";

const bindings: Promise<
  Bindings<"WebMap" | "mlnWebStopPump" | "mlnWebConfigureTileWorkers">
> = webgl2 ? import("./pkg/webgl/mln_web.js") : import("./pkg/mln_web.js");

let stopped = false;
// Stops the instance's work between frames, once it has started.
let stopPump = () => {};

function fatal(error: unknown) {
  if (stopped) return;
  stopped = true;
  try {
    stopPump();
  } catch {
    // The instance panicked: nothing runs in it any more.
  }
  const message: FromPreviews = {
    type: "fatal",
    message: self.mlnPanic ?? String(error),
  };
  postMessage(message);
}

// Calls into the instance, unless the previews have stopped.
function guard(f: () => void) {
  if (stopped) return;
  try {
    f();
  } catch (error) {
    fatal(error);
  }
}

// What throws outside `guard`: a fetch's or an image decode's completion.
addEventListener("error", (event) => fatal(event.error ?? event.message));
addEventListener("unhandledrejection", (event) => fatal(event.reason));

interface PreviewEntry {
  map: WebMap;
  show: ImageBitmapRenderingContext | null;
  canvas: OffscreenCanvas;
  camera: Camera;
  shownCamera: Camera;
  visible: boolean;
}

const maps = new Map<string, PreviewEntry>();
// Per-attachment generation tokens so an async WebMap.create() that resolves
// after remove (or after a rapid remove+re-add) frees itself cleanly.
let nextToken = 0;
const activeToken = new Map<string, number>();
const pendingCamera = new Map<string, Camera>();
const pendingVisibility = new Map<string, boolean>();

// With WebGL2, the canvas that every map draws into.
const shared = webgl2 ? new OffscreenCanvas(1, 1) : null;
let size: [number, number] = [1, 1];
let ratio = 1;
let currentProjection: ProjectionType | null = null;
let fallbackFontFaces: string | null = null;
let localIdeographs = true;

function fit(canvas: OffscreenCanvas) {
  canvas.width = Math.max(1, Math.floor(size[0] * ratio));
  canvas.height = Math.max(1, Math.floor(size[1] * ratio));
}

const sameCamera = (a: Camera, b: Camera) =>
  a.every((value, i) => value === b[i]);

let createPreview: ((preview: Preview, token: number) => Promise<void>) | null =
  null;
// Messages arriving before wasm initialization completes.
let early: ToPreviews[] | null = [];

onmessage = ({ data }: MessageEvent<ToPreviews>) => {
  if (data.type === "start") {
    run(data).catch(fatal);
  } else if (early) {
    early.push(data);
  } else {
    guard(() => handle(data));
  }
};

function removeEntry(id: string) {
  activeToken.delete(id);
  pendingCamera.delete(id);
  pendingVisibility.delete(id);
  const existing = maps.get(id);
  if (existing) {
    maps.delete(id);
    try {
      existing.map.free();
    } catch {
      // Ignore double-free or trapped instance teardown.
    }
  }
}

function handle(data: ToPreviews) {
  switch (data.type) {
    case "add": {
      const { preview } = data;
      removeEntry(preview.id);
      const token = ++nextToken;
      activeToken.set(preview.id, token);
      if (createPreview) {
        void createPreview(preview, token).catch(fatal);
      }
      break;
    }
    case "remove":
      removeEntry(data.id);
      break;
    case "visibility": {
      const entry = maps.get(data.id);
      if (entry) {
        entry.visible = data.visible;
      } else if (activeToken.has(data.id)) {
        pendingVisibility.set(data.id, data.visible);
      }
      break;
    }
    case "cameras":
      for (const [id, camera] of Object.entries(data.cameras)) {
        const entry = maps.get(id);
        if (entry) {
          entry.camera = camera;
        } else if (activeToken.has(id)) {
          pendingCamera.set(id, camera);
        }
      }
      break;
    case "projection":
      currentProjection = data.projection;
      for (const { map } of maps.values()) {
        map.set_projection(data.projection ?? undefined);
      }
      break;
    case "resize":
      size = [data.width, data.height];
      for (const entry of maps.values()) {
        if (entry.show) fit(entry.canvas);
        entry.map.resize(data.width, data.height);
      }
      break;
    case "pixelRatio":
      ratio = data.ratio;
      for (const entry of maps.values()) {
        if (entry.show) fit(entry.canvas);
        entry.map.set_pixel_ratio(data.ratio);
      }
      break;
    case "start":
      break;
  }
}

async function run(start: StartPreviews) {
  const {
    default: init,
    WebMap,
    mlnWebStopPump,
    mlnWebConfigureTileWorkers,
  } = await bindings;
  await init({ module_or_path: start.module });
  stopPump = mlnWebStopPump;

  // The maps' render sessions connect to the tile workers' Web Workers over
  // their control ports, which report their panics.
  for (const control of start.tileWorkers) {
    control.onmessage = ({ data }: MessageEvent<TileWorkerReport>) => {
      if ("fatal" in data) fatal(data.fatal);
    };
  }
  let spawned = 0;
  mlnWebConfigureTileWorkers(
    start.tileWorkers.length,
    () => start.tileWorkers[spawned++],
    1 << 20, // Each preview has its own cache in each shared worker.
  );

  // A style's font faces are shaped by a second module, which the instance
  // loads the first time a style declares them.
  const loadShaper = async () => {
    const shaper = await import("./pkg/mln_web_shaper.js");
    await shaper.default();
    return shaper;
  };

  size = [start.width, start.height];
  ratio = start.ratio;
  currentProjection = start.projection;
  fallbackFontFaces = start.fallbackFontFaces;
  localIdeographs = start.localIdeographs;

  createPreview = async (preview: Preview, token: number) => {
    const { id, canvas, style, terrain } = preview;
    const show = shared ? canvas.getContext("bitmaprenderer") : null;
    if (show) fit(canvas);

    let map: WebMap;
    try {
      map = await WebMap.create(
        shared ?? canvas,
        size[0],
        size[1],
        ratio,
        loadShaper,
        fallbackFontFaces,
        localIdeographs,
      );
    } catch (error) {
      if (stopped || activeToken.get(id) !== token) return;
      activeToken.delete(id);
      throw error;
    }

    if (stopped || activeToken.get(id) !== token) {
      try {
        map.free();
      } catch {
        // Ignore teardown errors on already-stopped worker.
      }
      return;
    }

    const camera = pendingCamera.get(id) ?? preview.camera;
    pendingCamera.delete(id);
    const visible = pendingVisibility.get(id) ?? true;
    pendingVisibility.delete(id);

    guard(() => {
      const terrainJson =
        terrain === undefined ? undefined : JSON.stringify(terrain);
      if ("url" in style) map.set_style_url(style.url, terrainJson);
      else map.set_style_json(style.json, terrainJson);
      map.set_projection(currentProjection ?? undefined);
      map.jump_to(...camera);
      maps.set(id, {
        map,
        show,
        canvas,
        camera,
        shownCamera: camera,
        visible,
      });
    });
  };

  // Only visible previews update cameras and render frames.
  function frame() {
    guard(() => {
      const now = performance.now();
      for (const entry of maps.values()) {
        if (!entry.visible) continue;
        if (!sameCamera(entry.camera, entry.shownCamera)) {
          entry.map.jump_to(...entry.camera);
          entry.shownCamera = entry.camera;
        }
        if (entry.map.frame(now) && shared && entry.show) {
          entry.show.transferFromImageBitmap(shared.transferToImageBitmap());
        }
      }
    });
    if (!stopped) requestAnimationFrame(frame);
  }
  requestAnimationFrame(frame);

  const waiting = early ?? [];
  early = null;
  guard(() => {
    for (const data of waiting) handle(data);
  });
}
