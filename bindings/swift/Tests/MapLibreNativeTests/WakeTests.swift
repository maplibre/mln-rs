import Foundation
import Testing

@testable import MapLibreNative

extension MapLibreNativeTests {
  /// Wakes: a `Signal` that the library wakes.
  @Suite struct Wakes {
    @Test func aSignalYieldsForWakesBeforeAndWhileItsConsumerWaits() async throws {
      let signal = Signal()
      // Wakes before the wait coalesce into one.
      signal.wake()
      signal.wake()
      var iterator = signal.makeAsyncIterator()
      #expect(await iterator.next() != nil)
      let waiting = Task {
        var iterator = signal.makeAsyncIterator()
        return await iterator.next() != nil
      }
      signal.wake()
      #expect(await waiting.value)
    }

    @Test func aFinishedSignalEndsAndDropsLaterWakes() async {
      let signal = Signal()
      signal.finish()
      signal.wake()
      var iterator = signal.makeAsyncIterator()
      #expect(await iterator.next() == nil)
    }

    @Test func aSessionsFrameWakeSignalsItsFrames() async throws {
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
      try session.demandFrame(demand: FrameDemand(flags: .force, token: 7))
      var results = try session.drainFrameResults()
      var wakes = frames.makeAsyncIterator()
      while results.isEmpty {
        _ = await wakes.next()
        results = try session.drainFrameResults()
      }
      #expect(results.map(\.token) == [7])
      #expect(results.first?.disposition == .rendered)
      try await session.release()
      try await release(runtime, map)
    }
  }
}
