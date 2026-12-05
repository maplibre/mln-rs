// MapLibre Native for Swift: the binding of mln-rs's C API.
//
// Generated from mln-rs's binding model by `binding-gen emit swift`; don't
// edit it.

internal import CMapLibreNative

/// The most zoom levels that ``ZoomLevels`` holds.
public let maxZoomLevels: UInt32 = 8

/// What a runtime reports about itself.
public struct RuntimeInfo: Hashable, Sendable {
  public var mapCount: UInt32
  public var cachePath: String?
  /// The runtime's cache database, as it is on disk.
  public var snapshot: [UInt8]

  /// The runtime info of these values.
  public init(mapCount: UInt32, cachePath: String? = nil, snapshot: [UInt8] = []) {
    self.mapCount = mapCount
    self.cachePath = cachePath
    self.snapshot = snapshot
  }
}

extension RuntimeInfo {
  init(decoding raw: mln_runtime_info) throws(MapLibreError) {
    self.init(
      mapCount: raw.map_count,
      cachePath: optionalString(from: raw.cache_path),
      snapshot: bytes(from: raw.snapshot, count: raw.snapshot_size)
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_runtime_info {
    var raw = mln_runtime_info()
    raw.size = cSize(of: mln_runtime_info.self)
    raw.map_count = mapCount
    raw.cache_path = arena.view(cachePath)
    let snapshotList = arena.list(snapshot)
    raw.snapshot = snapshotList.items
    raw.snapshot_size = snapshotList.count
    return raw
  }
}

/// An offline region of a runtime's cache database.
public struct Region: Hashable, Sendable {
  public var id: Int64
  public var name: String

  /// The region of these values.
  public init(id: Int64, name: String) {
    self.id = id
    self.name = name
  }
}

extension Region {
  init(decoding raw: mln_region) throws(MapLibreError) {
    self.init(id: raw.id, name: string(from: raw.name))
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_region {
    var raw = mln_region()
    raw.size = cSize(of: mln_region.self)
    raw.id = id
    raw.name = arena.view(name)
    return raw
  }
}

/// The regions that one download fetched.
public struct RegionBatch: Hashable, Sendable {
  public var regions: [Region]

  /// The region batch of these values.
  public init(regions: [Region] = []) {
    self.regions = regions
  }
}

extension RegionBatch {
  init(decoding raw: mln_region_batch) throws(MapLibreError) {
    try self.init(
      regions: list(mln_region.self, at: raw.regions, count: raw.region_count, stride: Int(raw.region_size)) { try Region(decoding: $0) }
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_region_batch {
    var raw = mln_region_batch()
    let regionsList = try arena.list(regions) { try $0.encode(arena) }
    raw.regions = regionsList.items
    raw.region_count = regionsList.count
    raw.region_size = cSize(of: mln_region.self)
    return raw
  }
}

/// The zoom levels that a runtime downloads, at most ``maxZoomLevels``.
public struct ZoomLevels: Hashable, Sendable {
  public var levels: [UInt16]

  /// The zoom levels of these values.
  public init(levels: [UInt16] = []) {
    self.levels = levels
  }
}

extension ZoomLevels {
  init(decoding raw: mln_zoom_levels) throws(MapLibreError) {
    try self.init(
      levels: fixedList(raw.levels, of: UInt16.self, count: raw.level_count, capacity: 8) { $0 }
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_zoom_levels {
    var raw = mln_zoom_levels()
    try fixedArray(levels, into: &raw.levels, capacity: 8, name: "levels")
    raw.level_count = levels.count
    return raw
  }
}

/// A maintenance action on a runtime's cache database.
///
/// A newer library can give values that this binding doesn't name.
public struct CacheDatabaseOperation: RawRepresentable, Hashable, Sendable {
  public var rawValue: UInt32

  public init(rawValue: UInt32) {
    self.rawValue = rawValue
  }

  /// Deletes the ambient cache.
  public static let clear = CacheDatabaseOperation(rawValue: 1)

  public static let reset = CacheDatabaseOperation(rawValue: 4)
}

/// A registry of plugins.
public final class Registry: Hashable, Sendable {
  let handle: Handle

  /// The object of `raw`, a handle that the caller owns.
  init(owning raw: mln_registry) {
    handle = Handle(raw, owned: true)
  }

  deinit {
    guard let raw = handle.takeOwned() else { return }
    mln_registry_release(raw)
  }

  public static func == (lhs: Registry, rhs: Registry) -> Bool {
    lhs === rhs
  }

  public func hash(into hasher: inout Hasher) {
    hasher.combine(ObjectIdentifier(self))
  }

  /// Loads the plugins at `path`, which the registry holds once it's ready.
  ///
  /// Returns the object at once: await the result's ``Started/value`` for it once it's ready.
  public static func load(path: String) throws(MapLibreError) -> Started<Registry> {
    let arena = Arena()
    defer { arena.end() }
    var out: mln_registry = 0
    let pending = Pending<Void>()
    try call {
      mln_registry_load(arena.view(path), &out, arena.completion(pending, completionNone), $0)
    }
    arena.commit()
    return Started(object: Registry(owning: out), ready: pending)
  }
}

/// A view of a runtime's cache database, which stays open while the view lives.
public final class CacheView: Hashable, Sendable {
  let handle: Handle

  /// The object of `raw`, a handle that the caller owns.
  init(owning raw: mln_cache_view) {
    handle = Handle(raw, owned: true)
  }

  deinit {
    guard let raw = handle.takeOwned() else { return }
    mln_runtime_cache_view_end(raw)
  }

  public static func == (lhs: CacheView, rhs: CacheView) -> Bool {
    lhs === rhs
  }

  public func hash(into hasher: inout Hasher) {
    hasher.combine(ObjectIdentifier(self))
  }

  /// Ends the cache view at once, rather than when it goes away.
  ///
  /// Once the runtime's last view ends, the runtime can close its cache database.
  public func close() {
    guard let raw = handle.takeOwned() else { return }
    mln_runtime_cache_view_end(raw)
  }
}

/// A runtime, which owns maps and their resources.
public final class Runtime: Hashable, Sendable {
  let handle: Handle

  /// The object of `raw`, a handle that the caller owns.
  init(owning raw: mln_runtime) {
    handle = Handle(raw, owned: true)
    Objects.insert(self, for: raw)
  }

  private init(borrowing raw: mln_runtime) {
    handle = Handle(raw, owned: false)
  }

  /// The host's object of `raw`, a handle that the library lends, or one
  /// that holds the handle without owning it.
  static func lent(_ raw: mln_runtime) -> Runtime {
    Objects.find(raw, as: Runtime.self) ?? Runtime(borrowing: raw)
  }

  deinit {
    guard let raw = handle.takeOwned() else { return }
    Objects.remove(raw)
    callIgnoringFailure { mln_runtime_dispose(raw, $0) }
  }

  public static func == (lhs: Runtime, rhs: Runtime) -> Bool {
    lhs === rhs
  }

  public func hash(into hasher: inout Hasher) {
    hasher.combine(ObjectIdentifier(self))
  }

  /// Creates a runtime.
  public convenience init(options: RuntimeOptions = .init()) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    var out: mln_runtime = 0
    try call {
      mln_runtime_new(arena.pointer(try options.encode(arena)), &out, $0)
    }
    self.init(owning: out)
  }

  /// Releases the runtime once its maps are gone.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/invalidState`` when the runtime still has maps.
  public func release() async throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<Void>()
    try call {
      mln_runtime_release(handle.raw, arena.completion(pending, completionNone), $0)
    }
    arena.commit()
    try await pending.value
  }

  /// Releases the runtime in the background.
  public func dispose() throws(MapLibreError) {
    try call {
      mln_runtime_dispose(handle.raw, $0)
    }
  }

  /// Runs a ``CacheDatabaseOperation`` on the runtime's database.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/unsupported`` when the runtime has no ``RuntimeOptions/cachePath``.
  public func runCacheDatabaseOperation(
    operation: CacheDatabaseOperation
  ) async throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<Void>()
    try call {
      mln_runtime_run_cache_database_operation(
        handle.raw,
        mln_cache_database_operation(rawValue: operation.rawValue),
        arena.completion(pending, completionNone),
        $0
      )
    }
    arena.commit()
    try await pending.value
  }

  /// Measures the runtime's cache database, in bytes.
  public func getCacheSize() async throws(MapLibreError) -> UInt64 {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<UInt64>()
    try call {
      mln_runtime_get_cache_size(
        handle.raw,
        arena.completion(pending, { try completionOne($0, UInt64.self) { $0 } }),
        $0
      )
    }
    arena.commit()
    return try await pending.value
  }

  /// Reads the runtime's info; see ``Runtime/dispose()``.
  public func getInfo() throws(MapLibreError) -> RuntimeInfo {
    return try handle.lending {
      var out = mln_runtime_info()
      out.size = cSize(of: mln_runtime_info.self)
      try call {
        mln_runtime_get_info(handle.raw, &out, $0)
      }
      return try RuntimeInfo(decoding: out)
    }
  }

  /// Reads the runtime's info once its pending commands have run.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/cancelled`` when the runtime is released first.
  public func readInfo() async throws(MapLibreError) -> RuntimeInfo {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<RuntimeInfo>()
    try call {
      mln_runtime_read_info(
        handle.raw,
        arena.completion(pending, { try completionOne($0, mln_runtime_info.self) { try RuntimeInfo(decoding: $0) } }),
        $0
      )
    }
    arena.commit()
    return try await pending.value
  }

  /// Replaces the runtime's cache database with a ``RuntimeInfo/snapshot``.
  public func restore(snapshot: [UInt8]) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    let snapshotList = arena.list(snapshot)
    try call {
      mln_runtime_restore(handle.raw, snapshotList.items, snapshotList.count, $0)
    }
  }

  /// Names the runtime in its log messages, and shares `registry`'s plugins.
  public func setLabel(label: String, registry: Registry) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_runtime_set_label(handle.raw, arena.view(label), registry.handle.raw, $0)
    }
  }

  /// Hands the runtime's maps to `other` and releases the runtime.
  ///
  /// The call consumes the object and `other` whatever it returns: a later call of a consumed
  /// object fails with ``MapLibreError/Kind/invalidState``.
  public func mergeInto(other: Runtime) throws(MapLibreError) {
    let rawSelf = try handle.take()
    let rawOther = try other.handle.take()
    try call {
      mln_runtime_merge_into(rawSelf, rawOther, $0)
    }
  }

  /// Opens a view of the runtime's cache database.
  ///
  /// The result is a new object of the caller's.
  public func beginCacheView() throws(MapLibreError) -> CacheView {
    var out: mln_cache_view = 0
    try call {
      mln_runtime_begin_cache_view(handle.raw, &out, $0)
    }
    return CacheView(owning: out)
  }

  /// Takes over `registry`'s plugins, if there is one.
  ///
  /// The call consumes `registry` whatever it returns: a later call of a consumed object fails with
  /// ``MapLibreError/Kind/invalidState``.
  public func take(registry: Registry? = nil) throws(MapLibreError) {
    let rawRegistry = try registry?.handle.take() ?? 0
    try call {
      mln_runtime_take(handle.raw, rawRegistry, $0)
    }
  }

  /// Creates a map on `surface`, a union of another module.
  ///
  /// The result is a new object of the caller's.
  public func createMap(surface: Surface) throws(MapLibreError) -> Map {
    let arena = Arena()
    defer { arena.end() }
    var out: mln_map = 0
    try call {
      mln_runtime_create_map(handle.raw, arena.pointer(try surface.encode(arena)), &out, $0)
    }
    return Map(owning: out)
  }

  /// Filters the runtime's requests.
  public func setRequestFilter(handler: RequestHandler) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_runtime_set_request_filter(handle.raw, arena.pointer(try handler.encode(arena)), $0)
    }
    arena.commit()
  }

  /// Creates work as ``HostWork/init(services:)`` does, whose requests a filter checks until the
  /// work ends.
  ///
  /// The result is a new object of the caller's, which disposes of itself when it goes away.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/invalidArgument`` when `services` is the largest count, which no
  ///     service can count past.
  public func createWork(
    services: UInt32,
    handler: RequestHandler
  ) throws(MapLibreError) -> HostWork {
    let arena = Arena()
    defer { arena.end() }
    var out: mln_host_work = 0
    try call {
      mln_runtime_create_work(
        handle.raw,
        services,
        arena.pointer(try handler.encode(arena)),
        &out,
        $0
      )
    }
    arena.commit()
    return HostWork(owning: out)
  }

  /// Adds headers to the runtime's requests.
  public func setHeaderSource(source: HeaderSourcing) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_runtime_set_header_source(handle.raw, arena.pointer(try source.encode(arena)), $0)
    }
    arena.commit()
  }

  /// Prefetches tiles as ``PrefetchOptions`` say.
  public func prefetch(options: PrefetchOptions = .init()) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_runtime_prefetch(handle.raw, arena.pointer(try options.encode(arena)), $0)
    }
    arena.commit()
  }

  /// Watches the runtime's cache as ``WatchOptions`` say.
  public func watch(options: WatchOptions = .init()) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_runtime_watch(handle.raw, arena.pointer(try options.encode(arena)), $0)
    }
    arena.commit()
  }

  /// Rewrites the URLs of the runtime's requests.
  public func setUrlRewriter(rewriting: UrlRewriting) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_runtime_set_url_rewriter(handle.raw, arena.pointer(try rewriting.encode(arena)), $0)
    }
    arena.commit()
  }

  /// Asks about each of the runtime's requests.
  ///
  /// Returns an ``EventStream`` of the callback's calls, which ends when the library stops sending
  /// them, as when another call takes its place. At most 16 items wait: a full stream drops the
  /// newest, and counts it in ``EventStream/dropped``.
  public func requests() throws(MapLibreError) -> EventStream<RequestAsked> {
    let arena = Arena()
    defer { arena.end() }
    let stream = EventStream<RequestAsked>(capacity: 16, overflow: .dropNewest)
    var registration = mln_request_questioner()
    registration.size = cSize(of: mln_request_questioner.self)
    registration.callback = { userData, info, question, source in
      StreamSink<RequestAsked>.send(userData) {
        let ownedQuestion = RequestQuestion(owning: question)
        return try RequestAsked(
          info: RequestInfo(decoding: required(info)),
          question: ownedQuestion,
          source: Runtime.lent(source)
        )
      }
    }
    registration.user_data = arena.adopt(StreamSink(stream))
    registration.release_user_data = releaseUserData
    try Registrations.register {
      try call {
        mln_runtime_set_request_callback(handle.raw, UnsafePointer(arena.pointer(registration)), $0)
      }
    }
    arena.commit()
    return stream
  }

  /// Sends the runtime's events to a handler.
  ///
  /// Returns an ``EventStream`` of the callback's calls, which ends when the library stops sending
  /// them, as when another call takes its place. The function sends the command that registers the
  /// callback before it returns: when the command fails, the stream throws its error after the
  /// items that wait. At most 64 items wait: a stream that would hold more throws
  /// ``MapLibreError/Kind/streamOverflow`` once you have the items that wait, which ends it.
  ///
  /// Finishing the stream, or dropping it, calls ``Runtime/clearEventHandler()`` unless the library
  /// stopped sending first.
  public func events() throws(MapLibreError) -> EventStream<RuntimeEvent> {
    let arena = Arena()
    defer { arena.end() }
    let stream = EventStream<RuntimeEvent>(capacity: 64, overflow: .fail)
    var registration = mln_runtime_event_handler()
    registration.size = cSize(of: mln_runtime_event_handler.self)
    registration.callback = { userData, events in
      StreamSink<RuntimeEvent>.sendEach(userData) {
        try list(mln_runtime_event.self, at: events?.pointee.items, count: events?.pointee.count ?? 0, stride: Int(events?.pointee.item_size ?? 0)) { try RuntimeEvent(decoding: $0) }
      }
    }
    registration.user_data = arena.adopt(StreamSink(stream))
    registration.release_user_data = releaseUserData
    let pending = Pending<Void>()
    let registered = try Registrations.register(revocable: .init("mln_runtime_clear_event_handler", handle.raw)) {
      try call {
        mln_runtime_set_event_handler(
          handle.raw,
          UnsafePointer(arena.pointer(registration)),
          arena.completion(pending, completionNone),
          $0
        )
      }
    }
    arena.commit()
    return stream.registered(by: pending).revoked(as: registered) { [handle] in
      callIgnoringFailure { mln_runtime_clear_event_handler(handle.raw, nil, $0) }
    }
  }

  /// Stops sending the runtime's events.
  ///
  /// Sends the command before it returns. Await the result's ``Pending/value`` to learn when the
  /// command finishes, and whether it failed.
  @discardableResult
  public func clearEventHandler() throws(MapLibreError) -> Pending<Void> {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<Void>()
    try call {
      mln_runtime_clear_event_handler(handle.raw, arena.completion(pending, completionNone), $0)
    }
    arena.commit()
    return pending
  }

  /// Limits the runtime's cache database to `bytes`.
  ///
  /// Sends the command before it returns. Await the result's ``Pending/value`` to learn when the
  /// command finishes, and whether it failed.
  @discardableResult
  public func setCacheLimit(bytes: UInt64) throws(MapLibreError) -> Pending<Void> {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<Void>()
    try call {
      mln_runtime_set_cache_limit(
        handle.raw,
        bytes,
        arena.completion(pending, completionNone),
        $0
      )
    }
    arena.commit()
    return pending
  }

  /// Finds the region named `name`, if there is one.
  public func findRegion(name: String) async throws(MapLibreError) -> Region? {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<Region?>()
    try call {
      mln_runtime_find_region(
        handle.raw,
        arena.view(name),
        arena.completion(pending, { try completionOptional($0, mln_region.self) { try Region(decoding: $0) } }),
        $0
      )
    }
    arena.commit()
    return try await pending.value
  }

  /// Lists the runtime's regions once its pending commands have run.
  public func listRegions() async throws(MapLibreError) -> [Region] {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<[Region]>()
    try call {
      mln_runtime_list_regions(
        handle.raw,
        arena.completion(pending, { try completionList($0, mln_region.self) { try Region(decoding: $0) } }),
        $0
      )
    }
    arena.commit()
    return try await pending.value
  }

  /// Reads the runtime's settings, as JSON.
  public func readSettings() async throws(MapLibreError) -> String {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<String>()
    try call {
      mln_runtime_read_settings(
        handle.raw,
        arena.completion(pending, { try completionOne($0, mln_buffer_view.self) { string(from: $0) } }),
        $0
      )
    }
    arena.commit()
    return try await pending.value
  }

  /// The regions that the runtime knows of now.
  public func regions() throws(MapLibreError) -> [Region] {
    var out = mln_region_list()
    out.size = cSize(of: mln_region_list.self)
    try call {
      mln_runtime_regions(handle.raw, &out, $0)
    }
    return try list(mln_region.self, at: out.items, count: out.count, stride: Int(out.item_size)) { try Region(decoding: $0) }
  }

  /// The regions that the runtime's last download fetched.
  public func getLastBatch() throws(MapLibreError) -> RegionBatch {
    return try handle.lending {
      var out = mln_region_batch()
      try call {
        mln_runtime_get_last_batch(handle.raw, &out, $0)
      }
      return try RegionBatch(decoding: out)
    }
  }

  /// The zoom levels that the runtime downloads.
  public func getZoomLevels() throws(MapLibreError) -> ZoomLevels {
    var out = mln_zoom_levels()
    try call {
      mln_runtime_get_zoom_levels(handle.raw, &out, $0)
    }
    return try ZoomLevels(decoding: out)
  }

  /// Downloads `levels` from now on.
  public func downloadZoomLevels(levels: ZoomLevels) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_runtime_download_zoom_levels(handle.raw, try levels.encode(arena), $0)
    }
  }

  /// The size of each region of `ids` in the cache database, in bytes.
  public func measureRegions(ids: [Int64]) throws(MapLibreError) -> [UInt64] {
    let arena = Arena()
    defer { arena.end() }
    let idsList = arena.list(ids)
    var out = [UInt64](repeating: UInt64(0), count: ids.count)
    try call {
      mln_runtime_measure_regions(handle.raw, idsList.items, idsList.count, &out, $0)
    }
    return out
  }

  /// Makes a request of `url`, which the runtime's `UrlRewriter` rewrites, its `RequestFilter`
  /// allows or not, with the headers of its `HeaderSource`, and which its `RequestCallback` asks
  /// about.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/notFound`` when the filter doesn't allow the request.
  public func request(url: String) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_runtime_request(handle.raw, arena.view(url), $0)
    }
  }
}

