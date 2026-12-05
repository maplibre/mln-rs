// The Web Worker that runs the page's map: it loads the library, makes a
// continuous map, and attaches a render session that draws on the canvas
// that the page transferred to it. The library starts its own tile workers
// beside this one. protocol.ts describes the messages.

import {
  type Backend,
  type GestureInput,
  type GestureRecognizer,
  type GestureResult,
  init,
  type LogicalSize,
  type Map,
  MapLibreError,
  type RenderSession,
  Runtime,
  RuntimeEvents,
  Wake,
} from "@maplibre/native";

import type { FromWorker, ToWorker } from "./protocol.ts";
import { type Style, styleFor } from "./styles.ts";

function post(message: FromWorker): void {
  self.postMessage(message);
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Resolves before the next frame that the browser shows. */
function nextFrame(): Promise<void> {
  return new Promise((resolve) => {
    if ("requestAnimationFrame" in self) {
      self.requestAnimationFrame(() => resolve());
    } else {
      setTimeout(resolve, 16);
    }
  });
}

/** WebGPU where the browser has an adapter for it, and WebGL2 elsewhere. */
async function pickBackend(): Promise<Backend> {
  const gpu = (
    navigator as { gpu?: { requestAdapter(): Promise<object | null> } }
  ).gpu;
  return (await gpu?.requestAdapter()) == null ? "webgl2" : "webgpu";
}

const DEFAULT_CAMERA = {
  center: { latitude: 48.8584, longitude: 2.2945 },
  zoom: 15.5,
  bearing: -30,
  pitch: 55,
};

/** The map, its render session, and the gesture recognizer that moves it. */
class MapApp {
  readonly #runtime: Runtime;
  readonly #map: Map;
  readonly #session: RenderSession;
  readonly #recognizer: GestureRecognizer;
  readonly #scaleFactor: number;
  #style: Style | undefined;
  /** The recognizer's clock, which only goes forward. */
  #time = 0;
  #tickTimer: ReturnType<typeof setTimeout> | undefined;
  #tickOnFrame = false;

  private constructor(
    runtime: Runtime,
    map: Map,
    session: RenderSession,
    scaleFactor: number,
  ) {
    this.#runtime = runtime;
    this.#map = map;
    this.#session = session;
    this.#recognizer = map.createGestureRecognizer();
    this.#scaleFactor = scaleFactor;
  }

  static async start(
    message: Extract<ToWorker, { type: "start" }>,
  ): Promise<MapApp> {
    const backend = message.backend ?? (await pickBackend());
    await init({ backend });
    const runtime = new Runtime();
    const map = await runtime.createMap({
      initialExtent: { ...message.size, scaleFactor: message.scaleFactor },
      mapMode: "continuous",
      eventMask:
        RuntimeEvents.MAP_STYLE_LOADED |
        RuntimeEvents.MAP_LOADING_FAILED |
        RuntimeEvents.MAP_RENDER_ERROR |
        RuntimeEvents.MAP_SOURCE_CHANGED,
    });
    await map.updateCamera("jump", DEFAULT_CAMERA);
    // The session makes the canvas's context, and draws in the library's own
    // tasks on this thread. It asks for a frame through `redraw` when it has
    // something new to draw, and reports each frame through `frames`.
    const redraw = new Wake();
    const frames = new Wake();
    const session = await map.attach(
      {
        kind: "web-canvas",
        logicalSize: message.size,
        canvas: message.canvas,
      },
      {
        driver: "core-worker",
        producerSyncKinds: 0,
        keepDepth: false,
        redrawWake: redraw,
        frameWake: frames,
      },
    );
    const app = new MapApp(runtime, map, session, message.scaleFactor);
    app.#drawFrames(redraw).catch(reportError);
    app.#checkFrames(frames).catch(reportError);
    app.#watchEvents().catch(reportError);
    post({ type: "ready", backend });
    app.setStyle(message.style);
    return app;
  }

  handle(message: ToWorker): void {
    switch (message.type) {
      case "start":
        break;
      case "resize":
        this.resize(message.size);
        break;
      case "gesture":
        this.gesture(message.inputs, message.time);
        break;
      case "style":
        this.setStyle(message.style);
        break;
    }
  }

  resize(size: LogicalSize): void {
    this.#session
      .resize({ ...size, scaleFactor: this.#scaleFactor })
      .catch(reportError);
  }

  setStyle(key: string): void {
    const style = styleFor(key);
    this.#style = style;
    const loading =
      style.url === undefined
        ? this.#map.setStyleJson(style.json)
        : this.#map.setStyleUrl(style.url);
    loading.catch(reportError);
    if (style.camera !== undefined) {
      const [longitude, latitude] = style.camera.center;
      this.#map
        .updateCamera("jump", {
          center: { latitude, longitude },
          zoom: style.camera.zoom,
        })
        .catch(reportError);
    }
  }

  /** Feeds the inputs of one event of the page to the recognizer. */
  gesture(inputs: readonly GestureInput[], time: number): void {
    // The page's clock starts at its own time origin.
    const now = this.#clock(time - performance.timeOrigin);
    for (const input of inputs) {
      this.#scheduleTick(this.#recognizer.handleInput(input, now));
    }
  }

  #clock(time: number): number {
    this.#time = Math.max(this.#time, time);
    return this.#time;
  }

  /**
   * Ticks the recognizer when it asks: each frame while the camera glides or
   * eases, or at a time, as when a press becomes a long press.
   */
  #scheduleTick({ nextTick, nextTickMs }: GestureResult): void {
    clearTimeout(this.#tickTimer);
    if (nextTick === "frame" && !this.#tickOnFrame) {
      this.#tickOnFrame = true;
      void nextFrame().then(() => {
        this.#tickOnFrame = false;
        this.#tick();
      });
    } else if (nextTick === "at") {
      this.#tickTimer = setTimeout(
        () => this.#tick(),
        nextTickMs - performance.now(),
      );
    }
  }

  #tick(): void {
    this.#scheduleTick(this.#recognizer.tick(this.#clock(performance.now())));
  }

  /** Demands a frame at the browser's next frame whenever the map changes. */
  async #drawFrames(redraw: Wake): Promise<void> {
    for await (const _ of redraw) {
      await nextFrame();
      this.#session.demandFrame({ flags: 0, token: 0n });
    }
  }

  async #checkFrames(frames: Wake): Promise<void> {
    for await (const _ of frames) {
      const results = this.#session.drainFrameResults();
      if (results.some((result) => result.disposition === "failed")) {
        post({
          type: "error",
          message: this.#session.getFailure(),
          fatal: true,
        });
        return;
      }
    }
  }

  async #watchEvents(): Promise<void> {
    for await (const event of this.#runtime.events()) {
      if (event.source !== this.#map) continue;
      switch (event.eventType) {
        case "map-style-loaded": {
          const style = this.#style;
          if (style !== undefined) {
            if (style.terrain !== undefined) {
              this.#addTerrain(style.terrain).catch(reportError);
            }
            post({ type: "loaded", style: style.key });
          }
          this.#updateAttributions();
          break;
        }
        case "map-source-changed":
          // A source's attribution arrives with its TileJSON.
          this.#updateAttributions();
          break;
        case "map-loading-failed":
          post({
            type: "error",
            message: event.message ?? "The style failed to load.",
            fatal: false,
          });
          break;
        case "map-render-error":
          post({
            type: "error",
            message: event.message ?? "The map failed to render.",
            fatal: false,
          });
          break;
        default:
          break;
      }
    }
  }

  async #addTerrain(terrain: Style["terrain"] & object): Promise<void> {
    const map = this.#map;
    await map.addStyleSourceJson("terrain", terrain.source);
    await map.setStyleRootProperty("terrain", {
      source: "terrain",
      exaggeration: terrain.exaggeration,
    });
    if (terrain.hillshade !== undefined) {
      const { paint, before } = terrain.hillshade;
      const layers = await map.listStyleLayers();
      const beforeLayer = layers.some((layer) => layer.id === before)
        ? before
        : undefined;
      await map.addStyleLayerJson(
        {
          id: "terrain-hillshade",
          type: "hillshade",
          source: "terrain",
          paint,
        },
        beforeLayer,
      );
    }
    if (
      terrain.sky !== undefined &&
      (await map.getStyleRootProperty("sky")) === undefined
    ) {
      await map.setStyleRootProperty("sky", terrain.sky);
    }
  }

  /**
   * Counts the attribution reads, so that a slow read doesn't report the
   * attributions of a style that the map has replaced.
   */
  #attributionRead = 0;

  #updateAttributions(): void {
    const read = ++this.#attributionRead;
    this.#map.listStyleSources().then((sources) => {
      if (read !== this.#attributionRead) return;
      post({
        type: "attributions",
        attributions: sources.flatMap((source) => source.attribution ?? []),
      });
    }, reportError);
  }
}

/** Reports a failed command, which leaves the map as it was. */
function reportError(error: unknown): void {
  // A style that the map replaced before it loaded fails as cancelled.
  if (error instanceof MapLibreError && error.kind === "cancelled") return;
  console.error(error);
  post({ type: "error", message: messageOf(error), fatal: false });
}

// The map, once it has started. The page's messages that arrive while it
// starts wait for it, in order.
let app: Promise<MapApp> | undefined;

self.addEventListener("message", ({ data }: MessageEvent<ToWorker>) => {
  if (data.type === "start") {
    app = MapApp.start(data);
    app.catch((error: unknown) => {
      console.error(error);
      post({ type: "error", message: messageOf(error), fatal: true });
    });
  } else {
    void app?.then((started) => started.handle(data));
  }
});
