// Render sessions: a session attaches to a map, renders its frames, and
// reads them back.

import {
  type AcquiredFrame,
  GpuDevice,
  GpuExportKinds,
  type GpuSync,
  MapLibreError,
  type RenderSession,
  type RenderTarget,
  Runtime,
  renderTarget,
  Signal,
} from "../src/index.ts";
import * as assert from "./assert.ts";
import { test, skip, throwsKind } from "./harness.ts";
import {
  attach,
  BLUE,
  offscreen,
  pixel,
  readBack,
  RED,
  RED_STYLE,
  stillTarget,
  WEST_BLUE_STYLE,
} from "./support.ts";

const EXTENT = { width: 64, height: 32, scaleFactor: 1 };

/** A consumer that waited on nothing, and is done with a frame. */
const FINISHED: GpuSync = { kind: "cpu-complete", handle: 0n, value: 0n };

/** Demands a frame of `token`, and waits for its result. */
async function render(
  session: RenderSession,
  frames: Signal,
  token: bigint,
): Promise<void> {
  session.demandFrame({ flags: 0x1, token });
  let results = session.drainFrameResults();
  while (results.length === 0) {
    await frames.next();
    results = session.drainFrameResults();
  }
  assert.deepEqual(
    results.map((result) => [result.token, result.disposition]),
    [[token, "rendered"]],
  );
}

test("a still image renders offscreen and reads back", async () => {
  // A target that this build doesn't render into fails its session's start,
  // which ends the session.
  const targets: [string, RenderTarget][] = [
    ["offscreen", offscreen(64, 32)],
    ["the host's", stillTarget(64, 32)],
  ];
  let rendered = 0;
  for (const [what, target] of targets) {
    await using runtime = new Runtime();
    await using map = await runtime.createMap({
      initialExtent: EXTENT,
      mapMode: "static",
    });
    await map.setStyleJson(WEST_BLUE_STYLE);
    let session: RenderSession;
    try {
      session = await attach(map, target);
    } catch (error) {
      if (error instanceof MapLibreError && error.kind === "unsupported") {
        continue;
      }
      throw error;
    }
    await using _session = session;
    // The image waits for the GeoJSON source's tiles, which the library's
    // threads make while the event loop goes on.
    await map.requestStillImage();
    const image = await readBack(session, target);
    assert.deepEqual([image.width, image.height], [64, 32], what);
    assert.deepEqual(pixel(image, 16, 16), BLUE, what);
    assert.deepEqual(pixel(image, 48, 16), RED, what);
    rendered += 1;
  }
  if (rendered === 0) {
    skip("this build renders into neither target");
  }
});

test("a continuous map's demanded frame wakes its signal and reads back", async () => {
  await using runtime = new Runtime();
  await using frames = new Signal();
  await using map = await runtime.createMap({
    initialExtent: EXTENT,
    mapMode: "continuous",
  });
  await map.setStyleJson(RED_STYLE);
  const target = stillTarget(64, 32);
  await using session = await attach(map, target, frames);
  await render(session, frames, 7n);
  const image = await readBack(session, target);
  assert.deepEqual(pixel(image, 0, 0), RED);
  // An offscreen or canvas session has no frames to acquire.
  throwsKind(() => session.acquireFrame(), "unsupported");
});

/** The size in pixels and scale factor of an exported frame's texture. */
function textureSize(
  session: RenderSession,
  frame: AcquiredFrame,
): [number, number, number] {
  const kind = session.getCapabilities().exportKind;
  switch (kind) {
    case "io-surface": {
      const surface = frame.getIoSurface();
      assert.notEqual(surface.surface, 0n);
      return [surface.width, surface.height, surface.scaleFactor];
    }
    case "opaque-fd": {
      const memory = frame.getOpaqueFd();
      assert.ok(memory.fd >= 0);
      return [memory.width, memory.height, memory.scaleFactor];
    }
    default:
      return assert.fail(`the ring exports ${kind}`);
  }
}

