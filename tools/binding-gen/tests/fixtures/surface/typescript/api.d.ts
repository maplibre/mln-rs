// The public API of mln-rs's TypeScript binding: the declarations of the `@maplibre/native` package, which
// tools/binding-gen generates from ffi/runtime/api.json and the package's handwritten entries
// (`mise run generate:bindings`). Do not edit.

// ---- errors ----

/**
 * What kind of error a call, its promise or a stream failed with, which a
 * {@link MapLibreError} names:
 *
 * - `"invalid-argument"`: An argument is invalid, such as malformed JSON or a
 *   value out of range.
 * - `"invalid-state"`: The call doesn't fit the current state, such as adding a
 *   layer to a style that hasn't loaded.
 * - `"wrong-thread"`: A thread-bound method was called from another thread than
 *   the one that its object belongs to.
 * - `"unsupported"`: The platform, the build or the render target lacks the
 *   feature.
 * - `"failed"`: The library or the platform hit an error, such as a malformed
 *   tile or a failed graphics driver call.
 * - `"cancelled"`: The work stopped before it finished, such as when its owner
 *   went away.
 * - `"busy"`: Another call is still using the same object.
 * - `"target-lost"`: The render target can't be drawn to anymore.
 * - `"not-found"`: Nothing has the given ID.
 * - `"already-exists"`: Something already has the given ID.
 * - `"stream-overflow"`: A stream that can't drop items held as many as it can,
 *   because its consumer fell behind, which ended the stream.
 */
export type ErrorKind =
  | "invalid-argument"
  | "invalid-state"
  | "wrong-thread"
  | "unsupported"
  | "failed"
  | "cancelled"
  | "busy"
  | "target-lost"
  | "not-found"
  | "already-exists"
  | "stream-overflow";

/**
 * An error of the library, or of a value that it can't take, with its
 * {@link ErrorKind}.
 */
export declare class MapLibreError extends Error {
  /** What kind of error it is. */
  readonly kind: ErrorKind;
  constructor(message: string, kind: ErrorKind, options?: ErrorOptions);
}

// ---- logging ----

// Log messages from the library.

/** The most messages that wait for a {@link log.messages | log}. */
export declare const MAX_QUEUED_MESSAGES = 1024;

/**
 * The severity of a log message.
 *
 * - `"info"`
 * - `"warning"`
 * - `"error"`
 */
export type LogSeverity = "info" | "warning" | "error";

/**
 * A set of {@link LogSeverity} values.
 *
 * {@link LogSeverities}'s values name each bit.
 */
export type LogSeverities = number;

/** The named bits of {@link LogSeverities}, and named sets of them. */
export declare const LogSeverities: {
  readonly INFO: 0x2;
  readonly WARNING: 0x4;
  readonly ERROR: 0x8;
  /** The severities that {@link log.messages} logs on a background thread. */
  readonly DEFAULT: 0x6;
  readonly ALL: 0xe;
};

/** A log message, as a {@link log.messages | log}'s stream yields it. */
export interface LogMessage {
  /** How severe the message is. */
  readonly severity: LogSeverity;
  /** The code of the event that the message reports, if it has one. */
  readonly code?: bigint;
  readonly message: string;
}

/** A log handler, for {@link log.messages}. */
export interface LogHandler {
  /**
   * The severities that also go to the platform's log; none sends {@link
   * LogSeverities.ALL} nowhere else.
   */
  readonly platformSeverities: LogSeverities;
}

/** The functions of the logging module. */
export declare const log: {
  /**
   * Sends log messages to a handler.
   *
   * Returns a {@link Stream} of {@link LogMessage} items, which ends when the
   * library stops sending them, as when another call takes its place.
   *
   * Ending the stream, as a `break` out of its loop or its disposal does, calls
   * {@link log.reset} unless the stream ended already.
   *
   * At most 1024 items wait: a full stream drops the oldest, and counts it in
   * {@link Stream.dropped}.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when
   *   {@link LogHandler.platformSeverities} names unknown bits.
   */
  messages(handler: LogHandler): Stream<LogMessage>;

  /**
   * Stops logging; {@link log.reset} is this one, and {@link runtime.reset}
   * another.
   */
  reset(): void;
};

