// A function whose result is a completion returns a future of its value.

import 'dart:isolate';

import 'package:maplibre_native/maplibre_native.dart';
import 'package:test/test.dart';

import 'support.dart';

void main() {
  test('a completion completes its future', () async {
    final directory = temporaryDirectory();
    final runtime = Runtime(cachePath: '${directory.path}/cache.db');
    await runtime.runCacheDatabaseOperation(CacheDatabaseOperation.pack);
    await runtime.release();
  });

  test('futures of one object run together', () async {
    final directory = temporaryDirectory();
    final runtime = Runtime(cachePath: '${directory.path}/cache.db');
    await Future.wait([
      for (final operation in CacheDatabaseOperation.values)
        runtime.runCacheDatabaseOperation(operation),
    ]);
    await runtime.release();
  });

  test('a call that fails to start fails its future', () async {
    final runtime = Runtime();
    await runtime.release();
    final operation = runtime.runCacheDatabaseOperation(
      CacheDatabaseOperation.clear,
    );
    await expectLater(
      operation,
      throwsA(
        isA<InvalidStateException>().having(
          (error) => error.message,
          'message',
          contains('released'),
        ),
      ),
    );
  });

  test('a command is sent before its future is awaited', () async {
    final runtime = Runtime();
    final cleared = runtime.clearEventHandler();
    // The release follows the command, which ran first.
    await runtime.release();
    await cleared;
  });

  test('a value arrives as its Dart value', () async {
    final runtime = Runtime();
    final map = await runtime
        .createMap(initialExtent: wide, mapMode: MapMode.static)
        .ready;
    await map.setStyleJson(red);
    expect(await map.getStyleRootProperty('version'), 8);
    expect(await map.getStyleSource('missing'), isNull);
    expect((await map.listStyleLayers()).map((layer) => layer.id), ['bg']);
    await map.release();
    await runtime.release();
  });

  test('each isolate completes its own futures', () async {
    final released = await Future.wait([
      for (var index = 0; index < 4; index++)
        Isolate.run(() async {
          final runtime = Runtime();
          await runtime.release();
          return true;
        }),
    ]);
    expect(released, [true, true, true, true]);
  });
}
