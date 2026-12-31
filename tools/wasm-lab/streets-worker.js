// Runs inside the browser ABI fixture's show() after attaching a WebGPU canvas.
// Explicit frame tokens keep the paced frames out of our measurements.
const snapshot = alloc(4096);
const update = alloc(256);
view().setUint32(update, 256, true);
view().setUint32(update + 8, 104, true);
view().setUint32(update + 12, 15, true);
async function move([lon, lat, zoom, bearing = 0, pitch = 0]) {
  for (const [offset, value] of [
    [16, lat],
    [24, lon],
    [72, zoom],
    [80, bearing],
    [88, pitch],
  ])
    view().setFloat64(update + offset, value, true);
  const moved = completion();
  check(
    wasm.mln_map_update_camera(map, update, moved.pointer, prepare()),
    "jump",
  );
  check(await moved.done, "camera");
}
const samples = [];
function frame() {
  const result = new Promise(
    (resolve, reject) => (settled = { resolve, reject }),
  );
  view().setUint32(demand + 4, 1, true);
  view().setBigUint64(demand + 8, ++token, true);
  demandFrame();
  view().setUint32(demand + 4, 0, true);
  view().setBigUint64(demand + 8, 0n, true);
  return result;
}
async function capture(name) {
  for (let stable = 0; stable < 4;) {
    const { repaint, generation } = await frame();
    view().setUint32(snapshot, 4096, true);
    check(wasm.mln_map_get_snapshot(map, snapshot, prepare()), "snapshot");
    const loaded = view().getUint8(snapshot + 16);
    const current = view().getBigUint64(snapshot + 32, true);
    if (frames > 50000) throw Error("did not settle: " + name);
    stable = loaded && !repaint && generation >= current ? stable + 1 : 0;
    if (frames % 200 === 0)
      log(name, frames, loaded, repaint, generation, current);
  }
  const elapsed = performance.now();
  const rgba = scratch.getImageData(0, 0, SIZE, SIZE).data;
  const colors = new Set(new Uint32Array(rgba.buffer)).size;
  if (colors < 100) throw Error("empty map: " + colors + " colors");
  log(name, Math.round(elapsed), "ms", colors, "colors", frames, "frames");
  samples.push({
    name,
    elapsed,
    colors,
    pixels: new Uint8Array(rgba.buffer).toBase64(),
  });
}
const { route, styles, training, benchmark, hold } = await (
  await fetch("/scenario.json")
).json();
async function setStyle(style) {
  const json = JSON.stringify(style);
  await glue.prepareStyle?.(wasm, json);
  const styled = completion();
  check(
    wasm.mln_map_set_style(
      map,
      jsonText(json.replaceAll("asset://", location.origin + "/assets/")),
      styled.pointer,
      prepare(),
    ),
    "set style",
  );
  check(await styled.done, "style");
}
await move(route[0]);
const timings = [];
const during = [];
async function moveWhileLoading() {
  await fetch("/held");
  try {
    let previous;
    for (const camera of route.slice(0, 3)) {
      await move(camera);
      const start = frames;
      for (;;) {
        const { generation } = await frame();
        view().setUint32(snapshot, 4096, true);
        check(
          wasm.mln_map_get_snapshot(map, snapshot, prepare()),
          "pending snapshot",
        );
        if (frames - start > 10000)
          throw Error("no street frame during download");
        if (generation < view().getBigUint64(snapshot + 32, true)) continue;
        const bytes = scratch.getImageData(0, 0, SIZE, SIZE).data;
        const colors = new Set(new Uint32Array(bytes.buffer)).size;
        if (colors < 500 || frames - start < 10) continue;
        const hash = new Uint8Array(
          await crypto.subtle.digest("SHA-256", bytes),
        ).toHex();
        if (previous === hash) continue;
        previous = hash;
        during.push({ camera, frames: frames - start, colors, hash });
        log("held", colors, "colors", frames - start, "frames");
        break;
      }
    }
  } finally {
    await fetch("/resume");
  }
}
for (const [name, style] of Object.entries(styles)) {
  await setStyle(style);
  if (hold && name === "faces") await moveWhileLoading();
  for (const [index, position] of route.entries()) {
    await move(position);
    await capture(name + index);
  }
  measuring = true;
  const rounds = benchmark ? 7 : 1,
    count = benchmark ? 500 : 60;
  for (let i = 0; i < (benchmark ? 100 : 12); i++) await frame();
  for (let round = 0; round < rounds; round++) {
    const start = performance.now();
    for (let i = 0; i < count; i++) await frame();
    timings.push((performance.now() - start) / count);
  }
  measuring = false;
  if (training) {
    const profiles = [
      profile(wasm),
      ...(await Promise.all(
        [...liveWorkers].map(async (worker) => {
          const { port1, port2 } = new MessageChannel();
          const response = new Promise(
            (resolve) => (port1.onmessage = (e) => resolve(e.data)),
          );
          worker.postMessage({ profile: port2 }, [port2]);
          const bytes = await response;
          port1.close();
          return bytes;
        }),
      )),
    ];
    await fetch("/profile/" + name, {
      method: "POST",
      body: new Blob(profiles),
    });
  }
  await fetch("/checkpoint/" + name);
}
postMessage({ ok: true, spawned, frames, timings, samples, during });
