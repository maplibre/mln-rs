import Testing

@testable import MapLibreNative

extension MapLibreNativeTests {
  /// Streams: a stream callback's calls as an `EventStream` of its items.
  @Suite struct Streams {
    @Test func callsArriveInOrderAsItems() async throws {
      let directory = try TemporaryDirectory()
      let cache = try directory.corruptCache()
      let received = try await withSynchronousLogs {
        let messages = try Logging.messages(platformSeverities: [])
        try await openCache(cache)
        Logging.clearCallback()
        var received: [LogMessage] = []
        for try await message in messages {
          received.append(message)
        }
        return received
      }
      let database = received.filter { $0.event == .database }
      #expect(database.map(\.severity) == [.error, .warning])
      #expect(database.first?.message.contains("file is not a database") == true)
      // A database error's code is SQLite's: SQLITE_NOTADB.
      #expect(database.first?.code == 26)
    }

    @Test(arguments: ["replaced", "cleared"])
    func endingTheCallbackEndsTheStream(how: String) async throws {
      try await withSynchronousLogs {
        let messages = try Logging.messages(platformSeverities: [])
        if how == "replaced" {
          _ = try Logging.messages(platformSeverities: [])
        } else {
          Logging.clearCallback()
        }
        var iterator = messages.makeAsyncIterator()
        #expect(try await iterator.next() == nil)
      }
    }

    @Test func finishingAStreamRevokesItsCallbackButNotItsReplacement() async throws {
      let directory = try TemporaryDirectory()
      let cache = try directory.corruptCache()
      try await withSynchronousLogs {
        let first = try Logging.messages(platformSeverities: [])
        let second = try Logging.messages(platformSeverities: [])
        first.finish()
        try await openCache(cache)
        var iterator = second.makeAsyncIterator()
        #expect(try await iterator.next() != nil)
        second.finish()
        #expect(try await iterator.next() == nil)
      }
    }

    @Test(arguments: [
      (StreamOverflow.dropOldest, [4, 5], false, 3),
      (StreamOverflow.dropNewest, [1, 2], false, 3),
      (StreamOverflow.fail, [1, 2], true, 1),
    ])
    func aFullStreamDropsOrFailsAsItsOverflowSays(
      overflow: StreamOverflow,
      kept: [Int],
      fails: Bool,
      dropped: Int
    ) async throws {
      let stream = EventStream<Int>(capacity: 2, overflow: overflow)
      for item in 1...5 {
        stream.queue.send(item)
      }
      stream.queue.close()
      var iterator = stream.makeAsyncIterator()
      var received: [Int] = []
      var failure: MapLibreError?
      do throws(MapLibreError) {
        while let item = try await iterator.next() {
          received.append(item)
        }
      } catch {
        failure = error
      }
      #expect(received == kept)
      #expect(failure?.kind == (fails ? .streamOverflow : nil))
      #expect(try await iterator.next() == nil)
      #expect(stream.dropped == dropped)
    }

    @Test(.timeLimit(.minutes(1)))
    func anItemThatLeavesTheStreamIsReleasedAtOnce() async throws {
      let stream = EventStream<Probe>(capacity: 2, overflow: .dropOldest)
      var released: [Pending<Void>] = []
      for _ in 0..<3 {
        let probe = Probe()
        released.append(probe.dropped)
        stream.queue.send(probe)
      }
      // The third item dropped the first, and the consumer takes the second
      // while the third waits.
      try await released[0].value
      var iterator = stream.makeAsyncIterator()
      _ = try await iterator.next()
      try await released[1].value
    }

    @Test func aFailedRegistrationEndsTheStreamWithItsError() async throws {
      let stream = EventStream<Int>(capacity: 4, overflow: .fail)
      let pending = Pending<Void>()
      _ = stream.registered(by: pending)
      stream.queue.send(1)
      pending.resolve(.failure(MapLibreError(.failed, message: "no handler")))
      var iterator = stream.makeAsyncIterator()
      #expect(try await iterator.next() == 1)
      let error = await #expect(throws: MapLibreError.self) { _ = try await iterator.next() }
      #expect(error?.kind == .failed)
      #expect(try await iterator.next() == nil)
    }

    @Test func aWaitingConsumerWakesForTheNextItem() async throws {
      let stream = EventStream<Int>(capacity: 4, overflow: .fail)
      let waiting = Task {
        var iterator = stream.makeAsyncIterator()
        return try await iterator.next()
      }
      stream.queue.send(9)
      #expect(try await waiting.value == 9)
    }

    @Test func finishingAStreamRevokesItOnceUnlessItsCallbackWasDroppedOrReplaced() throws {
      let revocations = Counter()
      func stream(_ key: Registrations.Key) throws -> EventStream<Int> {
        let registered = try Registrations.register(revocable: key) {}
        return EventStream<Int>(capacity: 4, overflow: .fail)
          .revoked(as: registered) { revocations.add() }
      }
      let key = Registrations.Key("test.revoke", UInt64.random(in: 1...UInt64.max))
      let revoked = try stream(key)
      revoked.finish()
      revoked.finish()
      #expect(revocations.value == 1)
      // A stream that the library ended has nothing to revoke.
      let ended = try stream(key)
      ended.queue.close()
      ended.finish()
      #expect(revocations.value == 1)
      // A later registration of the key replaced the first.
      let replaced = try stream(key)
      let replacement = try stream(key)
      replaced.finish()
      #expect(revocations.value == 1)
      replacement.finish()
      #expect(revocations.value == 2)
    }

    @Test func registrationFieldsAreCheckedBeforeTheCallbackIsSet() {
      let error = #expect(throws: MapLibreError.self) {
        try Logging.messages(platformSeverities: LogSeverities(rawValue: 1 << 9))
      }
      #expect(error?.kind == .invalidArgument)
    }
  }
}

/// A count that callbacks on any thread add to.
final class Counter: Sendable {
  private let count = Mutex(0)

  func add() {
    count.withLock { $0 += 1 }
  }

  var value: Int {
    count.withLock { $0 }
  }
}

import Synchronization
