import Synchronization

/// The C handle of an object of the binding, which the object owns or the
/// library lends it.
///
/// A call that consumes the object, or a method that retires it, takes the
/// handle from the object, which then has nothing to release when it goes
/// away. The handle stays the object's to pass: the C API rejects a retired
/// handle, so a later call fails as the C API says.
final class Handle: Sendable {
  /// The C handle.
  let raw: UInt64
  /// Whether the object releases the handle when it goes away: false for a
  /// handle that the library lends.
  let owned: Bool
  /// Whether a call took the handle, or the object's deinit did.
  private let taken = Atomic(false)
  /// Serializes the calls of a method whose result lends memory from the
  /// handle, until the binding has copied the result.
  private let lending = Mutex(())

  init(_ raw: UInt64, owned: Bool) {
    self.raw = raw
    self.owned = owned
  }

  /// Takes the handle for a call that consumes the object.
  ///
  /// - Throws: ``MapLibreError`` of kind ``MapLibreError/Kind/invalidState``
  ///   when a call took it already.
  func take() throws(MapLibreError) -> UInt64 {
    guard !taken.exchange(true, ordering: .acquiringAndReleasing) else {
      throw MapLibreError(.invalidState, message: "the object was consumed or retired")
    }
    return raw
  }

  /// Leaves the handle to the library, as a method that retires the object
  /// does once it succeeds.
  func retire() {
    taken.store(true, ordering: .releasing)
  }

  /// The handle that the object's deinit releases: none for a lent handle,
  /// or once a call took it.
  func takeOwned() -> UInt64? {
    guard owned, !taken.exchange(true, ordering: .acquiringAndReleasing) else { return nil }
    return raw
  }

  /// Runs `body`, a call whose result lends memory from the handle, and the
  /// copy of its result, one at a time.
  func lending<Result>(
    _ body: () throws -> Result
  ) throws(MapLibreError) -> Result {
    var result: Swift.Result<Result, MapLibreError>?
    lending.withLock { _ in
      result = Swift.Result { () throws(MapLibreError) in try converting(body) }
    }
    guard let result else { preconditionFailure("the lock ran no body") }
    return try result.get()
  }
}

/// The objects that the binding made from handles that it owns, by handle,
/// so that a handle that the library lends back, such as the map that an
/// event names, finds the host's own object.
enum Objects {
  private struct Entry: @unchecked Sendable {
    weak var object: AnyObject?
  }

  private static let table = Mutex<[UInt64: Entry]>([:])

  /// Notes `object`, which owns `raw`.
  static func insert(_ object: AnyObject, for raw: UInt64) {
    table.withLock { $0[raw] = Entry(object: object) }
  }

  /// Forgets the object of `raw`, as it goes away.
  static func remove(_ raw: UInt64) {
    _ = table.withLock { $0.removeValue(forKey: raw) }
  }

  /// The host's object that owns `raw`, if it is still alive and of type `T`.
  static func find<T: AnyObject>(_ raw: UInt64, as _: T.Type) -> T? {
    table.withLock { $0[raw]?.object as? T }
  }
}
