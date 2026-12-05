// How the library's calls reach Dart: every completion and stream callback
// names the isolate's delivery queue, which the library wakes through a port
// and which the isolate dispatches on its own thread, so that no Dart code
// runs on the library's threads. Completions become futures, and a
// callback's calls the items of a [BoundedStream].
part of 'runtime.dart';

/// The isolate's delivery queue, which the first completion or callback
/// makes.
final _Queue _queue = _Queue();

/// The queue that a delivery names: the library queues each call of its
/// callback, and the isolate dispatches it.
final class _Queue implements Finalizable {
  _Queue() {
    _port = RawReceivePort(_onWake, 'maplibre_native delivery')
      ..keepIsolateAlive = false;
    handle = encoding((encoder) {
      final wake = encoder<mln_wake>();
      check(
        mln_binding_dart_wake_create(
          NativeApi.postCObject.cast(),
          _port.sendPort.nativePort,
          wake,
          diagnostic,
        ),
      );
      encoder.onFailure(() => _releaseWake(wake.ref));
      final options = encoder<mln_delivery_queue_options>();
      options.ref
        ..size = sizeOf<mln_delivery_queue_options>()
        ..wake = wake.ref;
      final out = encoder<Uint64>();
      encoder.check(mln_delivery_queue_create(options, out, diagnostic));
      return out.value;
    });
    // The queue ends with the isolate, which abandons what it never
    // dispatched.
    _finalizer.attach(this, mln_binding_owner_token_create(handle));
  }

  static final NativeFinalizer _finalizer = NativeFinalizer(
    Native.addressOf<NativeFunction<Void Function(Pointer<Void>)>>(
      mln_binding_owner_finalize,
    ).cast(),
  );

  late final RawReceivePort _port;

  /// The C handle of the queue.
  late final int handle;

  var _next = 1;
  final Map<int, _Delivery> _deliveries = {};

  /// How many deliveries keep the isolate alive: pending completions, and
  /// streams whose consumers wait.
  var _waiting = 0;

  int add(_Delivery delivery) {
    final token = _next++;
    _deliveries[token] = delivery;
    return token;
  }

  void hold() {
    if (_waiting++ == 0) _port.keepIsolateAlive = true;
  }

  void unhold() {
    if (--_waiting == 0) _port.keepIsolateAlive = false;
  }

  void _onWake(Object? message) {
    // 1 says that the library released the wake, which only the queue's
    // end does.
    if (message != 0) return;
    mln_delivery_queue_dispatch(handle, nullptr);
  }
}

/// Runs a wake's `release_user_data`, for a wake that the library didn't
/// take.
void _releaseWake(mln_wake wake) {
  if (wake.release_user_data == nullptr) return;
  wake.release_user_data.asFunction<void Function(Pointer<Void>)>()(
    wake.user_data,
  );
}

/// What the library delivers to the isolate for a token.
sealed class _Delivery {
  /// The library dropped the callback, and calls it no more.
  void release();
}

final NativeCallable<mln_user_data_releaseFunction> _release =
    NativeCallable<mln_user_data_releaseFunction>.isolateLocal(_onRelease)
      ..keepIsolateAlive = false;

void _onRelease(Pointer<Void> userData) =>
    _queue._deliveries.remove(userData.address)?.release();

final NativeCallable<mln_completion_callbackFunction> _complete =
    NativeCallable<mln_completion_callbackFunction>.isolateLocal(_onComplete)
      ..keepIsolateAlive = false;

void _onComplete(
  Pointer<Void> userData,
  Pointer<mln_completion_result> result,
) {
  final delivery = _queue._deliveries[userData.address];
  if (delivery is _Completion) delivery.complete(result.ref);
}

final class _Completion<T> extends _Delivery {
  _Completion(this.decode, this.keepAlive);

  final T Function(mln_completion_result result) decode;
  final Completer<T> completer = Completer();

  /// The object whose method started the work, which the work keeps alive.
  final Object? keepAlive;

  bool _held = false;
  late final int token;

  /// Fills `completion` with this delivery, which holds the isolate alive
  /// until it completes.
  void fill(Pointer<mln_completion> completion) {
    token = _queue.add(this);
    _held = true;
    _queue.hold();
    completion.ref
      ..size = sizeOf<mln_completion>()
      ..callback = _complete.nativeFunction
      ..user_data = Pointer.fromAddress(token)
      ..release_user_data = _release.nativeFunction
      ..queue = _queue.handle;
  }