// ---- runtime ----

// Runtimes.

/** The most zoom levels that {@link ZoomLevels} holds. */
export declare const MAX_ZOOM_LEVELS = 8;

/** What a runtime reports about itself. */
export interface RuntimeInfo {
  readonly mapCount: number;
  readonly cachePath?: string;
  /** The runtime's cache database, as it is on disk. */
  readonly snapshot: Uint8Array;
}

/** An offline region of a runtime's cache database. */
export interface Region {
  readonly id: bigint;
  readonly name: string;
}

/** The regions that one download fetched. */
export interface RegionBatch {
  readonly regions: readonly Region[];
}

/**
 * The zoom levels that a runtime downloads, at most {@link MAX_ZOOM_LEVELS}.
 */
export interface ZoomLevels {
  readonly levels: readonly number[];
}

/**
 * A maintenance action on a runtime's cache database.
 *
 * - `"clear"`: Deletes the ambient cache.
 * - `"reset"`
 */
export type CacheDatabaseOperation = "clear" | "reset";

/** A registry of plugins. */
export declare class Registry {
  /** A registry comes only from the library. */
  private constructor();

  /**
   * Loads the plugins at `path`, which the registry holds once it's ready.
   *
   * Resolves with the registry once it's ready.
   */
  static load(path: string): Promise<Registry>;
}

/**
 * A view of a runtime's cache database, which stays open while the view lives.
 */
export declare class CacheView implements Disposable {
  /** A cache view comes only from the library. */
  private constructor();

  /**
   * Ends the cache view now, rather than once it's collected. A later call on
   * it throws a {@link MapLibreError} with kind "invalid-state", and closing it
   * again does nothing.
   */
  close(): void;

  /** Ends the cache view, as {@link CacheView.close} does. */
  [Symbol.dispose](): void;
}

/** A runtime, which owns maps and their resources. */
export declare class Runtime implements AsyncDisposable {
  /** Creates a runtime. */
  constructor(options?: RuntimeOptions);

  /**
   * Releases the runtime once its maps are gone.
   *
   * @throws {@link MapLibreError} with kind "invalid-state" when the runtime
   *   still has maps.
   */
  release(): Promise<void>;

  /** Releases the runtime in the background. */
  dispose(): void;

  /**
   * Runs a {@link CacheDatabaseOperation} on the runtime's database.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "unsupported" when the runtime has
   *   no {@link RuntimeOptions.cachePath}.
   */
  runCacheDatabaseOperation(
    operation: CacheDatabaseOperation,
    { signal }?: Abortable,
  ): Promise<void>;

  /**
   * Measures the runtime's cache database, in bytes.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  getCacheSize({ signal }?: Abortable): Promise<bigint>;

  /**
   * Reads the runtime's {@link RuntimeInfo | info}; see {@link
   * Runtime.dispose}.
   */
  getInfo(): RuntimeInfo;

  /**
   * Reads the runtime's info once its pending commands have run.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   *
   * @throws {@link MapLibreError} with kind "cancelled" when the runtime is
   *   released first.
   */
  readInfo({ signal }?: Abortable): Promise<RuntimeInfo>;

  /**
   * Replaces the runtime's cache database with a {@link RuntimeInfo.snapshot}.
   */
  restore(snapshot: Uint8Array): void;

  /** Names the runtime in its log messages, and shares `registry`'s plugins. */
  setLabel(label: string, registry: Registry): void;

  /**
   * Hands the runtime's maps to `other` and releases the runtime.
   *
   * The call consumes the runtime: a later call on it throws a {@link
   * MapLibreError} with kind "invalid-state".
   *
   * @param other - The call consumes it: a later call on it throws a
   *   {@link MapLibreError} with kind "invalid-state".
   */
  mergeInto(other: Runtime): void;