/// The settings of a new runtime.
public struct RuntimeOptions: Hashable, Sendable {
  /// The cache database's path, or none for no cache.
  public var cachePath: String?
  public var registry: Registry?
  public var maximumCacheSize: UInt64?
  public var tags: [String]
  public var statuses: [UInt32]
  public var stretchX: [Float]

  /// The runtime options of these values.
  public init(
    cachePath: String? = nil,
    registry: Registry? = nil,
    maximumCacheSize: UInt64? = nil,
    tags: [String] = [],
    statuses: [UInt32] = [],
    stretchX: [Float] = []
  ) {
    self.cachePath = cachePath
    self.registry = registry
    self.maximumCacheSize = maximumCacheSize
    self.tags = tags
    self.statuses = statuses
    self.stretchX = stretchX
  }
}

extension RuntimeOptions {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_runtime_options {
    var raw = mln_runtime_options()
    raw.size = cSize(of: mln_runtime_options.self)
    raw.cache_path = arena.view(cachePath)
    raw.registry = registry?.handle.raw ?? 0
    if let maximumCacheSize {
      raw.fields |= MLN_RUNTIME_OPTION_MAXIMUM_CACHE_SIZE.rawValue
      raw.maximum_cache_size = maximumCacheSize
    }
    let tagsList = try arena.list(tags) { arena.view($0) }
    raw.tags = tagsList.items
    raw.tag_count = tagsList.count
    let statusesList = arena.list(statuses)
    raw.statuses = statusesList.items
    raw.status_count = statusesList.count
    let stretchXList = arena.list(stretchX)
    raw.stretch_x = stretchXList.items
    raw.stretch_x_count = stretchXList.count
    return raw
  }
}

