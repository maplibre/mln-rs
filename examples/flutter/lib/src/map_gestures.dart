import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart' hide GestureRecognizer;
import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';
import 'package:maplibre_native/maplibre_native.dart';

/// Feeds the pointer's input over [child] to [recognizer], which turns
/// touches, pens, a mouse and a trackpad into the map's camera moves: a drag
/// pans, two fingers pinch, twist and tilt, a double tap zooms in, a
/// two-finger tap zooms out, a right drag rotates, the wheel zooms, and a
/// release glides on. This only translates Flutter's pointer events and ticks
/// the recognizer when it asks, and calls [onNotch] where the camera passes a
/// notch, such as north on the bearing.
class MapGestures extends StatefulWidget {
  const MapGestures({
    super.key,
    required this.recognizer,
    required this.onNotch,
    required this.child,
  });

  final GestureRecognizer? recognizer;
  final VoidCallback onNotch;
  final Widget child;

  @override
  State<MapGestures> createState() => _MapGesturesState();
}

class _MapGesturesState extends State<MapGestures> {
  /// The recognizer's clock, in milliseconds, which only goes forward.
  final _clock = Stopwatch()..start();
  double _time = 0;

  /// The pointers that are down, and where each last was.
  final _pressed = <int, ScreenPoint>{};

  /// The trackpad's scale and rotation so far in its gesture.
  double _scale = 1;
  double _rotation = 0;

  Timer? _timer;
  int? _frameCallback;

  double _now() => _time = math.max(_time, _clock.elapsedMicroseconds / 1000);

  @override
  void dispose() {
    _cancelTick();
    // The recognizer lives on, so the pointers that are still down end without
    // a tap or a glide.
    final now = _now();
    for (final MapEntry(key: id, value: position) in _pressed.entries) {
      widget.recognizer?.handleInput(
        PointerCancelGestureInput(GesturePointer(id: id, position: position)),
        now,
      );
    }
    super.dispose();
  }

  void _cancelTick() {
    _timer?.cancel();
    _timer = null;
    if (_frameCallback case final id?) {
      SchedulerBinding.instance.cancelFrameCallbackWithId(id);
    }
    _frameCallback = null;
  }

  /// Answers the result's events, and ticks the recognizer when it asks:
  /// every frame while the camera glides or eases, or once at a time, as when
  /// a press may become a long press.
  void _follow(GestureRecognizer recognizer, GestureResult result) {
    if (result.events.any((e) => e is GestureNotchEvent)) widget.onNotch();
    _cancelTick();
    switch (result.nextTick) {
      case GestureNextTick.frame:
        _frameCallback = SchedulerBinding.instance.scheduleFrameCallback((_) {
          _frameCallback = null;
          _follow(recognizer, recognizer.tick(_now()));
        });
        SchedulerBinding.instance.scheduleFrame();
      case GestureNextTick.at:
        final wait = math.max(0, result.nextTickMs - _now());
        _timer = Timer(Duration(microseconds: (wait * 1000).round()), () {
          _timer = null;
          _follow(recognizer, recognizer.tick(_now()));
        });
    }
  }

  void _handle(GestureInput input) {
    final recognizer = widget.recognizer;
    if (recognizer == null) return;
    _follow(recognizer, recognizer.handleInput(input, _now()));
  }

  static ScreenPoint _point(Offset offset) =>
      ScreenPoint(x: offset.dx, y: offset.dy);

  void _down(PointerDownEvent event) {
    final position = _point(event.localPosition);
    _pressed[event.pointer] = position;
    final kind = switch (event.kind) {
      PointerDeviceKind.mouse => PointerKind.mouse,
      PointerDeviceKind.stylus ||
      PointerDeviceKind.invertedStylus => PointerKind.pen,
      _ => PointerKind.touch,
    };
    _handle(
      GesturePointerDown(
        id: event.pointer,
        kind: kind,
        position: position,
        dragAction: event.buttons & kSecondaryMouseButton != 0
            ? GestureDragAction.rotate
            : GestureDragAction.pan,
        // Touches pinch, and a held second tap zooms.
        flags: kind == PointerKind.touch
            ? GesturePointerFlags.allowPinch | GesturePointerFlags.allowTapDrag
            : GesturePointerFlags.none,
      ),
    );
  }

  void _move(PointerMoveEvent event) {
    final position = _point(event.localPosition);
    _pressed[event.pointer] = position;
    _handle(
      PointerMoveGestureInput(
        GesturePointer(id: event.pointer, position: position),
      ),
    );
  }

  void _up(PointerEvent event, {required bool cancelled}) {
    if (_pressed.remove(event.pointer) == null) return;
    final pointer = GesturePointer(
      id: event.pointer,
      position: _point(event.localPosition),
    );
    _handle(
      cancelled
          ? PointerCancelGestureInput(pointer)
          : PointerUpGestureInput(pointer),
    );
  }

  /// A wheel's detent zooms a third of a level, and eases.
  void _signal(PointerSignalEvent event) {
    if (event is! PointerScrollEvent) return;
    _handle(
      GestureDelta(
        anchor: _point(event.localPosition),
        discrete: true,
        pan: const ScreenPoint(x: 0, y: 0),
        zoom: -event.scrollDelta.dy.sign / 3,
        bearing: 0,
        pitch: 0,
      ),
    );
  }

  /// A trackpad's two fingers pan, pinch and twist the map as they move, and
  /// glide on as they lift.
  void _panZoom(PointerPanZoomUpdateEvent event) {
    final zoom = math.log(event.scale / _scale) / math.ln2;
    final bearing = (_rotation - event.rotation) * 180 / math.pi;
    _scale = event.scale;
    _rotation = event.rotation;
    _handle(
      GestureDelta(
        anchor: _point(event.localPosition),
        discrete: false,
        pan: _point(event.localPanDelta),
        zoom: zoom,
        bearing: bearing,
        pitch: 0,
      ),
    );
  }

  @override
  Widget build(BuildContext context) => Listener(
    behavior: HitTestBehavior.opaque,
    onPointerDown: _down,
    onPointerMove: _move,
    onPointerUp: (event) => _up(event, cancelled: false),
    onPointerCancel: (event) => _up(event, cancelled: true),
    onPointerSignal: _signal,
    onPointerPanZoomStart: (_) {
      _scale = 1;
      _rotation = 0;
    },
    onPointerPanZoomUpdate: _panZoom,
    onPointerPanZoomEnd: (_) => _handle(const GestureDeltaEnd()),
    child: widget.child,
  );
}