test("an exported ring lends its frames until a release or discard", async () => {
  await using runtime = new Runtime();
  await using frames = new Signal();
  await using map = await runtime.createMap({
    initialExtent: EXTENT,
    mapMode: "continuous",
  });
  await map.setStyleJson(RED_STYLE);
  // Without a device, the session renders on the first of the platform's
  // backends whose device exports one of the kinds: IOSurfaces on Apple's
  // platforms, and Vulkan memory elsewhere.
  let session: RenderSession;
  try {
    session = await attach(
      map,
      {
        kind: "exported-ring",
        logicalSize: { width: 64, height: 32 },
        textureCount: 3,
        exportKinds: GpuExportKinds.IO_SURFACE | GpuExportKinds.OPAQUE_FD,
        dmaBufFormats: [],
        androidHardwareBufferUsage: 0n,
      },
      frames,
    );
  } catch (error) {
    if (error instanceof MapLibreError && error.kind === "unsupported") {
      skip("no device here exports an IOSurface or opaque memory");
    }
    throw error;
  }
  await using _session = session;

  // Without producer sync kinds, a frame finishes before it's acquired.
  await render(session, frames, 1n);
  const first = session.acquireFrame();
  assert.ok(first !== undefined);
  assert.equal(first.getResult().token, 1n);
  assert.equal(first.getProducerSync().kind, "cpu-complete");
  const [width, height, scaleFactor] = textureSize(session, first);
  const size = renderTarget.computePhysicalSize({ ...EXTENT, scaleFactor });
  assert.deepEqual([width, height], [size.width, size.height]);
  // A view holds the frame, so a release fails and leaves it to release
  // again once the view ends.
  {
    using _view = first.viewBegin();
    throwsKind(() => {
      first.release(FINISHED);
    }, "busy");
  }
  first.release(FINISHED);
  throwsKind(() => first.getResult(), "invalid-state");

  // A discard ends the frame even while a view of it is open.
  await render(session, frames, 2n);
  const second = session.acquireFrame();
  assert.ok(second !== undefined);
  {
    using _view = second.viewBegin();
    second.discard();
    throwsKind(() => second.getResult(), "invalid-state");
  }
});

/** What the test uses of a WebGL2 context, which only a browser has. */
interface WebGl2 {
  readonly TEXTURE_2D: number;
  readonly RGBA8: number;
  readonly RGBA: number;
  readonly UNSIGNED_BYTE: number;
  readonly FRAMEBUFFER: number;
  readonly COLOR_ATTACHMENT0: number;
  createTexture(): object | null;
  bindTexture(target: number, texture: object | null): void;
  texStorage2D(
    target: number,
    levels: number,
    format: number,
    width: number,
    height: number,
  ): void;
  createFramebuffer(): object | null;
  bindFramebuffer(target: number, framebuffer: object | null): void;
  framebufferTexture2D(
    target: number,
    attachment: number,
    textarget: number,
    texture: object | null,
    level: number,
  ): void;
  readPixels(
    x: number,
    y: number,
    width: number,
    height: number,
    format: number,
    type: number,
    pixels: Uint8Array,
  ): void;
}

/** A browser's `OffscreenCanvas`, for its WebGL2 context. */
type Canvas = new (
  width: number,
  height: number,
) => { getContext(kind: "webgl2"): WebGl2 | null };

test("a borrowed ring of WebGL2 textures lends each frame's texture as the host's object", async () => {
  const Canvas = (globalThis as { OffscreenCanvas?: Canvas }).OffscreenCanvas;
  const gl =
    Canvas === undefined ? null : new Canvas(64, 32).getContext("webgl2");
  if (gl === null) {
    skip("this host has no WebGL2");
  }
  let device: GpuDevice;
  try {
    device = GpuDevice.wrapOpenGl({ kind: "web-gl", context: gl });
  } catch (error) {
    if (error instanceof MapLibreError && error.kind === "unsupported") {
      skip("this build doesn't render with WebGL2");
    }
    throw error;
  }
  const textures = [0, 1].map(() => {
    const texture = gl.createTexture();
    assert.ok(texture !== null);
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, 64, 32);
    return texture;
  });
  gl.bindTexture(gl.TEXTURE_2D, null);

  await using runtime = new Runtime();
  await using frames = new Signal();
  await using map = await runtime.createMap({
    initialExtent: EXTENT,
    mapMode: "continuous",
  });
  await map.setStyleJson(RED_STYLE);
  await using session = await map.attach(
    {
      kind: "web-gl-borrowed-textures",
      logicalSize: { width: 64, height: 32 },
      physicalWidth: 64,
      physicalHeight: 32,
      textures: textures.map((texture) => ({ texture })),
      depthTextures: [],
    },
    device,
    {
      driver: "core-worker",
      producerSyncKinds: 0,
      keepDepth: false,
      frameWake: frames,
    },
  );
  await render(session, frames, 1n);
  const frame = session.acquireFrame();
  assert.ok(frame !== undefined);
  const lent = frame.getWebGlTexture();
  assert.ok(
    textures.includes(lent.texture),
    "the texture is one of the ring's",
  );
  assert.equal(lent.texture, textures[lent.slot]);
  assert.equal(lent.target, gl.TEXTURE_2D);
  // The frame's texture holds the map, which the host reads in its context.
  const framebuffer = gl.createFramebuffer();
  gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
  gl.framebufferTexture2D(
    gl.FRAMEBUFFER,
    gl.COLOR_ATTACHMENT0,
    gl.TEXTURE_2D,
    lent.texture,
    0,
  );
  const pixels = new Uint8Array(4);
  gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  assert.deepEqual([...pixels], RED);
  frame.release(FINISHED);
});
