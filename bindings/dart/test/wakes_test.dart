// A wake feeds a signal, a stream of the times that the library has work
// ready.

import 'dart:async';
import 'dart:ffi';

import 'package:maplibre_native/maplibre_native.dart';
import 'package:maplibre_native/src/generated/ffi.dart' as c;
import 'package:maplibre_native/src/runtime/runtime.dart' as rt;
import 'package:test/test.dart';

/// The wake of a call that takes `signal`, which the test calls as the
/// library would: [notify] from any thread, and [release] once.
final class Wake {
  Wake(Signal signal) : _wake = _create(signal);

  final ({c.mln_wake wake, void Function() release}) _wake;

  static ({c.mln_wake wake, void Function() release}) _create(Signal signal) {
    // The wake lives past the encoder's call, as the library's copy does.
    final copy = Struct.create<c.mln_wake>();
    rt.encoding((encoder) {
      final wake = encoder<c.mln_wake>();
      rt.encodeWake(encoder, wake.ref, signal);
      copy
        ..callback = wake.ref.callback
        ..user_data = wake.ref.user_data
        ..release_user_data = wake.ref.release_user_data;
    });
    return (
      wake: copy,
      release: () => copy.release_user_data
          .asFunction<void Function(Pointer<Void>)>()(copy.user_data),
    );
  }

  void notify() => _wake.wake.callback
      .asFunction<void Function(Pointer<Void>)>()(_wake.wake.user_data);

  void release() => _wake.release();
}

void main() {
  test('a signal has an event for the wakes before and while its consumer '
      'waits', () async {
    final signal = Signal();
    final wake = Wake(signal);
    final events = StreamIterator(signal);
    wake
      ..notify()
      ..notify()
      ..notify();
    expect(await events.moveNext(), isTrue);
    final next = events.moveNext();
    wake.notify();
    expect(await next, isTrue);
    wake.release();
    await events.cancel();
  });

  test('a closed signal ends, and drops later wakes', () async {
    final signal = Signal();
    final wake = Wake(signal);
    signal.close();
    wake
      ..notify()
      ..release();
    expect(await signal.toList(), isEmpty);
  });

  test('a closed signal takes no more wakes', () async {
    final signal = Signal();
    signal.close();
    expect(() => Wake(signal), throwsA(isA<InvalidStateException>()));
  });
}
