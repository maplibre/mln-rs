declare const brand: unique symbol;
export type HandleId<Kind extends string> = bigint & { readonly [brand]: Kind };
export interface Owner<Kind extends string> {
  readonly id: HandleId<Kind>;
  readonly disposed: boolean;
  /** True once a submission has accepted this owner as a transferred input, even if completion fails. */
  readonly transferred: boolean;
  dispose(): void;
  [Symbol.dispose](): void;
  [Symbol.asyncDispose](): Promise<void>;
}
export interface RegistryBuilderHandle {
  loadModule(module: WebAssembly.Module, config?: Uint8Array): void;
}
export interface CanvasTarget {
  /** WebGPU canvas texture format. */
  format?: string;
  canvas:
    | OffscreenCanvas
    | (typeof globalThis extends { HTMLCanvasElement: { prototype: infer T } }
        ? T
        : never);
  width: number;
  height: number;
}
/** Borrowed wasm32 addresses of an initialized render target and its attach options. */
export interface NativeTarget {
  target: number;
  options?: number;
}
export interface WebGLRing {
  width: number;
  height: number;
  physicalWidth?: number;
  physicalHeight?: number;
  textures: readonly WebGLTexture[];
  depthTextures?: readonly WebGLTexture[];
}
/** WebGL readback target. Use the core driver and resize it in place. */
export interface OffscreenTarget {
  offscreen: true;
  width: number;
  height: number;
}
export type PresentationTarget = NativeTarget | CanvasTarget | WebGLRing;
export type RenderSurface = PresentationTarget | OffscreenTarget;
export interface AttachOptions {
  producerSyncKinds?: number;
  keepDepth?: boolean;
  device?: HandleId<"GpuDevice">;
  onFrame?: () => void;
  onRedraw?: () => void;
  /** Caller-driven work runs on this thread through teardown. */
  driver?: "core" | "caller";
  /** With the caller driver, schedule serviceDriverWork yourself on each wake, including during release. */
  onDriverWork?: () => void;
}
export type WebGpuTexture = typeof globalThis extends {
  GPUTexture: { prototype: infer T };
}
  ? T
  : object;
export interface WebGLFrame {
  readonly texture: WebGLTexture;
  readonly target: number;
  readonly depthTexture: WebGLTexture | null;
}
export type NoticeHandler<K extends Notice["kind"]> = (
  value: Extract<Notice, { kind: K }>["value"],
  payload?: Uint8Array,
) => void;
export type WebGpuDevice = typeof globalThis extends {
  GPUDevice: { prototype: infer T };
}
  ? T
  : object;
export type DeviceDescriptor =
  | { webGl: WebGL2RenderingContext }
  | { webGpu: WebGpuDevice };
export type ImageDescriptor =
  /** The imported image retains the texture independently of its handle. */
  | { texture: HandleId<"GpuTexture"> }
  | { webGl: WebGLTexture; width: number; height: number }
  | { webGpu: WebGpuTexture; device: HandleId<"GpuDevice"> };
export interface AcquiredFrameHandle {
  withTexture<T>(use: (view: WebGLFrame) => T): T;
  withProducerSync<T>(use: (sync: GpuSync) => T): T;
}
export interface GpuTextureHandle {
  withInfo<T>(
    kind: "webGl",
    use: (view: { readonly texture: WebGLTexture }) => T,
  ): T;
  withInfo<T>(
    kind: "webGpu",
    use: (view: { readonly texture: WebGpuTexture }) => T,
  ): T;
}
export interface ClientLifetime {
  wrapGpuDevice(descriptor: DeviceDescriptor): GpuDeviceHandle;
  importGpuImage(
    descriptor: ImageDescriptor,
    sync?: ConsumerCompletion,
  ): GpuImageHandle;
  /** Register a handler for one notice kind. It takes precedence over onNotice. */
  on<K extends Notice["kind"]>(kind: K, handler: NoticeHandler<K>): () => void;
  onNotice?: (notice: Notice, payload?: Uint8Array) => void;
  close(): void;
  [Symbol.dispose](): void;
}
