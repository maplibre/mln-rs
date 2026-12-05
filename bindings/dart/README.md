# MapLibre Native for Dart

The `maplibre_native` package: mln-rs's C API for Dart 3.10 and later, through
`dart:ffi`.

The package is for Dart programs and Flutter apps: `examples/flutter` is a
Flutter app over it, on macOS and Android. A Flutter plugin with a texture
widget, which would composite the map's frames without a copy, is still to come.

```dart
import 'package:maplibre_native/maplibre_native.dart';

Future<void> main() async {
  final messages = Logging.messages(platformSeverities: LogSeverities.none);
  final runtime = Runtime();
  await runtime.runCacheDatabaseOperation(CacheDatabaseOperation.clear);
  await runtime.release();
  final expression = StyleExpression([
    '+',
    ['zoom'],
    1,
  ]);
  print(expression.evaluate(zoom: 3)); // 4.0
  expression.release();
  Logging.clearCallback();
  await for (final message in messages) {
    print('${message.severity.name} ${message.message}');
  }
}
```

## Layout

tools/binding-gen generates most of the binding from ffi/runtime/api.json and
the C API's declarations:

- `lib/src/generated`, written by each build: `api.dart`, the surface;
  `ffi.dart`, the `@Native` declarations of the C API that it calls; and
  `status.dart`, the exceptions.
- `api.txt`, committed: the public declarations of the package, and the model's
  items that it leaves out and why, which `mise run generate:bindings` writes
  and CI checks are current.

`lib/src/runtime` is the handwritten part: the C API's own primitives
(`c.dart`), calls and their arguments' memory (`calls.dart`), the delivery queue
that hands what the library's threads deliver to the isolate (`delivery.dart`),
objects' handles and their finalizers (`objects.dart`), and the types that the
package exports beside the generated surface (`public.dart`).

The package's build hook, `hook/build.dart`, bundles the C library as the code
asset that the `@Native` declarations resolve: the one that
`mise run dart:build` copies to `.dart_tool/maplibre_native`, or the one at the
user-define `library`. An app that builds for several targets, as a Flutter app
for Android's ABIs does, names each one's library with the user-define
`library_<os>_<architecture>`, such as `library_android_arm64`.

The generation is a mise task rather than part of the hook because it runs
binding-gen and Cargo from this checkout, which a package's hook can't count on;
the hook only bundles the library that the task built.

## How the C API looks in Dart

- A function whose work completes later returns a `Future`. A command sends its
  work before it returns, whether or not the future is awaited.
- A function that makes an object that its work readies returns a `Started`,
  whose `object` is there at once and whose `ready` completes once the work
  does.
- A callback's calls are a `BoundedStream`: a single-subscription stream that
  holds as many items for its consumer as the surface says, and then drops
  items, counting them in `dropped`, or ends with a `StreamOverflowException`.
  Cancelling the subscription, or dropping the stream unlistened, revokes the
  callback.
- A callback that the library calls on its own threads, such as a resource
  transform, is a table of rules that the library applies itself. One without
  rules, such as a device's queue lock, is left out, as `api.txt` lists.
- A wake is a `Signal`, a stream of the times the library has work ready.
- Each failing status is a subclass of the sealed `MapLibreException`, whose
  `kind` is its `ErrorKind`.
- Records are immutable classes that compare by value; options are named
  parameters; unions are sealed classes of their variants; and enums, flags and
  newtypes are extension types over their C values.
- An object compares by identity. A native finalizer disposes of an object
  that's dropped unreleased, on any thread and as the isolate ends. A two-phase
  object has a `release()` future and a `dispose()` that tears it down in the
  background, which does nothing after any teardown.

## Threads

Dart never runs on the library's threads. Every call runs on the calling
isolate, and each isolate has a delivery queue, which the library wakes through
a port, so that completions and callbacks run on the isolate that made the call.

A pending future, and a stream whose consumer waits, keep the isolate alive;
nothing else that the binding holds does.

## Building and testing

```sh
mise run dart:build  # the generated libraries, the packages and the C library
mise run dart:test   # dart format and dart analyze, then dart test
```

The tests render offscreen, on Metal on macOS and on Vulkan elsewhere, such as
Mesa's lavapipe on a machine without a GPU.
