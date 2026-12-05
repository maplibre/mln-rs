// What the suites share: styles, files, and the steps of rendering a map.

import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  type Map,
  type PremultipliedRgba8Image,
  type RenderSession,
  type RenderTarget,
  Runtime,
  type Signal,
} from "../src/node.ts";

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

/** A new directory of the suite's own. */
export function directory(): string {
  return mkdtempSync(join(tmpdir(), "mln-js-test-"));
}

/**
 * A cache database file that isn't a database, which a runtime that opens it
 * logs about, as an error and a warning, before it starts an empty one.
 */
export function corruptCache(): string {
  const path = join(directory(), "cache.db");
  writeFileSync(path, "not a database".repeat(100));
  return path;
}

/** Opens the cache database at `path`, and waits until the runtime has. */
export async function openCache(path: string): Promise<void> {
  await using runtime = new Runtime({ cachePath: path });
  await runtime.runCacheDatabaseOperation("pack");
}

/** An offscreen target of `width` by `height` logical pixels. */
export function offscreen(width: number, height: number): RenderTarget {
  return { kind: "offscreen", logicalSize: { width, height } };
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

/** The premultiplied RGBA of the pixel at `x`, `y`. */
export function pixel(
  image: PremultipliedRgba8Image,
  x: number,
  y: number,
): number[] {
  const start = y * image.stride + x * 4;
  return [...image.pixels.subarray(start, start + 4)];
}
