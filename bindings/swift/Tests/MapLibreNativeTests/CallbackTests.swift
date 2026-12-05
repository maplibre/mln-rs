import Foundation
import Testing

@testable import MapLibreNative

extension MapLibreNativeTests {
  /// Registrations: synchronous callbacks and their rules, a stream's
  /// callback that hands the host objects, and plugin sources.
  @Suite struct Callbacks {
    static let emptyStyle = Array(#"{"version":8,"sources":{},"layers":[]}"#.utf8)

    static func ok(_ bytes: [UInt8]) -> ResourceResponse {
      ResourceResponse(
        status: .ok,
        errorReason: .other,
        bytes: bytes,
        mustRevalidate: false,
        noStore: false
      )
    }

    @Test func aProviderServesTheRequestsThatItsRoutesMatch() async throws {
      let runtime = try Runtime()
      let requests = try runtime.resourceRequests(
        routes: [ResourceRoute(kinds: [], flags: .glob, url: "test://**")]
      )
      let map = try await runtime.createMap(
        MapOptions(
          initialExtent: LogicalExtent(width: 8, height: 8, scaleFactor: 1),
          mapMode: .continuous
        )
      ).value
      let styled = try map.setStyleURL("test://style.json")

      var iterator = requests.makeAsyncIterator()
      let requested = try #require(try await iterator.next())
      #expect(requested.info.kind == .style)
      #expect(requested.info.requestedURL == "test://style.json")
      try requested.request.complete(Self.ok(Self.emptyStyle))
      // The answer consumed the request.
      let again = #expect(throws: MapLibreError.self) {
        try requested.request.complete(Self.ok(Self.emptyStyle))
      }
      #expect(again?.kind == .invalidState)
      _ = try await styled.value

      requests.finish()
      try await map.release()
      try await runtime.release()
    }

    @Test func finishingAReplacedProviderKeepsItsReplacement() async throws {
      let runtime = try Runtime()
      let routes = [ResourceRoute(kinds: [], flags: .glob, url: "test://**")]
      let first = try runtime.resourceRequests(routes: routes)
      let second = try runtime.resourceRequests(routes: routes)
      first.finish()
      let map = try await runtime.createMap(
        MapOptions(
          initialExtent: LogicalExtent(width: 8, height: 8, scaleFactor: 1),
          mapMode: .continuous
        )
      ).value
      let styled = try map.setStyleURL("test://style.json")

      var iterator = second.makeAsyncIterator()
      let requested = try #require(try await iterator.next())
      #expect(requested.info.requestedURL == "test://style.json")
      try requested.request.complete(Self.ok(Self.emptyStyle))
      _ = try await styled.value

      second.finish()
      try await map.release()
      try await runtime.release()
    }

    @Test(.timeLimit(.minutes(1)))
    func aTransformsClosureRewritesTheURLsThatReachTheNetwork() async throws {
      let server = try StyleServer()
      let runtime = try Runtime()
      let transform = ResourceTransform(callback: { kind, url in
        kind == .style && url == "test://style.json" ? "\(server.url)/moved.json" : nil
      })
      _ = try await runtime.setResourceTransform(transform).value
      let map = try await runtime.createMap(
        MapOptions(
          initialExtent: LogicalExtent(width: 8, height: 8, scaleFactor: 1),
          mapMode: .static
        )
      ).value
      let styled = try map.setStyleURL("test://style.json")
      #expect(try await server.request.value.hasPrefix("GET /moved.json "))
      _ = try await styled.value
      try await release(runtime, map)
    }

    @Test(.timeLimit(.minutes(1)))
    func aReplacedOrClearedTransformReleasesItsClosure() async throws {
      let runtime = try Runtime()
      for clear in [false, true] {
        let dropped: Pending<Void>
        do {
          let probe = Probe()
          dropped = probe.dropped
          let transform = ResourceTransform(callback: { _, url in
            _ = probe
            return url
          })
          _ = try await runtime.setResourceTransform(transform).value
        }
        if clear {
          _ = try await runtime.clearResourceTransform().value
        } else {
          // Rules stand in for a callback.
          let rules = ResourceTransform(rules: [
            ResourceTransformRule(
              kinds: .style,
              flags: .glob,
              url: "https://example.com/**",
              parameters: [URLQueryParameter(name: "key", value: "secret")]
            )
          ])
          _ = try await runtime.setResourceTransform(rules).value
        }
        // The library releases the closure on one of its threads.
        try await dropped.value
      }
      try await runtime.release()
    }

