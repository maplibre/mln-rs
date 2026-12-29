import {
  AcquiredFrameHandle,
  RegistryBuilderHandle,
  GpuTextureHandle,
  serviceDriverWork,
  status as codes,
} from "./api.js";
import { mlnWebObjectGet, mlnWebObjectInsert } from "./raw/index.js";
import { u64 } from "./wire.js";

RegistryBuilderHandle.prototype.loadModule = function (
  module,
  config = new Uint8Array(),
) {
  const key = mlnWebObjectInsert(module);
  try {
    this.loadPlugin({ module: { kind: "web", value: key }, config });
  } finally {
    this.rpc.releaseObject(key);
  }
};

Object.assign(AcquiredFrameHandle.prototype, {
  withTexture(use) {
    return this.rpc.withView(this.id, "frame", use);
  },
  withProducerSync(use) {
    return this.rpc.withView(this.id, "sync", () => use(this.producerSync()));
  },
});
GpuTextureHandle.prototype.withInfo = function (kind, use) {
  if (kind !== "webGl" && kind !== "webGpu")
    throw new TypeError("Unknown texture kind");
  return this.rpc.withView(this.id, kind, use);
};

// The Wasm object table owns the wake through detach. Only the map should
// keep the application callback (which can itself capture the map) alive.
function weakWake(ref) {
  return function wake() {
    const callback = ref.deref()?.get(wake);
    if (callback) queueMicrotask(callback);
  };
}

function mapWake(owner, callback) {
  if (callback === undefined) return undefined;
  if (typeof callback !== "function")
    throw new TypeError("Expected a wake callback");
  const wakes = (owner.wakes ??= new WeakMap());
  const wake = weakWake(new WeakRef(wakes));
  wakes.set(wake, callback);
  return wake;
}