/// A request filter, for ``Runtime/setRequestFilter(handler:)``.
public struct RequestHandler: Sendable {
  /// A request's URL; the result is whether the request may go.
  ///
  /// The library calls it on its own thread, and waits for it: return quickly, and don't call the
  /// library from it.
  ///
  /// Without one, the rules that follow stand in for it.
  public var callback: (@Sendable (String) -> Bool)?
  public var allowedHosts: [String]

  /// The request handler of this callback and these settings.
  public init(callback: (@Sendable (String) -> Bool)? = nil, allowedHosts: [String] = []) {
    self.callback = callback
    self.allowedHosts = allowedHosts
  }
}

extension RequestHandler {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_request_handler {
    var raw = mln_request_handler()
    raw.size = cSize(of: mln_request_handler.self)
    if let callback {
      raw.callback = { userData, url, outResult in
        let callback = CallbackBox<@Sendable (String) -> Bool>.callback(userData)
        let result = callback(string(from: url))
        outResult?.pointee = result
        return MLN_STATUS_OK
      }
      raw.user_data = arena.adopt(CallbackBox(callback))
      raw.release_user_data = releaseUserData
      return raw
    }
    let allowedHostsList = try arena.list(allowedHosts) { arena.view($0) }
    raw.allowed_hosts = allowedHostsList.items
    raw.allowed_host_count = allowedHostsList.count
    return raw
  }
}

