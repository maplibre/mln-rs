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
  /// The 3D terrain that the app adds to the style once it loads.
  let terrain: Terrain?
}

/// 3D terrain over a style, as the JSON that the map takes: the elevations of
/// a `raster-dem` source, the style's `terrain` on it, a hillshade layer of
/// it, and a sky, when the catalog has them.
struct Terrain: Hashable, Sendable {
  struct Hillshade: Hashable, Sendable {
    let layer: String
    /// The layer that the hillshade goes under, if the style has it.
    let before: String?
  }

  static let sourceID = "terrain"
  static let hillshadeID = "terrain-hillshade"

  let source: String
  let terrain: String
  let hillshade: Hillshade?
  /// The style's `sky`, unless it has one.
  let sky: String?
}

struct StyleCatalog: Sendable {
  let styles: [MapStyle]
  let defaultStyle: MapStyle

  enum LoadError: Error {
    case missing
    case malformed(String)
  }

  /// The catalog in the app's bundle, without the styles that need plugins:
  /// the binding's default registry has none.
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
    styles = try entries.filter { $0["plugins"] == nil }.map(MapStyle.init(entry:))
    let defaultID = root["default"] as? String
    guard let defaultStyle = styles.first(where: { $0.id == defaultID }) ?? styles.first else {
      throw LoadError.malformed("no styles")
    }
    self.defaultStyle = defaultStyle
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
    terrain = try (entry["terrain"] as? [String: Any]).map(Terrain.init(entry:))
  }
}

extension Terrain {
  fileprivate init(entry: [String: Any]) throws {
    guard let source = entry["source"], let exaggeration = entry["exaggeration"] as? Double else {
      throw StyleCatalog.LoadError.malformed("terrain without a source or exaggeration")
    }
    self.source = try json(source)
    terrain = try json(["source": Self.sourceID, "exaggeration": exaggeration])
    if let hillshade = entry["hillshade"] as? [String: Any] {
      var layer: [String: Any] = [
        "id": Self.hillshadeID, "type": "hillshade", "source": Self.sourceID,
      ]
      layer["paint"] = hillshade["paint"]
      self.hillshade = Hillshade(layer: try json(layer), before: hillshade["before"] as? String)
    } else {
      hillshade = nil
    }
    sky = try entry["sky"].map(json)
  }
}

private func json(_ value: Any) throws -> String {
  String(decoding: try JSONSerialization.data(withJSONObject: value), as: UTF8.self)
}
