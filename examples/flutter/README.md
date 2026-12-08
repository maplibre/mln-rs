# Flutter example

A map app over the Dart binding (`bindings/dart`), in Flutter, for macOS and
Android: a continuous map that the pointer's gestures move, with a picker of the
styles that every example offers (`examples/styles.json`, which
`assets/styles.json` links to).

## Run it

From the repository root, on macOS:

```sh
mise run flutter:run macos
```

On this checkout's Android emulator, or a device assigned to it, in the
target-android environment, whose NDK builds the C library for Android:

```sh
mise -E target-android run flutter:run android
```

`mise run flutter:build macos` and
`mise -E target-android run flutter:build android` check the app's format and
lints and build it, as CI does for Android. The tasks pin the Flutter that they
run.

## How it fits together

- `MapController` holds the runtime, the map, its gesture recognizer and the
  style catalog, and notifies its listeners as they change.
- `MapView` renders the map at its size with an offscreen session, and reads
  each frame back into a `ui.Image` that a `RawImage` draws. It's a first
  version: every frame makes a copy through the CPU. A Flutter plugin that hands
  the engine the session's frames as a texture, an IOSurface on macOS and a
  `SurfaceProducer`'s window on Android, is still to come.
- `MapGestures` turns Flutter's pointer events into the recognizer's input,
  which moves the camera: a drag pans, two fingers pinch, twist and tilt, a
  right drag rotates, the wheel and a trackpad zoom, a double tap zooms in, and
  a release glides on.

The binding's build hook bundles the C library of Cargo's dev profile for each
target that the app builds for, as the user-defines of `pubspec.yaml` name it,
from the checkout's `target` directory. On Android, the library fetches HTTP(S)
through the app's Java VM: `MainActivity` sets it up with the app before the
Dart side starts, through a small JNI library of the app's own
(`android/app/src/main/cpp`), since Dart has no `JNIEnv*` or `Context` to give
it. That setup is still to come in the Dart binding, as an API that an app's
`MainActivity` calls; until then, an Android app of the binding carries this JNI
library. The macOS app's sandbox lets it connect to the network.