/// A priority picker, for ``PrefetchOptions/picker``.
public struct PriorityPicking: Sendable {
  /// A tile's URL; the result is its priority.
  ///
  /// The library calls it on its own thread, and waits for it: return quickly, and don't call the
  /// library from it.
  public var callback: @Sendable (String) -> UInt32

  /// The priority picking of this callback and these settings.
  public init(callback: @escaping @Sendable (String) -> UInt32) {
    self.callback = callback
  }
}

extension PriorityPicking {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_priority_picking {
    var raw = mln_priority_picking()
    raw.size = cSize(of: mln_priority_picking.self)
    raw.callback = { userData, url, outResult in
      let callback = CallbackBox<@Sendable (String) -> UInt32>.callback(userData)
      let result = callback(string(from: url))
      outResult?.pointee = result
      return MLN_STATUS_OK
    }
    raw.user_data = arena.adopt(CallbackBox(callback))
    raw.release_user_data = releaseUserData
    return raw
  }
}

/// How a runtime prefetches tiles.
public struct PrefetchOptions: Sendable {
  /// What picks each tile's priority, or none for the order of requests.
  public var picker: PriorityPicking?
  /// The most tiles to prefetch.
  public var limit: UInt32?

  /// The prefetch options of these values.
  public init(picker: PriorityPicking? = nil, limit: UInt32? = nil) {
    self.picker = picker
    self.limit = limit
  }
}

