import Testing

@testable import MapLibreNative

extension MapLibreNativeTests {
  /// Rendering: offscreen sessions and exported frames.
  @Suite struct Rendering {
    static let offscreen = RenderTarget.offscreen(
      OffscreenTarget(logicalSize: LogicalSize(width: 64, height: 32))
    )

    @Test func aMapRendersOffscreenAndReadsBack() async throws {
      let (runtime, map) = try await makeMap(style: westBlueStyle, mode: .static)
      let session = try await map.attach(
        target: Self.offscreen,
        options: RenderSessionAttachOptions(
          driver: .coreWorker,
          producerSyncKinds: [],
          keepDepth: false
        )
      ).value
      // The image waits for the GeoJSON source's tiles, which the library's
      // threads make.
      try await map.requestStillImage()
      let image = try await session.readTexture()
      #expect([image.width, image.height] == [64, 32])
      #expect(pixel(image, x: 16, y: 16) == [0, 0, 255, 255])
      #expect(pixel(image, x: 48, y: 16) == [255, 0, 0, 255])
      try await session.release()
      try await release(runtime, map)
    }

    /// The session once it's attached, or nil when the platform can't
    /// attach it.
    func readyUnlessUnsupported<Object>(
      _ started: Started<Object>
    ) async throws(MapLibreError) -> Object? {
      do {
        return try await started.value
      } catch  where error.kind == .unsupported {
        return nil
      }
    }

    /// The size in pixels of `frame`'s texture, of the kind that its ring
    /// exports.
    func textureSize(
      of frame: AcquiredFrame,
      exporting kind: GpuExportKind
    ) throws -> (width: UInt32, height: UInt32, scaleFactor: Double)? {
      switch kind {
      case .ioSurface:
        let surface = try frame.getIoSurface()
        return (surface.width, surface.height, surface.scaleFactor)
      case .opaqueFd:
        let memory = try frame.getOpaqueFd()
        #expect(memory.fd >= 0)
        return (memory.width, memory.height, memory.scaleFactor)
      default:
        Issue.record("the ring exports \(kind)")
        return nil
      }
    }

    /// Renders a frame of `token` and acquires it.
    func renderAndAcquire(
      _ session: RenderSession,
      _ frames: Signal,
      token: UInt64
    ) async throws -> AcquiredFrame {
      try session.demandFrame(demand: FrameDemand(flags: .force, token: token))
      var results = try session.drainFrameResults()
      var wakes = frames.makeAsyncIterator()
      while results.isEmpty {
        _ = await wakes.next()
        results = try session.drainFrameResults()
      }
      #expect(results.map(\.token) == [token])
      #expect(results.first?.disposition == .rendered)
      return try #require(try session.acquireFrame())
    }

    @Test func anExportedRingLendsItsFramesUntilAReleaseOrDiscardEndsThem() async throws {
      let (runtime, map) = try await makeMap()
      let frames = Signal()
      // Without a device, the session renders on the first of the platform's
      // backends whose device exports one of the kinds: IOSurfaces on
      // Apple's platforms, and Vulkan memory elsewhere.
      let started = try map.attach(
        target: .exportedRing(
          ExportedRingTarget(
            logicalSize: LogicalSize(width: 64, height: 32),
            textureCount: 3,
            exportKinds: [.ioSurface, .opaqueFd],
            androidHardwareBufferUsage: 0
          )
        ),
        options: RenderSessionAttachOptions(
          driver: .coreWorker,
          producerSyncKinds: [],
          frameWake: frames,
          keepDepth: false
        )
      )
      guard let session = try await readyUnlessUnsupported(started) else {
        try await release(runtime, map)
        try Test.cancel("the platform's devices export none of the kinds")
      }
      let capabilities = try session.getCapabilities()
      let finished = GpuSync(kind: .cpuComplete, handle: 0, value: 0)

      // Without producer sync kinds, a frame finishes before it's acquired.
      let first = try await renderAndAcquire(session, frames, token: 1)
      #expect(try first.getResult().token == 1)
      #expect(try first.getProducerSync().kind == .cpuComplete)
      // The texture has the ring's size in pixels.
      let texture = try #require(try textureSize(of: first, exporting: capabilities.exportKind))
      let size = try RenderTarget.computePhysicalSize(
        extent: LogicalExtent(width: 64, height: 32, scaleFactor: texture.scaleFactor)
      )
      #expect([size.width, size.height] == [texture.width, texture.height])

      // A view holds the frame, so a release fails and leaves it to release
      // again once the view ends.
      let view = try first.viewBegin()
      let busy = #expect(throws: MapLibreError.self) {
        try first.release(consumerCompletion: finished)
      }
      #expect(busy?.kind == .busy)
      view.close()
      try first.release(consumerCompletion: finished)
      let ended = #expect(throws: MapLibreError.self) { try first.getResult() }
      #expect(ended?.kind == .invalidState)

      // A discard ends the frame even while a view of it is open.
      let second = try await renderAndAcquire(session, frames, token: 2)
      let secondView = try second.viewBegin()
      try second.discard()
      let discarded = #expect(throws: MapLibreError.self) { try second.getResult() }
      #expect(discarded?.kind == .invalidState)
      secondView.close()

      try await session.release()
      try await release(runtime, map)
    }
  }
}
