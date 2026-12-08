// Plugin source types: a registry builder's stream of their tile fetches.

import {
  type PluginSourceTypeOptions,
  RegistryBuilder,
  Runtime,
  type Stream,
  type TileRequested,
} from "../src/index.ts";
import * as assert from "./assert.ts";
import { test, throwsKind } from "./harness.ts";
import { collect } from "./host.ts";
import { attach, BLUE, pixel, readBack, stillTarget } from "./support.ts";

const NAME = "test.typescript-source";

/**
 * A red background with a fill from a source of the plugin source type, in
 * the color of its features' property.
 */
const PLUGIN_STYLE = {
  version: 8,
  sources: { plugin: { type: NAME } },
  layers: [
    { id: "bg", type: "background", paint: { "background-color": "red" } },
    {
      id: "fill",
      type: "fill",
      source: "plugin",
      paint: { "fill-color": ["get", "color"], "fill-antialias": false },
    },
  ],
};

/** A tile's GeoJSON that covers it with a blue feature. */
const BLUE_TILE = {
  type: "FeatureCollection",
  features: [
    {
      type: "Feature",
      properties: { color: "blue" },
      geometry: {
        type: "Polygon",
        coordinates: [
          [
            [-179, -85],
            [179, -85],
            [179, 85],
            [-179, 85],
            [-179, -85],
          ],
        ],
      },
    },
  ],
};

/** Answers each of the stream's fetches, until it ends. */
async function serve(requests: Stream<TileRequested>): Promise<void> {
  for await (const { info, request } of requests) {
    request.deliver(
      info.sourceId === "plugin"
        ? { kind: "geo-json", json: BLUE_TILE, times: {} }
        : { kind: "missing" },
    );
  }
}

test("a source type serves the tiles that a map draws", async () => {
  const builder = new RegistryBuilder();
  builder.registerBuiltins();
  const requests = builder.tileRequests({
    name: NAME,
    kind: { kind: "geometry" },
  });
  const registry = builder.build();
  await using runtime = new Runtime({ registry });
  await using map = await runtime.createMap({
    initialExtent: { width: 64, height: 32, scaleFactor: 1 },
    mapMode: "static",
  });
  await map.setStyleJson(PLUGIN_STYLE);
  const target = stillTarget(64, 32);
  await using session = await attach(map, target);
  const served = serve(requests);
  await map.requestStillImage();
  const image = await readBack(session, target);
  assert.deepEqual(pixel(image, 32, 16), BLUE);
  await requests.return();
  await served;
});

/**
 * A source type's stream, whose builder nothing reaches once it returns:
 * no frame that runs keeps it, as an engine's registers may.
 */
function abandonedBuilder(): Stream<TileRequested> {
  return new RegistryBuilder().tileRequests({
    name: NAME,
    kind: { kind: "raster" },
  });
}

test("a source type's stream ends once its builder is collected", async () => {
  const requests = abandonedBuilder();
  // The builder's finalizer drops it.
  collect();
  assert.deepEqual(await requests.next(), { value: undefined, done: true });
});

test("a kind's options reach the library", async () => {
  const builder = new RegistryBuilder();
  // A buffer this wide overflows a 512 pixel tile's coordinates.
  const tooWide: PluginSourceTypeOptions = {
    name: NAME,
    kind: { kind: "geometry", buffer: 70000 },
  };
  throwsKind(() => builder.tileRequests(tooWide), "invalid-argument");
  const fits: PluginSourceTypeOptions = {
    name: NAME,
    kind: { kind: "geometry", buffer: 64 },
  };
  await using _requests = builder.tileRequests(fits);
  throwsKind(() => builder.tileRequests(fits), "already-exists");
});
