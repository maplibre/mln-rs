// Spliced into the browser package after the generated bindings. One promise
// per capability, including concurrent requests from different maps.
const pending = new Map(),
  installed = new Map(),
  active = new Set();
function newTileWorker() {
  const worker = new Worker(new URL("./tile_worker.js", import.meta.url), {
    type: "module",
  });
  const stop = worker.terminate.bind(worker);
  const waiting = new Set();
  const record = { worker, waiting };
  active.add(record);
  worker.terminate = () => {
    active.delete(record);
    for (const finish of waiting) finish();
    stop();
  };
  for (const [id, module] of installed)
    worker.postMessage({ preload: { id, module } });
  return worker;
}
function attach({ worker, waiting }, id, module) {
  return new Promise((resolve, reject) => {
    const { port1, port2 } = new MessageChannel();
    const timer = setTimeout(() => finish("worker link timeout"), 10000);
    function finish(error) {
      waiting.delete(finish);
      clearTimeout(timer);
      port1.close();
      if (error) reject(Error(error));
      else resolve();
    }
    waiting.add(finish);
    port1.onmessage = (event) => finish(event.data);
    worker.postMessage({ extension: { id, module }, port: port2 }, [port2]);
  });
}
async function install(primary, id) {
  const file = { 1: "faces", 2: "mlt", 4: "geojson" }[id];
  if (!file) throw Error("unknown capability");
  let module;
  try {
    const response = await fetch(new URL(file + ".wasm", import.meta.url), {
      integrity: integrity[file],
    });
    if (!response.ok) throw Error("could not load " + file);
    module = await WebAssembly.compileStreaming(response);
  } catch (error) {
    // Retries are safe before any instance has been modified. A partial link
    // instead leaves the capability unavailable for the rest of this session.
    pending.delete(id);
    throw error;
  }
  await WebAssembly.instantiate(module, { primary });
  // Workers created during the acknowledgements get this module on startup.
  installed.set(id, module);
  await Promise.all(Array.from(active, (record) => attach(record, id, module)));
  bindings.mlnCapabilityLinked(id);
}
function ensure(primary, id) {
  if (!pending.has(id)) pending.set(id, install(primary, id));
  return pending.get(id);
}
