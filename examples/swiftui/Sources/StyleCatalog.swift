// The styles that the picker offers: examples/styles.json, which the app
// bundles as a resource.

import Foundation
import MapLibreNative

/// A style from the catalog.
struct MapStyle: Identifiable, Hashable, Sendable {
  /// Where the map loads the style from.
  enum Source: Hashable, Sendable {
    case url(String)
    /// The style itself, for a style that no server hosts.
    case json(String)
  }

  let id: String
  let name: String
  let provider: String
  let source: Source
  /// Whether the style draws a dark map, so the controls can match it.
  let isDark: Bool
  /// Where the camera goes for a style that covers one region.
  let camera: CameraOptions?
}

struct StyleCatalog: Sendable {
  let styles: [MapStyle]
  let defaultStyle: MapStyle

  enum LoadError: Error {
    case missing
    case malformed(String)
  }

  /// The catalog in the app's bundle. The styles that only the Rust apps
  /// draw are left out: those that add terrain to another style, and those in
  /// a projection that a plugin of theirs registers, such as EPSG:3413.
  static func bundled() throws -> StyleCatalog {
    guard let url = Bundle.main.url(forResource: "styles", withExtension: "json") else {
      throw LoadError.missing
    }
    return try StyleCatalog(json: Data(contentsOf: url))
  }

  init(json: Data) throws {
    guard let root = try JSONSerialization.jsonObject(with: json) as? [String: Any],
      let entries = root["styles"] as? [[String: Any]]
    else { throw LoadError.malformed("no list of styles") }
    styles = try entries.filter(Self.drawable).map(MapStyle.init(entry:))
    let defaultID = root["default"] as? String
    guard let defaultStyle = styles.first(where: { $0.id == defaultID }) ?? styles.first else {
      throw LoadError.malformed("no styles")
    }
    self.defaultStyle = defaultStyle
  }
}

extension StyleCatalog {
  /// The style specification's projections, which every map draws.
  private static let specProjections: Set<String> = ["mercator", "globe", "vertical-perspective"]

  private static func drawable(_ entry: [String: Any]) -> Bool {
    guard entry["terrain"] == nil else { return false }
    let style = entry["json"] as? [String: Any]
    let projection = style?["projection"] as? [String: Any]
    guard let type = projection?["type"] as? String else { return true }
    return specProjections.contains(type)
  }
}

extension MapStyle {
  fileprivate init(entry: [String: Any]) throws {
    guard let key = entry["key"] as? String, let name = entry["name"] as? String else {
      throw StyleCatalog.LoadError.malformed("a style without a key or name")
    }
    if let url = entry["url"] as? String {
      source = .url(url)
    } else if let style = entry["json"] {
      source = .json(
        String(decoding: try JSONSerialization.data(withJSONObject: style), as: UTF8.self)
      )
    } else {
      throw StyleCatalog.LoadError.malformed("style \(key) has neither a URL nor JSON")
    }
    id = key
    self.name = name
    provider = entry["provider"] as? String ?? ""
    isDark = entry["dark"] as? Bool ?? false
    if let camera = entry["camera"] as? [String: Any],
      let center = camera["center"] as? [Double], center.count == 2
    {
      self.camera = CameraOptions(
        center: LatLng(latitude: center[1], longitude: center[0]),
        zoom: camera["zoom"] as? Double,
        bearing: 0,
        pitch: 0
      )
    } else {
      self.camera = nil
    }
  }
}
