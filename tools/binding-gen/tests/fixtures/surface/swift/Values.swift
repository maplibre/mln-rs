// MapLibre Native for Swift: the binding of mln-rs's C API.
//
// Generated from mln-rs's binding model by `binding-gen emit swift`; don't
// edit it.

internal import CMapLibreNative

/// A point on the map.
public struct LatLng: Hashable, Sendable {
  public var latitude: Double
  public var longitude: Double

  /// The lat lng of these values.
  public init(latitude: Double, longitude: Double) {
    self.latitude = latitude
    self.longitude = longitude
  }
}

extension LatLng {
  init(decoding raw: mln_lat_lng) throws(MapLibreError) {
    self.init(latitude: raw.latitude, longitude: raw.longitude)
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_lat_lng {
    var raw = mln_lat_lng()
    raw.latitude = latitude
    raw.longitude = longitude
    return raw
  }
}

/// The overlays that show how the map draws, each a bit of its own.
public struct DebugOverlays: OptionSet, Hashable, Sendable {
  public let rawValue: UInt64

  public init(rawValue: UInt64) {
    self.rawValue = rawValue
  }

  /// The borders of each tile.
  public static let tileBorders = DebugOverlays(rawValue: 1 << 0)

  /// The boxes that keep labels apart, which ``DebugOverlays/tileBorders`` and
  /// ``DebugOverlays/tileBorders`` draw beside.
  public static let collision = DebugOverlays(rawValue: 1 << 40)

  /// Every overlay.
  public static let all: DebugOverlays = [.tileBorders, .collision]
}

/// Space around the map's center, in pixels.
public struct Edges: Hashable, Sendable {
  public var top: Double?
  public var bottom: Double?

