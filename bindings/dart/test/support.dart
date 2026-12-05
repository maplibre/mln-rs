// What the tests share: maps, styles and a cache that logs.

import 'dart:io';

import 'package:maplibre_native/maplibre_native.dart';
import 'package:test/test.dart';

/// A 64 by 32 map's extent.
const LogicalExtent wide = LogicalExtent(width: 64, height: 32, scaleFactor: 1);

/// A style of a red background.
const Map<String, Object?> red = {
  'version': 8,
  'sources': <String, Object?>{},
  'layers': [
    {
      'id': 'bg',
      'type': 'background',
      'paint': {'background-color': 'red'},
    },
  ],
};

/// A red background with the western hemisphere filled blue, from inline
/// GeoJSON, so that the map loads nothing over the network.
const Map<String, Object?> westBlue = {
  'version': 8,
  'sources': {
    'west': {
      'type': 'geojson',
      'data': {
        'type': 'Polygon',
        'coordinates': [
          [
            [-180, -85],
            [0, -85],
            [0, 85],
            [-180, 85],
            [-180, -85],
          ],
        ],
      },
    },
  },
  'layers': [
    {
      'id': 'bg',
      'type': 'background',
      'paint': {'background-color': 'red'},
    },
    {
      'id': 'west',
      'type': 'fill',
      'source': 'west',
      'paint': {'fill-color': 'blue', 'fill-antialias': false},
    },
  ],
};

/// A new directory that the test deletes once it ends.
Directory temporaryDirectory() {
  final directory = Directory.systemTemp.createTempSync('maplibre_native');
  addTearDown(() => directory.delete(recursive: true));
  return directory;
}

/// A cache database file that isn't a database, which a runtime that opens
/// it logs about, as an error and a warning, before it starts an empty one.
String corruptCache([Directory? directory]) {
  final file = File('${(directory ?? temporaryDirectory()).path}/cache.db')
    ..writeAsStringSync('not a database' * 100);
  return file.path;
}

/// Opens the cache database at `path`, and waits until the runtime has.
Future<void> openCache(String path) async {
  final runtime = Runtime(cachePath: path);
  await runtime.runCacheDatabaseOperation(CacheDatabaseOperation.pack);
  await runtime.release();
}

/// Logs every message on the thread that logs it, so that a stream has it
/// by the time the call that logs it returns, and leaves no callback behind.
void synchronousLogs() {
  setUp(() => Logging.setAsyncSeverityMask(const LogSeverities(0)));
  tearDown(() {
    Logging.clearCallback();
    Logging.setAsyncSeverityMask(LogSeverities.default_);
  });
}