  /// Forgets the delivery of a call that failed, which the library never
  /// completes.
  void drop() {
    _queue._deliveries.remove(token);
    _unhold();
  }

  void complete(mln_completion_result result) {
    if (completer.isCompleted) return;
    if (result.status != statusOk) {
      completer.completeError(
        exceptionOf(result.status, textOf(result.diagnostic)),
      );
    } else {
      try {
        completer.complete(decode(result));
      } on Object catch (error, stack) {
        completer.completeError(error, stack);
      }
    }
    _unhold();
  }

  @override
  void release() {
    if (!completer.isCompleted) {
      completer.completeError(
        const CancelledException('the library dropped the work unfinished'),
      );
    }
    _unhold();
  }

  void _unhold() {
    if (!_held) return;
    _held = false;
    _queue.unhold();
  }
}

/// The work that a function starts with a completion, as a future of the
/// value that `decode` reads from its result: `start` calls the function
/// with the completion and returns its status, and a failure fails the
/// future without the completion ever running. `keepAlive` stays reachable
/// until the work completes.
Future<T> complete<T>(
  int Function(Encoder encoder, Pointer<mln_completion> completion) start,
  T Function(mln_completion_result result) decode, {
  Object? keepAlive,
}) {
  try {
    return _start(start, decode, keepAlive).completer.future;
  } on Object catch (error, stack) {
    return Future.error(error, stack);
  }
}

_Completion<T> _start<T>(
  int Function(Encoder encoder, Pointer<mln_completion> completion) start,
  T Function(mln_completion_result result) decode,
  Object? keepAlive,
) {
  final delivery = _Completion<T>(decode, keepAlive);
  encoding((encoder) {
    final completion = encoder<mln_completion>();
    delivery.fill(completion);
    encoder.onFailure(delivery.drop);
    encoder.check(start(encoder, completion));
  });
  return delivery;
}

/// The object that a function makes at once, with the work that readies
/// it: `start` calls the function with the completion and the object's out
/// parameter, and a failure throws at once. `wrap` makes the object of its
/// handle.
Started<T> started<T>(
  int Function(
    Encoder encoder,
    Pointer<mln_completion> completion,
    Pointer<Uint64> out,
  )
  start,
  T Function(int handle) wrap, {
  Object? keepAlive,
}) {
  late final T object;
  final delivery = _start<T>(
    (encoder, completion) {
      final out = encoder<Uint64>();
      final status = start(encoder, completion, out);
      if (status == statusOk) object = wrap(out.value);
      return status;
    },
    (_) => object,
    keepAlive,
  );
  return Started._(object, delivery.completer.future);
}

/// The value of a completion's result: its one item, which `decode` reads.
T one<T>(mln_completion_result result, T Function(Pointer<Void> item) decode) {
  if (result.value_count < 1 || result.value == nullptr) {
    throw const FailedException('the library completed without a value');
  }
  return decode(result.value);
}

/// The value of a completion's result: its one item, or null for none.
T? optional<T>(
  mln_completion_result result,
  T Function(Pointer<Void> item) decode,
) => result.value_count == 0 || result.value == nullptr
    ? null
    : decode(result.value);

/// The value of a completion's result: each of its items, which are
/// `value_size` bytes apart.
List<T> list<T>(
  mln_completion_result result,
  T Function(Pointer<Void> item) decode,
) => [
  for (var index = 0; index < result.value_count; index++)
    decode(itemAt(result.value, result.value_size, index)),
];

/// Where a registration's C struct points the library: the callback's user
/// data, its release and the isolate's queue.
final class StreamDelivery {
  StreamDelivery._(this._token);

  final int _token;

  /// The registration's `user_data`.
  Pointer<Void> get userData => Pointer.fromAddress(_token);

  /// The registration's `release_user_data`.
  Pointer<NativeFunction<mln_user_data_releaseFunction>> get release =>
      _release.nativeFunction;

  /// The registration's `queue`.
  int get queue => _queue.handle;
}

/// The latest registration of each revocation key: a registration that
/// replaces another makes the library drop the other, whose stream then ends
/// without revoking its replacement.
final Map<Object, int> _latest = {};

