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

    @Test func aFullStreamDropsItsOldestItems() async throws {
      let stream = EventStream<Int>(capacity: 2, overflow: .dropOldest)
      for item in 1...5 {
        stream.queue.send(item)
      }
      stream.queue.close()
      var received: [Int] = []
      for try await item in stream {
        received.append(item)
      }
      #expect(received == [4, 5])
      #expect(stream.dropped == 3)
    }

    @Test func aFullStreamDropsItsNewestItems() async throws {
      let stream = EventStream<Int>(capacity: 2, overflow: .dropNewest)
      for item in 1...5 {
        stream.queue.send(item)
      }
      stream.queue.close()
      var received: [Int] = []
      for try await item in stream {
        received.append(item)
      }
      #expect(received == [1, 2])
      #expect(stream.dropped == 3)
    }

    @Test func aFullStreamThatCantDropItemsEndsWithAnError() async throws {
      let stream = EventStream<Int>(capacity: 2, overflow: .fail)
      for item in 1...4 {
        stream.queue.send(item)
      }
      var iterator = stream.makeAsyncIterator()
      #expect(try await iterator.next() == 1)
      #expect(try await iterator.next() == 2)
      let error = await #expect(throws: MapLibreError.self) { _ = try await iterator.next() }
      #expect(error?.kind == .streamOverflow)
      #expect(try await iterator.next() == nil)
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

    @Test func finishingAStreamRevokesItOnce() async throws {
      let revocations = Counter()
      let stream = EventStream<Int>(capacity: 4, overflow: .fail)
        .revoked(by: { revocations.add() })
      stream.finish()
      stream.finish()
      #expect(revocations.value == 1)
      // A stream that the library ended has nothing to revoke.
      let ended = EventStream<Int>(capacity: 4, overflow: .fail)
        .revoked(by: { revocations.add() })
      ended.queue.close()
      ended.finish()
      #expect(revocations.value == 1)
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
