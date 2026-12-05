// What the suites share: styles, files, logs, and the steps of rendering a
// map.

import {
  type Map,
  type PremultipliedRgba8Image,
  type RenderSession,
  type RenderTarget,
  Runtime,
  type Signal,
} from "../src/index.ts";
import { files, host } from "./host.ts";

/** A style with no sources and no layers. */
export const EMPTY_STYLE: unknown = { version: 8, sources: {}, layers: [] };

/** A red background. */
export const RED_STYLE: unknown = {
  version: 8,
  sources: {},
  layers: [
    { id: "bg", type: "background", paint: { "background-color": "red" } },
  ],
};

/**
 * A red background with the western hemisphere filled blue, from inline
 * GeoJSON, so the map loads nothing over the network.
 */
export const WEST_BLUE_STYLE: unknown = {
  version: 8,
  sources: {
    west: {
      type: "geojson",
      data: {
        type: "Polygon",
        coordinates: [
          [
            [-180, -85],
            [0, -85],
            [0, 85],
            [-180, 85],
            [-180, -85],
          ],
        ],
      },
    },
  },
  layers: [
    { id: "bg", type: "background", paint: { "background-color": "red" } },
    {
      id: "west",
      type: "fill",
      source: "west",
      paint: { "fill-color": "blue", "fill-antialias": false },
    },
  ],
};

export const BLUE: readonly number[] = [0, 0, 255, 255];
export const RED: readonly number[] = [255, 0, 0, 255];

/** A new cache database's path, in a directory of the suite's own. */
export function cachePath(): string {
  const { directory, join } = files();
  return join(directory(), "cache.db");
}

/**
 * A cache database file that isn't a database, which a runtime that opens it
 * logs about, as an error and a warning, before it starts an empty one.
 */
export function corruptCache(): string {
  const path = cachePath();
  files().write(path, "not a database".repeat(100));
  return path;
}

/** Opens the cache database at `path`, and waits until the runtime has. */
export async function openCache(path: string): Promise<void> {
  await using runtime = new Runtime({ cachePath: path });
  await runtime.runCacheDatabaseOperation("pack");
}

/**
 * The messages that {@link provokeLogs} makes the library log, in order: a
 * style's layer of a type that no registration has, and then a style's
 * source.
 */
export const PROVOKED: readonly RegExp[] = [
  /Style layer is invalid/,
  /Style source is invalid/,
];

/**
 * Makes the library log the warnings of {@link PROVOKED}, on every host, and
 * waits until it has.
 */
export async function provokeLogs(): Promise<void> {
  await using runtime = new Runtime();
  await using map = await runtime.createMap({
    initialExtent: { width: 64, height: 64, scaleFactor: 1 },
    mapMode: "static",
  });
  await map.setStyleJson({
    version: 8,
    sources: {},
    layers: [{ id: "unknown", type: "unknown" }],
  });
  await map.setStyleJson({
    version: 8,
    sources: { unknown: { type: "unknown" } },
    layers: [],
  });
}

/** An offscreen target of `width` by `height` logical pixels. */
export function offscreen(width: number, height: number): RenderTarget {
  return { kind: "offscreen", logicalSize: { width, height } };
}

/**
 * A target of `width` by `height` logical pixels that the host renders a
 * test's map into: the host's canvas where it has one, as a browser does,
 * whose WebGPU build renders only into canvases, and an offscreen image
 * elsewhere.
 */
export function stillTarget(width: number, height: number): RenderTarget {
  const { canvas } = host();
  return canvas === undefined
    ? offscreen(width, height)
    : {
        kind: "web-canvas",
        logicalSize: { width, height },
        canvas: canvas(width, height),
      };
}

/** Attaches a session to `map` that renders `target` on the library's worker. */
export async function attach(
  map: Map,
  target: RenderTarget,
  frameWake?: Signal,
): Promise<RenderSession> {
  return map.attach(target, undefined, {
    driver: "core-worker",
    producerSyncKinds: 0,
    keepDepth: false,
    ...(frameWake === undefined ? {} : { frameWake }),
  });
}

/** What a browser's 2D context of an `OffscreenCanvas` reads. */
interface Context2d {
  drawImage(image: object, x: number, y: number): void;
  getImageData(
    x: number,
    y: number,
    width: number,
    height: number,
  ): { readonly data: Uint8ClampedArray };
}

/** A browser's `OffscreenCanvas`, for a 2D context. */
type Canvas2d = new (
  width: number,
  height: number,
) => { getContext(kind: "2d"): Context2d | null };

/**
 * The pixels of the frame that `session` rendered into `target`: through
 * the session's readback, or a canvas's through a 2D context, as a session
 * that presents to a canvas reads none back.
 */
export async function readBack(
  session: RenderSession,
  target: RenderTarget,
): Promise<PremultipliedRgba8Image> {
  if (target.kind !== "web-canvas") {
    return session.readTexture();
  }
  const { width, height } = target.logicalSize;
  const Canvas = (globalThis as { OffscreenCanvas?: Canvas2d }).OffscreenCanvas;
  const context =
    Canvas === undefined ? null : new Canvas(width, height).getContext("2d");
  if (context === null) {
    throw new Error("the host has no 2D context to read a canvas with");
  }
  // The canvas's frame, which a WebGPU canvas holds only until it presents.
  const frame = (
    target.canvas as { transferToImageBitmap(): object }
  ).transferToImageBitmap();
  context.drawImage(frame, 0, 0);
  // The map's pixels are opaque, so their premultiplied values are these.
  const { data } = context.getImageData(0, 0, width, height);
  return {
    width,
    height,
    stride: width * 4,
    pixels: new Uint8Array(data.buffer, data.byteOffset, data.byteLength),
  };
}

/** The premultiplied RGBA of the pixel at `x`, `y`. */
export function pixel(
  image: PremultipliedRgba8Image,
  x: number,
  y: number,
): number[] {
  const start = y * image.stride + x * 4;
  return [...image.pixels.subarray(start, start + 4)];
}