export function createGraphics(
  wasm,
  diagnostic,
  check,
  u32,
  isClosed,
  assertAvailable,
) {
  function driverWake(client, handle) {
    // A caller-driven session can have work left after release has
    // consumed the owner. Service it with the original receiver.
    const service = () => {
      if (isClosed()) return;
      try {
        serviceDriverWork(client, handle);
      } catch (error) {
        // A queued wake can outlive its attachment.
        if (error.status !== codes.invalidState) throw error;
      }
    };
    return () => queueMicrotask(service);
  }

  function prepareCanvas(graphics, client, handle) {
    const registrations = [];
    let descriptor = 0;
    const objects = [];
    const arrays = [];
    function lend(object) {
      if (!object) throw new TypeError("Missing graphics object");
      const key = mlnWebObjectInsert(object);
      objects.push(key);
      return key;
    }
    function lendTextures(textures) {
      if (!textures.length) return 0;
      const ids = textures.map(lend);
      const ptr = wasm.mln_web_alloc(ids.length * 4, 4) >>> 0;
      if (!ptr) throw new Error("Failed to allocate texture keys");
      arrays.push([ptr, ids.length * 4]);
      new Uint32Array(wasm.memory.buffer, ptr, ids.length).set(ids);
      return ptr;
    }
    function close(accepted = false) {
      if (descriptor)
        wasm.mln_web_free(descriptor, wasm.mln_web_canvas_size(), 8);
      for (const [ptr, size] of arrays) wasm.mln_web_free(ptr, size, 4);
      for (const key of objects) wasm.mln_web_object_release(key);
      if (!accepted)
        for (const key of registrations) wasm.mln_web_object_release(key);
    }
    try {
      const { canvasTarget: target, attach } = graphics;
      const driver = attach?.driver ?? "core";
      if (driver !== "core" && driver !== "caller")
        throw new TypeError("Unknown graphics driver");
      if (attach?.onDriverWork !== undefined && driver !== "caller")
        throw new TypeError("A driver wake requires the caller driver");
      const register = (callback) => {
        if (callback === undefined) return 0;
        const key = mlnWebObjectInsert(callback);
        registrations.push(key);
        return key;
      };
      descriptor = wasm.mln_web_alloc(wasm.mln_web_canvas_size(), 8) >>> 0;
      if (!descriptor) throw new Error("Failed to allocate canvas descriptor");
      let format = 0;
      let formatSize = 0;
      if (target.format !== undefined) {
        if (typeof target.format !== "string")
          throw new TypeError("Expected a texture format");
        const bytes = new TextEncoder().encode(target.format);
        formatSize = bytes.length;
        if (formatSize) {
          format = wasm.mln_web_alloc(formatSize, 4) >>> 0;
          if (!format) throw new Error("Failed to allocate format");
          arrays.push([format, formatSize]);
          new Uint8Array(wasm.memory.buffer, format, formatSize).set(bytes);
        }
      }
      const textures = target.textures ?? [];
      const depth = target.depthTextures ?? [];
      const offscreen = target.offscreen === true;
      const canvas =
        offscreen || "textures" in target ? 0 : lend(target.canvas);
      check(
        wasm.mln_web_canvas_input(
          descriptor,
          offscreen,
          canvas,
          format,
          formatSize,
          u32(target.width),
          u32(target.height),
          u32(target.physicalWidth ?? target.width),
          u32(target.physicalHeight ?? target.height),
          lendTextures(textures),
          u32(textures.length),
          lendTextures(depth),
          u32(depth.length),
          attach !== undefined,
          u32(attach?.producerSyncKinds ?? 0),
          attach?.keepDepth ?? false,
          register(mapWake(graphics.owner, attach?.onFrame)),
          register(mapWake(graphics.owner, attach?.onRedraw)),
          register(
            driver === "caller"
              ? (mapWake(graphics.owner, attach.onDriverWork) ??
                  driverWake(client, handle))
              : undefined,
          ),
          diagnostic,
        ),
      );

      return { descriptor, close };
    } catch (error) {
      close();
      throw error;
    }
  }
  function graphics(target, attach, owner) {
    if ("target" in target) {
      if (
        attach?.producerSyncKinds ||
        attach?.keepDepth ||
        attach?.onFrame ||
        attach?.onRedraw ||
        attach?.onDriverWork ||
        attach?.driver ||
        (!attach && target.options)
      )
        throw new TypeError(
          "Native descriptors carry their own attach options",
        );
      return target;
    }
    return { canvasTarget: target, attach, owner };
  }

  function withView(id, kind, use) {
    assertAvailable();
    const frame = kind === "frame" || kind === "sync";
    if (!frame && kind !== "webGl" && kind !== "webGpu")
      throw new TypeError("Unknown texture kind");
    const begin = frame
      ? wasm.mln_acquired_frame_view_begin
      : wasm.mln_gpu_texture_view_begin;
    const end = frame
      ? wasm.mln_acquired_frame_view_end
      : wasm.mln_gpu_texture_view_end;
    // The scope pointer is independent of the scratch buffer a nested call can reuse.
    const ptr = wasm.mln_web_alloc(72, 8) >>> 0;
    if (!ptr) throw new Error("Failed to allocate texture view");
    let scope = 0;
    let view;
    try {
      check(begin(id, ptr + 64, diagnostic));
      view = new DataView(wasm.memory.buffer);
      scope = view.getUint32(ptr + 64, true);
      const visit = (...args) => {
        const result = use(...args);
        if (typeof result?.then === "function")
          throw new TypeError("A texture view requires a synchronous callback");
        return result;
      };
      if (kind === "sync") return visit();
      view.setUint32(ptr, 64, true);
      const get = frame
        ? wasm.mln_acquired_frame_get_texture
        : wasm.mln_gpu_texture_get_info;
      check(get(id, frame ? 4 : kind === "webGl" ? 5 : 6, ptr, diagnostic));
      view = new DataView(wasm.memory.buffer);
      const texture = mlnWebObjectGet(view.getUint32(ptr + 8, true));
      const guard = (value) => {
        if (!scope) throw new Error("Texture view expired");
        return value;
      };
      if (!frame)
        return visit({
          get texture() {
            return guard(texture);
          },
        });
      const depth = view.getUint32(ptr + 16, true);
      return visit({
        get texture() {
          return guard(texture);
        },
        target: view.getUint32(ptr + 12, true),
        get depthTexture() {
          return guard(depth) ? mlnWebObjectGet(depth) : null;
        },
      });
    } finally {
      if (scope) end(scope);
      scope = 0;
      wasm.mln_web_free(ptr, 72, 8);
    }
  }

  function createHandle(object, call) {
    assertAvailable();
    const ptr = wasm.mln_web_alloc(8, 8) >>> 0;
    if (!ptr) throw new Error("Failed to allocate handle storage");
    new DataView(wasm.memory.buffer).setBigUint64(ptr, 0n, true);
    let key = 0;
    try {
      if (object) key = mlnWebObjectInsert(object);
      check(call(key, ptr, diagnostic));
      return new DataView(wasm.memory.buffer).getBigUint64(ptr, true);
    } finally {
      if (key) wasm.mln_web_object_release(key);
      wasm.mln_web_free(ptr, 8, 8);
    }
  }

  const deviceMethods = {
    wrapGpuDevice(descriptor) {
      const gpu = "webGpu" in descriptor;
      const object = gpu ? descriptor.webGpu : descriptor.webGl;
      if (!object) throw new TypeError("Missing device or context");
      return this.adoptGpuDevice(
        createHandle(object, (key, ptr, diag) =>
          wasm.mln_web_wrap_device(gpu, key, ptr, diag),
        ),
      );
    },
    importGpuImage(descriptor, sync = "cpuComplete") {
      if (sync !== "cpuComplete" && sync !== "queueOrder")
        throw new TypeError("Unknown synchronization mode");
      const gpu = "webGpu" in descriptor;
      const owned = "texture" in descriptor;
      const texture = owned ? u64(descriptor.texture) : 0n;
      const object = gpu ? descriptor.webGpu : descriptor.webGl;
      const device = gpu ? u64(descriptor.device) : 0n;
      if (owned ? !texture : !object || (gpu && !device))
        throw new TypeError("Missing texture or device");
      return this.adoptGpuImage(
        createHandle(object, (key, ptr, diag) =>
          wasm.mln_web_import_image(
            texture,
            device,
            key,
            gpu || owned ? 0 : u32(descriptor.width),
            gpu || owned ? 0 : u32(descriptor.height),
            sync === "queueOrder",
            ptr,
            diag,
          ),
        ),
      );
    },
  };
  return {
    graphics,
    prepareCanvas,
    withView,
    deviceMethods,
    releaseObject: wasm.mln_web_object_release,
  };
}