  /// The edges of these values.
  public init(top: Double? = nil, bottom: Double? = nil) {
    self.top = top
    self.bottom = bottom
  }
}

extension Edges {
  init(decoding raw: mln_edges) throws(MapLibreError) {
    self.init(
      top: raw.fields & MLN_EDGE_TOP.rawValue != 0 ? raw.top : nil,
      bottom: raw.fields & MLN_EDGE_BOTTOM.rawValue != 0 ? raw.bottom : nil
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_edges {
    var raw = mln_edges()
    if let top {
      raw.fields |= MLN_EDGE_TOP.rawValue
      raw.top = top
    }
    if let bottom {
      raw.fields |= MLN_EDGE_BOTTOM.rawValue
      raw.bottom = bottom
    }
    return raw
  }
}

/// How the camera moves.
public struct CameraOptions: Hashable, Sendable {
  /// Where the camera looks, or none to keep its center.
  public var center: LatLng?
  public var padding: Edges
  /// Where the map draws from now on, or none to keep its surface.
  public var surface: Surface?

  /// The camera options of these values.
  public init(center: LatLng? = nil, padding: Edges = .init(), surface: Surface? = nil) {
    self.center = center
    self.padding = padding
    self.surface = surface
  }
}

extension CameraOptions {
  init(decoding raw: mln_camera_options) throws(MapLibreError) {
    try self.init(
      center: raw.fields & MLN_CAMERA_OPTION_CENTER.rawValue != 0 ? LatLng(decoding: raw.center) : nil,
      padding: Edges(decoding: raw.padding),
      surface: raw.fields & MLN_CAMERA_OPTION_SURFACE.rawValue != 0 ? Surface(decoding: raw.surface) : nil
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_camera_options {
    var raw = mln_camera_options()
    raw.size = cSize(of: mln_camera_options.self)
    if let center {
      raw.fields |= MLN_CAMERA_OPTION_CENTER.rawValue
      raw.center = try center.encode(arena)
    }
    raw.padding = try padding.encode(arena)
    if let surface {
      raw.fields |= MLN_CAMERA_OPTION_SURFACE.rawValue
      raw.surface = try surface.encode(arena)
    }
    return raw
  }
}

/// How the camera is padded, each setting given or kept.
public struct PaddingOptions: Hashable, Sendable {
  /// The camera's padding.
  public var edges: Edges?
  /// The zooms at which the padding applies, of which the map keeps the first as its zoom.
  public var zooms: [Double]?

  /// The padding options of these values.
  public init(edges: Edges? = nil, zooms: [Double]? = nil) {
    self.edges = edges
    self.zooms = zooms
  }
}

extension PaddingOptions {
  func encode(_ arena: Arena) throws(MapLibreError) -> mln_padding_options {
    var raw = mln_padding_options()
    raw.size = cSize(of: mln_padding_options.self)
    if let edges {
      raw.fields |= MLN_PADDING_OPTION_EDGES.rawValue
      raw.edges = try edges.encode(arena)
    }
    if let zooms {
      raw.fields |= MLN_PADDING_OPTION_ZOOMS.rawValue
      let zoomsList = arena.list(zooms)
      raw.zooms = zoomsList.items
      raw.zoom_count = zoomsList.count
    }
    return raw
  }
}

/// What a source reports about itself.
public struct SourceState: Hashable, Sendable {
  /// The zoom that the source has loaded, if any.
  public var zoom: Double?
  /// Why the source failed, or none.
  public var error: MapLibreError.Kind?

  /// The source state of these values.
  public init(zoom: Double? = nil, error: MapLibreError.Kind? = nil) {
    self.zoom = zoom
    self.error = error
  }
}

extension SourceState {
  init(decoding raw: mln_source_state) throws(MapLibreError) {
    self.init(
      zoom: raw.fields & MLN_SOURCE_STATE_ZOOM.rawValue != 0 ? raw.zoom : nil,
      error: MapLibreError.Kind(status: raw.error)
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_source_state {
    var raw = mln_source_state()
    if let zoom {
      raw.fields |= MLN_SOURCE_STATE_ZOOM.rawValue
      raw.zoom = zoom
    }
    raw.error = error?.status ?? MLN_STATUS_OK
    return raw
  }
}

/// Where a map draws.
public enum Surface: Hashable, Sendable {
  /// Nowhere, until it gets a surface.
  case detached

  /// Around a point.
  case anchored(LatLng)
}

extension Surface {
  init(decoding raw: mln_surface) throws(MapLibreError) {
    switch raw.kind {
    case MLN_SURFACE_KIND_DETACHED: self = .detached
    case MLN_SURFACE_KIND_ANCHORED: self = .anchored(try LatLng(decoding: raw.data.anchored))
    default:
      throw MapLibreError(
        .failed,
        message: "a surface of a kind that this binding doesn't know: \(raw.kind.rawValue)"
      )
    }
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_surface {
    var raw = mln_surface()
    switch self {
    case .detached:
      raw.kind = MLN_SURFACE_KIND_DETACHED
    case .anchored(let payload):
      raw.kind = MLN_SURFACE_KIND_ANCHORED
      raw.data.anchored = try payload.encode(arena)
    }
    return raw
  }
}

/// What a map shows and follows.
public struct MapStatus: Hashable, Sendable {
  /// Where the map draws.
  public var surface: Surface
  /// The map that this one follows, if any.
  public var leader: Map?

  /// The map status of these values.
  public init(surface: Surface, leader: Map? = nil) {
    self.surface = surface
    self.leader = leader
  }
}

extension MapStatus {
  init(decoding raw: mln_map_status) throws(MapLibreError) {
    try self.init(
      surface: Surface(decoding: raw.surface),
      leader: raw.leader == 0 ? nil : Map.lent(raw.leader)
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_map_status {
    var raw = mln_map_status()
    raw.size = cSize(of: mln_map_status.self)
    raw.surface = try surface.encode(arena)
    raw.leader = leader?.handle.raw ?? 0
    return raw
  }
}

/// A window of the host's that a map draws into, by its platform's objects.
public struct NativeWindow: Hashable, Sendable {
  /// The window.
  public var window: NativePointer
  /// The window's display, or none for the platform's default one.
  public var display: NativePointer?
  /// The texture that the window shows, or none.
  public var texture: UInt32?
  /// The canvas of the window's page, or none.
  public var canvas: WebObject?

  /// The native window of these values.
  public init(
    window: NativePointer,
    display: NativePointer? = nil,
    texture: UInt32? = nil,
    canvas: WebObject? = nil
  ) {
    self.window = window
    self.display = display
    self.texture = texture
    self.canvas = canvas
  }
}

extension NativeWindow {
  init(decoding raw: mln_native_window) throws(MapLibreError) {
    try self.init(
      window: platformObject(NativePointer(raw.window)),
      display: NativePointer(raw.display),
      texture: raw.texture == 0 ? nil : raw.texture,
      canvas: WebObject(rawValue: raw.canvas)
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_native_window {
    var raw = mln_native_window()
    raw.size = cSize(of: mln_native_window.self)
    raw.window = window.rawValue
    raw.display = display?.rawValue
    raw.texture = texture ?? 0
    raw.canvas = canvas?.rawValue ?? 0
    return raw
  }
}

/// An image of the host's swapchain, by its platform's nonzero integer.
///
/// It is never 0: an optional value holds none.
public struct ImageId: RawRepresentable, Hashable, Sendable {
  public var rawValue: UInt64

  public init?(rawValue: UInt64) {
    guard rawValue != 0 else { return nil }
    self.rawValue = rawValue
  }
}

/// The images that a frame draws into.
public struct FrameImages: Hashable, Sendable {
  /// The image of the frame's colors.
  public var color: ImageId
  /// The image of its depth, or none.
  public var depth: ImageId?

  /// The frame images of these values.
  public init(color: ImageId, depth: ImageId? = nil) {
    self.color = color
    self.depth = depth
  }
}

extension FrameImages {
  init(decoding raw: mln_frame_images) throws(MapLibreError) {
    try self.init(
      color: platformObject(ImageId(rawValue: raw.color)),
      depth: ImageId(rawValue: raw.depth)
    )
  }

  func encode(_ arena: Arena) throws(MapLibreError) -> mln_frame_images {
    var raw = mln_frame_images()
    raw.size = cSize(of: mln_frame_images.self)
    raw.color = color.rawValue
    raw.depth = depth?.rawValue ?? 0
    return raw
  }
}

/// A frame that a map lends its host until one of its methods ends it. Dropping it discards it.
public final class Frame: Hashable, Sendable {
  let handle: Handle

  /// The object of `raw`, a handle that the caller owns.
  init(owning raw: mln_frame) {
    handle = Handle(raw, owned: true)
  }

  deinit {
    guard let raw = handle.takeOwned() else { return }
    callIgnoringFailure { mln_frame_discard(raw, $0) }
  }

  public static func == (lhs: Frame, rhs: Frame) -> Bool {
    lhs === rhs
  }

  public func hash(into hasher: inout Hasher) {
    hasher.combine(ObjectIdentifier(self))
  }

  /// Reads the images that the frame draws into.
  ///
  /// Only on Linux and Windows: elsewhere the library fails with
  /// ``MapLibreError/Kind/unsupported``.
  public func getImages() throws(MapLibreError) -> FrameImages {
    var out = mln_frame_images()
    out.size = cSize(of: mln_frame_images.self)
    try call {
      mln_frame_get_images(handle.raw, &out, $0)
    }
    return try FrameImages(decoding: out)
  }

  /// Gives the frame back once the host has shown it `times` times.
  ///
  /// The call ends the object once it succeeds, and leaves it to call again after a failure: a
  /// later call fails with ``MapLibreError/Kind/invalidState``.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/invalidArgument`` when `times` is 0, which leaves the frame to give
  ///     back again.
  public func present(times: UInt32) throws(MapLibreError) {
    try call {
      mln_frame_present(handle.raw, times, $0)
    }
    handle.retire()
  }

  /// Gives the frame back without showing it.
  ///
  /// The call ends the object once it succeeds, and leaves it to call again after a failure: a
  /// later call fails with ``MapLibreError/Kind/invalidState``.
  public func discard() throws(MapLibreError) {
    try call {
      mln_frame_discard(handle.raw, $0)
    }
    handle.retire()
  }
}

/// A map.
public final class Map: Hashable, Sendable {
  let handle: Handle

  /// The object of `raw`, a handle that the caller owns.
  init(owning raw: mln_map) {
    handle = Handle(raw, owned: true)
    Objects.insert(self, for: raw)
  }

  private init(borrowing raw: mln_map) {
    handle = Handle(raw, owned: false)
  }

  /// The host's object of `raw`, a handle that the library lends, or one
  /// that holds the handle without owning it.
  static func lent(_ raw: mln_map) -> Map {
    Objects.find(raw, as: Map.self) ?? Map(borrowing: raw)
  }

  deinit {
    guard let raw = handle.takeOwned() else { return }
    Objects.remove(raw)
    mln_map_release(raw)
  }

  public static func == (lhs: Map, rhs: Map) -> Bool {
    lhs === rhs
  }

  public func hash(into hasher: inout Hasher) {
    hasher.combine(ObjectIdentifier(self))
  }

  /// Creates a map.
  public convenience init(surface: Surface) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    var out: mln_map = 0
    try call {
      mln_map_new(arena.pointer(try surface.encode(arena)), &out, $0)
    }
    self.init(owning: out)
  }

  /// Moves the camera.
  public func jumpTo(options: CameraOptions = .init()) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_map_jump_to(handle.raw, arena.pointer(try options.encode(arena)), $0)
    }
  }

  /// Pads the camera as ``PaddingOptions`` say.
  public func pad(options: PaddingOptions = .init()) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_map_pad(handle.raw, arena.pointer(try options.encode(arena)), $0)
    }
  }

  /// Centers the map, or keeps its center for none, at a zoom, or its zoom for none, and shows
  /// overlays, or keeps its overlays for none.
  public func setCenter(
    center: LatLng? = nil,
    zoom: Double? = nil,
    overlays: DebugOverlays? = nil
  ) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_map_set_center(
        handle.raw,
        try arena.pointer(center.map { (value) throws(MapLibreError) in try value.encode(arena) }),
        arena.pointer(zoom),
        arena.pointer(overlays.map { $0.rawValue }),
        $0
      )
    }
  }

  /// Reads the map's center.
  public func getCenter() throws(MapLibreError) -> LatLng {
    var out = mln_lat_lng()
    try call {
      mln_map_get_center(handle.raw, &out, $0)
    }
    return try LatLng(decoding: out)
  }

  /// Reads the map's zoom, if it has one.
  public func getZoom() -> Double? {
    var out = Double(0)
    var has = false
    callInfallible("mln_map_get_zoom") {
      mln_map_get_zoom(handle.raw, &out, &has, $0)
    }
    guard has else { return nil }
    return out
  }

  /// Reads the overlays that the map shows.
  public func getDebug() -> DebugOverlays {
    var out = UInt64(0)
    callInfallible("mln_map_get_debug") {
      mln_map_get_debug(handle.raw, &out, $0)
    }
    return DebugOverlays(rawValue: out)
  }

  /// Reads a source's state, or none when the map has no such source.
  public func getSourceState(id: String) throws(MapLibreError) -> SourceState? {
    let arena = Arena()
    defer { arena.end() }
    var out = mln_source_state()
    var has = false
    try call {
      mln_map_get_source_state(handle.raw, arena.view(id), &out, &has, $0)
    }
    guard has else { return nil }
    return try SourceState(decoding: out)
  }

  /// Reads where the map draws.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/failed`` when the result holds a kind of union that this binding
  ///     doesn't know, of a newer library's.
  public func getSurface() throws(MapLibreError) -> Surface {
    var out = mln_surface()
    try call {
      mln_map_get_surface(handle.raw, &out, $0)
    }
    return try Surface(decoding: out)
  }

  /// Reads how the camera was last moved, as ``Map/jumpTo(options:)`` takes it.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/failed`` when the result holds a kind of union that this binding
  ///     doesn't know, of a newer library's.
  public func getCamera() throws(MapLibreError) -> CameraOptions {
    var out = mln_camera_options()
    out.size = cSize(of: mln_camera_options.self)
    try call {
      mln_map_get_camera(handle.raw, &out, $0)
    }
    return try CameraOptions(decoding: out)
  }

  /// Reads how the camera was last moved, as ``Map/getCamera()`` does, once the map has applied its
  /// earlier commands.
  public func readCamera() async throws(MapLibreError) -> CameraOptions {
    let arena = Arena()
    defer { arena.end() }
    let pending = Pending<CameraOptions>()
    try call {
      mln_map_read_camera(
        handle.raw,
        arena.completion(pending, { try completionOne($0, mln_camera_options.self) { try CameraOptions(decoding: $0) } }),
        $0
      )
    }
    arena.commit()
    return try await pending.value
  }

  /// Reads what the map shows and follows.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/failed`` when the result holds a kind of union that this binding
  ///     doesn't know, of a newer library's.
  public func getStatus() throws(MapLibreError) -> MapStatus {
    return try handle.lending {
      var out = mln_map_status()
      out.size = cSize(of: mln_map_status.self)
      try call {
        mln_map_get_status(handle.raw, &out, $0)
      }
      return try MapStatus(decoding: out)
    }
  }

  /// Reads the map that this one follows, if any.
  ///
  /// The result is a new object of the caller's.
  public func getLeader() throws(MapLibreError) -> Map? {
    var out: mln_map = 0
    try call {
      mln_map_get_leader(handle.raw, &out, $0)
    }
    return out == 0 ? nil : Map(owning: out)
  }

  /// Follows another map, or stops following for none.
  public func follow(leader: Map? = nil) throws(MapLibreError) {
    try call {
      mln_map_follow(handle.raw, leader?.handle.raw ?? 0, $0)
    }
  }

  /// Draws into a window from now on.
  public func setWindow(window: NativeWindow) throws(MapLibreError) {
    let arena = Arena()
    defer { arena.end() }
    try call {
      mln_map_set_window(handle.raw, arena.pointer(try window.encode(arena)), $0)
    }
  }

  /// Reads the window that the map draws into.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/notFound`` when the map has no window.
  public func getWindow() throws(MapLibreError) -> NativeWindow {
    var out = mln_native_window()
    out.size = cSize(of: mln_native_window.self)
    try call {
      mln_map_get_window(handle.raw, &out, $0)
    }
    return try NativeWindow(decoding: out)
  }

  /// Lends the map's next frame, drawn into `images`, or none while the map has no surface to draw.
  ///
  /// The result is a new object of the caller's.
  public func acquireFrame(images: FrameImages) throws(MapLibreError) -> Frame? {
    let arena = Arena()
    defer { arena.end() }
    var out: mln_frame = 0
    try call {
      mln_map_acquire_frame(handle.raw, arena.pointer(try images.encode(arena)), &out, $0)
    }
    return out == 0 ? nil : Frame(owning: out)
  }
}

/// Values of every shape.
public enum Values {
  /// The most maps at once.
  public static func maxMaps() -> UInt32 {
    mln_values_max_maps()
  }
}
