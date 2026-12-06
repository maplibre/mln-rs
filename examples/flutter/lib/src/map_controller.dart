import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:maplibre_native/maplibre_native.dart';

import 'styles.dart';

/// What the map is doing, which the app shows over it.
sealed class MapStatus {
  const MapStatus();
}

final class MapLoading extends MapStatus {
  const MapLoading(this.message);
  final String message;
}

final class MapReady extends MapStatus {
  const MapReady();
}

final class MapFailed extends MapStatus {
  const MapFailed(this.message);
  final String message;
}

/// The app's map: a runtime with one continuous map, the gesture recognizer
/// that moves the map's camera, and the style catalog to pick the map's style
/// from. `MapView` shows the map, and listens for its changes.
final class MapController extends ChangeNotifier {
  MapController() {
    unawaited(_report(_start()));
  }

  final _runtime = Runtime();
  StreamSubscription<RuntimeEvent>? _events;
  bool _disposed = false;

  /// The map, once the runtime has made it.
  MapLibreMap? get map => _map;
  MapLibreMap? _map;

  /// The recognizer that turns the pointer's input into the map's camera
  /// moves.
  GestureRecognizer? get gestures => _gestures;
  GestureRecognizer? _gestures;

  StyleCatalog? get catalog => _catalog;
  StyleCatalog? _catalog;

  MapStyle? get style => _style;
  MapStyle? _style;

  MapStatus get status => _status;
  MapStatus _status = const MapLoading('Loading the map…');

  Future<void> _start() async {
    // A view gives the map its size once it has one.
    final map = await _runtime
        .createMap(
          initialExtent: const LogicalExtent(
            width: 1,
            height: 1,
            scaleFactor: 1,
          ),
          mapMode: MapMode.continuous,
          eventMask:
              RuntimeEvents.mapStyleLoaded |
              RuntimeEvents.mapLoadingFailed |
              RuntimeEvents.mapRenderError,
        )
        .ready;
    if (_disposed) {
      map.dispose();
      return;
    }
    // What the controller makes, it holds before its next wait, so that a
    // dispose meanwhile ends it.
    _map = map;
    // Listening registers for the events, before the style loads.
    _events = _runtime.events().listen((event) {
      if (event.source == map) unawaited(_report(_onEvent(map, event)));
    });
    _gestures = map.createGestureRecognizer();
    await map.updateCamera(
      CameraUpdateMode.jump,
      center: const LatLng(latitude: 48.8584, longitude: 2.2945),
      zoom: 15.5,
      bearing: -30,
      pitch: 55,
    );
    final catalog = await StyleCatalog.load();
    if (_disposed) return;
    _catalog = catalog;
    select(catalog.defaultStyle);
  }

  /// Loads [style] into the map.
  void select(MapStyle style) {
    final map = _map;
    if (map == null || _disposed) return;
    _style = style;
    _setStatus(MapLoading('Loading ${style.name}…'));
    unawaited(_report(map.load(style)));
  }

  Future<void> _onEvent(MapLibreMap map, RuntimeEvent event) async {
    switch (event.eventType) {
      case RuntimeEventType.mapStyleLoaded:
        _setStatus(const MapReady());
        if (_style?.terrain case final terrain?) await map.addTerrain(terrain);
      case RuntimeEventType.mapLoadingFailed || RuntimeEventType.mapRenderError:
        fail(event.message ?? 'The map failed to load.');
    }
  }

  /// Shows [message] in place of the map's progress, until the next style
  /// loads.
  void fail(String message) => _setStatus(MapFailed(message));

  void _setStatus(MapStatus status) {
    if (_disposed) return;
    _status = status;
    notifyListeners();
  }

  /// Shows the failure of [work], once it ends.
  Future<void> _report(Future<void> work) async {
    try {
      await work;
    } on Exception catch (error) {
      fail('$error');
    }
  }

  /// Ends the map and its runtime, whose teardown finishes in the background.
  @override
  void dispose() {
    _disposed = true;
    unawaited(_events?.cancel());
    _gestures?.release();
    _map?.dispose();
    _runtime.dispose();
    super.dispose();
  }
}
