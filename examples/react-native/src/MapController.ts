// A continuous map on a MapLibreSurfaceView. The view lends its surface when
// the platform gives it one, and the controller attaches a render session to
// it, or gives the attached session the new surface. The session paces its
// frames to the display: Android's Choreographer, or iOS's CADisplayLink.

import {
  type GestureRecognizer,
  type LogicalSize,
  type Map as MapLibreMap,
  MapLibreError,
  type RenderSession,
  type RenderTarget,
  Runtime,
  RuntimeEvents,
  surfaces,
  Wake,
} from "@maplibre/native-react-native";
import { PixelRatio } from "react-native";

import type { Style, Terrain } from "./styles";

export interface Status {
  readonly message: string;
  readonly error: boolean;
}

const DEFAULT_CAMERA = {
  center: { latitude: 48.8584, longitude: 2.2945 },
  zoom: 15.5,
  bearing: -30,
  pitch: 55,
};

export class MapController {
  readonly #onStatus: (status: Status) => void;
  #style: Style;
  #failed = false;
  #disposed = false;
  // Fast Refresh disposes and starts the same controller again, so a start
  // that finishes after a later dispose drops what it made.
  #epoch = 0;

  #runtime: Runtime | undefined;
  #map: MapLibreMap | undefined;
  #recognizer: GestureRecognizer | undefined;
  #session: RenderSession | undefined;
  #frames: Wake | undefined;

  // The view's latest size, its latest surface, and the surface that the
  // session draws on.
  #size: LogicalSize | undefined;
  #surface: number | undefined;
  #target: number | undefined;
  // Target changes run one at a time, in the order that the view reports
  // them.
  #targets: Promise<void> = Promise.resolve();

  constructor(style: Style, onStatus: (status: Status) => void) {
    this.#style = style;
    this.#onStatus = onStatus;
  }

  /** The recognizer that moves the camera, once the map is ready. */
  get recognizer(): GestureRecognizer | undefined {
    return this.#recognizer;
  }

  start(): void {
    this.#disposed = this.#failed = false;
    this.#start(++this.#epoch).catch((error: unknown) => this.#fail(error));
  }

