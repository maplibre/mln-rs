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
  let runtime = try Runtime(options: RuntimeOptions(cachePath: path))
  try await runtime.runCacheDatabaseOperation(operation: .pack)
  try await runtime.release()
}

/// A runtime and a continuous map of 64 by 32 pixels with `style`.
func makeMap(
  style: String = redStyle,
  mode: MapMode = .continuous
) async throws -> (Runtime, Map) {
  let runtime = try Runtime()
  let map = try await runtime.createMap(
    options: MapOptions(
      initialExtent: LogicalExtent(width: 64, height: 32, scaleFactor: 1),
      mapMode: mode
    )
  ).value
  _ = try await map.setStyleJson(json: style).value
  return (runtime, map)
}

/// Releases `map`, then `runtime`.
func release(_ runtime: Runtime, _ map: Map) async throws {
  try await map.release()
  try await runtime.release()
}

/// The RGBA bytes of the pixel at `x`, `y` of `image`.
func pixel(_ image: PremultipliedRgba8Image, x: Int, y: Int) -> [UInt8] {
  let start = y * Int(image.stride) + x * 4
  return Array(image.pixels[start..<start + 4])
}

/// Logs every message on the thread that logs it, so that a stream has it
/// by the time the call that logs it returns, runs `body`, and leaves no
/// callback behind.
func withSynchronousLogs<T>(_ body: () async throws -> T) async throws -> T {
  Logging.setAsyncSeverityMask(mask: [])
  defer {
    Logging.clearCallback()
    Logging.setAsyncSeverityMask(mask: .default)
  }
  return try await body()
}
