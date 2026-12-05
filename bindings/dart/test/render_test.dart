// A render session attaches to a map, renders its frames, and reads them
// back.

import 'dart:async';
import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:maplibre_native/maplibre_native.dart';
import 'package:test/test.dart';

import 'support.dart';

const OffscreenTarget offscreen = OffscreenTarget(
  logicalSize: LogicalSize(width: 64, height: 32),
);

/// The red, green, blue and alpha of the pixel of `image` at `x` and `y`.
List<int> pixel(PremultipliedRgba8Image image, int x, int y) {
  final start = y * image.stride + x * 4;
  return image.pixels.sublist(start, start + 4);
}

/// Renders a frame of `token` on `session`, whose frame wake feeds
/// `frames`, and waits for its result.
Future<void> render(
  RenderSession session,
  StreamIterator<void> frames,
  int token,
) async {
  session.demandFrame(FrameDemand(flags: FrameDemandFlags.force, token: token));
  var results = session.drainFrameResults();
  while (results.isEmpty) {
    expect(await frames.moveNext(), isTrue);
    results = session.drainFrameResults();
  }
  expect(results.map((result) => (result.token, result.disposition)), [
    (token, RenderResult.rendered),
  ]);
}

/// A new `CAMetalLayer`, which the caller releases, or null off macOS.
Pointer<Void>? metalLayer() {
  if (!Platform.isMacOS) return null;
  DynamicLibrary.open(
    '/System/Library/Frameworks/QuartzCore.framework/QuartzCore',
  );
  final name = 'CAMetalLayer'.toNativeUtf8();
  try {
    final layerClass = _objcGetClass(name);
    if (layerClass == nullptr) return null;
    final layer = objcSend(layerClass, 'new');
    return layer == nullptr ? null : layer;
  } finally {
    malloc.free(name);
  }
}

final DynamicLibrary _objc = DynamicLibrary.open('/usr/lib/libobjc.A.dylib');

final Pointer<Void> Function(Pointer<Utf8>) _objcGetClass = _objc
    .lookupFunction<
      Pointer<Void> Function(Pointer<Utf8>),
      Pointer<Void> Function(Pointer<Utf8>)
    >('objc_getClass');

final Pointer<Void> Function(Pointer<Utf8>) _selRegisterName = _objc
    .lookupFunction<
      Pointer<Void> Function(Pointer<Utf8>),
      Pointer<Void> Function(Pointer<Utf8>)
    >('sel_registerName');

final Pointer<Void> Function(Pointer<Void>, Pointer<Void>) _objcMsgSend = _objc
    .lookupFunction<
      Pointer<Void> Function(Pointer<Void>, Pointer<Void>),
      Pointer<Void> Function(Pointer<Void>, Pointer<Void>)
    >('objc_msgSend');

/// Sends `selector`, which takes no arguments, to `receiver`.
Pointer<Void> objcSend(Pointer<Void> receiver, String selector) {
  final name = selector.toNativeUtf8();
  try {
    return _objcMsgSend(receiver, _selRegisterName(name));
  } finally {
    malloc.free(name);
  }
}

/// Services a session that this isolate drives, each time it wakes.
final class Driver {
  Driver(this.session, Signal wakes) : _wakes = StreamIterator(wakes);

  final RenderSession session;
  final StreamIterator<void> _wakes;
  Future<void>? _wake;

  /// Services the session, then waits for its next wake or for `work`.
  ///
  /// Returns false, without waiting, once the service no longer takes the
  /// session: the teardown of a release or dispose has ended, which its
  /// future tells this isolate only later. The wait for the wake stays
  /// pending across turns, so that no wake is lost.
  Future<bool> turn([Future<void>? work]) async {
    try {
      session.serviceDriverWork();
    } on InvalidStateException {
      return false;
    }
    final wake = _wake ??= _wakes.moveNext().then((_) => _wake = null);
    await Future.any([wake, ?work]);
    return true;
  }

  /// Services the session until `work` is done, and returns its result.
  Future<T> until<T>(Future<T> work) async {
    var done = false;
    final settled = work.then<void>(
      (_) => done = true,
      onError: (Object _) => done = true,
    );
    while (!done && await turn(settled)) {}
    return work;
  }

  /// Stops waiting for wakes.
  Future<void> close() => _wakes.cancel();
}

