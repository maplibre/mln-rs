// Registrations: plugin source types, a stream of their tile fetches that
// a host answers, and a gesture recognizer's inputs and events.

import 'package:maplibre_native/maplibre_native.dart';
import 'package:test/test.dart';

import 'support.dart';

const String sourceType = 'test.dart-source';

void main() {
  test('a source type serves the tiles that a map renders', () async {
    final builder = RegistryBuilder()..registerBuiltins();
    final requests = builder.tileRequests(
      name: sourceType,
      kind: const GeometryPluginSourceKindOptions(
        PluginGeometrySourceOptions(),
      ),
      maxZoom: 0,
    );
    final registry = builder.build();
    final runtime = Runtime(registry: registry);
    final map = await runtime
        .createMap(initialExtent: wide, mapMode: MapMode.static)
        .ready;
    await map.setStyleJson({
      'version': 8,
      'sources': {
        'plugin': {'type': sourceType},
      },
      'layers': [
        {
          'id': 'fill',
          'type': 'fill',
          'source': 'plugin',
          'source-layer': 'shapes',
        },
      ],
    });
    final session = await map
        .attach(
          const OffscreenTarget(
            logicalSize: LogicalSize(width: 64, height: 32),
          ),
          driver: RenderDriverKind.coreWorker,
          producerSyncKinds: const GpuSyncKinds(0),
          keepDepth: false,
        )
        .ready;
    final image = map.requestStillImage();
    final requested = await requests.first;
    expect(requested.info.sourceId, 'plugin');
    expect(requested.info.tileId, const CanonicalTileId(z: 0, x: 0, y: 0));
    requested.request.deliver(const MissingPluginTileResponse());
    await image;
    await session.release();
    await map.release();
    await runtime.release();
    registry.release();
  });

  test('a source type stream ends once its builder is released', () async {
    final builder = RegistryBuilder();
    final requests = builder.tileRequests(
      name: sourceType,
      kind: const RasterPluginSourceKindOptions(),
    );
    builder.release();
    expect(await requests.toList(), isEmpty);
  });

  test("a kind's options reach the library", () {
    final builder = RegistryBuilder();
    // A buffer this wide overflows a 512 pixel tile's coordinates.
    const tooWide = GeometryPluginSourceKindOptions(
      PluginGeometrySourceOptions(buffer: 70000),
    );
    expect(
      () => builder.tileRequests(name: sourceType, kind: tooWide),
      throwsA(isA<InvalidArgumentException>()),
    );
    const fits = GeometryPluginSourceKindOptions(
      PluginGeometrySourceOptions(buffer: 64),
    );
    builder.tileRequests(name: sourceType, kind: fits);
    expect(
      () => builder.tileRequests(name: sourceType, kind: fits),
      throwsA(isA<AlreadyExistsException>()),
    );
    builder.release();
  });

  test("inputs and events cross as the unions' classes", () async {
    const position = ScreenPoint(x: 10, y: 20);
    final runtime = Runtime();
    final map = await runtime
        .createMap(
          initialExtent: const LogicalExtent(
            width: 256,
            height: 256,
            scaleFactor: 1,
          ),
          mapMode: MapMode.static,
        )
        .ready;
    final recognizer = map.createGestureRecognizer(
      axes: const GestureAxes(
        zoom: GestureAxisOptions(
          notches: [GestureNotch(spacing: 1, offset: 0, kind: 7)],
        ),
      ),
    );
    final pressed = recognizer.handleInput(
      GesturePointerDown(
        id: 1,
        kind: PointerKind.mouse,
        position: position,
        dragAction: GestureDragAction.pan,
        flags: const GesturePointerFlags(0),
      ),
      0,
    );
    final lifted = recognizer.handleInput(
      const PointerUpGestureInput(GesturePointer(id: 1, position: position)),
      10,
    );
    expect(pressed.handled, isTrue);
    expect(pressed.events, isEmpty);
    expect(lifted.events, [
      const TapGestureEvent(GestureTap(id: 1, position: position)),
    ]);
    recognizer.release();
    await map.release();
    await runtime.release();
  });
}
