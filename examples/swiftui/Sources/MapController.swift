// A continuous map on a CAMetalLayer. The view reports itself, its size and
// its scale factor, and the scene reports whether the window shows. The
// controller attaches a render session to the view's layer, and keeps the map
// and the session in line with them.

import Foundation
import MapLibreNative
import Observation
import QuartzCore

/// What the status line says.
enum MapStatus: Equatable {
  case loading
  case loaded
  case failed(String)
}

@MainActor @Observable
final class MapController {
  let catalog: StyleCatalog

  /// The style that the map shows, which the app keeps for its next launch.
  /// Setting it loads the style.
  var style: MapStyle {
    didSet {
      guard style != oldValue else { return }
      UserDefaults.standard.set(style.id, forKey: Self.styleKey)
      loadStyle()
    }
  }

  /// The defaults key of the style's ID, which a launch argument such as
  /// `-style dark` also sets.
  private static let styleKey = "style"

  private(set) var status = MapStatus.loading

  /// Moves the map's camera with the view's input, once the map exists.
  @ObservationIgnored private(set) var gestures: GestureRecognizer?

  @ObservationIgnored private var runtime: Runtime?
  @ObservationIgnored private var map: Map?
  @ObservationIgnored private var session: RenderSession?
  /// Wakes when the session has frame results to drain.
  @ObservationIgnored private let frames = Signal()
  /// The tasks that follow the runtime's events and the session's frames.
  @ObservationIgnored private var listeners: [Task<Void, Never>] = []

  // What the view reports.
  @ObservationIgnored private weak var view: MetalView?
  @ObservationIgnored private var size: LogicalSize?
  @ObservationIgnored private var scaleFactor: Double?
  @ObservationIgnored private var visible = true

  // What the session has.
  @ObservationIgnored private var sessionExtent: LogicalExtent?
  @ObservationIgnored private var hasTarget = false

  // Changes to the map and the session run one at a time, in order.
  @ObservationIgnored private var started = false
  @ObservationIgnored private var changes: Task<Void, Never>?
  @ObservationIgnored private var changeQueued = false

  init(catalog: StyleCatalog) {
    self.catalog = catalog
    let saved = UserDefaults.standard.string(forKey: Self.styleKey)
    style = catalog.styles.first { $0.id == saved } ?? catalog.defaultStyle
  }

  func start() {
    started = true
    update()
  }

  /// Releases the session, and then the map and the runtime that it uses,
  /// after any change in flight.
  func stop() {
    started = false
    let previous = changes
    changes = Task {
      await previous?.value
      for listener in listeners { listener.cancel() }
      listeners = []
      let (session, map, runtime) = (session, map, runtime)
      gestures = nil
      self.session = nil
      self.map = nil
      self.runtime = nil
      sessionExtent = nil
      hasTarget = false
      try? await session?.release()
      try? await map?.release()
      try? await runtime?.release()
    }
  }

  /// The view, while it's in a window.
  func setView(_ view: MetalView?) {
    self.view = view
    update()
  }

  func setSize(_ size: LogicalSize) {
    self.size = size
    update()
  }

  func setScaleFactor(_ scaleFactor: Double) {
    self.scaleFactor = scaleFactor
    update()
  }

  func setVisible(_ visible: Bool) {
    self.visible = visible
    update()
  }

  /// Brings the map and the session in line with what the view last
  /// reported.
  private func update() {
    guard started, !changeQueued else { return }
    changeQueued = true
    let previous = changes
    changes = Task {
      await previous?.value
      changeQueued = false
      do {
        try await applyChanges()
      } catch {
        fail(error)
      }
    }
  }

  private func applyChanges() async throws {
    guard started, let size, let scaleFactor else { return }

    // The view can't show frames, as when the app goes to the background or
    // the view leaves its window. The session lets go of the layer and keeps
    // its tiles for when the view shows again.
    guard visible, let view else {
      if let session, hasTarget {
        hasTarget = false
        _ = try await session.releaseTarget()
      }
      return
    }
    if case .failed = status, map == nil { return }

    let extent = LogicalExtent(width: size.width, height: size.height, scaleFactor: scaleFactor)
    let map: Map
    if let current = self.map {
      map = current
    } else {
      map = try await createMap(extent: extent)
    }
    guard let session else {
      try await attach(map: map, view: view, extent: extent)
      return
    }
    if !hasTarget {
      _ = try await session.setTarget(view.target(size: size))
      hasTarget = true
    }
    // The session resizes the map with it, and takes a new scale factor when
    // the view moves to a display of another density.
    if sessionExtent != extent {
      try session.resize(extent)
      sessionExtent = extent
    }
  }