  /** Opens a {@link CacheView | view} of the runtime's cache database. */
  beginCacheView(): CacheView;

  /**
   * Takes over `registry`'s plugins, if there is one.
   *
   * @param registry - The call consumes it: a later call on it throws a
   *   {@link MapLibreError} with kind "invalid-state".
   */
  take(registry?: Registry): void;

  /** Creates a map on `surface`, a union of another module. */
  createMap(surface: Surface): Map;

  /**
   * Filters the runtime's requests.
   *
   * @param rules - The hosts that requests may go to, which decide for a
   *   `request filter` where a host's own code can't.
   */
  setRequestFilter(rules: RequestRules): void;

  /**
   * Creates work as {@link HostWork} does, whose requests a filter checks until
   * the work ends.
   *
   * @param rules - The hosts that requests may go to, which decide for a
   *   `request filter` where a host's own code can't.
   * @throws {@link MapLibreError} with kind "invalid-argument" when `services`
   *   is the largest count, which no service can count past.
   */
  createWork(services: number, rules: RequestRules): HostWork;

  /**
   * Adds headers to the runtime's requests.
   *
   * @param rules - The headers that every request gets, which decide for a
   *   {@link Runtime.setHeaderSource | header source} where a host's own code
   *   can't.
   */
  setHeaderSource(rules: HeaderRules): void;

  /** Prefetches tiles as {@link PrefetchOptions} say. */
  prefetch(options?: PrefetchOptions): void;

  /** Watches the runtime's cache as {@link WatchOptions} say. */
  watch(options?: WatchOptions): void;

  /**
   * Rewrites the URLs of the runtime's requests.
   *
   * @param rules - The rules that rewrite URLs, which decide for a
   *   {@link Runtime.setUrlRewriter | URL rewriter} where a host's own code
   *   can't: the first rule whose prefix a URL starts with adds its parameters,
   *   and a URL that no rule matches keeps its URL.
   */
  setUrlRewriter(rules: RewriteRules): void;

  /**
   * Asks about each of the runtime's requests.
   *
   * Returns a {@link Stream} of {@link RequestAsked} items, which ends when the
   * library stops sending them, as when another call takes its place.
   *
   * At most 16 items wait: a full stream drops the newest, and counts it in
   * {@link Stream.dropped}.
   */
  requests(): Stream<RequestAsked>;

  /**
   * Sends the runtime's events to a handler.
   *
   * Returns a {@link Stream} of {@link RuntimeEvent} items, which ends when the
   * library stops sending them, as when another call takes its place.
   *
   * Sends the command that registers the stream before it returns: when the
   * command fails, the stream throws its error after the items that wait.
   *
   * Ending the stream, as a `break` out of its loop or its disposal does, calls
   * {@link Runtime.clearEventHandler} unless the stream ended already.
   *
   * At most 64 items wait: a stream that would hold more throws a {@link
   * MapLibreError} with kind "stream-overflow" once you have the items that
   * wait, which ends it.
   */
  events(): Stream<RuntimeEvent>;

  /**
   * Stops sending the runtime's events.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  clearEventHandler(): Promise<void>;

  /**
   * Limits the runtime's cache database to `bytes`.
   *
   * Sends the command before it returns: the promise resolves once the command
   * finishes, or rejects with its failure.
   */
  setCacheLimit(bytes: bigint): Promise<void>;

  /**
   * Finds the {@link Region | region} named `name`, if there is one.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  findRegion(name: string, { signal }?: Abortable): Promise<Region | undefined>;

  /**
   * Lists the runtime's regions once its pending commands have run.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  listRegions({ signal }?: Abortable): Promise<readonly Region[]>;

  /**
   * Reads the runtime's settings, as JSON.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  readSettings({ signal }?: Abortable): Promise<unknown>;

  /** The regions that the runtime knows of now. */
  regions(): readonly Region[];

  /** The regions that the runtime's last download fetched. */
  getLastBatch(): RegionBatch;

