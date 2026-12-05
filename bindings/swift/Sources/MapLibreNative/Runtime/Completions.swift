internal import CMapLibreNative
import Synchronization

/// The result of work that the library has started, which it completes on
/// one of its threads.
///
/// A command, which changes state, is sent when its function returns, which
/// returns its `Pending` result: commands run in the order that they're
/// sent, so a caller can send several before it awaits any. Discarding the
/// result leaves the command to run. Await ``value`` for the command's
/// value, as often as you like.
public final class Pending<Value: Sendable>: Sendable {
  private typealias Waiter = (
    id: UInt64, continuation: CheckedContinuation<Result<Value, MapLibreError>, Never>
  )
  private typealias Observer = @Sendable (Result<Value, MapLibreError>) -> Void

  private enum State {
    case waiting([Waiter], [Observer])
    case done(Result<Value, MapLibreError>)
  }

  private let state = Mutex<State>(.waiting([], []))
  private let nextWaiter = Atomic<UInt64>(0)

  init() {}

  /// The work's value, once it completes.
  ///
  /// Cancelling the task that awaits ends its wait, which then throws
  /// ``MapLibreError`` of kind ``MapLibreError/Kind/cancelled``. The work
  /// still runs to its end.
  ///
  /// - Throws: ``MapLibreError`` with the work's error when it fails.
  public var value: Value {
    get async throws(MapLibreError) {
      let id = nextWaiter.add(1, ordering: .relaxed).newValue
      let result = await withTaskCancellationHandler {
        await withCheckedContinuation { continuation in
          let done: Result<Value, MapLibreError>? = state.withLock { state in
            switch state {
            case .done(let result):
              return result
            case .waiting(var waiters, let observers):
              if Task.isCancelled {
                return .failure(MapLibreError(.cancelled, message: "the wait was cancelled"))
              }
              waiters.append((id, continuation))
              state = .waiting(waiters, observers)
              return nil
            }
          }
          if let done {
            continuation.resume(returning: done)
          }
        }
      } onCancel: {
        let continuation = state.withLock { state in
          guard case .waiting(var waiters, let observers) = state,
            let index = waiters.firstIndex(where: { $0.id == id })
          else { return CheckedContinuation<Result<Value, MapLibreError>, Never>?.none }
          let continuation = waiters.remove(at: index).continuation
          state = .waiting(waiters, observers)
          return continuation
        }
        continuation?.resume(
          returning: .failure(MapLibreError(.cancelled, message: "the wait was cancelled"))
        )
      }
      return try result.get()
    }
  }

  /// Completes the work with `result`, which wakes every wait. Later
  /// results do nothing.
  func resolve(_ result: Result<Value, MapLibreError>) {
    let (waiters, observers) = state.withLock { state in
      guard case .waiting(let waiters, let observers) = state else {
        return ([Waiter](), [Observer]())
      }
      state = .done(result)
      return (waiters, observers)
    }
    for waiter in waiters {
      waiter.continuation.resume(returning: result)
    }
    for observer in observers {
      observer(result)
    }
  }

  /// Runs `observer` with the result once the work completes, at once if it
  /// has.
  func observe(_ observer: @escaping @Sendable (Result<Value, MapLibreError>) -> Void) {
    let done: Result<Value, MapLibreError>? = state.withLock { state in
      switch state {
      case .done(let result):
        return result
      case .waiting(let waiters, var observers):
        observers.append(observer)
        state = .waiting(waiters, observers)
        return nil
      }
    }
    if let done {
      observer(done)
    }
  }
}

/// An object that its function returns at once, and that becomes ready once
/// the work that the function started completes.
///
/// Await ``value`` for the object once it's ready. Take ``object`` before
/// then when your own calls make it ready, as a render session that you drive
/// attaches only once you service its driver work.
public struct Started<Object: Sendable>: Sendable {
  /// The object, which may not be ready yet.
  public let object: Object
  /// The work that makes the object ready.
  public let ready: Pending<Void>

  /// The object, once it's ready.
  ///
  /// - Throws: ``MapLibreError`` with the work's error when it fails, or of
  ///   kind ``MapLibreError/Kind/cancelled`` when the task that awaits is
  ///   cancelled.
  public var value: Object {
    get async throws(MapLibreError) {
      try await ready.value
      return object
    }
  }
}

/// The user data of a completion, which its C function pointer calls.
class CompletionSink: UserData, @unchecked Sendable {
  func complete(_ result: UnsafePointer<mln_completion_result>) {}
}

/// The user data of a completion: what decodes its value and the result that
/// it resolves.
final class CompletionBox<Value: Sendable>: CompletionSink, @unchecked Sendable {
  let pending: Pending<Value>
  let decode: (UnsafePointer<mln_completion_result>) throws -> Value

  init(
    _ pending: Pending<Value>,
    _ decode: @escaping (UnsafePointer<mln_completion_result>) throws -> Value
  ) {
    self.pending = pending
    self.decode = decode
  }

  override func complete(_ result: UnsafePointer<mln_completion_result>) {
    if let error = MapLibreError(status: result.pointee.status, message: result.pointee.diagnostic)
    {
      pending.resolve(.failure(error))
      return
    }
    do throws(MapLibreError) {
      pending.resolve(.success(try converting { try decode(result) }))
    } catch {
      pending.resolve(.failure(error))
    }
  }

  override func released() {
    // A completion that the library dropped without calling it.
    pending.resolve(.failure(MapLibreError(.cancelled, message: "the library dropped the work")))
  }
}

extension Arena {
  /// A C completion that resolves `pending` with the value that `decode`
  /// reads from its result, adopted by the arena.
  func completion<Value>(
    _ pending: Pending<Value>,
    _ decode: @escaping (UnsafePointer<mln_completion_result>) throws -> Value
  ) -> UnsafePointer<mln_completion> {
    var raw = mln_completion()
    raw.size = cSize(of: mln_completion.self)
    raw.callback = { userData, result in
      guard let result else { return }
      UserData.of(userData, as: CompletionSink.self).complete(result)
    }
    raw.user_data = adopt(CompletionBox(pending, decode))
    raw.release_user_data = releaseUserData
    return UnsafePointer(pointer(raw))
  }
}

/// A completion's value of nothing.
func completionNone(_: UnsafePointer<mln_completion_result>) throws(MapLibreError) {}

/// A completion's one item, of C type `C`, converted by `decode`.
func completionOne<C, T>(
  _ result: UnsafePointer<mln_completion_result>,
  _: C.Type,
  _ decode: (C) throws -> T
) throws(MapLibreError) -> T {
  let value = result.pointee
  guard value.value_count >= 1, let data = value.value else {
    throw MapLibreError(.failed, message: "the library completed without a value")
  }
  let item = item(C.self, at: data, size: Int(value.value_size))
  return try converting { try decode(item) }
}

/// A completion's one item, of C type `C`, converted by `decode`, or nil for
/// none.
func completionOptional<C, T>(
  _ result: UnsafePointer<mln_completion_result>,
  _: C.Type,
  _ decode: (C) throws -> T
) throws(MapLibreError) -> T? {
  guard result.pointee.value_count > 0 else { return nil }
  return try completionOne(result, C.self, decode)
}

/// A completion's items, of C type `C`, each converted by `decode`.
func completionList<C, T>(
  _ result: UnsafePointer<mln_completion_result>,
  _: C.Type,
  _ decode: (C) throws -> T
) throws(MapLibreError) -> [T] {
  let value = result.pointee
  return try list(
    C.self,
    at: value.value,
    count: value.value_count,
    stride: Int(value.value_size),
    decode
  )
}
