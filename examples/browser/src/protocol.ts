// The messages between the page (main.ts) and the Web Worker that runs its
// map (map.worker.ts). The library runs on the thread that loads it, so the
// page keeps it off its own: it transfers its canvas to the worker, and sends
// it the user's input.

import type { Backend, GestureInput, LogicalSize } from "@maplibre/native";

export type ToWorker =
  | {
      readonly type: "start";
      /** The page's canvas, which the map's render session draws on. */
      readonly canvas: OffscreenCanvas;
      readonly size: LogicalSize;
      readonly scaleFactor: number;
      /** The backend to draw with, or none for WebGPU where it works. */
      readonly backend: Backend | undefined;
      readonly style: string;
    }
  | { readonly type: "resize"; readonly size: LogicalSize }
  /**
   * The inputs of one event, for the map's gesture recognizer, at the
   * event's time as `performance.timeOrigin + event.timeStamp`.
   */
  | {
      readonly type: "gesture";
      readonly inputs: readonly GestureInput[];
      readonly time: number;
    }
  | { readonly type: "style"; readonly style: string };

export type FromWorker =
  /** The map is on the canvas, and takes input. */
  | { readonly type: "ready"; readonly backend: Backend }
  /** The style loaded. */
  | { readonly type: "loaded"; readonly style: string }
  /** The attributions of the style's sources, which are HTML. */
  | { readonly type: "attributions"; readonly attributions: readonly string[] }
  /** A failure; a fatal one ends the map. */
  | {
      readonly type: "error";
      readonly message: string;
      readonly fatal: boolean;
    };
