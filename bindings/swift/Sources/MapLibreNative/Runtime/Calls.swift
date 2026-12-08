internal import CMapLibreNative

/// Fails unless the library has the API epoch of the headers that this
/// binding was built with: headers and a library of different epochs aren't
/// compatible.
///
/// - Throws: ``MapLibreError`` of kind ``MapLibreError/Kind/unsupported`` when
///   the epochs differ.
public func checkVersion() throws(MapLibreError) {
  guard mln_c_version() == MLN_C_VERSION else {
    throw MapLibreError(
      .unsupported,
      message: "the library's API epoch is \(mln_c_version()), not \(MLN_C_VERSION)"
    )
  }
}

/// Calls `body` with a diagnostic, and throws the error of the status that
/// it returns, with the diagnostic's message.
func call(
  _ body: (UnsafeMutablePointer<mln_diagnostic>) throws -> mln_status
) throws(MapLibreError) {
  var diagnostic = mln_diagnostic()
  diagnostic.size = UInt32(MemoryLayout<mln_diagnostic>.stride)
  let status = try converting { try body(&diagnostic) }
  if let error = MapLibreError(status: status, diagnostic: &diagnostic) {
    throw error
  }
}

/// Calls `body`, of C function `symbol`, which the binding model says can't
/// fail. The C API still rejects an object that was consumed or retired,
/// which is the caller's mistake, so a failure stops the program with the
/// library's message.
func callInfallible(
  _ symbol: StaticString,
  _ body: (UnsafeMutablePointer<mln_diagnostic>) -> mln_status
) {
  do {
    try call(body)
  } catch {
    preconditionFailure("\(symbol) failed: \(error)")
  }
}

/// Calls `body`, a function that writes text to its caller's buffer, with
/// the buffer, its capacity and the text's length, and returns the text: a
/// longer text than the first buffer holds takes a second call.
func readText(
  _ body: (
    UnsafeMutablePointer<CChar>, Int, UnsafeMutablePointer<Int>,
    UnsafeMutablePointer<mln_diagnostic>
  ) throws -> mln_status
) throws(MapLibreError) -> String {
  var capacity = 256
  while true {
    var buffer = [CChar](repeating: 0, count: capacity)
    var length = 0
    try buffer.withUnsafeMutableBufferPointer { (buffer) throws(MapLibreError) in
      try call { try body(buffer.baseAddress!, capacity, &length, $0) }
    }
    // The function wrote the text only when it fit with its terminator.
    if length < capacity {
      return buffer.withUnsafeBufferPointer { buffer in
        String(decoding: UnsafeRawBufferPointer(buffer).prefix(length), as: UTF8.self)
      }
    }
    capacity = length + 1
  }
}

/// Calls `body`, which revokes or tears down something on the binding's
/// behalf, where nothing can take its failure.
func callIgnoringFailure(_ body: (UnsafeMutablePointer<mln_diagnostic>) -> mln_status) {
  var diagnostic = mln_diagnostic()
  diagnostic.size = UInt32(MemoryLayout<mln_diagnostic>.stride)
  _ = body(&diagnostic)
}

/// The memory that a call's C arguments point to, and the user data that the
/// call hands to the library.
///
/// The generated code converts each argument into the arena, makes the call,
/// and then ends the arena, which frees its memory. User data that the arena
/// adopted goes to the library once the call succeeds and ``commit()`` runs;
/// otherwise ``end()`` releases it, as the library takes it only from a call
/// that succeeds.
final class Arena {
  private var allocations: [UnsafeMutableRawPointer] = []
  private var adopted: [UnsafeMutableRawPointer] = []

  /// A copy of `value` in the arena, for a C parameter that points to it.
  func pointer<T>(_ value: T) -> UnsafeMutablePointer<T> {
    let pointer = UnsafeMutablePointer<T>.allocate(capacity: 1)
    pointer.initialize(to: value)
    allocations.append(UnsafeMutableRawPointer(pointer))
    return pointer
  }

  /// A copy of `value` in the arena, or a null pointer for none.
  func pointer<T>(_ value: T?) -> UnsafeMutablePointer<T>? {
    value.map { pointer($0) }
  }

  /// A copy of `items` in the arena, and their count: no pointer for none.
  func list<T>(_ items: [T]) -> (items: UnsafePointer<T>?, count: Int) {
    guard !items.isEmpty else { return (nil, 0) }
    let pointer = UnsafeMutablePointer<T>.allocate(capacity: items.count)
    _ = UnsafeMutableBufferPointer(start: pointer, count: items.count).initialize(from: items)
    allocations.append(UnsafeMutableRawPointer(pointer))
    return (UnsafePointer(pointer), items.count)
  }

  /// The C forms of `items`, which `encode` converts, in the arena, and
  /// their count.
  func list<T, C>(
    _ items: [T],
    _ encode: (T) throws -> C
  ) throws(MapLibreError) -> (items: UnsafePointer<C>?, count: Int) {
    list(try encodeEach(items, encode))
  }

  /// A view of `text`'s UTF-8 in the arena.
  func view(_ text: String) -> mln_buffer_view {
    let utf8 = list(Array(text.utf8))
    return mln_buffer_view(data: UnsafeRawPointer(utf8.items), size: utf8.count)
  }

  /// A view of `text`, empty for none.
  func view(_ text: String?) -> mln_buffer_view {
    view(text ?? "")
  }

  /// `box`, retained as the user data of a C registration, completion or
  /// wake that the call hands to the library.
  func adopt(_ box: UserData) -> UnsafeMutableRawPointer {
    let userData = Unmanaged.passRetained(box).toOpaque()
    adopted.append(userData)
    return userData
  }

  /// Leaves the user data that the arena adopted to the library, which took
  /// it with a call that succeeded.
  func commit() {
    adopted.removeAll()
  }

  /// Frees the arena's memory, and releases the user data that the library
  /// didn't take.
  func end() {
    for pointer in allocations {
      pointer.deallocate()
    }
    allocations.removeAll()
    for userData in adopted {
      releaseUserData(userData)
    }
    adopted.removeAll()
  }

  deinit {
    end()
  }
}