/// Registers a stream callback, as a stream of its items: `start` calls the
/// function that takes the registration, which `delivery` fills, and
/// returns its status, and a failure throws at once. At most `capacity`
/// items wait for the consumer, and `overflow` says what a full stream does
/// with another. Once the consumer ends the stream, `revoke` revokes the
/// registration unless the library dropped it already, or a later
/// registration of the same `revokeKey` replaced it.
BoundedStream<T> openStream<T>(
  int Function(Encoder encoder, StreamDelivery delivery) start, {
  required int capacity,
  required Overflow overflow,
  void Function()? revoke,
  Object? revokeKey,
}) {
  final registration = _Registration<T>(capacity, overflow, revoke, revokeKey);
  encoding((encoder) {
    final token = registration.register();
    encoder.onFailure(registration.drop);
    encoder.check(start(encoder, StreamDelivery._(token)));
  });
  return registration.opened();
}

/// As [openStream], for a command that takes the registration: `start`
/// calls it with a completion too, whose failure ends the stream with its
/// exception after the items that wait.
BoundedStream<T> openCommandStream<T>(
  int Function(
    Encoder encoder,
    StreamDelivery delivery,
    Pointer<mln_completion> completion,
  )
  start, {
  required int capacity,
  required Overflow overflow,
  void Function()? revoke,
  Object? revokeKey,
}) {
  final registration = _Registration<T>(capacity, overflow, revoke, revokeKey);
  final sent = _Completion<void>((_) {}, null);
  encoding((encoder) {
    final token = registration.register();
    encoder.onFailure(registration.drop);
    final completion = encoder<mln_completion>();
    sent.fill(completion);
    encoder.onFailure(sent.drop);
    encoder.check(start(encoder, StreamDelivery._(token), completion));
  });
  sent.completer.future.then<void>((_) {}, onError: registration.fail);
  return registration.opened();
}

/// Delivers the item that `decode` reads from a callback's arguments to the
/// stream of the registration whose user data is `userData`.
///
/// `discard` releases the objects that the call gives the isolate when they
/// reach no consumer: when `decode` fails, when no stream takes the item, or
/// when the stream drops it or its consumer cancels before it arrives. Their
/// library then has its default answer at once, rather than once the
/// objects are collected.
void deliver<T>(
  Pointer<Void> userData,
  T Function() decode, {
  void Function()? discard,
}) {
  final registration = _queue._deliveries[userData.address];
  final T item;
  try {
    item = decode();
  } on Object catch (error, stack) {
    discard?.call();
    if (registration is _Registration<T>) registration.pushError(error, stack);
    return;
  }
  if (registration is _Registration<T>) {
    registration.push(item, discard);
  } else {
    discard?.call();
  }
}

/// As [deliver], for a callback whose items `decode` reads as one list,
/// which the stream yields one by one.
void deliverAll<T>(Pointer<Void> userData, List<T> Function() decode) {
  final registration = _queue._deliveries[userData.address];
  try {
    final items = decode();
    if (registration is _Registration<T>) items.forEach(registration.push);
  } on Object catch (error, stack) {
    if (registration is _Registration<T>) registration.pushError(error, stack);
  }
}

/// Writes a wake that feeds `signal` to `out`, which the call that takes
/// it owns once it succeeds.
void encodeWake(Encoder encoder, mln_wake out, Signal signal) {
  final wake = encoder<mln_wake>();
  check(
    mln_binding_dart_wake_create(
      NativeApi.postCObject.cast(),
      signal._open(),
      wake,
      diagnostic,
    ),
  );
  encoder.onFailure(() => _releaseWake(wake.ref));
  out
    ..callback = wake.ref.callback
    ..user_data = wake.ref.user_data
    ..release_user_data = wake.ref.release_user_data
    ..queue = wake.ref.queue;
}

/// A stream callback's registration and the items that wait for its
/// consumer.
final class _Registration<T> extends _Delivery {
  _Registration(this.capacity, this.overflow, this._revoke, this._revokeKey);

  final int capacity;
  final Overflow overflow;
  void Function()? _revoke;
  final Object? _revokeKey;
  int _token = 0;

  final ListQueue<_Item<T>> _items = ListQueue();
  int dropped = 0;

  /// Whether the library called the callback for the last time.
  var _released = false;

  /// Whether the stream ends once its items are delivered, and with what.
  var _ending = false;
  Object? _error;
  StackTrace? _errorStack;

  StreamController<T>? _controller;
  var _cancelled = false;
  var _scheduled = false;
  var _held = false;

  int register() => _token = _queue.add(this);

  /// Forgets the registration of a call that failed, whose callback the
  /// library never calls.
  void drop() => _queue._deliveries.remove(_token);

  BoundedStream<T> opened() {
    if (_revokeKey case final key?) _latest[key] = _token;
    return BoundedStream._(this);
  }

