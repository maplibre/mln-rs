// The runtime's types that the package exports beside the generated surface.
part of 'runtime.dart';

/// What a full [BoundedStream] does with another item.
enum Overflow {
  /// Drops the oldest item that waits.
  dropOldest,

  /// Drops the new item.
  dropNewest,

  /// Ends the stream with a [StreamOverflowException] once its consumer has
  /// the items that wait.
  fail,
}

/// The calls of one of the library's callbacks, in order, as a
/// single-subscription stream.
///
/// The stream ends when the library stops calling, or once its consumer
/// cancels its subscription or drops it unlistened, which revokes what calls
/// it. A bounded number of items wait for the consumer, before it listens or
/// while it pauses: a full stream drops one and counts it in [dropped], or
/// ends with a [StreamOverflowException] once the consumer has the items that
/// wait, as the function that returns it says.
final class BoundedStream<T> extends Stream<T> {
  BoundedStream._(this._registration) {
    _abandoned.attach(this, _registration);
  }

  static final Finalizer<_Registration<Object?>> _abandoned = Finalizer(
    (registration) => registration.abandon(),
  );

  final _Registration<T> _registration;

  /// How many items the stream dropped because its consumer fell behind.
  int get dropped => _registration.dropped;

  @override
  StreamSubscription<T> listen(
    void Function(T event)? onData, {
    Function? onError,
    void Function()? onDone,
    bool? cancelOnError,
  }) => _registration.listen(
    onData,
    onError: onError,
    onDone: onDone,
    cancelOnError: cancelOnError,
  );
}

/// The times that the library has work ready for you, as a stream.
///
/// Pass a signal where a call takes a wake, and the library feeds it from
/// any thread. Each event stands for every wake since the last one that the
/// consumer had: wakes that come while it pauses add none. A signal is a
/// single-subscription stream that ends once you [close] it or cancel its
/// subscription, and wakes that come after are dropped.
final class Signal extends Stream<void> {
  /// A signal that no call feeds yet.
  Signal() {
    _controller = StreamController<void>(
      sync: true,
      onListen: _update,
      onPause: _update,
      onResume: _update,
      onCancel: close,
    );
  }

  late final StreamController<void> _controller;
  RawReceivePort? _port;
  var _pending = false;
  var _closed = false;

  /// The port of the wakes that feed the signal.
  int _open() {
    if (_closed) {
      throw const InvalidStateException('the signal was closed');
    }
    final port = _port ??= RawReceivePort(_onWake, 'maplibre_native signal')
      ..keepIsolateAlive = false;
    _update();
    return port.sendPort.nativePort;
  }

  void _onWake(Object? message) {
    // 1 says that the library released a wake, which feeds nothing more.
    if (message != 0 || _closed) return;
    _pending = true;
    _update();
  }

  /// Delivers a pending wake, and holds the isolate alive while the
  /// consumer waits for one.
  void _update() {
    final waiting = _controller.hasListener && !_controller.isPaused;
    _port?.keepIsolateAlive = waiting && !_closed;
    if (waiting && _pending && !_closed) {
      _pending = false;
      _controller.add(null);
    }
  }

  @override
  StreamSubscription<void> listen(
    void Function(void event)? onData, {
    Function? onError,
    void Function()? onDone,
    bool? cancelOnError,
  }) => _controller.stream.listen(
    onData,
    onError: onError,
    onDone: onDone,
    cancelOnError: cancelOnError,
  );

  /// Ends the signal: later wakes are dropped, and its consumer has its
  /// done event once it listens.
  void close() {
    if (_closed) return;
    _closed = true;
    _port?.close();
    _port = null;
    _controller.close().ignore();
  }
}

/// An object that a call returns at once, with the work that makes it
/// ready.
///
/// Take [object] at once when your own calls make the object ready, as a
/// render session that you drive attaches only once you service its driver
/// work, or await [ready] for it once it's ready.
final class Started<T> {
  Started._(this.object, this.ready) {
    // A caller that never awaits the work doesn't fail its isolate.
    ready.ignore();
  }

  /// The object, which may not be ready yet.
  final T object;

  /// The object once it's ready, which fails with the work's exception when
  /// the work fails.
  final Future<T> ready;
}

/// A JavaScript object that a browser host names by its ID, as `web.h`'s
/// `mln_web_object` does.
extension type const WebObject(int id) implements Object {}
