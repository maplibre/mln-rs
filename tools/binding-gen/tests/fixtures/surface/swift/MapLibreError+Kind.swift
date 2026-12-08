// MapLibre Native for Swift: the binding of mln-rs's C API.
//
// Generated from mln-rs's binding model by `binding-gen emit swift`; don't
// edit it.

internal import CMapLibreNative

extension MapLibreError {
  /// What went wrong: one kind for each failing status of the C API, and
  /// ``streamOverflow`` for a stream whose consumer fell behind.
  public enum Kind: Hashable, Sendable {
    /// An argument is invalid, such as malformed JSON or a value out of range.
    case invalidArgument
    /// The call doesn't fit the current state, such as adding a layer to a style that hasn't
    /// loaded.
    case invalidState
    /// The call came from a thread that can't make it.
    case wrongThread
    /// The platform, the build or the render target lacks the feature.
    case unsupported
    /// The library or the platform hit an error, such as a malformed tile or a failed graphics
    /// driver call. A status that this binding doesn't know is this kind too.
    case failed
    /// The work stopped before it finished, such as when its owner went away.
    case cancelled
    /// Another call is still using the same object.
    case busy
    /// The render target can't be drawn to anymore.
    case targetLost
    /// Nothing has the given ID.
    case notFound
    /// Something already has the given ID.
    case alreadyExists
    /// A stream that can't drop items held as many as it can, because its
    /// consumer fell behind, which ended the stream.
    case streamOverflow

    /// The kind of mistake or failure that the kind is.
    public var category: Category {
      switch self {
      case .invalidArgument, .alreadyExists: .argument
      case .invalidState, .wrongThread, .busy: .state
      case .notFound: .lookup
      case .unsupported: .unsupported
      case .cancelled: .cancelled
      case .failed, .targetLost, .streamOverflow: .failure
      }
    }

    /// The kind of a failing status, or nil for `MLN_STATUS_OK`: a status that
    /// this binding doesn't know is ``failed``.
    init?(status: mln_status) {
      switch status {
      case MLN_STATUS_OK: return nil
      case MLN_STATUS_INVALID_ARGUMENT: self = .invalidArgument
      case MLN_STATUS_INVALID_STATE: self = .invalidState
      case MLN_STATUS_WRONG_THREAD: self = .wrongThread
      case MLN_STATUS_UNSUPPORTED: self = .unsupported
      case MLN_STATUS_NATIVE_ERROR: self = .failed
      case MLN_STATUS_CANCELLED: self = .cancelled
      case MLN_STATUS_BUSY: self = .busy
      case MLN_STATUS_TARGET_LOST: self = .targetLost
      case MLN_STATUS_NOT_FOUND: self = .notFound
      case MLN_STATUS_ALREADY_EXISTS: self = .alreadyExists
      default: self = .failed
      }
    }

    /// The status of the kind, as a callback returns it.
    var status: mln_status {
      switch self {
      case .invalidArgument: MLN_STATUS_INVALID_ARGUMENT
      case .invalidState: MLN_STATUS_INVALID_STATE
      case .wrongThread: MLN_STATUS_WRONG_THREAD
      case .unsupported: MLN_STATUS_UNSUPPORTED
      case .failed: MLN_STATUS_NATIVE_ERROR
      case .cancelled: MLN_STATUS_CANCELLED
      case .busy: MLN_STATUS_BUSY
      case .targetLost: MLN_STATUS_TARGET_LOST
      case .notFound: MLN_STATUS_NOT_FOUND
      case .alreadyExists: MLN_STATUS_ALREADY_EXISTS
      case .streamOverflow: MLN_STATUS_NATIVE_ERROR
      }
    }
  }

  /// The kinds of mistake or failure that the error kinds are, as other
  /// languages give them error types of their own.
  public enum Category: Hashable, Sendable {
    /// An argument is wrong.
    case argument
    /// The call doesn't fit the state of what it calls.
    case state
    /// Nothing has the given ID.
    case lookup
    /// The platform or the build lacks the feature.
    case unsupported
    /// The work stopped before it finished.
    case cancelled
    /// The library or the platform failed.
    case failure
  }
}
