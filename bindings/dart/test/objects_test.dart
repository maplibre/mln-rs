// Objects: their constructors, teardown, identity and what dropping them does.

import 'package:maplibre_native/maplibre_native.dart';
import 'package:test/test.dart';

const extent = LogicalExtent(width: 16, height: 16, scaleFactor: 1);

void main() {
  test('a release ends the object, and a second release fails', () async {
    final runtime = Runtime();
    await runtime.release();
    await expectLater(runtime.release(), throwsA(isA<InvalidStateException>()));
  });

  test('a dispose after any teardown does nothing', () async {
    final teardowns = <String, Future<void> Function(Runtime)>{
      'release': (runtime) => runtime.release(),
      'dispose': (runtime) async => runtime.dispose(),
    };
    for (final MapEntry(key: name, value: teardown) in teardowns.entries) {
      final runtime = Runtime();
      await teardown(runtime);
      runtime.dispose();
      await expectLater(
        runtime.release(),
        throwsA(isA<InvalidStateException>()),
        reason: name,
      );
    }
  });

  test('a release that the library refuses leaves the object live', () async {
    final runtime = Runtime();
    final map = await runtime
        .createMap(initialExtent: extent, mapMode: MapMode.static)
        .ready;
    await expectLater(
      runtime.release(),
      throwsA(
        isA<InvalidStateException>().having(
          (error) => error.message,
          'message',
          contains('maps'),
        ),
      ),
    );
    await map.release();
    await runtime.release();
  });

  test('a single-phase object ends with its release', () {
    final expression = StyleExpression(1);
    expect(expression.evaluate(), 1);
    expression.release();
    expect(expression.evaluate, throwsA(isA<InvalidStateException>()));
    expression.release();
  });

  test('objects compare by identity', () {
    final first = StyleExpression(1);
    final second = StyleExpression(1);
    expect(first, same(first));
    expect(first == second, isFalse);
    expect({first, first, second}, hasLength(2));
  });

  test('a started object is there at once, and ready later', () async {
    final runtime = Runtime();
    final started = runtime.createMap(
      initialExtent: extent,
      mapMode: MapMode.static,
    );
    expect(await started.ready, same(started.object));
    await started.object.release();
    await runtime.release();
  });
}
