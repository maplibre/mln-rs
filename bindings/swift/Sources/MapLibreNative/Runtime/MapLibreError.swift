internal import CMapLibreNative

/// The error of a call into the library, of a completion, or of a stream.
///
/// Every function that can fail throws it: ``kind`` says what went wrong,
/// and ``message`` holds the library's explanation. The generated
/// ``MapLibreError/Kind`` has one case for each failing status of the C API,
/// and ``MapLibreError/Kind/streamOverflow`` for a stream whose consumer fell
/// behind.
public struct MapLibreError: Error, Hashable, Sendable, CustomStringConvertible {
  /// What went wrong.
  public var kind: Kind
  /// The library's message, which explains why the call failed. It may be
  /// empty.
  public var message: String

  /// An error of `kind`, with `message`.
  public init(_ kind: Kind, message: String = "") {
    self.kind = kind
    self.message = message
  }

  public var description: String {
    message.isEmpty ? "\(kind)" : "\(kind): \(message)"
  }

  /// The error of a failing `status`, with the message that `diagnostic`
  /// holds, or nil for `MLN_STATUS_OK`.
  init?(status: mln_status, diagnostic: UnsafePointer<mln_diagnostic>?) {
    guard let kind = Kind(status: status) else { return nil }
    let message = diagnostic.map { diagnostic in
      withUnsafeBytes(of: diagnostic.pointee.message) { bytes in
        String(decoding: bytes.prefix { $0 != 0 }, as: UTF8.self)
      }
    }
    self.init(kind, message: message ?? "")
  }

  /// The error that `error` is: the closures that the binding's helpers
  /// take throw only `MapLibreError`, which Swift doesn't infer for a
  /// closure, so the helpers take closures that throw any error and convert
  /// it here.
  init(converting error: any Error) {
    self = error as? MapLibreError ?? MapLibreError(.failed, message: "\(error)")
  }

  /// The error of a failing `status`, with `message`, or nil for
  /// `MLN_STATUS_OK`.
  init?(status: mln_status, message: mln_buffer_view) {
    guard let kind = Kind(status: status) else { return nil }
    self.init(kind, message: string(from: message))
  }
}

/// The result of `body`, whose errors are all `MapLibreError`s.
func converting<T>(_ body: () throws -> T) throws(MapLibreError) -> T {
  do {
    return try body()
  } catch {
    throw MapLibreError(converting: error)
  }
}