    @Test(.timeLimit(.minutes(1)))
    func aRegistrationInTheOptionsOfARefusedCallIsDroppedOnce() async throws {
      var probe: Probe? = Probe()
      let dropped = try #require(probe).dropped
      let locks = Counter()
      let error = #expect(throws: MapLibreError.self) {
        try GPUDevice.create(
          GPUDeviceOptions(
            adapterUUID: Array(repeating: 0, count: 7),
            queueLock: QueueLock(callback: { [probe] _ in
              _ = probe
              locks.add()
            })
          )
        )
      }
      #expect(error?.kind == .invalidArgument)
      #expect(locks.value == 0)
      probe = nil
      try await dropped.value
    }

    /// A red background with a fill from a source of the plugin source type
    /// test.swift-source, in the color of its features' property.
    static let pluginStyle = """
      {"version":8,
       "sources":{"plugin":{"type":"test.swift-source"}},
       "layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}},
         {"id":"fill","type":"fill","source":"plugin",
          "paint":{"fill-color":["get","color"],"fill-antialias":false}}]}
      """

    /// A tile's GeoJSON that covers it with a blue feature.
    static let blueTile = """
      {"type":"FeatureCollection","features":[{"type":"Feature",
       "properties":{"color":"blue"},
       "geometry":{"type":"Polygon","coordinates":[[[-179,-85],[179,-85],[179,85],[-179,85],[-179,-85]]]}}]}
      """

    @Test(.timeLimit(.minutes(1)))
    func aSourceTypeServesTheTilesThatAMapDraws() async throws {
      let builder = RegistryBuilder()
      try builder.registerBuiltins()
      let requests = try builder.tileRequests(
        PluginSourceTypeOptions(
          name: "test.swift-source",
          kind: .geometry(PluginGeometrySourceOptions())
        )
      )
      let runtime = try Runtime(RuntimeOptions(registry: try builder.build()))
      let map = try await runtime.createMap(
        MapOptions(
          initialExtent: LogicalExtent(width: 64, height: 32, scaleFactor: 1),
          mapMode: .static
        )
      ).value
      _ = try await map.setStyleJSON(Self.pluginStyle).value
      let session = try await map.attach(
        Rendering.offscreen,
        options: RenderSessionAttachOptions(
          driver: .coreWorker,
          producerSyncKinds: [],
          keepDepth: false
        )
      ).value

      // The source answers each fetch, which the still image waits for.
      let served = Task {
        for try await requested in requests {
          let tile = PluginTileJSON(json: Self.blueTile, times: PluginTileTimes())
          try requested.request.deliver(
            requested.info.sourceID == "plugin" ? .geoJSON(tile) : .missing
          )
        }
      }
      try await map.requestStillImage()
      let image = try await session.readTexture()
      #expect(pixel(image, x: 32, y: 16) == [0, 0, 255, 255])
      requests.finish()
      try await served.value
      try await session.release()
      try await release(runtime, map)
    }

    @Test func aSourceTypesStreamEndsOnceItsBuilderDropsIt() async throws {
      var builder: RegistryBuilder? = RegistryBuilder()
      let requests = try #require(builder).tileRequests(
        PluginSourceTypeOptions(name: "test.swift-source", kind: .raster)
      )
      builder = nil
      var iterator = requests.makeAsyncIterator()
      #expect(try await iterator.next() == nil)
    }

    @Test func aKindsOptionsReachTheLibrary() throws {
      let builder = RegistryBuilder()
      // A buffer this wide overflows a 512 pixel tile's coordinates.
      let tooWide = #expect(throws: MapLibreError.self) {
        try builder.tileRequests(
          PluginSourceTypeOptions(
            name: "test.swift-source",
            kind: .geometry(PluginGeometrySourceOptions(buffer: 70000))
          )
        )
      }
      #expect(tooWide?.kind == .invalidArgument)
      let fits = PluginSourceTypeOptions(
        name: "test.swift-source",
        kind: .geometry(PluginGeometrySourceOptions(buffer: 64))
      )
      _ = try builder.tileRequests(fits)
      let twice = #expect(throws: MapLibreError.self) { try builder.tileRequests(fits) }
      #expect(twice?.kind == .alreadyExists)
    }
  }
}

/// An object whose end a test awaits.
final class Probe: Sendable {
  /// Resolves when the probe goes away.
  let dropped = Pending<Void>()

  deinit {
    dropped.resolve(.success(()))
  }
}