extension PrefetchOptions {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_prefetch_options {
    var raw = mln_prefetch_options()
    raw.size = cSize(of: mln_prefetch_options.self)
    if let picker {
      raw.picker = UnsafePointer(arena.pointer(try picker.encode(arena)))
    }
    if let limit {
      raw.fields |= MLN_PREFETCH_OPTION_LIMIT.rawValue
      raw.limit = limit
    }
    return raw
  }
}

/// How a runtime tells its host that its cache changed.
public struct WatchOptions: Hashable, Sendable {
  /// What the runtime calls once the cache changes.
  public var wake: Signal?
  /// The least time between two calls, in milliseconds.
  public var interval: UInt32?

  /// The watch options of these values.
  public init(wake: Signal? = nil, interval: UInt32? = nil) {
    self.wake = wake
    self.interval = interval
  }
}

extension WatchOptions {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_watch_options {
    var raw = mln_watch_options()
    raw.size = cSize(of: mln_watch_options.self)
    raw.wake = arena.wake(wake)
    if let interval {
      raw.fields |= MLN_WATCH_OPTION_INTERVAL.rawValue
      raw.interval = interval
    }
    return raw
  }
}

/// A header of a request.
public struct RequestHeader: Hashable, Sendable {
  public var name: String
  public var value: String

