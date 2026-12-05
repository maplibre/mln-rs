// Values cross as Dart's types, and a bad one throws the exception of its
// kind.

import 'package:maplibre_native/maplibre_native.dart';
import 'package:maplibre_native/src/generated/ffi.dart' as c;
import 'package:test/test.dart';

import 'support.dart';

void main() {
  test('JSON crosses as Dart values', () {
    final expression = StyleExpression(['get', 'values']);
    const feature = {
      'type': 'Feature',
      'geometry': null,
      'properties': {
        'values': [
          1,
          'two',
          null,
          {'three': true},
        ],
      },
    };
    expect(expression.evaluate(feature: feature), [
      1,
      'two',
      null,
      {'three': true},
    ]);
    expression.release();
  });

  test('records, options and lists reach the library and come back', () {
    const camera = StyleExpressionCamera(
      zoom: 2,
      bearing: 0,
      pitch: 0,
      roll: 0,
      fieldOfView: 36.87,
      center: LatLng(latitude: 10, longitude: 20),
      centerAltitude: 0,
      viewportWidth: 512,
      viewportHeight: 512,
      metersPerPixel: 1,
      isGlobe: false,
    );
    final expression = StyleExpression(
      [
        '+',
        ['zoom'],
        1,
      ],
      expectedType: const StyleExpressionType(
        kind: StyleExpressionTypeKind.number,
        itemKind: StyleExpressionTypeKind.value,
        itemCount: 0,
      ),
    );
    expect(
      expression.evaluate(
        zoom: 3,
        canonicalTileId: const CanonicalTileId(z: 1, x: 0, y: 1),
        availableImages: ['marker'],
        camera: camera,
        globalState: const <String, Object?>{},
      ),
      4.0,
    );
    expect(
      expression.info(),
      const StyleExpressionInfo(isFeatureConstant: true, isZoomConstant: false),
    );
    expression.release();
  });

  test('records compare by value', () {
    const center = LatLng(latitude: 1, longitude: 2);
    expect(center, const LatLng(latitude: 1, longitude: 2));
    expect(center.hashCode, const LatLng(latitude: 1, longitude: 2).hashCode);
    expect(center, isNot(const LatLng(latitude: 2, longitude: 1)));
    expect(
      const ResourceTransformRule(
        kinds: ResourceKinds.all,
        flags: UrlMatchFlags.glob,
        url: 'a',
        parameters: [],
      ),
      ResourceTransformRule(
        kinds: ResourceKinds.all,
        flags: UrlMatchFlags.glob,
        url: 'a',
        parameters: List.empty(),
      ),
    );
    expect(center.toString(), contains('latitude: 1'));
  });

  test('a camera round-trips through a map', () async {
    final runtime = Runtime();
    final map = await runtime
        .createMap(initialExtent: wide, mapMode: MapMode.static)
        .ready;
    await map.updateCamera(
      CameraUpdateMode.jump,
      center: const LatLng(latitude: 10, longitude: 20),
      zoom: 3,
    );
    final camera = (await map.camera()).camera;
    expect(camera.center.latitude, closeTo(10, 1e-9));
    expect(camera.center.longitude, closeTo(20, 1e-9));
    expect(camera.zoom, 3);
    await map.release();
    await runtime.release();
  });

  test('bad values throw the exception of their kind', () {
    final expression = StyleExpression(1);
    const pole = LatLng(latitude: 91, longitude: 0);
    const camera = StyleExpressionCamera(
      zoom: 2,
      bearing: 0,
      pitch: 0,
      roll: 0,
      fieldOfView: 36.87,
      center: pole,
      centerAltitude: 0,
      viewportWidth: 512,
      viewportHeight: 512,
      metersPerPixel: 1,
      isGlobe: false,
    );
    final cases =
        <String, (Object? Function(), TypeMatcher<MapLibreException>, String)>{
          'a value out of range': (
            () => expression.evaluate(camera: camera),
            isA<InvalidArgumentException>(),
            'within [-90, 90]',
          ),
          'an empty image name': (
            () => expression.evaluate(availableImages: ['', 'b']),
            isA<InvalidArgumentException>(),
            'must not be empty',
          ),
          'a number that JSON lacks': (
            () => expression.evaluate(globalState: double.nan),
            isA<InvalidArgumentException>(),
            'NaN',
          ),
          'a malformed expression': (
            () => StyleExpression(['nope']),
            isA<InvalidArgumentException>(),
            'nope',
          ),
          'a value that JSON lacks': (
            () => StyleExpression(Object()),
            isA<InvalidArgumentException>(),
            'JSON',
          ),
        };
    for (final MapEntry(key: name, value: (call, kind, message))
        in cases.entries) {
      expect(
        call,
        throwsA(
          kind.having((error) => error.message, 'message', contains(message)),
        ),
        reason: name,
      );
    }
    expression.release();
  });

  test('each failing status is the exception of its kind', () {
    for (final kind in ErrorKind.values) {
      if (kind == ErrorKind.streamOverflow) continue;
      final exception = c.exceptionOf(c.statusOf(kind), 'message');
      expect(exception.kind, kind);
      expect(exception.message, 'message');
      expect(c.errorKindOf(c.statusOf(kind)), kind);
    }
    expect(c.exceptionOf(-1000, 'unknown'), isA<FailedException>());
    expect(c.errorKindOf(c.statusOk), isNull);
  });

  test("a stream's overflow is a failure of its own kind", () {
    const FailedException overflow = StreamOverflowException('message');
    expect(overflow.kind, ErrorKind.streamOverflow);
    expect(c.statusOf(ErrorKind.streamOverflow), c.statusOf(ErrorKind.failed));
  });

  test('flags hold a bit for each value past their offset', () {
    expect(LogSeverities.info.bits, 1 << 1);
    expect(LogSeverities.defaults, LogSeverities.info | LogSeverities.warning);
    expect(LogSeverities.all.contains(LogSeverities.error), isTrue);
    expect(LogSeverities.all.without(LogSeverities.all).isEmpty, isTrue);
    expect(GpuExportKinds.ioSurface.bits, 1);
  });

  test('enums name their values', () {
    expect(MapMode.values, contains(MapMode.static));
    expect(MapMode.static.name, 'static');
    expect(LogEvent.values.map((event) => event.name), contains('database'));
  });

  test('a union is a sealed class of its variants', () {
    const RenderTarget target = OffscreenTarget(
      logicalSize: LogicalSize(width: 256, height: 256),
    );
    final name = switch (target) {
      OffscreenTarget() => 'offscreen',
      _ => 'other',
    };
    expect(name, 'offscreen');
  });
}