  bool get accepting => !_ending && !_cancelled;

  /// Queues `item`, or drops it as the stream's overflow says. `discard`
  /// releases what the item holds once it reaches no consumer.
  void push(T item, [void Function()? discard]) {
    if (!accepting) {
      discard?.call();
      return;
    }
    if (_items.length >= capacity) {
      dropped++;
      switch (overflow) {
        case Overflow.dropNewest:
          discard?.call();
          return;
        case Overflow.dropOldest:
          _items.removeFirst().discard?.call();
        case Overflow.fail:
          discard?.call();
          _end(
            StreamOverflowException(
              'the stream held $capacity items, and its consumer fell behind',
            ),
            StackTrace.current,
          );
          _revokeNow();
          return;
      }
    }
    _items.add(_Item(item, discard));
    _schedule();
  }

  void pushError(Object error, StackTrace stack) {
    if (!accepting) return;
    _items.add(_Item.error(error, stack));
    _schedule();
  }

  /// Ends the stream with `error` after the items that wait.
  void fail(Object error, StackTrace stack) => _end(error, stack);

  @override
  void release() {
    _released = true;
    _revoke = null;
    _end(null, null);
  }

  void _end(Object? error, StackTrace? stack) {
    if (_ending || _cancelled) return;
    _ending = true;
    _error = error;
    _errorStack = stack;
    _schedule();
  }

  void _revokeNow() {
    final revoke = _revoke;
    _revoke = null;
    if (revoke == null || _released) return;
    final key = _revokeKey;
    if (key != null) {
      // A later registration replaced this one, which the library dropped.
      if (_latest[key] != _token) return;
      _latest.remove(key);
    }
    try {
      revoke();
    } on Object {
      // The registration ended, which is all that its consumer asked.
    }
  }

  StreamSubscription<T> listen(
    void Function(T event)? onData, {
    Function? onError,
    void Function()? onDone,
    bool? cancelOnError,
  }) {
    if (_controller != null) {
      throw StateError('the stream can be listened to once');
    }
    final controller = StreamController<T>(
      sync: true,
      onPause: _update,
      onResume: _update,
      onCancel: _cancel,
    );
    _controller = controller;
    final subscription = controller.stream.listen(
      onData,
      onError: onError,
      onDone: onDone,
      cancelOnError: cancelOnError,
    );
    if (_cancelled) {
      // The stream was abandoned before its consumer listened.
      controller.close();
      return subscription;
    }
    _update();
    return subscription;
  }

  /// Holds the isolate alive while the consumer waits for items, and
  /// delivers those that wait.
  void _update() {
    final controller = _controller;
    final waiting =
        controller != null &&
        !controller.isPaused &&
        !_cancelled &&
        !controller.isClosed;
    if (waiting != _held) {
      _held = waiting;
      waiting ? _queue.hold() : _queue.unhold();
    }
    _schedule();
  }

  void _schedule() {
    if (_scheduled || _controller == null) return;
    _scheduled = true;
    scheduleMicrotask(_pump);
  }

  void _pump() {
    _scheduled = false;
    final controller = _controller;
    if (controller == null || _cancelled || controller.isClosed) return;
    while (_items.isNotEmpty && !controller.isPaused) {
      final item = _items.removeFirst();
      if (item.error case final error?) {
        controller.addError(error, item.stack);
      } else {
        controller.add(item.value as T);
      }
      if (_cancelled) return;
    }
    if (_items.isEmpty && _ending && !controller.isPaused) {
      if (_error case final error?) controller.addError(error, _errorStack);
      _finish();
      controller.close();
    }
  }

  void _cancel() {
    if (_cancelled) return;
    _cancelled = true;
    for (final item in _items) {
      item.discard?.call();
    }
    _items.clear();
    _revokeNow();
    _finish();
  }

  /// Stops holding the isolate and forgets the registration, whose later
  /// calls find no stream.
  void _finish() {
    if (_held) {
      _held = false;
      _queue.unhold();
    }
    if (!_released) _queue._deliveries.remove(_token);
  }

  /// The consumer dropped the stream without listening to it.
  void abandon() {
    if (_controller != null) return;
    _cancel();
  }
}

final class _Item<T> {
  _Item(T this.value, this.discard) : error = null, stack = null;
  _Item.error(Object this.error, this.stack) : value = null, discard = null;

  final T? value;
  final Object? error;
  final StackTrace? stack;

  /// Releases what the item holds, once it reaches no consumer.
  final void Function()? discard;
}
