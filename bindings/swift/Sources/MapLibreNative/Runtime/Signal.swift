internal import CMapLibreNative
import Synchronization

/// The times that the library has work ready for you, as an async sequence.
///
/// Give a signal where an options type takes a wake, and the library feeds it
/// from its own threads. Each item stands for every wake since you took the
/// last: wakes that come while one waits add none. A signal ends once you
/// call ``finish()`` or cancel the task that iterates it, and wakes that come
/// after are dropped. One task iterates a signal at a time.
public final class Signal: AsyncSequence, Hashable, Sendable {
  public typealias Element = Void
  public typealias Failure = Never

  private struct State {
    var woken = false
    var ended = false
    var waiter: CheckedContinuation<Void, Never>?
  }

  private let state = Mutex(State())

  /// A signal that no call feeds yet.
  public init() {}

  /// Ends the signal: later wakes are dropped, and a wait for the next one
  /// ends.
  public func finish() {
    let waiter = state.withLock { state in
      state.ended = true
      return state.waiter.take()
    }
    waiter?.resume()
  }

  /// Feeds the signal, as the library's wake does.
  func wake() {
    let waiter = state.withLock { state -> CheckedContinuation<Void, Never>? in
      guard !state.ended else { return nil }
      state.woken = true
      return state.waiter.take()
    }
    waiter?.resume()
  }

  public func makeAsyncIterator() -> AsyncIterator {
    AsyncIterator(signal: self)
  }

  /// Iterates the signal's wakes.
  public struct AsyncIterator: AsyncIteratorProtocol {
    let signal: Signal

    /// The next wake, or nil once the signal ends.
    public mutating func next(isolation actor: isolated (any Actor)? = #isolation) async -> Void? {
      await signal.next()
    }

    public mutating func next() async -> Void? {
      await signal.next()
    }
  }

  private func next() async -> Void? {
    while true {
      await withTaskCancellationHandler {
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
          let ready = state.withLock { state -> Bool in
            if state.woken || state.ended || Task.isCancelled { return true }
            state.waiter = continuation
            return false
          }
          if ready {
            continuation.resume()
          }
        }
      } onCancel: {
        finish()
      }
      let woken = state.withLock { state -> Bool? in
        if state.ended { return nil }
        if state.woken {
          state.woken = false
          return true
        }
        return false
      }
      switch woken {
      case nil: return nil
      case true?: return ()
      case false?: continue
      }
    }
  }

  public static func == (lhs: Signal, rhs: Signal) -> Bool {
    lhs === rhs
  }

  public func hash(into hasher: inout Hasher) {
    hasher.combine(ObjectIdentifier(self))
  }
}

/// The user data of a wake that feeds a signal.
private final class SignalBox: UserData, @unchecked Sendable {
  let signal: Signal

  init(_ signal: Signal) {
    self.signal = signal
  }
}

extension Arena {
  /// The C wake that feeds `signal`, adopted by the arena, or a wake that is
  /// off for none.
  func wake(_ signal: Signal?) -> mln_wake {
    var raw = mln_wake()
    guard let signal else { return raw }
    raw.callback = { userData in
      UserData.of(userData, as: SignalBox.self).signal.wake()
    }
    raw.user_data = adopt(SignalBox(signal))
    raw.release_user_data = releaseUserData
    return raw
  }
}