  /// The request header of these values.
  public init(name: String, value: String) {
    self.name = name
    self.value = value
  }
}

extension RequestHeader {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_request_header {
    var raw = mln_request_header()
    raw.name = arena.view(name)
    raw.value = arena.view(value)
    return raw
  }
}

/// A header source, for ``Runtime/setHeaderSource(source:)``.
public struct HeaderSourcing: Sendable {
  /// A request's URL; the result is the headers to add.
  ///
  /// The library calls it on its own thread, and waits for it: return quickly, and don't call the
  /// library from it.
  ///
  /// Without one, the rules that follow stand in for it.
  public var callback: (@Sendable (String) -> [RequestHeader])?
  /// The headers, in order.
  public var headers: [RequestHeader]

  /// The header sourcing of this callback and these settings.
  public init(
    callback: (@Sendable (String) -> [RequestHeader])? = nil,
    headers: [RequestHeader] = []
  ) {
    self.callback = callback
    self.headers = headers
  }
}

extension HeaderSourcing {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_header_sourcing {
    var raw = mln_header_sourcing()
    raw.size = cSize(of: mln_header_sourcing.self)
    if let callback {
      raw.callback = { userData, url, outResponse in
        let callback = CallbackBox<@Sendable (String) -> [RequestHeader]>.callback(userData)
        do throws(MapLibreError) {
          let result = callback(string(from: url))
          let arena = Arena()
          defer { arena.end() }
          for item in result {
            let status = mln_header_source_response_push(outResponse, arena.pointer(try item.encode(arena)), nil)
            if status != MLN_STATUS_OK { return status }
          }
          return MLN_STATUS_OK
        } catch {
          return error.kind.status
        }
      }
      raw.user_data = arena.adopt(CallbackBox(callback))
      raw.release_user_data = releaseUserData
      return raw
    }
    let headersList = try arena.list(headers) { try $0.encode(arena) }
    raw.headers = headersList.items
    raw.header_count = headersList.count
    return raw
  }
}