void main() {
  test('a map renders offscreen and reads back', () async {
    final runtime = Runtime();
    final map = await runtime
        .createMap(initialExtent: wide, mapMode: MapMode.static)
        .ready;
    await map.setStyleJson(westBlue);
    final session = await map
        .attach(
          offscreen,
          driver: RenderDriverKind.coreWorker,
          producerSyncKinds: const GpuSyncKinds(0),
          keepDepth: false,
        )
        .ready;
    // The image waits for the GeoJSON source's tiles, which the library's
    // threads make while the isolate waits.
    await map.requestStillImage();
    final image = await session.readTexture();
    expect((image.width, image.height), (64, 32));
    expect(pixel(image, 16, 16), [0, 0, 255, 255]);
    expect(pixel(image, 48, 16), [255, 0, 0, 255]);
    await session.release();
    await map.release();
    await runtime.release();
  });

  test('an offscreen session renders a frame that reads back', () async {
    final runtime = Runtime();
    final frames = Signal();
    final map = await runtime
        .createMap(initialExtent: wide, mapMode: MapMode.continuous)
        .ready;
    await map.setStyleJson(red);
    final session = await map
        .attach(
          offscreen,
          driver: RenderDriverKind.coreWorker,
          producerSyncKinds: const GpuSyncKinds(0),
          frameWake: frames,
          keepDepth: false,
        )
        .ready;
    final wakes = StreamIterator(frames);
    await render(session, wakes, 7);
    final image = await session.readTexture();
    expect((image.width, image.height), (64, 32));
    expect(pixel(image, 0, 0), [255, 0, 0, 255]);
    // An offscreen session lends no frames.
    expect(session.acquireFrame, throwsA(isA<UnsupportedException>()));
    await session.release();
    await wakes.cancel();
    await map.release();
    await runtime.release();
  });

  test(
    'an exported ring lends its frames until a release or discard',
    () async {
      const finished = GpuSync(
        kind: GpuSyncKind.cpuComplete,
        handle: 0,
        value: 0,
      );
      final runtime = Runtime();
      final frames = Signal();
      final map = await runtime
          .createMap(initialExtent: wide, mapMode: MapMode.continuous)
          .ready;
      await map.setStyleJson(red);
      // Without a device, the session renders on the first of the platform's
      // backends whose device exports one of the kinds: IOSurfaces on Apple's
      // platforms, and Vulkan memory elsewhere.
      final RenderSession session;
      try {
        session = await map
            .attach(
              ExportedRingTarget(
                logicalSize: const LogicalSize(width: 64, height: 32),
                textureCount: 3,
                exportKinds: GpuExportKinds.ioSurface | GpuExportKinds.opaqueFd,
                dmaBufFormats: const [],
                androidHardwareBufferUsage: 0,
              ),
              driver: RenderDriverKind.coreWorker,
              producerSyncKinds: const GpuSyncKinds(0),
              frameWake: frames,
              keepDepth: false,
            )
            .ready;
      } on UnsupportedException {
        frames.close();
        await map.release();
        await runtime.release();
        markTestSkipped('no device here exports an IOSurface or opaque memory');
        return;
      }
      final wakes = StreamIterator(frames);

      // Without producer sync kinds, a frame finishes before it's acquired.
      await render(session, wakes, 1);
      final first = session.acquireFrame()!;
      expect(first.getResult().token, 1);
      expect(first.getProducerSync().kind, GpuSyncKind.cpuComplete);
      final (width, height, scaleFactor) = switch (session
          .getCapabilities()
          .exportKind) {
        GpuExportKind.ioSurface => () {
          final surface = first.getIoSurface();
          expect(surface.surface.address, isNot(0));
          return (surface.width, surface.height, surface.scaleFactor);
        }(),
        GpuExportKind.opaqueFd => () {
          final memory = first.getOpaqueFd();
          expect(memory.fd, greaterThanOrEqualTo(0));
          return (memory.width, memory.height, memory.scaleFactor);
        }(),
        final kind => fail('the ring exports $kind'),
      };
      final size = RenderTarget.computePhysicalSize(
        LogicalExtent(width: 64, height: 32, scaleFactor: scaleFactor),
      );
      expect((width, height), (size.width, size.height));
      // A view holds the frame, so a release fails and leaves it to release
      // again once the view ends.
      final view = first.viewBegin();
      expect(() => first.release(finished), throwsA(isA<BusyException>()));
      view.close();
      first.release(finished);
      expect(first.getResult, throwsA(isA<InvalidStateException>()));

      // A discard ends the frame even while a view of it is open.
      await render(session, wakes, 2);
      final second = session.acquireFrame()!;
      final secondView = second.viewBegin();
      second.discard();
      expect(second.getResult, throwsA(isA<InvalidStateException>()));
      secondView.close();

      await session.release();
      await wakes.cancel();
      await map.release();
      await runtime.release();
    },
  );

  test("a session that this isolate drives runs its work in the isolate's "
      'services', () async {
    // A Metal layer is the target that a session driven on the caller's
    // thread renders to without the host's device or textures.
    final layer = metalLayer();
    if (layer == null) {
      markTestSkipped('only macOS has a Metal layer that the test can make');
      return;
    }
    addTearDown(() => objcSend(layer, 'release'));
    final runtime = Runtime();
    final wakes = Signal();
    final map = await runtime
        .createMap(initialExtent: wide, mapMode: MapMode.continuous)
        .ready;
    await map.setStyleJson(red);
    // The attach completes in a service of the session, which the started
    // object gives before then.
    final started = map.attach(
      MetalLayerTarget(
        logicalSize: const LogicalSize(width: 64, height: 32),
        layer: layer,
      ),
      driver: RenderDriverKind.callerGraphicsThread,
      producerSyncKinds: const GpuSyncKinds(0),
      frameWake: wakes,
      driverWorkWake: wakes,
      keepDepth: false,
    );
    final driver = Driver(started.object, wakes);
    final session = await driver.until(started.ready);
    expect(session, same(started.object));
    expect(
      session.getCapabilities().driver,
      RenderDriverKind.callerGraphicsThread,
    );
    session.demandFrame(FrameDemand(flags: FrameDemandFlags.force, token: 3));
    var results = session.drainFrameResults();
    while (results.isEmpty) {
      await driver.turn();
      results = session.drainFrameResults();
    }
    expect(results.map((result) => (result.token, result.disposition)), [
      (3, RenderResult.rendered),
    ]);
    // The release detaches the session in a later service, which still
    // takes the released session.
    await driver.until(session.release());
    expect(session.serviceDriverWork, throwsA(isA<InvalidStateException>()));
    // A dispose of a released session does nothing.
    session.dispose();
    await driver.close();
    await map.release();
    await runtime.release();
  });
}
