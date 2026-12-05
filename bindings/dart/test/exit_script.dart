// A program that leaves the library live as it exits, in the way that its
// first argument names, for exit_test.dart. Its second argument is a cache
// database file that logs as it opens.

import 'dart:async';
import 'dart:io';

import 'package:maplibre_native/maplibre_native.dart';

/// How the program leaves the library, then ends.
final Map<String, Future<void> Function(String cache)> exits = {
  'live objects and a stream nobody reads': (cache) async {
    Logging.messages(platformSeverities: LogSeverities.all);
    for (var index = 0; index < 8; index++) {
      Runtime(cachePath: cache);
    }
  },
  'a consumer waiting on a stream': (cache) async {
    Logging.messages(platformSeverities: const LogSeverities(0)).listen(null);
    // The waiting consumer holds the isolate alive.
    exit(0);
  },
  'a future never awaited and work still running': (cache) async {
    final runtime = Runtime(cachePath: cache);
    unawaited(runtime.runCacheDatabaseOperation(CacheDatabaseOperation.pack));
    runtime.createMap(
      initialExtent: const LogicalExtent(width: 16, height: 16, scaleFactor: 1),
      mapMode: MapMode.static,
    );
  },
  'logs from the library threads as it exits': (cache) async {
    Logging.setAsyncSeverityMask(LogSeverities.all);
    Logging.messages(platformSeverities: const LogSeverities(0));
    for (var index = 0; index < 8; index++) {
      Runtime(cachePath: cache).dispose();
    }
  },
  'a render session attached': (cache) async {
    final runtime = Runtime();
    final map = await runtime
        .createMap(
          initialExtent: const LogicalExtent(
            width: 16,
            height: 16,
            scaleFactor: 1,
          ),
          mapMode: MapMode.continuous,
        )
        .ready;
    await map
        .attach(
          const OffscreenTarget(
            logicalSize: LogicalSize(width: 16, height: 16),
          ),
          driver: RenderDriverKind.coreWorker,
          producerSyncKinds: const GpuSyncKinds(0),
          keepDepth: false,
        )
        .ready;
  },
};

Future<void> main(List<String> arguments) async {
  await exits[arguments[0]]!(arguments[1]);
}
