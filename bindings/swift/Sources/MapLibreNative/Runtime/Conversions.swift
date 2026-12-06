internal import CMapLibreNative

/// An address of the platform's, such as a window or a GPU object, which the
/// library uses as the platform's API says and never frees. It is never
/// null: an optional `NativePointer` holds none.
public struct NativePointer: Hashable, @unchecked Sendable {
  /// The address.
  public var rawValue: UnsafeMutableRawPointer

  /// The pointer at `rawValue`.
  public init(_ rawValue: UnsafeMutableRawPointer) {
    self.rawValue = rawValue
  }

  /// The pointer at `rawValue`, or nil for a null pointer.
  public init?(_ rawValue: UnsafeMutableRawPointer?) {
    guard let rawValue else { return nil }
    self.rawValue = rawValue
  }
}

/// A handle to a JavaScript object of a browser's, which only the browser
/// build of the library takes. It is never 0: an optional `WebObject` holds
/// none.
public struct WebObject: RawRepresentable, Hashable, Sendable {
  public var rawValue: UInt32

  public init?(rawValue: UInt32) {
    guard rawValue != 0 else { return nil }
    self.rawValue = rawValue
  }
}

/// The text of `view`, copied.
func string(from view: mln_buffer_view) -> String {
  guard let data = view.data, view.size > 0 else { return "" }
  return String(decoding: UnsafeRawBufferPointer(start: data, count: view.size), as: UTF8.self)
}

/// The text of `view`, copied, or nil for empty text.
func optionalString(from view: mln_buffer_view) -> String? {
  let text = string(from: view)
  return text.isEmpty ? nil : text
}

/// The `count` bytes at `data`, copied.
func bytes(from data: UnsafePointer<UInt8>?, count: Int) -> [UInt8] {
  guard let data, count > 0 else { return [] }
  return Array(UnsafeBufferPointer(start: data, count: count))
}

/// A platform object that the library gave, which is never none.
func platformObject<T>(_ value: T?) throws(MapLibreError) -> T {
  guard let value else {
    throw MapLibreError(.failed, message: "the library gave none for a platform object")
  }
  return value
}

/// The value of type `T` whose C form is the `size` bytes at `data`: a C
/// form larger than this binding's, of a newer library's, is read as far as
/// this binding knows it, and a smaller one is read as zeros beyond its end.
func item<T>(_: T.Type, at data: UnsafeRawPointer, size: Int) -> T {
  withUnsafeTemporaryAllocation(of: T.self, capacity: 1) { buffer in
    let raw = UnsafeMutableRawBufferPointer(buffer)
    raw.initializeMemory(as: UInt8.self, repeating: 0)
    raw.copyMemory(from: UnsafeRawBufferPointer(start: data, count: min(size, raw.count)))
    return buffer[0]
  }
}

/// The `count` items of C type `C` at `data`, `stride` bytes apart, each
/// converted by `decode`: a newer library's larger records make the stride
/// greater than this binding's size of them.
func list<C, T>(
  _: C.Type,
  at data: UnsafeRawPointer?,
  count: Int,
  stride: Int,
  _ decode: (C) throws -> T
) throws(MapLibreError) -> [T] {
  guard count > 0 else { return [] }
  guard let data else {
    throw MapLibreError(.failed, message: "the library gave a list without its items")
  }
  var items: [T] = []
  items.reserveCapacity(count)
  for index in 0..<count {
    let value = item(C.self, at: data + index * stride, size: stride)
    items.append(try converting { try decode(value) })
  }
  return items
}

/// The `count` items of the C array `array`, a tuple of `capacity` items of
/// `C`, each converted by `decode`: a count past the capacity fails, as the
/// library never gives one.
func fixedList<Array, C, T>(
  _ array: Array,
  of _: C.Type,
  count: Int,
  capacity: Int,
  _ decode: (C) throws -> T
) throws(MapLibreError) -> [T] {
  guard count <= capacity else {
    throw MapLibreError(.failed, message: "the library gave \(count) items for \(capacity) places")
  }
  var items: [T] = []
  items.reserveCapacity(count)
  for value in withUnsafeBytes(of: array, { Swift.Array($0.bindMemory(to: C.self).prefix(count)) })
  {
    items.append(try converting { try decode(value) })
  }
  return items
}

/// The C array of `capacity` items, a tuple, that holds `items` and zeros
/// after them: more items than fit fail as an invalid argument.
func fixedArray<Array, C>(
  _ items: [C],
  into array: inout Array,
  capacity: Int,
  name: StaticString
) throws(MapLibreError) {
  guard items.count <= capacity else {
    throw MapLibreError(
      .invalidArgument,
      message: "`\(name)` holds \(items.count) items, more than its \(capacity)"
    )
  }
  withUnsafeMutableBytes(of: &array) { bytes in
    bytes.initializeMemory(as: UInt8.self, repeating: 0)
    let typed = bytes.bindMemory(to: C.self)
    for (index, item) in items.enumerated() {
      typed[index] = item
    }
  }
}

/// The size of a C struct, as its `size` member and a list's stride hold it.
func cSize<T>(of _: T.Type) -> UInt32 {
  UInt32(MemoryLayout<T>.stride)
}

/// The C forms of `items`, which `encode` converts.
func encodeEach<T, C>(_ items: [T], _ encode: (T) throws -> C) throws(MapLibreError) -> [C] {
  try converting { try items.map(encode) }
}

/// The values of the C items `items`, which `decode` converts.
func decodeEach<C, T>(_ items: [C], _ decode: (C) throws -> T) throws(MapLibreError) -> [T] {
  try converting { try items.map(decode) }
}

/// The value of the C value at `pointer`, which `decode` converts, or nil
/// for a null pointer.
func pointee<C, T>(
  _ pointer: UnsafePointer<C>?,
  _ decode: (C) throws -> T
) throws(MapLibreError) -> T? {
  guard let pointer else { return nil }
  let value = pointer.pointee
  return try converting { try decode(value) }
}

/// The C value at `pointer`, which the library never gives null.
func required<C>(_ pointer: UnsafePointer<C>?) throws(MapLibreError) -> C {
  guard let pointer else {
    throw MapLibreError(.failed, message: "the library gave a null pointer for a value")
  }
  return pointer.pointee
}