  private func createMap(extent: LogicalExtent) async throws -> Map {
    let runtime = try Runtime()
    self.runtime = runtime
    let events = try runtime.events()
    listeners.append(
      Task { [weak self] in
        do {
          for try await event in events { self?.handle(event) }
        } catch {
          self?.fail(error)
        }
      }
    )

    let map = try await runtime.createMap(
      MapOptions(
        initialExtent: extent,
        mapMode: .continuous,
        eventMask: [.mapStyleLoaded, .mapLoadingFailed, .mapRenderError]
      )
    ).value
    self.map = map
    gestures = try map.createGestureRecognizer()
    try map.updateCamera(
      .jump,
      options: CameraOptions(
        center: LatLng(latitude: 48.8584, longitude: 2.2945),
        zoom: 15.5,
        bearing: -30,
        pitch: 55
      )
    )
    loadStyle()
    return map
  }

  /// Attaches a session to the view's layer, on a device that the session
  /// creates, which renders on a library thread.
  private func attach(map: Map, view: MetalView, extent: LogicalExtent) async throws {
    let session = try await map.attach(
      view.target(size: LogicalSize(width: extent.width, height: extent.height)),
      options: RenderSessionAttachOptions(
        driver: .coreWorker,
        producerSyncKinds: [],
        frameWake: frames,
        keepDepth: false
      )
    ).value
    self.session = session
    hasTarget = true
    sessionExtent = extent
    listeners.append(
      Task { [weak self, frames] in
        for await _ in frames { self?.drainFrameResults() }
      }
    )
    // The library demands each frame at a refresh of the display that shows
    // the view.
    try session.setFramePacing(FramePacingOptions(view: NativePointer(view.pointer)))
  }

  private func loadStyle() {
    guard let map else { return }
    status = .loading
    do {
      switch style.source {
      case .url(let url): try map.setStyleURL(url)
      case .json(let json): try map.setStyleJSON(json)
      }
      if let camera = style.camera {
        try map.updateCamera(.ease, options: camera, animation: AnimationOptions(durationMs: 800))
      }
    } catch {
      fail(error)
    }
  }

  private func handle(_ event: RuntimeEvent) {
    guard let map, event.source == map else { return }
    switch event.eventType {
    case .mapStyleLoaded:
      if status == .loading { status = .loaded }
      if let terrain = style.terrain {
        Task {
          do {
            try await map.addTerrain(terrain)
          } catch {
            fail("Couldn't add the terrain: \(error)")
          }
        }
      }
    case .mapLoadingFailed, .mapRenderError:
      fail(event.message ?? "The map failed to load.")
    default:
      break
    }
  }

  private func drainFrameResults() {
    guard let session else { return }
    do {
      let results = try session.drainFrameResults()
      if results.contains(where: { $0.disposition == .failed }) {
        fail((try? session.failure()) ?? "The map failed to render a frame.")
      }
    } catch {
      fail(error)
    }
  }

  private func fail(_ error: any Error) {
    fail(String(describing: error))
  }

  /// Shows an error until another style loads.
  private func fail(_ message: String) {
    print("Map error: \(message)")
    if case .failed = status { return }
    status = .failed(message)
  }
}

extension Map {
  /// Adds `terrain` to the loaded style: its source, the style's terrain on
  /// it, a hillshade under the layer that it names, if the style has it, and a
  /// sky if the style has none.
  fileprivate func addTerrain(_ terrain: Terrain) async throws {
    _ = try await addStyleSourceJSON(sourceID: Terrain.sourceID, sourceJSON: terrain.source).value
    _ = try await setStyleRootProperty(propertyName: "terrain", propertyValue: terrain.terrain)
      .value
    if let hillshade = terrain.hillshade {
      let layers = try await listStyleLayers()
      let before = layers.contains { $0.id == hillshade.before } ? hillshade.before : nil
      _ = try await addStyleLayerJSON(hillshade.layer, beforeLayerID: before).value
    }
    if let sky = terrain.sky, try await styleRootProperty(propertyName: "sky") == nil {
      _ = try await setStyleRootProperty(propertyName: "sky", propertyValue: sky).value
    }
  }
}