/// A query parameter that a ``RewriteRule`` adds to a URL.
public struct QueryParameter: Hashable, Sendable {
  public var name: String
  public var value: String

  /// The query parameter of these values.
  public init(name: String, value: String) {
    self.name = name
    self.value = value
  }
}

extension QueryParameter {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_query_parameter {
    var raw = mln_query_parameter()
    raw.name = arena.view(name)
    raw.value = arena.view(value)
    return raw
  }
}

/// Query parameters to add to the URLs that start with a prefix.
public struct RewriteRule: Hashable, Sendable {
  /// The start of the URLs to rewrite, as `https://example.com/` covers `https://example.com/*`.
  public var prefix: String
  /// The parameters, in order.
  public var parameters: [QueryParameter]

  /// The rewrite rule of these values.
  public init(prefix: String, parameters: [QueryParameter] = []) {
    self.prefix = prefix
    self.parameters = parameters
  }
}

extension RewriteRule {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_rewrite_rule {
    var raw = mln_rewrite_rule()
    raw.size = cSize(of: mln_rewrite_rule.self)
    raw.prefix = arena.view(prefix)
    let parametersList = try arena.list(parameters) { try $0.encode(arena) }
    raw.parameters = parametersList.items
    raw.parameter_count = parametersList.count
    return raw
  }
}

/// A URL rewriter, for ``Runtime/setUrlRewriter(rewriting:)``.
public struct UrlRewriting: Sendable {
  /// A request's URL; the result is the URL to load instead, or none to keep it.
  ///
  /// The library calls it on its own thread, and waits for it: return quickly, and don't call the
  /// library from it.
  ///
  /// Without one, the rules that follow stand in for it.
  public var callback: (@Sendable (String) -> String?)?
  public var rules: [RewriteRule]

  /// The url rewriting of this callback and these settings.
  public init(callback: (@Sendable (String) -> String?)? = nil, rules: [RewriteRule] = []) {
    self.callback = callback
    self.rules = rules
  }
}

extension UrlRewriting {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_url_rewriting {
    var raw = mln_url_rewriting()
    raw.size = cSize(of: mln_url_rewriting.self)
    if let callback {
      raw.callback = { userData, url, outResponse in
        let callback = CallbackBox<@Sendable (String) -> String?>.callback(userData)
        let result = callback(string(from: url))
        let arena = Arena()
        defer { arena.end() }
        return mln_url_rewriter_response_set(outResponse, arena.view(result), nil)
      }
      raw.user_data = arena.adopt(CallbackBox(callback))
      raw.release_user_data = releaseUserData
      return raw
    }
    let rulesList = try arena.list(rules) { try $0.encode(arena) }
    raw.rules = rulesList.items
    raw.rule_count = rulesList.count
    raw.rule_size = cSize(of: mln_rewrite_rule.self)
    return raw
  }
}

/// A question about a request, which its host answers, or drops for the default answer: the request
/// goes ahead.
public final class RequestQuestion: Hashable, Sendable {
  let handle: Handle

  /// The object of `raw`, a handle that the caller owns.
  init(owning raw: mln_request_question) {
    handle = Handle(raw, owned: true)
  }

  deinit {
    guard let raw = handle.takeOwned() else { return }
    mln_request_question_release(raw)
  }

  public static func == (lhs: RequestQuestion, rhs: RequestQuestion) -> Bool {
    lhs === rhs
  }

  public func hash(into hasher: inout Hasher) {
    hasher.combine(ObjectIdentifier(self))
  }

  /// Stops the request.
  public func block() throws(MapLibreError) {
    try call {
      mln_request_question_block(handle.raw, $0)
    }
  }
}

/// What a `RequestCallback` learns of a request.
public struct RequestInfo: Hashable, Sendable {
  public var url: String
  /// The zoom levels that the runtime downloads.
  public var levels: ZoomLevels

  /// The request info of these values.
  public init(url: String, levels: ZoomLevels) {
    self.url = url
    self.levels = levels
  }
}