  /** The zoom levels that the runtime downloads. */
  getZoomLevels(): ZoomLevels;

  /** Downloads `levels` from now on. */
  downloadZoomLevels(levels: ZoomLevels): void;

  /** The size of each region of `ids` in the cache database, in bytes. */
  measureRegions(ids: readonly bigint[]): readonly bigint[];

  /**
   * Makes a request of `url`, which the runtime's {@link Runtime.setUrlRewriter
   * | URL rewriter} rewrites, its `request filter` allows or not, with the
   * headers of its {@link Runtime.setHeaderSource | header source}, and which
   * its {@link Runtime.requests | request} asks about.
   *
   * @throws {@link MapLibreError} with kind "not-found" when the filter doesn't
   *   allow the request.
   */
  request(url: string): void;

  /**
   * Sets the least {@link LogSeverity | severity} that the runtime's maps log.
   */
  setLogSeverity(severity: LogSeverity): void;

  /**
   * Releases the runtime, as {@link Runtime.release} does, unless it was
   * released or disposed already, as an `await using` declaration's scope ends.
   * When the release fails, it disposes of the runtime, as {@link
   * Runtime.dispose} does, and throws the release's error.
   */
  [Symbol.asyncDispose](): Promise<void>;
}

/** The settings of a new runtime. */
export interface RuntimeOptions {
  /** The cache database's path, or none for no cache. */
  readonly cachePath?: string;
  readonly registry?: Registry;
  readonly maximumCacheSize?: bigint;
  readonly tags?: readonly string[];
  readonly statuses?: readonly number[];
  readonly stretchX?: readonly number[];
}

/**
 * The hosts that requests may go to, which decide for a `request filter` where
 * a host's own code can't.
 */
export interface RequestRules {
  readonly allowedHosts: readonly string[];
}

/** How a runtime prefetches tiles. */
export interface PrefetchOptions {
  /** The most tiles to prefetch. */
  readonly limit?: number;
}

/** How a runtime tells its host that its cache changed. */
export interface WatchOptions {
  /**
   * What the runtime calls once the cache changes.
   *
   * The library feeds the {@link Wake} once it has work ready for you. Leave it
   * out to turn it off.
   */
  readonly wake?: Wake;
  /** The least time between two calls, in milliseconds. */
  readonly interval?: number;
}

/** A header of a request. */
export interface RequestHeader {
  readonly name: string;
  readonly value: string;
}

/**
 * The headers that every request gets, which decide for a {@link
 * Runtime.setHeaderSource | header source} where a host's own code can't.
 */
export interface HeaderRules {
  /** The headers, in order. */
  readonly headers: readonly RequestHeader[];
}

/** A query parameter that a {@link RewriteRule} adds to a URL. */
export interface QueryParameter {
  readonly name: string;
  readonly value: string;
}

/** Query parameters to add to the URLs that start with a prefix. */
export interface RewriteRule {
  /**
   * The start of the URLs to rewrite, as `https://example.com/` covers
   * `https://example.com/*`.
   */
  readonly prefix: string;
  /** The parameters, in order. */
  readonly parameters: readonly QueryParameter[];
}

/**
 * The rules that rewrite URLs, which decide for a {@link Runtime.setUrlRewriter
 * | URL rewriter} where a host's own code can't: the first rule whose prefix a
 * URL starts with adds its parameters, and a URL that no rule matches keeps its
 * URL.
 */
export interface RewriteRules {
  readonly rules: readonly RewriteRule[];
}

/**
 * A question about a request, which its host answers, or drops for the default
 * answer: the request goes ahead.
 */
export declare class RequestQuestion {
  /** A request question comes only from the library. */
  private constructor();

  /** Stops the request. */
  block(): void;
}

/** What a {@link Runtime.requests | request} learns of a request. */
export interface RequestInfo {
  readonly url: string;
  /** The zoom levels that the runtime downloads. */
  readonly levels: ZoomLevels;
}

