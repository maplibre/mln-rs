import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:maplibre_native/maplibre_native.dart';

import 'map_controller.dart';
import 'map_gestures.dart';

/// The map of [controller], which the pointer's gestures move.
///
/// An offscreen render session renders the map at the widget's size, and the
/// widget reads each frame back into an image that it draws: a copy of each
/// frame through the CPU, which a texture that the engine composites would
/// save. The session asks for a frame when the map has something new to draw,
/// and the widget demands one at its next frame.
class MapView extends StatefulWidget {
  const MapView({super.key, required this.controller});

  final MapController controller;

  @override
  State<MapView> createState() => _MapViewState();
}

class _MapViewState extends State<MapView> {
  final _redraws = Signal();
  final _frames = Signal();
  final _subscriptions = <StreamSubscription<void>>[];
  RenderSession? _session;
  LogicalExtent? _extent;
  LogicalExtent? _wanted;
  ui.Image? _image;
  bool _layoutScheduled = false;
  bool _frameScheduled = false;
  bool _reading = false;
  bool _readPending = false;

  @override
  void dispose() {
    for (final subscription in _subscriptions) {
      unawaited(subscription.cancel());
    }
    _session?.dispose();
    _image?.dispose();
    super.dispose();
  }

  /// Lays the session out at [extent] once the frame that measured it is
  /// done, rather than in the build.
  void _scheduleLayout(MapLibreMap map, LogicalExtent extent) {
    _wanted = extent;
    if (_layoutScheduled) return;
    _layoutScheduled = true;
    SchedulerBinding.instance.addPostFrameCallback((_) {
      _layoutScheduled = false;
      if (mounted) _layout(map, _wanted!);
    });
  }

  /// Attaches the session once the map and the widget's size are both there,
  /// and gives it each later size.
  void _layout(MapLibreMap map, LogicalExtent extent) {
    if (_extent case final previous?
        when previous.width == extent.width &&
            previous.height == extent.height &&
            previous.scaleFactor == extent.scaleFactor) {
      return;
    }
    _extent = extent;
    if (_session case final session?) {
      unawaited(_report(session.resize(extent)));
      return;
    }
    final started = map.attach(
      OffscreenTarget(
        logicalSize: LogicalSize(width: extent.width, height: extent.height),
      ),
      driver: RenderDriverKind.coreWorker,
      producerSyncKinds: GpuSyncKinds.none,
      frameWake: _frames,
      redrawWake: _redraws,
      keepDepth: false,
    );
    final session = _session = started.object;
    _subscriptions
      ..add(_redraws.listen((_) => _scheduleRedraw(session)))
      ..add(_frames.listen((_) => _drain(session)));
    unawaited(_report(session.resize(extent)));
  }

  /// Demands a frame at the widget's next frame, once for the redraws that
  /// come before it.
  void _scheduleRedraw(RenderSession session) {
    if (_frameScheduled) return;
    _frameScheduled = true;
    SchedulerBinding.instance.scheduleFrameCallback((_) {
      _frameScheduled = false;
      if (mounted) session.demandFrame(_redraw);
    });
    SchedulerBinding.instance.scheduleFrame();
  }

  void _drain(RenderSession session) {
    final results = session.drainFrameResults();
    if (results.any((r) => r.disposition == RenderResult.failed)) {
      widget.controller.fail(
        'The map failed to render a frame: ${session.failure()}',
      );
      return;
    }
    if (!results.any((r) => r.disposition == RenderResult.rendered)) return;
    if (_reading) {
      _readPending = true;
    } else {
      unawaited(_report(_readLatest(session)));
    }
  }

  /// Reads the session's latest frame back into the image that the widget
  /// draws, one at a time: a frame that renders meanwhile is read next.
  Future<void> _readLatest(RenderSession session) async {
    _reading = true;
    try {
      do {
        _readPending = false;
        await _read(session);
      } while (_readPending && mounted);
    } finally {
      _reading = false;
    }
  }

  Future<void> _read(RenderSession session) async {
    final PremultipliedRgba8Image frame;
    try {
      frame = await session.readTexture();
    } on InvalidStateException {
      // The session resized after it rendered the frame, which leaves it
      // nothing to read until it renders the new size.
      return;
    }
    final image = await _decode(frame);
    if (!mounted) {
      image.dispose();
      return;
    }
    setState(() {
      _image?.dispose();
      _image = image;
    });
  }

  Future<void> _report(Future<void> work) async {
    try {
      await work;
    } on MapLibreException catch (error) {
      if (mounted) widget.controller.fail(error.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    final map = widget.controller.map;
    final ratio = MediaQuery.devicePixelRatioOf(context);
    return LayoutBuilder(
      builder: (context, constraints) {
        if (map != null) {
          _scheduleLayout(
            map,
            LogicalExtent(
              width: constraints.maxWidth.round().clamp(1, 1 << 14),
              height: constraints.maxHeight.round().clamp(1, 1 << 14),
              scaleFactor: ratio,
            ),
          );
        }
        return MapGestures(
          recognizer: widget.controller.gestures,
          // A notch, such as north on the bearing, ticks the phone.
          onNotch: HapticFeedback.selectionClick,
          child: RawImage(image: _image, fit: BoxFit.fill),
        );
      },
    );
  }
}

/// The demand that the widget makes for a frame, as a redraw asks: one
/// without flags.
const _redraw = FrameDemand(flags: FrameDemandFlags.none, token: 0);

/// The image of [frame]'s pixels, which are premultiplied: the engine takes
/// them as they are, which an opaque map's are alike either way.
Future<ui.Image> _decode(PremultipliedRgba8Image frame) async {
  final buffer = await ui.ImmutableBuffer.fromUint8List(
    frame.pixels is Uint8List
        ? frame.pixels as Uint8List
        : Uint8List.fromList(frame.pixels),
  );
  final descriptor = ui.ImageDescriptor.raw(
    buffer,
    width: frame.width,
    height: frame.height,
    rowBytes: frame.stride,
    pixelFormat: ui.PixelFormat.rgba8888,
  );
  final codec = await descriptor.instantiateCodec();
  final image = (await codec.getNextFrame()).image;
  codec.dispose();
  descriptor.dispose();
  buffer.dispose();
  return image;
}
