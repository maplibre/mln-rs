// A continuous map on an XComponent's surface. The component reports its
// surface when the platform creates one, and the controller attaches a render
// session to the surface's window, or gives the attached session the new
// window. The session paces its frames to the display with OH_NativeVSync.

import {
  GestureRecognizer,
  LogicalSize,
  Map as MapLibreMap,
  MapLibreError,
  RenderFrameResult,
  RenderSession,
  RenderTarget,
  Runtime,
  RuntimeEvent,
  RuntimeEvents,
  StyleLayerInfo,
  Wake,
} from '@maplibre/native';
import { releaseWindow, windowFromSurfaceId } from 'libohos_window.so';

import { Style, Terrain } from './styles';

export interface Status {
  message: string;
  error: boolean;
}

export class MapController {
  private readonly onStatus: (status: Status) => void;
  private readonly scaleFactor: number;
  private style: Style;
  private failed = false;
  private disposed = false;

  private runtime: Runtime | undefined = undefined;
  private map: MapLibreMap | undefined = undefined;
  private recognizer: GestureRecognizer | undefined = undefined;
  private session: RenderSession | undefined = undefined;
  private frames: Wake | undefined = undefined;

  // The component's latest size, its latest surface, and the surface that the
  // session draws on, by the IDs that the component reports.
  private size: LogicalSize | undefined = undefined;
  private surface: bigint | undefined = undefined;
  private target: bigint | undefined = undefined;
  // Target changes run one at a time, in the order that the component reports
  // them.
  private targets: Promise<void> = Promise.resolve();

  constructor(style: Style, scaleFactor: number, onStatus: (status: Status) => void) {
    this.style = style;
    this.scaleFactor = scaleFactor;
    this.onStatus = onStatus;
  }

  /** The recognizer that moves the camera, once the map is ready. */
  get currentRecognizer(): GestureRecognizer | undefined {
    return this.recognizer;
  }

  start(): void {
    this.startMap().catch((error: Error) => this.fail(error));
  }

  dispose(): void {
    this.disposed = true;
    const session = this.session;
    const frames = this.frames;
    const map = this.map;
    const runtime = this.runtime;
    this.session = undefined;
    this.frames = undefined;
    this.recognizer = undefined;
    this.map = undefined;
    this.runtime = undefined;
    this.target = undefined;
    // After any target change under way, release the session, and only then
    // the objects that it used.
    this.targets = this.targets.then(async () => {
      try {
        await session?.release();
      } finally {
        await frames?.return();
        map?.dispose();
        runtime?.dispose();
      }
    }).catch((error: Error) => console.error(`MapLibre: ${error.message}`));
  }

  setSize(size: LogicalSize): void {
    this.size = size;
    const session = this.session;
    if (session !== undefined && this.target !== undefined) {
      session.resize({ width: size.width, height: size.height, scaleFactor: this.scaleFactor })
        .catch((error: Error) => this.fail(error));
    } else {
      this.retarget();
    }
  }

  setStyle(style: Style): void {
    this.style = style;
    this.failed = false;
    if (this.map !== undefined) {
      this.loadStyle(this.map, style);
    }
  }

  surfaceAvailable(surface: bigint): void {
    this.surface = surface;
    this.retarget();
  }

  /**
   * The platform is destroying the surface. The session lets go of it, and
   * keeps its map and tiles for the next surface.
   */
  surfaceLost(surface: bigint): void {
    if (this.surface === surface) {
      this.surface = undefined;
    }
    this.enqueue(async () => {
      if (this.target === surface) {
        this.target = undefined;
        await this.session?.releaseTarget();
      }
    });
  }

  private async startMap(): Promise<void> {
    this.showStatus('Loading the library…');
    const runtime = new Runtime();
    const map = await runtime.createMap({
      initialExtent: {
        width: this.size?.width ?? 1,
        height: this.size?.height ?? 1,
        scaleFactor: this.scaleFactor,
      },
      mapMode: 'continuous',
      eventMask: RuntimeEvents.MAP_STYLE_LOADED | RuntimeEvents.MAP_LOADING_FAILED |
      RuntimeEvents.MAP_RENDER_ERROR,
    });
    if (this.disposed) {
      map.dispose();
      runtime.dispose();
      return;
    }
    this.runtime = runtime;
    this.map = map;
    this.watchEvents(runtime, map).catch((error: Error) => this.fail(error));
    await map.updateCamera('jump', {
      center: { latitude: 48.8584, longitude: 2.2945 },
      zoom: 15.5,
      bearing: -30,
      pitch: 55,
    });
    this.recognizer = map.createGestureRecognizer();
    this.loadStyle(map, this.style);
    this.retarget();
  }

  private loadStyle(map: MapLibreMap, style: Style): void {
    this.showStatus(`Loading ${style.name}…`);
    const loading = style.url === undefined ? map.setStyleJson(style.json) : map.setStyleUrl(style.url);
    loading.catch((error: Error) => this.report(error));
    const camera = style.camera;
    if (camera !== undefined) {
      map.updateCamera('jump', {
        center: { latitude: camera.center[1], longitude: camera.center[0] },
        zoom: camera.zoom,
      }).catch((error: Error) => this.report(error));
    }
  }