/** A request that a {@link Runtime.requests | request} asks about. */
export interface RequestAsked {
  readonly info: RequestInfo;
  /** The question, which dropping answers. */
  readonly question: RequestQuestion;
  /** The runtime that makes the request. */
  readonly source: Runtime;
}

/** Something that happened to a runtime. */
export interface RuntimeEvent {
  /** The id of the region that the event concerns. */
  readonly region: bigint;
  readonly message: string;
  /** The zoom levels that the region downloads. */
  readonly levels: ZoomLevels;
}

/**
 * Work that a host runs on a thread of its own, which only its {@link
 * HostWork.service | service} finishes.
 */
export declare class HostWork implements AsyncDisposable {
  /**
   * Creates work that no thread has serviced yet, whose count of services
   * starts at `services`.
   */
  constructor(services: number);

  /** Ends the work once a service runs what it left. */
  release(): Promise<void>;

  /**
   * Ends the work in the background, once a service runs what it left.
   *
   * The methods that take the host work after a release take it until the
   * teardown that this starts ends. A dispose while a release or dispose is
   * pending leaves the host work to that teardown.
   */
  dispose(): void;

  /**
   * Runs the work that's ready, and finishes a pending release or dispose; the
   * result is how many services ran.
   *
   * The host work belongs to the first thread that calls one of its
   * thread-bound methods, until it's released: a call from another thread
   * throws a {@link MapLibreError} with kind "wrong-thread".
   *
   * It takes the host work while a release or dispose of it is pending, until
   * the teardown that it started ends.
   */
  service(): number;

  /**
   * How many services ran.
   *
   * The host work belongs to the first thread that calls one of its
   * thread-bound methods, until it's released: a call from another thread
   * throws a {@link MapLibreError} with kind "wrong-thread".
   */
  getServiceCount(): number;

  /**
   * Releases the host work, as {@link HostWork.release} does, unless it was
   * released or disposed already, as an `await using` declaration's scope ends.
   * When the release fails, it disposes of the host work, as {@link
   * HostWork.dispose} does, and throws the release's error.
   */
  [Symbol.asyncDispose](): Promise<void>;
}

/** The functions of the runtime module. */
export declare const runtime: {
  /**
   * Resets every runtime, unlike {@link log.reset}; see {@link runtime.reset}.
   */
  reset(): void;
};

// ---- values ----

// Values of every shape.

/** A point on the map. */
export interface LatLng {
  readonly latitude: number;
  readonly longitude: number;
}

/**
 * The overlays that show how the map draws, each a bit of its own.
 *
 * {@link DebugOverlays}'s bits name each bit.
 */
export type DebugOverlays = bigint;

/** The named bits of {@link DebugOverlays}, and named sets of them. */
export declare const DebugOverlays: {
  /** The borders of each tile. */
  readonly TILE_BORDERS: 0x1n;
  /**
   * The boxes that keep labels apart, which {@link DebugOverlays.TILE_BORDERS}
   * and {@link DebugOverlays.TILE_BORDERS} draw beside.
   */
  readonly COLLISION: 0x10000000000n;
  /** Every overlay. */
  readonly ALL: 0x10000000001n;
};

/** Space around the map's center, in pixels. */
export interface Edges {
  readonly top?: number;
  readonly bottom?: number;
}

/** How the camera moves. */
export interface CameraOptions {
  /** Where the camera looks, or none to keep its center. */
  readonly center?: LatLng;
  readonly padding?: Edges;
  /** Where the map draws from now on, or none to keep its surface. */
  readonly surface?: Surface;
}

/** How the camera is padded, each setting given or kept. */
export interface PaddingOptions {
  /** The camera's padding. */
  readonly edges?: Edges;
  /**
   * The zooms at which the padding applies, of which the map keeps the first as
   * its zoom.
   */
  readonly zooms?: readonly number[];
}

/** What a source reports about itself. */
export interface SourceState {
  /** The zoom that the source has loaded, if any. */
  readonly zoom?: number;
  /** Why the source failed, or none. */
  readonly error?: ErrorKind;
}

