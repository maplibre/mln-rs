internal import CMapLibreNative
import Synchronization

/// The calls of one of the library's callbacks, in order, as an async
/// sequence of items.
///
/// The library sends items from its own threads, which never wait for the
/// consumer: at most a stream's capacity of items wait, and a full stream
/// drops one and counts it in ``dropped``, and goes on or ends with
/// ``MapLibreError`` of kind ``MapLibreError/Kind/streamOverflow`` once its
/// consumer has the items that wait, as the function that returns it says.
///
/// A stream ends when the library stops sending, as when another call takes
/// its place. Its consumer ends it with ``finish()``, by cancelling the task
/// that iterates it, or by dropping it and its iterators, which revokes what
/// sends to it. One task iterates a stream at a time.
public final class EventStream<Element: Sendable>: AsyncSequence, Sendable {
  public typealias Failure = MapLibreError

  let queue: StreamQueue<Element>
  private let revocation = Mutex<Revocation?>(nil)

  private struct Revocation {
    let registration: Registrations.Registration
    let revoke: @Sendable () -> Void
  }

  init(capacity: Int, overflow: StreamOverflow) {
    queue = StreamQueue(capacity: capacity, overflow: overflow)
  }

  /// How many items the stream dropped because it was full.
  public var dropped: Int {
    queue.state.withLock { $0.dropped }
  }

  /// Ends the stream: drops the items that wait, and revokes what sends to
  /// it. A wait for the next item ends.
  public func finish() {
    queue.end()
    guard let revocation = revocation.withLock({ $0.take() }) else { return }
    Registrations.revoke(revocation.registration) {
      // The library dropped the callback already, as when it released the
      // callback's object.
      if !queue.state.withLock({ $0.closed }) {
        revocation.revoke()
      }
    }
  }

  deinit {
    finish()
  }

  public func makeAsyncIterator() -> AsyncIterator {
    AsyncIterator(stream: self)
  }

  /// Iterates the stream's items.
  public struct AsyncIterator: AsyncIteratorProtocol {
    let stream: EventStream

    /// The next item, or nil once the stream ends.
    ///
    /// - Throws: ``MapLibreError`` that ends the stream after the items that
    ///   wait: of kind ``MapLibreError/Kind/streamOverflow`` when a stream that
    ///   can't drop items fell behind, or the error of the command that
    ///   registers its callback.
    public mutating func next(
      isolation actor: isolated (any Actor)? = #isolation
    ) async throws(MapLibreError) -> Element? {
      try await stream.next()
    }

    public mutating func next() async throws(MapLibreError) -> Element? {
      try await stream.next()
    }
  }

  private func next() async throws(MapLibreError) -> Element? {
    while true {
      let outcome = await queue.wait()
      switch outcome {
      case .item(let item):
        return item
      case .failure(let error):
        finish()
        throw error
      case .end:
        // The consumer's task was cancelled, or the library stopped sending.
        finish()
        return nil
      case .again:
        continue
      }
    }
  }

  /// The stream with `revoke` as what ends `registration`, its callback's,
  /// when the consumer ends it first.
  func revoked(
    as registration: Registrations.Registration,
    by revoke: @escaping @Sendable () -> Void
  ) -> Self {
    revocation.withLock { $0 = Revocation(registration: registration, revoke: revoke) }
    return self
  }

  /// The stream, which `pending`, of the command that registers its
  /// callback, ends with the command's error, after the items that wait.
  /// Until the command completes, the library's drop of the callback doesn't
  /// end the stream.
  func registered(by pending: Pending<Void>) -> Self {
    queue.state.withLock { $0.registering = true }
    pending.observe { [queue] result in
      queue.registered(result)
    }
    return self
  }
}

/// What a full stream does with another item.
enum StreamOverflow {
  /// Drops the oldest item that waits, to make room for the new one.
  case dropOldest
  /// Drops the new item.
  case dropNewest
  /// Drops the new item and takes no more: the stream ends with
  /// ``MapLibreError/Kind/streamOverflow`` after the items that wait.
  case fail
}

