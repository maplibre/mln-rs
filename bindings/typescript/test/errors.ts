// Errors: the library's errors are MapLibreErrors of their kinds, thrown by
// a call or rejecting its promise.

import {
  type ErrorKind,
  GpuDevice,
  MapLibreError,
  RegistryBuilder,
  Runtime,
  renderTarget,
  UrlMatchFlags,
} from "../src/index.ts";
import { native } from "../src/runtime/native.ts";
import * as assert from "./assert.ts";
import { assertKind, test, watch } from "./harness.ts";
import { EMPTY_STYLE } from "./support.ts";

const EXTENT = { width: 64, height: 64, scaleFactor: 1 };

/** Runs `call` and returns what it threw or rejected with. */
async function failure(call: () => unknown): Promise<unknown> {
  try {
    await call();
  } catch (error) {
    return error;
  }
  return assert.fail("the call succeeded");
}

test("each error kind that a call reports is a MapLibreError of it", async () => {
  await using runtime = new Runtime();
  await using map = await runtime.createMap({
    initialExtent: EXTENT,
    mapMode: "static",
  });
  await map.setStyleJson(EMPTY_STYLE);
  const builder = new RegistryBuilder();
  const plugin = { name: "test.errors", kind: { kind: "raster" } } as const;
  await using _requests = builder.tileRequests(plugin);
  const cases: [ErrorKind, () => unknown][] = [
    [
      "invalid-argument",
      () =>
        renderTarget.computePhysicalSize({
          width: 0,
          height: 0,
          scaleFactor: 1,
        }),
    ],
    [
      "invalid-state",
      async () => {
        const released = new Runtime();
        await released.release();
        await released.release();
      },
    ],
    ["unsupported", () => GpuDevice.wrap({ kind: "web-gpu", device: {} })],
    ["failed", async () => native.testingFailed("no luck")],
    [
      "cancelled",
      async () => {
        // The provider holds the style's request, so a second style load
        // begins before the first parses.
        await using requests = runtime.resourceRequests({
          routes: [{ kinds: 0, flags: UrlMatchFlags.GLOB, url: "test://**" }],
        });
        const loading = watch(map.setStyleUrl("test://style.json"));
        await requests.next();
        await map.setStyleJson(EMPTY_STYLE);
        await loading.promise;
      },
    ],
    [
      "not-found",
      async () => map.invalidateSourceTile("nowhere", { z: 0, x: 0, y: 0 }),
    ],
    ["already-exists", () => builder.tileRequests(plugin)],
    [
      "stream-overflow",
      async () => {
        const stream = native.testingStream(1, "fail", ["one", "two"]);
        await stream.next();
        await stream.next();
      },
    ],
  ];
  for (const [kind, call] of cases) {
    const error = await failure(call);
    assertKind(error, kind);
    assert.ok(error instanceof Error, kind);
    assert.equal((error as Error).name, "MapLibreError", kind);
  }
});

test("a MapLibreError is an Error with its kind and cause", () => {
  const cause = new Error("cause");
  const error = new MapLibreError("message", "busy", { cause });
  assert.ok(error instanceof Error);
  assert.equal(error.kind, "busy");
  assert.equal(error.message, "message");
  assert.equal(error.cause, cause);
});