  private async watchEvents(runtime: Runtime, map: MapLibreMap): Promise<void> {
    const events = runtime.events();
    for (let next = await events.next(); !next.done; next = await events.next()) {
      const event: RuntimeEvent = next.value;
      if (event.source !== map) {
        continue;
      }
      if (event.eventType === 'map-style-loaded') {
        this.showStatus('');
        const terrain = this.style.terrain;
        if (terrain !== undefined) {
          addTerrain(map, terrain).catch((error: Error) => this.report(error));
        }
      } else if (event.eventType === 'map-loading-failed' || event.eventType === 'map-render-error') {
        this.fail(new Error(event.message ?? event.eventType));
      }
    }
  }

  /**
   * Gives the session the component's latest surface, attaching the session
   * first if there is none.
   */
  private retarget(): void {
    this.enqueue(async () => {
      const map = this.map;
      const size = this.size;
      const surface = this.surface;
      if (map === undefined || size === undefined || surface === undefined || surface === this.target) {
        return;
      }
      // The session takes its own reference to the window as the call that
      // takes the target runs, so the controller lets go of its own after.
      const window = windowFromSurfaceId(surface);
      const target: RenderTarget = { kind: 'ohos-window', logicalSize: size, window: window };
      try {
        if (this.session === undefined) {
          await this.attach(map, target);
        } else {
          await this.session.setTarget(target);
        }
        // The session draws on the surface only once the call that gave it
        // the surface succeeded.
        this.target = surface;
      } finally {
        releaseWindow(window);
      }
    });
  }

  /**
   * Attaches a session that draws on a library thread, in a graphics context
   * that the library makes for the target's window.
   */
  private async attach(map: MapLibreMap, target: RenderTarget): Promise<void> {
    const frames = new Wake();
    const session = await map.attach(target, {
      driver: 'core-worker',
      producerSyncKinds: 0,
      keepDepth: false,
      frameWake: frames,
    }).catch(async (error: Error): Promise<RenderSession> => {
      await frames.return();
      throw error;
    });
    this.session = session;
    this.frames = frames;
    this.checkFrames(session, frames).catch((error: Error) => this.fail(error));
    // The session demands a frame at the display's next refresh after the map
    // changes.
    session.setFramePacing({});
  }

  private enqueue(change: () => Promise<void>): void {
    this.targets = this.targets
      .then(() => this.disposed ? undefined : change())
      .catch((error: Error) => this.fail(error));
  }

  /** The session demands the frames, and its frame wake reports them. */
  private async checkFrames(session: RenderSession, frames: Wake): Promise<void> {
    for (let next = await frames.next(); !next.done; next = await frames.next()) {
      const results = session.drainFrameResults();
      if (results.some((result: RenderFrameResult) => result.disposition === 'failed')) {
        this.fail(new Error(session.getFailure()));
        return;
      }
    }
  }

  /** Shows a failed command, unless the map replaced the style it was for. */
  private report(error: Error): void {
    if (error instanceof MapLibreError && error.kind === 'cancelled') {
      return;
    }
    this.fail(error);
  }

  // Once the controller shows an error, progress doesn't replace it until
  // another style loads.
  private showStatus(message: string): void {
    if (this.failed || this.disposed) {
      return;
    }
    this.onStatus({ message: message, error: false });
  }

  private fail(error: Error): void {
    console.error(`MapLibre: ${error.message}`);
    if (this.failed || this.disposed) {
      return;
    }
    this.failed = true;
    this.onStatus({ message: error.message, error: true });
  }
}

/**
 * Adds `terrain` to the map's style: its source, the style's terrain on it, a
 * hillshade under the layer that it names, if the style has it, and a sky if
 * the style has none.
 */
async function addTerrain(map: MapLibreMap, terrain: Terrain): Promise<void> {
  await map.addStyleSourceJson('terrain', terrain.source);
  await map.setStyleRootProperty('terrain', new TerrainProperty(terrain.exaggeration));
  const hillshade = terrain.hillshade;
  if (hillshade !== undefined) {
    const layers = await map.listStyleLayers();
    const before = layers.some((layer: StyleLayerInfo) => layer.id === hillshade.before) ? hillshade.before : undefined;
    await map.addStyleLayerJson(new HillshadeLayer(hillshade.paint), before);
  }
  if (terrain.sky !== undefined && (await map.getStyleRootProperty('sky')) === undefined) {
    await map.setStyleRootProperty('sky', terrain.sky);
  }
}

/** The style's `terrain`, on the source that addTerrain() adds. */
class TerrainProperty {
  readonly source = 'terrain';
  readonly exaggeration: number;

  constructor(exaggeration: number) {
    this.exaggeration = exaggeration;
  }
}

/** A hillshade layer of the source that addTerrain() adds. */
class HillshadeLayer {
  readonly id = 'terrain-hillshade';
  readonly type = 'hillshade';
  readonly source = 'terrain';
  readonly paint?: Object;

  constructor(paint?: Object) {
    this.paint = paint;
  }
}