/// The items of a stream that wait for its consumer.
final class StreamQueue<Element: Sendable>: Sendable {
  struct State {
    /// The items that wait from `head` on. A slot empties as its item
    /// leaves, so that an item that holds an object releases it at once.
    var items: [Element?] = []
    var head = 0
    /// Whether the library dropped the callback.
    var closed = false
    /// Whether the consumer ended the stream, or has its error.
    var ended = false
    /// Whether the command that registers the callback still runs.
    var registering = false
    /// The error that ends the stream after the items that wait.
    var failure: MapLibreError?
    var dropped = 0
    var waiter: CheckedContinuation<Void, Never>?

    var count: Int { items.count - head }
  }

  enum Outcome {
    case item(Element)
    case failure(MapLibreError)
    case end
    case again
  }

  let state = Mutex(State())
  let capacity: Int
  let overflow: StreamOverflow

  init(capacity: Int, overflow: StreamOverflow) {
    self.capacity = capacity
    self.overflow = overflow
  }

  /// Queues `item`, or drops it as the stream's overflow says.
  func send(_ item: Element) {
    // Dropped outside the lock: an item may hold an object whose deinit
    // calls the library.
    var dropped: Element?
    defer { _ = dropped }
    let waiter = state.withLock { state -> CheckedContinuation<Void, Never>? in
      guard !state.ended, state.failure == nil else { return nil }
      if state.count >= capacity {
        switch overflow {
        case .dropOldest:
          dropped = state.items[state.head].take()
          state.head += 1
          state.dropped += 1
        case .dropNewest:
          state.dropped += 1
          return nil
        case .fail:
          state.dropped += 1
          state.failure = MapLibreError(
            .streamOverflow,
            message: "the stream held \(capacity) items and its consumer fell behind"
          )
          return state.waiter.take()
        }
      }
      if state.head > 64, state.head * 2 > state.items.count {
        state.items.removeFirst(state.head)
        state.head = 0
      }
      state.items.append(item)
      return state.waiter.take()
    }
    waiter?.resume()
  }

  /// Ends the stream with `error` after the items that wait, as an item that
  /// the binding couldn't read does.
  func fail(_ error: MapLibreError) {
    let waiter = state.withLock { state -> CheckedContinuation<Void, Never>? in
      if state.failure == nil, !state.ended {
        state.failure = error
      }
      return state.waiter.take()
    }
    waiter?.resume()
  }

  /// Ends the stream once the items that wait are taken: the library dropped
  /// the callback.
  func close() {
    let waiter = state.withLock { state -> CheckedContinuation<Void, Never>? in
      state.closed = true
      return state.waiter.take()
    }
    waiter?.resume()
  }

  /// Notes the end of the command that registers the callback.
  func registered(_ result: Result<Void, MapLibreError>) {
    let waiter = state.withLock { state -> CheckedContinuation<Void, Never>? in
      state.registering = false
      if case .failure(let error) = result, !state.ended, state.failure == nil {
        state.failure = error
      }
      return state.waiter.take()
    }
    waiter?.resume()
  }

  /// Ends the stream for its consumer, and drops the items that wait.
  func end() {
    let (waiter, items) = state.withLock {
      state -> (CheckedContinuation<Void, Never>?, [Element?]) in
      state.ended = true
      let items = state.items
      state.items = []
      state.head = 0
      return (state.waiter.take(), items)
    }
    // Outside the lock: an item may hold an object whose deinit calls the
    // library.
    _ = items
    waiter?.resume()
  }

  /// The next item or end of the stream, once there is one.
  func wait() async -> Outcome {
    await withTaskCancellationHandler {
      await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
        let ready = state.withLock { state -> Bool in
          if state.count > 0 || state.ended || state.failure != nil
            || (state.closed && !state.registering) || Task.isCancelled
          {
            return true
          }
          state.waiter = continuation
          return false
        }
        if ready {
          continuation.resume()
        }
      }
      return state.withLock { state -> Outcome in
        if state.count > 0, let item = state.items[state.head].take() {
          state.head += 1
          if state.head == state.items.count {
            state.items.removeAll(keepingCapacity: true)
            state.head = 0
          }
          return .item(item)
        }
        if state.ended { return .end }
        if let failure = state.failure {
          state.ended = true
          state.failure = nil
          return .failure(failure)
        }
        if state.closed && !state.registering || Task.isCancelled { return .end }
        return .again
      }
    } onCancel: {
      let waiter = state.withLock { $0.waiter.take() }
      waiter?.resume()
    }
  }
}

