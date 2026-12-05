// Values: records, unions, enums, flags, bytes and JSON cross as
// JavaScript's values, and a bad one throws an error that names it.

import assert from "node:assert/strict";
import { join } from "node:path";

import {
  LogSeverities,
  type OfflineRegionDefinition,
  Runtime,
  StyleExpression,
  type StyleExpressionCamera,
} from "../src/node.ts";
import { assertKind, test } from "./harness.ts";
import { directory } from "./support.ts";

const CAMERA: StyleExpressionCamera = {
  zoom: 2,
  bearing: 0,
  pitch: 0,
  roll: 0,
  fieldOfView: 36.87,
  center: { latitude: 10, longitude: 20 },
  centerAltitude: 0,
  viewportWidth: 512,
  viewportHeight: 512,
  metersPerPixel: 1,
  isGlobe: false,
};

test("JSON crosses as JavaScript values", () => {
  const expression = new StyleExpression(["get", "values"]);
  const values = [1, "two", null, { three: true }];
  const feature = {
    type: "Feature",
    geometry: null,
    properties: { values },
  };
  assert.deepEqual(expression.evaluate({ feature }), values);
});

test("options and inputs are objects of their fields", () => {
  const expression = new StyleExpression(["+", ["zoom"], 1], {
    expectedType: { kind: "number", itemKind: "value", itemCount: 0 },
  });
  const result = expression.evaluate({
    zoom: 3,
    canonicalTileId: { z: 1, x: 0, y: 1 },
    availableImages: ["marker"],
    camera: CAMERA,
    globalState: {},
  });
  assert.equal(result, 4);
  assert.deepEqual(expression.getInfo(), {
    isFeatureConstant: true,
    isZoomConstant: false,
  });
});

test("records, unions, bytes and 64-bit integers round-trip", async () => {
  await using runtime = new Runtime({
    cachePath: join(directory(), "cache.db"),
  });
  const definition: OfflineRegionDefinition = {
    kind: "tile-pyramid",
    styleUrl: "test://style.json",
    bounds: {
      southwest: { latitude: -10, longitude: -10 },
      northeast: { latitude: 10, longitude: 10 },
    },
    minZoom: 0,
    maxZoom: 2,
    pixelRatio: 1,
    includeIdeographs: false,
  };
  const metadata = new Uint8Array([0, 1, 254, 255]);
  const created = await runtime.createOfflineRegion(definition, metadata);
  assert.equal(typeof created.id, "bigint");
  const found = await runtime.getOfflineRegion(created.id);
  assert.deepEqual(found, { id: created.id, definition, metadata });
  assert.equal(await runtime.getOfflineRegion(created.id + 1000n), undefined);
});

test("a bad value throws an error that names it", () => {
  const expression = new StyleExpression(1);
  const cases: [string, () => unknown, string, RegExp][] = [
    [
      "a number of the wrong type",
      () => expression.evaluate({ zoom: "3" as never }),
      "TypeError",
      /inputs\.zoom must be a number/,
    ],
    [
      "a record of the wrong type",
      () => expression.evaluate({ camera: "camera" as never }),
      "TypeError",
      /inputs\.camera must be a StyleExpressionCamera/,
    ],
    [
      "a list of the wrong type",
      () => expression.evaluate({ availableImages: "marker" as never }),
      "TypeError",
      /inputs\.availableImages must be an array/,
    ],
    [
      "a field that the library refuses",
      () =>
        expression.evaluate({
          camera: { ...CAMERA, center: { latitude: 91, longitude: 0 } },
        }),
      "invalid-argument",
      /within \[-90, 90\]/,
    ],
    [
      "an enum's unknown name",
      () =>
        new StyleExpression(1, {
          expectedType: {
            kind: "nope" as never,
            itemKind: "value",
            itemCount: 0,
          },
        }),
      "invalid-argument",
      /options\.expectedType\.kind has no value "nope"/,
    ],
    [
      "an integer out of range",
      () =>
        new StyleExpression(1, {
          expectedType: { kind: "array", itemKind: "value", itemCount: -1 },
        }),
      "RangeError",
      /options\.expectedType\.itemCount must be an integer/,
    ],
    [
      "a missing field",
      () =>
        new StyleExpression(1, {
          expectedType: { kind: "array", itemKind: "value" } as never,
        }),
      "TypeError",
      /options\.expectedType\.itemCount/,
    ],
  ];
  for (const [what, call, kind, message] of cases) {
    assert.throws(
      call,
      (error: unknown) => {
        assert.ok(error instanceof Error, what);
        if (kind === "TypeError" || kind === "RangeError") {
          assert.equal(error.name, kind, `${what}: ${error.message}`);
        } else {
          assertKind(error, "invalid-argument");
        }
        assert.match(error.message, message, what);
        return true;
      },
      what,
    );
  }
});

test("flags are numbers with a frozen table of their bits", () => {
  assert.equal(LogSeverities.INFO, 1 << 1);
  assert.equal(
    LogSeverities.DEFAULT,
    LogSeverities.INFO | LogSeverities.WARNING,
  );
  assert.ok(Object.isFrozen(LogSeverities));
});