extension RequestInfo {
  init(decoding raw: mln_request_info) throws(MapLibreError) {
    try self.init(url: string(from: raw.url), levels: ZoomLevels(decoding: raw.levels))
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_request_info {
    var raw = mln_request_info()
    raw.size = cSize(of: mln_request_info.self)
    raw.url = arena.view(url)
    raw.levels = try levels.encode(arena)
    return raw
  }
}

/// A request that a `RequestCallback` asks about.
public struct RequestAsked: Hashable, Sendable {
  public var info: RequestInfo
  /// The question, which dropping answers.
  public var question: RequestQuestion
  /// The runtime that makes the request.
  public var source: Runtime

  /// The request asked of these values.
  public init(info: RequestInfo, question: RequestQuestion, source: Runtime) {
    self.info = info
    self.question = question
    self.source = source
  }
}

/// Something that happened to a runtime.
public struct RuntimeEvent: Hashable, Sendable {
  /// The id of the region that the event concerns.
  public var region: Int64
  public var message: String
  /// The zoom levels that the region downloads.
  public var levels: ZoomLevels

  /// The runtime event of these values.
  public init(region: Int64, message: String, levels: ZoomLevels) {
    self.region = region
    self.message = message
    self.levels = levels
  }
}

extension RuntimeEvent {
  init(decoding raw: mln_runtime_event) throws(MapLibreError) {
    try self.init(
      region: raw.region,
      message: string(from: raw.message),
      levels: ZoomLevels(decoding: raw.levels)
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_runtime_event {
    var raw = mln_runtime_event()
    raw.region = region
    raw.message = arena.view(message)
    raw.levels = try levels.encode(arena)
    return raw
  }
}

/// Work that a host runs on a thread of its own, which only its service finishes.
public final class HostWork: Hashable, Sendable {
  let handle: Handle

  /// The object of `raw`, a handle that the caller owns.
  init(owning raw: mln_host_work) {
    handle = Handle(raw, owned: true)
  }

  deinit {
    guard let raw = handle.takeOwned() else { return }
    callIgnoringFailure { mln_host_work_dispose(raw, $0) }
  }

  public static func == (lhs: HostWork, rhs: HostWork) -> Bool {
    lhs === rhs
  }

  public func hash(into hasher: inout Hasher) {
    hasher.combine(ObjectIdentifier(self))
  }

  /// Creates work that no thread has serviced yet, whose count of services starts at `services`.
  public convenience init(services: UInt32) throws(MapLibreError) {
    var out: mln_host_work = 0
    try call {
      mln_host_work_new(services, &out, $0)
    }
    self.init(owning: out)
  }

  /// Ends the work once a service runs what it left.
  public func release() async throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<Void>()
    try call {
      mln_host_work_release(handle.raw, arena.completion(pending, completionNone), $0)
    }
    arena.commit()
    try await pending.value
  }

  /// Ends the work in the background, once a service runs what it left.
  ///
  /// The methods that take the object after a release take it until the teardown that this starts
  /// ends. A dispose while a release or dispose is pending leaves the object to that teardown.
  public func dispose() throws(MapLibreError) {
    try call {
      mln_host_work_dispose(handle.raw, $0)
    }
  }

  /// Runs the work that's ready, and finishes a pending release or dispose; the result is how many
  /// services ran.
  ///
  /// The object belongs to the first thread that calls one of its thread-bound methods, until it's
  /// released: a call from another thread fails with ``MapLibreError/Kind/wrongThread``. Swift's
  /// tasks can move between threads, so make these calls from one thread of your own, such as the
  /// main thread.
  ///
  /// It takes the object while a release or dispose of it is pending, until the teardown that it
  /// started ends.
  public func service() throws(MapLibreError) -> UInt32 {
    var out = UInt32(0)
    try call {
      mln_host_work_service(handle.raw, &out, $0)
    }
    return out
  }

  /// How many services ran.
  ///
  /// The object belongs to the first thread that calls one of its thread-bound methods, until it's
  /// released: a call from another thread fails with ``MapLibreError/Kind/wrongThread``. Swift's
  /// tasks can move between threads, so make these calls from one thread of your own, such as the
  /// main thread.
  public func getServiceCount() throws(MapLibreError) -> UInt32 {
    var out = UInt32(0)
    try call {
      mln_host_work_get_service_count(handle.raw, &out, $0)
    }
    return out
  }
}

extension Runtime {
  /// Resets every runtime, unlike ``Logging/reset()``; see ``Runtime/reset()``.
  public static func reset() {
    callInfallible("mln_runtime_reset") {
      mln_runtime_reset($0)
    }
  }
}
