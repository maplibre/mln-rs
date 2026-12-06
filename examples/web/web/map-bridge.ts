// External reactive store bridging the non-React map worker engine to React
// via useSyncExternalStore, keeping canvas and window.mln lifecycle outside
// React rendering.

import type {
  Backend,
  Camera,
  CameraFull,
  DebugStats,
  FrameSample,
  LabControlValue,
  LabSnapshot,
  ProjectionType,
} from "./protocol.ts";
import type { Style } from "./styles.ts";

export interface TelemetryState {
  enabled: boolean;
  fps: number | null;
  frameMs: number | null;
  /**
   * The display's refresh interval in milliseconds, which a frame's work
   * must fit in, or null before two frames have drawn in a row.
   */
  budgetMs: number | null;
  stats: DebugStats | null;
  samples: FrameSample[];
}

export interface BridgeState {
  theme: "light" | "dark";
  backend: Backend;
  canSwitchBackend: boolean;
  styleKey: string | null;
  styleName: string;
  attributions: string[];
  projection: ProjectionType | null;
  camera: Camera;
  cameraFull: CameraFull;
  mapSize: [number, number];
  ratio: number;
  lab: LabSnapshot | null;
  compare: boolean;
  telemetry: TelemetryState;
  initialShowcaseId: string | null;
  fixedViewport: boolean;
  /** Incremented on each confirmed primary single-tap on the map canvas. */
  mapTapCount: number;
}

export interface BridgeActions {
  selectShowcase(id: string | null): void;
  setControl(id: string, value: LabControlValue): void;
  setTool(id: "tile-grid" | "label-boxes" | "inspect", on: boolean): void;
  clearPopup(): void;
  setProjection(projection: ProjectionType | null): void;
  selectStyle(style: Style): void;
  selectStyleUrl(url: string): void;
  zoomBy(delta: number): void;
  resetNorth(): void;
  setCompare(on: boolean): void;
  setTelemetry(on: boolean): void;
  switchBackend(): void;
  getPreviewModule(): Promise<WebAssembly.Module>;
  getPreviewConfig(): {
    backend: Backend;
    tileWorkers: number;
    fallbackFontFaces: string | null;
    localIdeographs: boolean;
  };
}

const MAX_SAMPLES = 120;

// Frames drawn in a row are one or more refresh intervals apart, so the
// shortest intervals are each one refresh interval, give or take the jitter of
// when a frame starts. Their median is the display's refresh interval; a frame
// that skipped a refresh is at least half an interval longer.
function refreshInterval(samples: FrameSample[]): number | null {
  const intervals = samples.map((s) => s.interval).sort((a, b) => a - b);
  const short = intervals[Math.floor(intervals.length * 0.1)];
  if (short === undefined) return null;
  const single = intervals.filter((i) => i < short * 1.5);
  return single[Math.floor(single.length / 2)] ?? null;
}

export class MapBridge {
  private state: BridgeState;
  private listeners = new Set<() => void>();
  readonly actions: BridgeActions;

  constructor(initial: BridgeState, actions: BridgeActions) {
    this.state = initial;
    this.actions = actions;
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  getSnapshot = (): BridgeState => this.state;

  update(patch: Partial<BridgeState>) {
    this.state = { ...this.state, ...patch };
    document.documentElement.dataset.theme = this.state.theme;
    for (const listener of this.listeners) listener();
  }

  notifyMapTap() {
    this.update({ mapTapCount: this.state.mapTapCount + 1 });
  }

  pushSample(sample: FrameSample) {
    const samples =
      this.state.telemetry.samples.length >= MAX_SAMPLES
        ? [...this.state.telemetry.samples.slice(1), sample]
        : [...this.state.telemetry.samples, sample];
    const recent = samples.slice(-24);
    const avgInterval =
      recent.reduce((sum, s) => sum + s.interval, 0) /
      Math.max(1, recent.length);
    const fps = avgInterval > 0 ? Math.round(1000 / avgInterval) : null;
    const frameMs = sample.phases.reduce((sum, p) => sum + p, 0);
    this.update({
      telemetry: {
        ...this.state.telemetry,
        fps,
        frameMs,
        budgetMs: refreshInterval(samples),
        samples,
      },
    });
  }

  setStats(stats: DebugStats) {
    this.update({
      telemetry: { ...this.state.telemetry, stats },
    });
  }

  setTelemetryEnabled(enabled: boolean) {
    this.update({
      telemetry: enabled
        ? { ...this.state.telemetry, enabled: true }
        : {
            enabled: false,
            fps: null,
            frameMs: null,
            budgetMs: null,
            stats: null,
            samples: [],
          },
    });
  }
}
