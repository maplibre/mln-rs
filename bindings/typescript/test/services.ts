// A runtime's services: its resource provider and events, which are streams
// that a host answers and reads, and its rule tables, which rewrite its
// requests.

import assert from "node:assert/strict";
import { once } from "node:events";
import {
  createServer,
  type IncomingMessage,
  type ServerResponse,
} from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";

import {
  type OfflineRegionInfo,
  ResourceKinds,
  type ResourceResponse,
  type RuntimeEvent,
  Runtime,
  RuntimeEvents,
  UrlMatchFlags,
} from "../src/node.ts";
import { rejectsKind, test } from "./harness.ts";
import { directory, EMPTY_STYLE } from "./support.ts";

const STYLE_URL = "test://style.json";
const ROUTES = [{ kinds: 0, flags: UrlMatchFlags.GLOB, url: "test://**" }];

const STYLE_RESPONSE: ResourceResponse = {
  status: "ok",
  errorReason: "other",
  bytes: new TextEncoder().encode(JSON.stringify(EMPTY_STYLE)),
  mustRevalidate: false,
  noStore: false,
};

/**
 * Starts the download of an offline region of the style, which requests the
 * style first, and observes its status.
 */
async function startDownload(runtime: Runtime): Promise<OfflineRegionInfo> {
  const region = await runtime.createOfflineRegion(
    {
      kind: "tile-pyramid",
      styleUrl: STYLE_URL,
      bounds: {
        southwest: { latitude: -10, longitude: -10 },
        northeast: { latitude: 10, longitude: 10 },
      },
      minZoom: 0,
      maxZoom: 0,
      pixelRatio: 1,
      includeIdeographs: false,
    },
    new Uint8Array(),
  );
  await runtime.setOfflineRegionObserved(
    region.id,
    RuntimeEvents.OFFLINE_REGION_STATUS_CHANGED,
  );
  await runtime.setOfflineRegionDownloadState(region.id, "active");
  return region;
}

test("a provider serves a download that events report", async () => {
  await using runtime = new Runtime({
    cachePath: join(directory(), "cache.db"),
  });
  await using events = runtime.events();
  await using requests = runtime.resourceRequests({ routes: ROUTES });
  const region = await startDownload(runtime);

  const requested = await requests.next();
  assert.equal(requested.done, false);
  assert.equal(requested.value.info.requestedUrl, STYLE_URL);
  assert.equal(requested.value.info.kind, "style");
  requested.value.request.complete(STYLE_RESPONSE);

  let complete: RuntimeEvent | undefined;
  for await (const event of events) {
    const payload = event.payload;
    if (
      payload.kind === "offline-region-status" &&
      payload.regionId === region.id &&
      payload.status.complete
    ) {
      complete = event;
      break;
    }
  }
  assert.equal(complete?.eventType, "offline-region-status-changed");
  assert.equal(complete.source, undefined);
  assert.equal(complete.generation, 0n);
});

test("ending a replaced provider keeps its replacement", async () => {
  await using runtime = new Runtime({
    cachePath: join(directory(), "cache.db"),
  });
  const first = runtime.resourceRequests({ routes: ROUTES });
  await using second = runtime.resourceRequests({ routes: ROUTES });
  await first.return();
  await startDownload(runtime);
  const requested = await second.next();
  assert.equal(requested.value?.info.requestedUrl, STYLE_URL);
  requested.value?.request.complete(STYLE_RESPONSE);
});

test("rule tables rewrite a request's URL and add its headers", async () => {
  const server = createServer();
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const { port } = server.address() as AddressInfo;
  try {
    await using runtime = new Runtime();
    await using map = await runtime.createMap({
      initialExtent: { width: 64, height: 64, scaleFactor: 1 },
      mapMode: "static",
    });
    await runtime.setResourceTransform({
      rules: [
        {
          kinds: ResourceKinds.STYLE,
          flags: UrlMatchFlags.GLOB,
          url: "http://127.0.0.1*/**",
          parameters: [{ name: "key", value: "a b" }],
        },
      ],
    });
    await runtime.setHttpHeaderTransform({
      rules: [
        {
          kinds: ResourceKinds.ALL,
          flags: UrlMatchFlags.GLOB,
          url: "http://127.0.0.1*/**",
          headers: [{ name: "X-Test", value: "yes" }],
        },
      ],
    });
    const request = once(server, "request") as Promise<
      [IncomingMessage, ServerResponse]
    >;
    const loaded = map.setStyleUrl(`http://127.0.0.1:${port}/style.json`);
    const [message, response] = await request;
    const url = new URL(message.url ?? "", `http://127.0.0.1:${port}`);
    assert.equal(url.pathname, "/style.json");
    assert.deepEqual(Object.fromEntries(url.searchParams), { key: "a b" });
    assert.equal(message.headers["x-test"], "yes");
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify(EMPTY_STYLE));
    await loaded;
    await runtime.clearResourceTransform();
    await runtime.clearHttpHeaderTransform();
  } finally {
    server.closeAllConnections();
    server.close();
  }
});

test("a rule that the library refuses rejects its command", async () => {
  await using runtime = new Runtime();
  await rejectsKind(
    runtime.setResourceTransform({
      rules: [
        {
          kinds: 1 << 20,
          flags: UrlMatchFlags.GLOB,
          url: "test://**",
          parameters: [],
        },
      ],
    }),
    "invalid-argument",
  );
});