/**
 * Where a map draws.
 *
 * Its `kind` is one of:
 *
 * - `"detached"`: Nowhere, until it gets a surface.
 * - `"anchored"`: Around a point.
 */
export type Surface =
  | { readonly kind: "detached" }
  | ({ readonly kind: "anchored" } & LatLng);

/** What a map shows and follows. */
export interface MapStatus {
  /** Where the map draws. */
  readonly surface: Surface;
  /** The map that this one follows, if any. */
  readonly leader?: Map;
}

/** A window of the host's that a map draws into, by its platform's objects. */
export interface NativeWindow {
  /** The window. */
  readonly window: bigint;
  /** The window's display, or none for the platform's default one. */
  readonly display?: bigint;
  /** The texture that the window shows, or none. */
  readonly texture?: number;
  /** The canvas of the window's page, or none. */
  readonly canvas?: object;
}

/** An image of the host's swapchain, by its platform's nonzero integer. */
export type ImageId = bigint;

/** The images that a frame draws into. */
export interface FrameImages {
  /** The image of the frame's colors. */
  readonly color: ImageId;
  /** The image of its depth, or none. */
  readonly depth?: ImageId;
}

/**
 * A frame that a map lends its host until one of its methods ends it. Dropping
 * it discards it.
 */
export declare class Frame {
  /** A frame comes only from the library. */
  private constructor();

  /**
   * Reads the images that the frame draws into.
   *
   * Only on Linux and Windows. Elsewhere, it throws a {@link MapLibreError}
   * with kind "unsupported".
   */
  getImages(): FrameImages;

  /**
   * Gives the frame back once the host has shown it `times` times.
   *
   * A call that succeeds ends the frame: a later call on it throws a {@link
   * MapLibreError} with kind "invalid-state". After a failure, you can call it
   * again.
   *
   * @throws {@link MapLibreError} with kind "invalid-argument" when `times` is
   *   0, which leaves the frame to give back again.
   */
  present(times: number): void;

  /**
   * Gives the frame back without showing it.
   *
   * A call that succeeds ends the frame: a later call on it throws a {@link
   * MapLibreError} with kind "invalid-state". After a failure, you can call it
   * again.
   */
  discard(): void;
}

/** A map. */
export declare class Map {
  /** Creates a map. */
  constructor(surface: Surface);

  /** Moves the camera. */
  jumpTo(options?: CameraOptions): void;

  /** Pads the camera as {@link PaddingOptions} say. */
  pad(options?: PaddingOptions): void;

  /**
   * Centers the map, or keeps its center for none, at a zoom, or its zoom for
   * none, and shows overlays, or keeps its overlays for none.
   */
  setCenter(center?: LatLng, zoom?: number, overlays?: DebugOverlays): void;

  /** Reads the map's center. */
  getCenter(): LatLng;

  /** Reads the map's zoom, if it has one. */
  getZoom(): number | undefined;

  /** Reads the overlays that the map shows. */
  getDebug(): DebugOverlays;

  /** Reads a source's state, or none when the map has no such source. */
  getSourceState(id: string): SourceState | undefined;

  /** Reads where the map draws. */
  getSurface(): Surface;

  /** Reads how the camera was last moved, as {@link Map.jumpTo} takes it. */
  getCamera(): CameraOptions;

  /**
   * Reads how the camera was last moved, as {@link Map.getCamera} does, once
   * the map has applied its earlier commands.
   *
   * Aborting the signal rejects the promise with its reason and drops the
   * value; the library's work goes on.
   */
  readCamera({ signal }?: Abortable): Promise<CameraOptions>;

  /** Reads what the map shows and follows. */
  getStatus(): MapStatus;

  /** Reads the map that this one follows, if any. */
  getLeader(): Map | undefined;

  /** Follows another map, or stops following for none. */
  follow(leader?: Map): void;

  /** Draws into a window from now on. */
  setWindow(window: NativeWindow): void;