/// The user data of a stream's callback: the library's calls send their
/// items to the stream's queue, and its release ends the stream.
final class StreamSink<Element: Sendable>: UserData, @unchecked Sendable {
  let queue: StreamQueue<Element>

  init(_ stream: EventStream<Element>) {
    queue = stream.queue
  }

  /// Sends the item that `make` reads from a call's arguments to the stream
  /// of `userData`: an item that the binding can't read ends the stream with
  /// its error.
  static func send(
    _ userData: UnsafeMutableRawPointer?,
    _ make: () throws -> Element
  ) {
    let queue = of(userData, as: StreamSink.self).queue
    do throws(MapLibreError) {
      queue.send(try converting(make))
    } catch {
      queue.fail(error)
    }
  }

  /// Sends each of the items that `make` reads from a call's arguments.
  static func sendEach(
    _ userData: UnsafeMutableRawPointer?,
    _ make: () throws -> [Element]
  ) {
    let queue = of(userData, as: StreamSink.self).queue
    do throws(MapLibreError) {
      for item in try converting(make) {
        queue.send(item)
      }
    } catch {
      queue.fail(error)
    }
  }

  override func released() {
    queue.close()
  }
}

/// The registrations of the streams' callbacks, which the calls that
/// register them and the revocations go through one at a time.
///
/// The library applies a runtime's commands in the order they are sent, and
/// drops a replaced callback later, on its own thread. A stream that the
/// consumer ends revokes its registration only while it is still the latest
/// of its revocation's key, so that it never revokes the registration that
/// replaced it.
enum Registrations {
  /// What a revocation ends: its C function, and the handle that it takes,
  /// or 0 for a function of no object.
  struct Key: Hashable, Sendable {
    let revoke: String
    let receiver: UInt64

    init(_ revoke: String, _ receiver: UInt64 = 0) {
      self.revoke = revoke
      self.receiver = receiver
    }
  }

  /// One stream's registration under a key.
  struct Registration: Sendable {
    let key: Key
    let serial: UInt64
  }

  private struct State {
    var serial: UInt64 = 0
    var latest: [Key: UInt64] = [:]
  }

  private static let state = Mutex(State())

  /// Runs `body`, which hands a stream's callback to the library, with no
  /// revocation running.
  static func register<Result>(
    _ body: () throws -> Result
  ) throws(MapLibreError) -> Result {
    var result: Swift.Result<Result, MapLibreError>?
    state.withLock { _ in
      result = Swift.Result { () throws(MapLibreError) in try converting(body) }
    }
    guard let result else { preconditionFailure("the lock ran no body") }
    return try result.get()
  }

  /// Runs `body`, which hands a stream's callback to the library, and notes
  /// the callback as the latest registration of `key` once `body` succeeds.
  static func register(
    revocable key: Key,
    _ body: () throws -> Void
  ) throws(MapLibreError) -> Registration {
    var result: Swift.Result<Registration, MapLibreError>?
    state.withLock { state in
      result = Swift.Result { () throws(MapLibreError) in
        try converting(body)
        state.serial += 1
        state.latest[key] = state.serial
        return Registration(key: key, serial: state.serial)
      }
    }
    guard let result else { preconditionFailure("the lock ran no body") }
    return try result.get()
  }

  /// Runs `revoke` when `registration` is still the latest of its key.
  static func revoke(_ registration: Registration, _ revoke: () -> Void) {
    state.withLock { state in
      guard state.latest[registration.key] == registration.serial else { return }
      state.latest[registration.key] = nil
      revoke()
    }
  }
}
