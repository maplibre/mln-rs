import Testing

@testable import MapLibreNative

extension MapLibreNativeTests {
  /// Objects: their identity, and their teardown.
  @Suite struct Objects {
    @Test func objectsCompareByIdentity() throws {
      let first = RegistryBuilder()
      let second = RegistryBuilder()
      #expect(first == first)
      #expect(first != second)
      #expect(Set([first, first, second]).count == 2)
    }

    @Test func aReleasedObjectFailsASecondReleaseAndIgnoresADispose() async throws {
      let runtime = try Runtime()
      try await runtime.release()
      let again = await #expect(throws: MapLibreError.self) { try await runtime.release() }
      #expect(again?.kind == .invalidState)
      // A dispose after any teardown leaves the object as it is.
      try runtime.dispose()
    }

    @Test func aDisposedObjectFailsItsReleaseAndIgnoresADispose() async throws {
      let runtime = try Runtime()
      try runtime.dispose()
      try runtime.dispose()
      let release = await #expect(throws: MapLibreError.self) { try await runtime.release() }
      #expect(release?.kind == .invalidState)
    }

    @Test func droppingAnObjectTearsItDown() async throws {
      // A runtime with maps fails its release: the map that goes away
      // disposes of itself, which lets the runtime's release finish.
      let runtime = try Runtime()
      var map: Map? = try await runtime.createMap(
        options: MapOptions(
          initialExtent: LogicalExtent(width: 8, height: 8, scaleFactor: 1),
          mapMode: .continuous
        )
      ).value
      #expect(map != nil)
      map = nil
      try await runtime.release()
    }

    @Test func anOffscreenSessionLendsNoFrames() async throws {
      let (runtime, map) = try await makeMap()
      let frames = Signal()
      let session = try await map.attach(
        target: .offscreen(OffscreenTarget(logicalSize: LogicalSize(width: 64, height: 32))),
        options: RenderSessionAttachOptions(
          driver: .coreWorker,
          producerSyncKinds: [],
          frameWake: frames,
          keepDepth: false
        )
      ).value
      let error = #expect(throws: MapLibreError.self) { try session.acquireFrame() }
      #expect(error?.kind == .unsupported)
      try await session.release()
      try await release(runtime, map)
    }
  }
}