  dispose(): void {
    this.#disposed = true;
    this.#epoch++;
    const session = this.#session;
    const frames = this.#frames;
    const map = this.#map;
    const runtime = this.#runtime;
    const target = this.#target;
    this.#session = this.#frames = this.#recognizer = undefined;
    this.#map = this.#runtime = this.#target = undefined;
    // After any target change under way, release the session, and only then
    // let go of the surface that it drew on.
    this.#targets = this.#targets.then(async () => {
      try {
        await session?.release();
        map?.dispose();
        runtime?.dispose();
      } catch (error) {
        // On a reload, React Native tears the binding down before React
        // unmounts the app, which ended these objects already.
        console.log("The binding was torn down already:", error);
      }
      await frames?.return();
      if (target !== undefined) surfaces.release(target);
    });
  }

  setSize(size: LogicalSize): void {
    this.#size = size;
    if (this.#session === undefined) {
      this.#retarget();
    } else {
      this.#session
        .resize({ ...size, scaleFactor: PixelRatio.get() })
        .catch((error: unknown) => this.#fail(error));
    }
  }

  setStyle(style: Style): void {
    this.#style = style;
    this.#failed = false;
    if (this.#map !== undefined) this.#loadStyle(this.#map, style);
  }

  surfaceAvailable(surface: number): void {
    this.#surface = surface;
    this.#retarget();
  }

  /**
   * The platform took the surface away, as when the app goes to the
   * background. The session lets go of it, and keeps its map and tiles for
   * the next surface.
   */
  surfaceLost(surface: number): void {
    if (this.#surface === surface) this.#surface = undefined;
    this.#enqueue(async () => {
      if (this.#target === surface) {
        this.#target = undefined;
        await this.#session?.releaseTarget();
      }
      surfaces.release(surface);
    });
  }

  async #start(epoch: number): Promise<void> {
    this.#showStatus("Loading the library…");
    const runtime = new Runtime();
    const map = await runtime.createMap({
      initialExtent: {
        width: 1,
        height: 1,
        ...this.#size,
        scaleFactor: PixelRatio.get(),
      },
      mapMode: "continuous",
      eventMask:
        RuntimeEvents.MAP_STYLE_LOADED |
        RuntimeEvents.MAP_LOADING_FAILED |
        RuntimeEvents.MAP_RENDER_ERROR,
    });
    if (epoch !== this.#epoch) {
      map.dispose();
      runtime.dispose();
      return;
    }
    this.#runtime = runtime;
    this.#map = map;
    this.#watchEvents(runtime, map).catch((error: unknown) =>
      this.#fail(error),
    );
    await map.updateCamera("jump", DEFAULT_CAMERA);
    this.#recognizer = map.createGestureRecognizer();
    this.#loadStyle(map, this.#style);
    this.#retarget();
  }

  #loadStyle(map: MapLibreMap, style: Style): void {
    this.#showStatus(`Loading ${style.name}…`);
    const loading =
      style.url === undefined
        ? map.setStyleJson(style.json)
        : map.setStyleUrl(style.url);
    loading.catch((error: unknown) => this.#report(error));
    if (style.camera !== undefined) {
      const [longitude, latitude] = style.camera.center;
      map
        .updateCamera("jump", {
          center: { latitude, longitude },
          zoom: style.camera.zoom,
        })
        .catch((error: unknown) => this.#report(error));
    }
  }

  async #watchEvents(runtime: Runtime, map: MapLibreMap): Promise<void> {
    for await (const event of runtime.events()) {
      if (event.source !== map) continue;
      switch (event.eventType) {
        case "map-style-loaded": {
          this.#showStatus("");
          const { terrain } = this.#style;
          if (terrain !== undefined) {
            addTerrain(map, terrain).catch((error: unknown) =>
              this.#report(error),
            );
          }
          break;
        }
        case "map-loading-failed":
        case "map-render-error":
          this.#fail(new Error(event.message ?? event.eventType));
          break;
        default:
          break;
      }
    }
  }

  /**
   * Gives the session the view's latest surface, attaching the session first
   * if there is none.
   */
  #retarget(): void {
    this.#enqueue(async () => {
      const map = this.#map;
      const size = this.#size;
      const surface = this.#surface;
      if (
        map === undefined ||
        size === undefined ||
        surface === undefined ||
        surface === this.#target
      ) {
        return;
      }
      const target = surfaces.acquire(surface, size);
      // The view withdrew the surface before the controller got to it.
      if (target === undefined) return;
      try {
        if (this.#session === undefined) {
          await this.#attach(map, target);
        } else {
          await this.#session.setTarget(target);
        }
      } catch (error) {
        surfaces.release(surface);
        throw error;
      }
      // The session draws on the surface only once the call that gave it the
      // surface succeeded.
      const previous = this.#target;
      this.#target = surface;
      if (previous !== undefined) surfaces.release(previous);
    });
  }

  /**
   * Attaches a session that draws on a library thread, which on Android also
   * makes the window's graphics context.
   */
  async #attach(map: MapLibreMap, target: RenderTarget): Promise<void> {
    const frames = new Wake();
    let session: RenderSession;
    try {
      session = await map.attach(target, {
        driver: "core-worker",
        producerSyncKinds: 0,
        keepDepth: false,
        frameWake: frames,
      });
    } catch (error) {
      await frames.return();
      throw error;
    }
    this.#session = session;
    this.#frames = frames;
    this.#checkFrames(session, frames).catch((error: unknown) =>
      this.#fail(error),
    );
    // The session demands a frame at the display's next refresh after the map
    // changes.
    session.setFramePacing({});
  }

  #enqueue(change: () => Promise<void>): void {
    this.#targets = this.#targets
      .then(() => (this.#disposed ? undefined : change()))
      .catch((error: unknown) => this.#fail(error));
  }

  /** The session demands the frames, and its frame wake reports them. */
  async #checkFrames(session: RenderSession, frames: Wake): Promise<void> {
    for await (const _ of frames) {
      const results = session.drainFrameResults();
      if (results.some(({ disposition }) => disposition === "failed")) {
        this.#fail(new Error(session.getFailure()));
        return;
      }
    }
  }

  /** Shows a failed command, unless the map replaced the style it was for. */
  #report(error: unknown): void {
    if (error instanceof MapLibreError && error.kind === "cancelled") return;
    this.#fail(error);
  }

  // Once the controller shows an error, progress doesn't replace it until
  // another style loads.
  #showStatus(message: string): void {
    if (this.#failed || this.#disposed) return;
    this.#onStatus({ message, error: false });
  }

  #fail(error: unknown): void {
    console.error(error);
    if (this.#failed || this.#disposed) return;
    this.#failed = true;
    this.#onStatus({
      message: error instanceof Error ? error.message : String(error),
      error: true,
    });
  }
}

/**
 * Adds `terrain` to the map's style: its source, the style's terrain on it,
 * a hillshade under the layer that it names, if the style has it, and a sky
 * if the style has none.
 */
async function addTerrain(map: MapLibreMap, terrain: Terrain): Promise<void> {
  await map.addStyleSourceJson("terrain", terrain.source);
  await map.setStyleRootProperty("terrain", {
    source: "terrain",
    exaggeration: terrain.exaggeration,
  });
  if (terrain.hillshade !== undefined) {
    const { paint, before } = terrain.hillshade;
    const layers = await map.listStyleLayers();
    await map.addStyleLayerJson(
      { id: "terrain-hillshade", type: "hillshade", source: "terrain", paint },
      layers.some((layer) => layer.id === before) ? before : undefined,
    );
  }
  if (
    terrain.sky !== undefined &&
    (await map.getStyleRootProperty("sky")) === undefined
  ) {
    await map.setStyleRootProperty("sky", terrain.sky);
  }
}
