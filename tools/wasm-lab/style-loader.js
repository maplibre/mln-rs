// Included in the experimental package's index.js. The manifest is generated
// against one exact primary. Never cache a secondary across different builds.
const linked = new Map();
const workers = new Set();
let queue = Promise.resolve();
function newTileWorker() {
  const worker = new Worker(new URL("./tile_worker.js", import.meta.url), {
    type: "module",
  });
  workers.add(worker);
  const terminate = worker.terminate.bind(worker);
  worker.terminate = () => {
    workers.delete(worker);
    terminate();
  };
  for (const module of linked.values()) worker.postMessage({ preload: module });
  return worker;
}
async function link(primary, name) {
  if (linked.has(name)) return;
  const module = await WebAssembly.compileStreaming(
    fetch(new URL(name + ".wasm", import.meta.url)),
  );
  await WebAssembly.instantiate(module, { primary });
  linked.set(name, module);
  await Promise.all(
    [...workers].map(
      (worker) =>
        new Promise((resolve, reject) => {
          const { port1, port2 } = new MessageChannel();
          const timer = setTimeout(() => done("worker link timeout"), 10000);
          function done(error) {
            clearTimeout(timer);
            port1.close();
            if (error) reject(Error(error));
            else resolve();
          }
          port1.onmessage = (event) => done(event.data);
          worker.postMessage({ moduleToLink: module, port: port2 }, [port2]);
        }),
    ),
  );
}
// Preflight BEFORE submitting an immutable style to the synchronous ABI.
// A failed link poisons the queue. The host must discard this instance.
export function prepareStyle(primary, json) {
  return (queue = queue.then(async () => {
    const digest = await crypto.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(json),
    );
    const key = new Uint8Array(digest).toHex();
    for (const name of plans[key] ?? plans.other) await link(primary, name);
  }));
}
