internal import CMapLibreNative

/// What the binding hands the C API as the user data of a completion, a
/// registration or a wake: a retained object that the library releases with
/// ``releaseUserData(_:)`` after its last call, from any thread.
class UserData: @unchecked Sendable {
  /// Runs once, when the library releases the user data, or when the call
  /// that would take it fails.
  func released() {}

  /// The user data of type `Box` that `userData` points to, without taking
  /// the library's reference.
  static func of<Box: UserData>(_ userData: UnsafeMutableRawPointer?, as _: Box.Type) -> Box {
    // The library calls only with the user data that the binding gave it.
    unsafeDowncast(
      Unmanaged<UserData>.fromOpaque(userData!).takeUnretainedValue(),
      to: Box.self
    )
  }
}

/// Releases user data of the binding's: the C API's `release_user_data` of
/// every completion, registration and wake that the binding hands it.
let releaseUserData: @convention(c) (UnsafeMutableRawPointer?) -> Void = { userData in
  guard let userData else { return }
  let box = Unmanaged<UserData>.fromOpaque(userData).takeRetainedValue()
  box.released()
}

/// A Swift callback that the library calls while it waits, on its own
/// threads, such as a synchronous callback's closure.
final class CallbackBox<Callback: Sendable>: UserData, @unchecked Sendable {
  let callback: Callback

  init(_ callback: Callback) {
    self.callback = callback
  }

  /// The callback of the box that `userData` points to.
  static func callback(_ userData: UnsafeMutableRawPointer?) -> Callback {
    of(userData, as: CallbackBox.self).callback
  }
}
