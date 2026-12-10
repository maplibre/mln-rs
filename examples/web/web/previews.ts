// Live Web Worker map previews for the Styles tab. Starts when the Styles tab
// mounts, attaches individual style cards lazily as they enter the viewport,
// pauses off-screen cards, and terminates immediately on unmount so closed tabs
// hold zero GPU or worker memory.

import type {
  Backend,
  Camera,
  FromPreviews,
  ProjectionType,
  ToPreviews,
} from "./protocol.ts";
import { type Style, styleId } from "./styles.ts";
import { startTileWorker, tileWorker } from "./workers.ts";

export interface PreviewSessionOptions {
  backend: Backend;
  module: Promise<WebAssembly.Module>;
  tileWorkers: number;
  width: number;
  height: number;
  ratio: number;
  camera: Camera;
  currentStyleId: string;
  mapSize: [number, number];
  projection: ProjectionType | null;
  fallbackFontFaces: string | null;
  localIdeographs: boolean;
}

export interface PreviewSession {
  /** Transfers `canvas` to the preview worker and starts rendering `style`. */
  attach(style: Style, canvas: HTMLCanvasElement): void;
  /** Pauses or resumes rendering for an already-attached preview card. */
  setVisible(id: string, visible: boolean): void;
  /** Detaches and frees the preview map for `id` (e.g. on card unmount). */
  detach(id: string): void;
  setCamera(
    camera: Camera,
    currentStyleId: string,
    mapSize: [number, number],
  ): void;
  setProjection(projection: ProjectionType | null): void;
  setRatio(ratio: number): void;
  stop(): void;
}

function previewCameraFor(
  style: Style,
  camera: Camera,
  currentStyleId: string,
  mapSize: [number, number],
  width: number,
  height: number,
): Camera {
  const [lat, lon, zoom, bearing, pitch] = camera;
  const smaller = Math.max(
    mapSize[0] / Math.max(1, width),
    mapSize[1] / Math.max(1, height),
    1,
  );
  const id = styleId(style);
  const own = id === currentStyleId ? undefined : style.camera;
  const [centerLat, centerLon, centerZoom] = own
    ? [own.center[1], own.center[0], own.zoom]
    : [lat, lon, zoom];
  return [
    centerLat,
    centerLon,
    Math.max(0, centerZoom - Math.log2(smaller)),
    bearing,
    pitch,
  ];
}

interface AttachedPreview {
  style: Style;
  visible: boolean;
  sent: boolean;
  pendingCanvas?: HTMLCanvasElement;
}

export function startPreviewSession(
  options: PreviewSessionOptions,
): PreviewSession {
  const { backend, width, height } = options;
  let stopped = false;
  let started = false;
  let ratio = options.ratio;
  let camera = options.camera;
  let currentStyleId = options.currentStyleId;
  let mapSize = options.mapSize;
  let projection = options.projection;

  const attached = new Map<string, AttachedPreview>();
  const transferred = new WeakSet<HTMLCanvasElement>();

  const worker =
    backend === "webgl2"
      ? new Worker(new URL("./preview-worker.ts", import.meta.url), {
          type: "module",
          name: "webgl2",
        })
      : new Worker(new URL("./preview-worker.ts", import.meta.url), {
          type: "module",
        });
  const tileWorkers = Array.from({ length: options.tileWorkers }, () =>
    tileWorker(backend),
  );

  const post = (message: ToPreviews, transfer: Transferable[] = []) => {
    if (!stopped) worker.postMessage(message, transfer);
  };

  const stop = () => {
    if (stopped) return;
    stopped = true;
    attached.clear();
    worker.terminate();
    for (const tw of tileWorkers) tw.terminate();
  };

  const sendAdd = (id: string, entry: AttachedPreview) => {
    const canvas = entry.pendingCanvas;
    if (!canvas || transferred.has(canvas)) return;
    transferred.add(canvas);
    entry.pendingCanvas = undefined;
    entry.sent = true;
    const offscreen = canvas.transferControlToOffscreen();
    post(
      {
        type: "add",
        preview: {
          id,
          canvas: offscreen,
          style: entry.style.source,
          terrain: entry.style.terrain,
          camera: previewCameraFor(
            entry.style,
            camera,
            currentStyleId,
            mapSize,
            width,
            height,
          ),
        },
      },
      [offscreen],
    );
    if (!entry.visible) {
      post({ type: "visibility", id, visible: false });
    }
  };

  worker.onmessage = ({ data }: MessageEvent<FromPreviews>) => {
    console.error(`style previews stopped: ${data.message}`);
    stop();
  };

  void options.module.then(
    (module) => {
      if (stopped) return;
      const controls = tileWorkers.map((tw) => startTileWorker(tw, module));
      post(
        {
          type: "start",
          module,
          tileWorkers: controls,
          width,
          height,
          ratio,
          projection,
          fallbackFontFaces: options.fallbackFontFaces,
          localIdeographs: options.localIdeographs,
        },
        controls,
      );
      started = true;
      for (const [id, entry] of attached) {
        if (!entry.sent) sendAdd(id, entry);
      }
    },
    () => {},
  );

  return {
    attach(style, canvas) {
      if (stopped) return;
      const id = styleId(style);
      if (attached.has(id) || transferred.has(canvas)) return;
      const entry: AttachedPreview = {
        style,
        visible: true,
        sent: false,
        pendingCanvas: canvas,
      };
      attached.set(id, entry);
      if (started) sendAdd(id, entry);
    },
    setVisible(id, visible) {
      const entry = attached.get(id);
      if (!entry || entry.visible === visible) return;
      entry.visible = visible;
      if (started && entry.sent) {
        post({ type: "visibility", id, visible });
        if (visible) {
          post({
            type: "cameras",
            cameras: {
              [id]: previewCameraFor(
                entry.style,
                camera,
                currentStyleId,
                mapSize,
                width,
                height,
              ),
            },
          });
        }
      }
    },
    detach(id) {
      const entry = attached.get(id);
      if (!entry) return;
      attached.delete(id);
      if (started && entry.sent) {
        post({ type: "remove", id });
      }
    },
    setCamera(nextCamera, nextStyleId, nextMapSize) {
      camera = nextCamera;
      currentStyleId = nextStyleId;
      mapSize = nextMapSize;
      if (!started || attached.size === 0) return;
      const cameras: Record<string, Camera> = {};
      for (const [id, entry] of attached) {
        if (!entry.sent) continue;
        cameras[id] = previewCameraFor(
          entry.style,
          camera,
          currentStyleId,
          mapSize,
          width,
          height,
        );
      }
      if (Object.keys(cameras).length > 0) {
        post({ type: "cameras", cameras });
      }
    },
    setProjection(nextProjection) {
      projection = nextProjection;
      if (started) post({ type: "projection", projection });
    },
    setRatio(nextRatio) {
      ratio = nextRatio;
      if (started) post({ type: "pixelRatio", ratio });
    },
    stop,
  };
}
