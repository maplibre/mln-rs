// Added to a scratch copy of check.mjs. Keep real PMTiles range requests.
import { writeFileSync, createReadStream } from "node:fs";
import { stat } from "node:fs/promises";
const requests = [];
const resources = {};
const checkpoints = {};
const requested = Promise.withResolvers(),
  release = Promise.withResolvers();
let freeAt = 0;
async function sceneRequest(request, response, url) {
  const key = decodeURIComponent(url.pathname);
  if (key === "/held") {
    await requested.promise;
    response.end();
    return true;
  }
  if (key === "/resume") {
    release.resolve();
    response.end();
    return true;
  }
  if (key.startsWith("/assets/")) {
    const root = path.resolve(process.env.ASSETS);
    const file = path.resolve(root, key.slice(8));
    if (!file.startsWith(root + path.sep)) throw Error("outside fixture");
    const { size } = await stat(file);
    const range = request.headers.range;
    const match = range && /^bytes=(\d+)-(\d*)$/.exec(range);
    if (range && !match) throw Error("bad range " + range);
    const start = match ? Number(match[1]) : 0,
      end = match?.[2] ? Math.min(Number(match[2]), size - 1) : size - 1;
    if (end < start) throw Error("invalid range");
    const ext = path.extname(file);
    resources[ext] = (resources[ext] ?? 0) + 1;
    response.writeHead(match ? 206 : 200, {
      "accept-ranges": "bytes",
      "content-length": end - start + 1,
      ...(match
        ? { "content-range": "bytes " + start + "-" + end + "/" + size }
        : {}),
      "content-type": ext === ".png" ? "image/png" : "application/octet-stream",
    });
    createReadStream(file, { start, end }).pipe(response);
    return true;
  }
  if (key.startsWith("/profile/") && /^\w+$/.test(key.slice(9))) {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    writeFileSync(
      path.join(here, key.slice(9) + ".profiles"),
      Buffer.concat(chunks),
    );
    response.end();
    return true;
  }
  if (key.startsWith("/checkpoint/")) {
    checkpoints[key.slice(12)] = {
      requests: [...requests],
      resources: { ...resources },
    };
    response.end();
    return true;
  }
  if (key.endsWith(".wasm")) {
    requests.push(path.basename(key));
    if (process.env.HOLD && key === "/pkg/faces.wasm") {
      requested.resolve();
      await release.promise;
    }
    if (process.env.SLOW_WASM) {
      const br = await readFile(path.join(pkg, path.basename(key) + ".br"));
      response.writeHead(200, {
        "content-type": "application/wasm",
        "content-encoding": "br",
        "content-length": br.length,
      });
      freeAt = Math.max(freeAt, performance.now());
      for (let offset = 0; offset < br.length; offset += 4096) {
        const chunk = br.subarray(offset, offset + 4096);
        freeAt += chunk.length / 125;
        await new Promise((resolve) =>
          setTimeout(resolve, Math.max(0, freeAt - performance.now())),
        );
        if (response.destroyed) return true;
        response.write(chunk);
      }
      response.end();
      return true;
    }
  }
  return false;
}
function saveResult(result) {
  if (!result?.ok) return;
  for (const sample of result.samples) {
    writeFileSync(
      path.join(here, sample.name + ".rgba"),
      Buffer.from(sample.pixels, "base64"),
    );
    delete sample.pixels;
  }
  result.checkpoints = checkpoints;
  writeFileSync(
    path.join(here, "result.json"),
    JSON.stringify(result, null, 2),
  );
}
