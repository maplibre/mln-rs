import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:maplibre_native/maplibre_native.dart';

/// The styles that every example offers: examples/styles.json.
final class StyleCatalog {
  StyleCatalog._(this.styles, this.defaultStyle);

  /// Reads the catalog from the app's assets, without the styles that need
  /// plugins: the binding's default registry has none.
  static Future<StyleCatalog> load() async {
    final json =
        jsonDecode(await rootBundle.loadString('assets/styles.json'))
            as Map<String, Object?>;
    final styles = [
      for (final style in json['styles'] as List<Object?>)
        if ((style as Map<String, Object?>)['plugins'] == null)
          MapStyle._fromJson(style),
    ];
    final key = json['default'] as String;
    return StyleCatalog._(styles, styles.firstWhere((s) => s.key == key));
  }

  final List<MapStyle> styles;

  /// The style that the app starts with.
  final MapStyle defaultStyle;
}

/// A style of the catalog: a style document's [url], or the document itself,
/// [json].
final class MapStyle {
  MapStyle._fromJson(Map<String, Object?> json)
    : key = json['key'] as String,
      name = json['name'] as String,
      provider = json['provider'] as String,
      url = json['url'] as String?,
      json = json['json'] as Map<String, Object?>?,
      dark = json['dark'] as bool,
      terrain = switch (json['terrain']) {
        final Map<String, Object?> terrain => Terrain._fromJson(terrain),
        _ => null,
      },
      camera = switch (json['camera']) {
        {
          'center': [final num longitude, final num latitude],
          'zoom': num zoom,
        } =>
          (
            center: LatLng(
              latitude: latitude.toDouble(),
              longitude: longitude.toDouble(),
            ),
            zoom: zoom.toDouble(),
          ),
        _ => null,
      };

  final String key;
  final String name;
  final String provider;
  final String? url;
  final Map<String, Object?>? json;

  /// Whether the style draws a dark map, which the app's controls match.
  final bool dark;

  /// Terrain that the app adds to the style once it loads.
  final Terrain? terrain;

  /// Where the camera jumps to for the style, such as a projection's own
  /// region.
  final ({LatLng center, double zoom})? camera;
}

/// Terrain over a style: the elevations of a `raster-dem` [source], drawn at
/// [exaggeration], with a hillshade layer and a sky, when the catalog has them.
final class Terrain {
  Terrain._fromJson(Map<String, Object?> json)
    : source = json['source'] as Map<String, Object?>,
      exaggeration = (json['exaggeration'] as num).toDouble(),
      hillshade = json['hillshade'] as Map<String, Object?>?,
      sky = json['sky'] as Map<String, Object?>?;

  final Map<String, Object?> source;
  final double exaggeration;

  /// The hillshade layer's `paint`, and the layer that it goes `before`.
  final Map<String, Object?>? hillshade;

  /// The style's `sky`, unless it has one.
  final Map<String, Object?>? sky;
}

const _terrainSource = 'terrain';
const _terrainHillshade = 'terrain-hillshade';

extension MapStyles on MapLibreMap {
  /// Loads [style], and jumps to its camera, if it has one.
  Future<void> load(MapStyle style) async {
    if (style.url case final url?) {
      await setStyleUrl(url);
    } else if (style.json case final json?) {
      await setStyleJson(json);
    }
    if (style.camera case final camera?) {
      await updateCamera(
        CameraUpdateMode.jump,
        center: camera.center,
        zoom: camera.zoom,
        bearing: 0,
        pitch: 0,
      );
    }
  }

  /// Adds [terrain] to the style that loaded: its source, hillshade and sky,
  /// and the style's `terrain`.
  Future<void> addTerrain(Terrain terrain) async {
    if (await styleSource(_terrainSource) != null) return;
    await addStyleSourceJson(_terrainSource, terrain.source);
    if (terrain.hillshade case final hillshade?) {
      final before = hillshade['before'] as String?;
      await addStyleLayerJson(
        {
          'id': _terrainHillshade,
          'type': 'hillshade',
          'source': _terrainSource,
          'paint': hillshade['paint'],
        },
        beforeLayerId: before != null && await styleLayer(before) != null
            ? before
            : null,
      );
    }
    await setStyleRootProperty('terrain', {
      'source': _terrainSource,
      'exaggeration': terrain.exaggeration,
    });
    if (terrain.sky case final sky?
        when await styleRootProperty('sky') == null) {
      await setStyleRootProperty('sky', sky);
    }
  }
}
