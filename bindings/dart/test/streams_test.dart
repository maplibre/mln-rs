// A stream callback's calls are the items of a stream.

import 'dart:async';
import 'dart:ffi';

import 'package:maplibre_native/maplibre_native.dart';
import 'package:maplibre_native/src/runtime/c.dart' show statusOk;
import 'package:maplibre_native/src/runtime/runtime.dart' as rt;
import 'package:test/test.dart';

import 'support.dart';

/// A registration that the test calls as the library would: each [call] a
/// call of its callback, and [release] its last.
final class Source {
  Source({
    required int capacity,
    required Overflow overflow,
    Object? revokeKey,
  }) {
    stream = rt.openStream<String>(
      (encoder, delivery) {
        _delivery = delivery;
        return statusOk;
      },
      capacity: capacity,
      overflow: overflow,
      revoke: () => revoked++,
      revokeKey: revokeKey,
    );
  }

  late final BoundedStream<String> stream;
  late final rt.StreamDelivery _delivery;

  /// How many times the stream revoked the registration.
  int revoked = 0;

  /// The items that reached no consumer, as the stream discarded them.
  final discarded = <String>[];

  void call(String item) => rt.deliver(
    _delivery.userData,
    () => item,
    discard: () => discarded.add(item),
  );

  /// A call whose item can't be read.
  void fail(String item) => rt.deliver<String>(
    _delivery.userData,
    () => throw const FormatException('unreadable'),
    discard: () => discarded.add(item),
  );

  void release() => _delivery.release
      .asFunction<void Function(Pointer<Void>)>()(_delivery.userData);
}

/// The items of `stream` and the error that it ends with, if any.
Future<(List<T>, Object?)> drain<T>(Stream<T> stream) {
  final items = <T>[];
  Object? error;
  final done = Completer<(List<T>, Object?)>();
  stream.listen(
    items.add,
    onError: (Object failure) => error = failure,
    onDone: () => done.complete((items, error)),
  );
  return done.future;
}

void main() {
  synchronousLogs();

  BoundedStream<LogMessage> messages() =>
      Logging.messages(platformSeverities: const LogSeverities(0));

  test('calls arrive in order as items', () async {
    final stream = messages();
    await openCache(corruptCache());
    Logging.clearCallback();
    final database = [
      for (final message in await stream.toList())
        if (message.event == LogEvent.database) message,
    ];
    expect(database.map((message) => message.severity), [
      LogSeverity.error,
      LogSeverity.warning,
    ]);
    expect(database.first.message, contains('file is not a database'));
    // A database error's code is SQLite's: SQLITE_NOTADB.
    expect(database.first.code, 26);
  });

  test('a waiting consumer has the next item', () async {
    final next = messages().first;
    await openCache(corruptCache());
    expect(await next, isA<LogMessage>());
  });

  test('the library dropping the callback ends the stream', () async {
    final ends = <String, void Function()>{
      'replaced': messages,
      'cleared': Logging.clearCallback,
    };
    for (final MapEntry(key: name, value: end) in ends.entries) {
      final items = messages().toList();
      end();
      expect(await items, isEmpty, reason: name);
    }
  });

  test('cancelling a replaced stream keeps its replacement', () async {
    final first = messages();
    final second = messages();
    await first.listen(null).cancel();
    final next = second.first;
    await openCache(corruptCache());
    expect(await next, isA<LogMessage>());
  });

  test('a full stream drops or fails as its overflow says', () async {
    final cases = <Overflow, (List<String>, List<String>, Matcher)>{
      Overflow.dropOldest: (['c', 'd'], ['a', 'b'], isNull),
      Overflow.dropNewest: (['a', 'b'], ['c', 'd'], isNull),
      // The item that overflows is dropped, and those after the end are
      // discarded without counting.
      Overflow.fail: (['a', 'b'], ['c', 'd'], isA<StreamOverflowException>()),
    };
    for (final MapEntry(key: overflow, value: (items, discarded, error))
        in cases.entries) {
      final source = Source(capacity: 2, overflow: overflow);
      ['a', 'b', 'c', 'd'].forEach(source.call);
      source.release();
      final (received, failure) = await drain(source.stream);
      expect(received, items, reason: '$overflow');
      expect(source.discarded, discarded, reason: '$overflow');
      expect(failure, error, reason: '$overflow');
      expect(
        source.stream.dropped,
        overflow == Overflow.fail ? 1 : 2,
        reason: '$overflow',
      );
    }
  });

  test('an item that reaches no consumer is discarded at once', () async {
    final cancelled = Source(capacity: 4, overflow: Overflow.dropNewest);
    final subscription = cancelled.stream.listen(null)..pause();
    cancelled('waiting');
    await subscription.cancel();
    cancelled('after the end');
    expect(cancelled.discarded, ['waiting', 'after the end']);

    final unreadable = Source(capacity: 4, overflow: Overflow.dropNewest);
    unreadable.fail('unreadable');
    expect(unreadable.discarded, ['unreadable']);

    final released = Source(capacity: 4, overflow: Overflow.dropNewest);
    await released.stream.listen(null).cancel();
    released('unregistered');
    expect(released.discarded, ['unregistered']);
  });

  test('a stream that its consumer ends revokes its registration', () async {
    final cancelled = Source(capacity: 4, overflow: Overflow.dropNewest);
    await cancelled.stream.listen(null).cancel();
    expect(cancelled.revoked, 1);

    final released = Source(capacity: 4, overflow: Overflow.dropNewest)
      ..release();
    await released.stream.listen(null).cancel();
    expect(released.revoked, 0);

    final replaced = Source(
      capacity: 4,
      overflow: Overflow.dropNewest,
      revokeKey: 'key',
    );
    final replacement = Source(
      capacity: 4,
      overflow: Overflow.dropNewest,
      revokeKey: 'key',
    );
    await replaced.stream.listen(null).cancel();
    expect(replaced.revoked, 0);
    await replacement.stream.listen(null).cancel();
    expect(replacement.revoked, 1);
  });

  test('items wait while the consumer pauses', () async {
    final source = Source(capacity: 4, overflow: Overflow.dropNewest);
    final received = <String>[];
    final subscription = source.stream.listen(received.add)..pause();
    source
      ..call('a')
      ..call('b');
    await pumpEventQueue();
    expect(received, isEmpty);
    subscription.resume();
    await pumpEventQueue();
    expect(received, ['a', 'b']);
    await subscription.cancel();
  });

  test('a stream is listened to once', () {
    final source = Source(capacity: 1, overflow: Overflow.dropNewest);
    source.stream.listen(null);
    expect(() => source.stream.listen(null), throwsStateError);
  });

  test('a registration that the library refuses throws at once', () async {
    final released = Runtime();
    await released.release();
    final cases = <String, (Object Function(), Matcher)>{
      'unknown severities': (
        () => Logging.messages(platformSeverities: const LogSeverities(1 << 9)),
        throwsA(isA<InvalidArgumentException>()),
      ),
      'a released runtime': (
        released.events,
        throwsA(isA<InvalidStateException>()),
      ),
    };
    for (final MapEntry(key: name, value: (call, error)) in cases.entries) {
      expect(call, error, reason: name);
    }
  });
}
