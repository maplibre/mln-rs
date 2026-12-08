// The process exits with the library's objects and callbacks live.

import 'dart:io';

import 'package:test/test.dart';

import 'exit_script.dart';
import 'support.dart';

void main() {
  test('the process exits with the library live', () async {
    final directory = temporaryDirectory();
    for (final name in exits.keys) {
      final cache = corruptCache(directory);
      final exited = await Process.run(Platform.resolvedExecutable, [
        'run',
        'test/exit_script.dart',
        name,
        cache,
      ]);
      expect(exited.exitCode, 0, reason: '$name: ${exited.stderr}');
      expect(
        exited.stderr,
        isNot(contains('Unhandled exception')),
        reason: name,
      );
    }
  }, timeout: const Timeout(Duration(minutes: 3)));
}