  /**
   * Reads the window that the map draws into.
   *
   * @throws {@link MapLibreError} with kind "not-found" when the map has no
   *   window.
   */
  getWindow(): NativeWindow;

  /**
   * Lends the map's next frame, drawn into `images`, or none while the map has
   * no surface to draw.
   */
  acquireFrame(images: FrameImages): Frame | undefined;
}

/** The functions of the values module. */
export declare const values: {
  /** The most maps at once. */
  maxMaps(): number;
};

// ---- runtime ----

/** What a query or operation takes last, to stop waiting for it. */
export interface Abortable {
  /**
   * Rejects the promise with the signal's reason once it aborts, and drops
   * the value; the library's work goes on.
   */
  readonly signal?: AbortSignal | undefined;
}

/**
 * The wakes that the library sends you, as an async iterator: its one
 * item stands for every wake that came since you took the last. Give it
 * where an options field takes a wake.
 */
export declare class Wake
  implements AsyncIterableIterator<void, undefined>, AsyncDisposable
{
  constructor();
  next(): Promise<IteratorResult<void, undefined>>;
  /** Ends it: later wakes are dropped. */
  return(): Promise<IteratorResult<void, undefined>>;
  [Symbol.asyncIterator](): this;
  /** Ends the wake, as {@link Wake.return} does. */
  [Symbol.asyncDispose](): Promise<void>;
}

/**
 * The items that the library sends, in order, as an async iterator. A
 * stream ends when the library stops sending, or once you end it, as a
 * `break` out of a `for await` loop or its disposal does, which revokes
 * what sends them. At most as many items wait as its function says, and a
 * full stream drops items, which {@link Stream.dropped} counts, or ends
 * with a {@link MapLibreError} with kind "stream-overflow".
 */
export declare class Stream<T>
  implements AsyncIterableIterator<T, undefined>, AsyncDisposable
{
  /** A stream comes only from the library. */
  private constructor();
  /** How many items the stream dropped because it was full. */
  get dropped(): number;
  next(): Promise<IteratorResult<T, undefined>>;
  /** Ends the stream, and revokes what sends its items. */
  return(): Promise<IteratorResult<T, undefined>>;
  [Symbol.asyncIterator](): this;
  /** Ends the stream, as {@link Stream.return} does. */
  [Symbol.asyncDispose](): Promise<void>;
}

// ---- browser ----

/** The backend that the browser build draws with: WebGPU, or WebGL2. */
export type Backend = "webgpu" | "webgl2";

/** How {@link init} loads the library. */
export interface InitOptions {
  /**
   * The backend that the library draws with. By default WebGPU where the
   * browser has it, and WebGL2 elsewhere.
   */
  readonly backend?: Backend | undefined;
  /**
   * The backend's WebAssembly module, or where to fetch it from, when it
   * isn't beside the package's scripts, as a bundler may move it.
   */
  readonly module?: WebAssembly.Module | URL | string | undefined;
  /**
   * How many Web Workers lay out the maps' tiles: by default one fewer than
   * the browser's logical processors, from one to four. With 0, the tiles
   * load on the library's own thread.
   */
  readonly tileWorkers?: number | undefined;
}

/**
 * Loads the library, which the package's other calls need, once. A later
 * call resolves once the first's load does, and rejects for another
 * backend.
 */
export declare function init(options?: InitOptions): Promise<void>;

/**
 * The native module's functions, once {@link init} has loaded them: the table
 * that the package's classes call, which a binding of another language over
 * the package calls in their place, as Kotlin's does in a browser.
 * tools/binding-gen generates the table and its callers from one model, so
 * such a binding comes from the same checkout as the package.
 */
export declare function nativeModule(): object;

/**
 * Serves the tile workers of the map at the other end of `port`, in a Web
 * Worker of your own that lays out the map's tiles with `registry`, which
 * the same calls as the map's registry built. Without one, the tiles lay out
 * with the default registry, as the package's own tile workers do.
 */
export declare function serveTileWorker(
  port: MessagePort,
  registry?: Registry,
): void;
