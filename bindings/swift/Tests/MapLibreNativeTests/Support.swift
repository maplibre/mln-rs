import Foundation
import Testing

@testable import MapLibreNative

/// The binding's tests: what it adds to the C API, which the C ABI suite
/// covers. Its generated conversions, errors and objects, and its
/// handwritten completions, streams, wakes and callbacks.
///
/// The library's log callback and network status are the process's, so the
/// suites run one test at a time.
@Suite(.serialized)
struct MapLibreNativeTests {}

/// A red background, which loads nothing.
let redStyle = """
  {"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}
  """

/// A red background with the western hemisphere filled blue, from inline
/// GeoJSON, so the map loads nothing over the network.
let westBlueStyle = """
  {"version":8,
   "sources":{"west":{"type":"geojson","data":{"type":"Polygon",
     "coordinates":[[[-180,-85],[0,-85],[0,85],[-180,85],[-180,-85]]]}}},
   "layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}},
     {"id":"west","type":"fill","source":"west","paint":{"fill-color":"blue","fill-antialias":false}}]}
  """

/// A directory of the test's own, which it removes.
struct TemporaryDirectory: ~Copyable {
  let url: URL

  init() throws {
    url = FileManager.default.temporaryDirectory
      .appendingPathComponent("mln-swift-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
  }

  /// The path of `name` in the directory.
  func path(_ name: String) -> String {
    url.appendingPathComponent(name).path
  }

  /// A cache database file that isn't a database, which a runtime that
  /// opens it logs about, as an error and a warning, before it starts an
  /// empty one.
  func corruptCache(_ name: String = "cache.db") throws -> String {
    let path = path(name)
    try Data(repeating: 0x61, count: 1400).write(to: URL(fileURLWithPath: path))
    return path
  }

  deinit {
    try? FileManager.default.removeItem(at: url)
  }
}

/// Opens the cache database at `path`, and waits until the runtime has.
func openCache(_ path: String) async throws {
  let runtime = try Runtime(RuntimeOptions(cachePath: path))
  try await runtime.runCacheDatabaseOperation(.pack)
  try await runtime.release()
}

/// A runtime and a continuous map of 64 by 32 pixels with `style`.
func makeMap(
  style: String = redStyle,
  mode: MapMode = .continuous
) async throws -> (Runtime, Map) {
  let runtime = try Runtime()
  let map = try await runtime.createMap(
    MapOptions(
      initialExtent: LogicalExtent(width: 64, height: 32, scaleFactor: 1),
      mapMode: mode
    )
  ).value
  _ = try await map.setStyleJSON(style).value
  return (runtime, map)
}

/// Releases `map`, then `runtime`.
func release(_ runtime: Runtime, _ map: Map) async throws {
  try await map.release()
  try await runtime.release()
}

/// The RGBA bytes of the pixel at `x`, `y` of `image`.
func pixel(_ image: PremultipliedRGBA8Image, x: Int, y: Int) -> [UInt8] {
  let start = y * Int(image.stride) + x * 4
  return Array(image.pixels[start..<start + 4])
}

/// Logs every message on the thread that logs it, so that a stream has it
/// by the time the call that logs it returns, runs `body`, and leaves no
/// callback behind.
func withSynchronousLogs<T>(_ body: () async throws -> T) async throws -> T {
  Logging.setAsyncSeverityMask([])
  defer {
    Logging.clearCallback()
    Logging.setAsyncSeverityMask(.default)
  }
  return try await body()
}

/// A server on the loopback interface that answers one HTTP request with an
/// empty style, so a test sees what reaches the network.
final class StyleServer: Sendable {
  /// The server's URL, without a path.
  let url: String
  /// Resolves with the request line of the request, such as
  /// `GET /style.json HTTP/1.1`.
  let request = Pending<String>()

  init() throws {
    let listener = socket(AF_INET, socketStream, 0)
    guard listener >= 0 else { throw POSIXError(.EIO) }
    var address = sockaddr_in()
    address.sin_family = sa_family_t(AF_INET)
    address.sin_addr.s_addr = UInt32(0x7f00_0001).bigEndian
    var length = socklen_t(MemoryLayout<sockaddr_in>.size)
    let bound = withUnsafeMutablePointer(to: &address) { pointer in
      pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { address in
        bind(listener, address, length) == 0 && listen(listener, 1) == 0
          && getsockname(listener, address, &length) == 0
      }
    }
    guard bound else {
      close(listener)
      throw POSIXError(.EIO)
    }
    url = "http://127.0.0.1:\(UInt16(bigEndian: address.sin_port))"
    let request = request
    Thread.detachNewThread {
      defer { close(listener) }
      let connection = accept(listener, nil, nil)
      guard connection >= 0 else { return }
      defer { close(connection) }
      var received: [UInt8] = []
      var buffer = [UInt8](repeating: 0, count: 4096)
      while !received.suffix(4).elementsEqual("\r\n\r\n".utf8) {
        let count = read(connection, &buffer, buffer.count)
        guard count > 0 else { break }
        received += buffer[..<count]
      }
      let style = #"{"version":8,"sources":{},"layers":[]}"#
      let response =
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: \(style.utf8.count)\r\n"
        + "Connection: close\r\n\r\n\(style)"
      _ = Array(response.utf8).withUnsafeBytes { write(connection, $0.baseAddress, $0.count) }
      let line = String(decoding: received, as: UTF8.self).split(separator: "\r\n").first
      request.resolve(.success(line.map(String.init) ?? ""))
    }
  }
}

#if os(Linux)
  private let socketStream = Int32(SOCK_STREAM.rawValue)
#else
  private let socketStream = SOCK_STREAM
#endif
