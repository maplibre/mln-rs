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
        options: MapOptions(
          initialExtent: LogicalExtent(width: 8, height: 8, scaleFactor: 1),
          mapMode: .continuous
        )
      ).value
      let styled = try map.setStyleUrl(url: "test://style.json")

      var iterator = requests.makeAsyncIterator()
      let requested = try #require(try await iterator.next())
      #expect(requested.info.kind == .style)
      #expect(requested.info.requestedUrl == "test://style.json")
      try requested.request.complete(response: Self.ok(Self.emptyStyle))
      // The answer consumed the request.
      let again = #expect(throws: MapLibreError.self) {
        try requested.request.complete(response: Self.ok(Self.emptyStyle))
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
        options: MapOptions(
          initialExtent: LogicalExtent(width: 8, height: 8, scaleFactor: 1),
          mapMode: .continuous
        )
      ).value
      let styled = try map.setStyleUrl(url: "test://style.json")

      var iterator = second.makeAsyncIterator()
      let requested = try #require(try await iterator.next())
      #expect(requested.info.requestedUrl == "test://style.json")
      try requested.request.complete(response: Self.ok(Self.emptyStyle))
      _ = try await styled.value

      second.finish()
      try await map.release()
      try await runtime.release()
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
          _ = try await runtime.setResourceTransform(transform: transform).value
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
              parameters: [UrlQueryParameter(name: "key", value: "secret")]
            )
          ])
          _ = try await runtime.setResourceTransform(transform: rules).value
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
        try GpuDevice.create(
          options: GpuDeviceOptions(
            adapterUuid: Array(repeating: 0, count: 7),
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

    @Test func aSourceTypesStreamEndsOnceItsBuilderDropsIt() async throws {
      var builder: RegistryBuilder? = RegistryBuilder()
      let requests = try #require(builder).tileRequests(
        options: PluginSourceTypeOptions(name: "test.swift-source", kind: .raster)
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
          options: PluginSourceTypeOptions(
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
      _ = try builder.tileRequests(options: fits)
      let twice = #expect(throws: MapLibreError.self) { try builder.tileRequests(options: fits) }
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
