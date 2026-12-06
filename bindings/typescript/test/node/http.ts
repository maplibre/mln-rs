// Rule tables against a server of the suite's own, which sees the requests
// that the library sends.

import { once } from "node:events";
import {
  createServer,
  type IncomingMessage,
  type ServerResponse,
} from "node:http";
import type { AddressInfo } from "node:net";

import { ResourceKinds, Runtime, UrlMatchFlags } from "../../src/index.ts";
import * as assert from "../assert.ts";
import { test } from "../harness.ts";
import { EMPTY_STYLE } from "../support.ts";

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
