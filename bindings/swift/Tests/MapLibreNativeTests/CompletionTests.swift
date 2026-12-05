import Testing

@testable import MapLibreNative

extension MapLibreNativeTests {
  /// Completions: async functions, commands' `Pending` results and started
  /// objects.
  @Suite struct Completions {
    @Test func anAsyncFunctionReturnsItsWorksValue() async throws {
      let directory = try TemporaryDirectory()
      let runtime = try Runtime(options: RuntimeOptions(cachePath: directory.path("cache.db")))
      try await runtime.runCacheDatabaseOperation(operation: .pack)
      try await runtime.setMaximumAmbientCacheSize(size: 1 << 20)
      try await runtime.release()
    }

    @Test func aCommandIsSentBeforeItsResultIsAwaited() async throws {
      let (runtime, map) = try await makeMap()
      // Commands run in the order they're sent: the second style wins.
      let first = try map.setStyleJson(json: westBlueStyle)
      let second = try map.setStyleJson(json: redStyle)
      _ = try await second.value
      // A result can be awaited again, and after a later command's.
      _ = try await first.value
      _ = try await first.value
      try await release(runtime, map)
    }

    @Test func aCommandThatFailsToSendThrowsAtOnce() async throws {
      let (runtime, map) = try await makeMap()
      try await map.release()
      let error = #expect(throws: MapLibreError.self) { try map.setStyleJson(json: redStyle) }
      #expect(error?.kind == .invalidState)
      try await runtime.release()
    }

    @Test func aFailedCommandThrowsWhenAwaited() async throws {
      let (runtime, map) = try await makeMap()
      let pending = try map.setStyleJson(json: "{")
      let error = await #expect(throws: MapLibreError.self) { _ = try await pending.value }
      #expect(error?.kind == .invalidArgument)
      try await release(runtime, map)
    }

    @Test func aStartedObjectIsThereAtOnceAndAwaitsItsReadiness() async throws {
      let runtime = try Runtime()
      let started = try runtime.createMap(
        options: MapOptions(
          initialExtent: LogicalExtent(width: 8, height: 8, scaleFactor: 1),
          mapMode: .continuous
        )
      )
      let map = try await started.value
      #expect(map === started.object)
      try await release(runtime, map)
    }

    @Test func aCancelledWaitThrowsAndLeavesTheWorkToOtherWaits() async throws {
      let pending = Pending<Int>()
      let cancelled = Task { try await pending.value }
      cancelled.cancel()
      let error = await #expect(throws: MapLibreError.self) { try await cancelled.value }
      #expect(error?.kind == .cancelled)
      pending.resolve(.success(7))
      #expect(try await pending.value == 7)
    }

    @Test func workThatTheLibraryDropsIsCancelled() async throws {
      let pending = Pending<Void>()
      let arena = Arena()
      let completion = arena.completion(pending, completionNone)
      #expect(completion.pointee.user_data != nil)
      // Without a commit, the arena releases the user data, as the library
      // drops a completion that it never calls.
      arena.end()
      let error = await #expect(throws: MapLibreError.self) { try await pending.value }
      #expect(error?.kind == .cancelled)
    }
  }
}
