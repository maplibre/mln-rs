# Compose Multiplatform example

A map app over the Kotlin binding (`bindings/kotlin`), in Compose Multiplatform,
for the desktop and Android: a continuous map that the pointer's gestures move,
with a picker of the styles that every example offers (`examples/styles.json`).

## Run it

On the desktop, from the repository root:

```sh
mise run compose:run desktop
```

On this checkout's Android emulator, or a device assigned to it, in the
target-android environment, whose NDK builds the binding's JNI library:

```sh
mise -E target-android run compose:run android
```

`mise run compose:build` lints the example and builds the desktop app, and in
the target-android environment the Android app too, as CI does.

## How it fits together

- `shared` is the app, a Kotlin Multiplatform library for the JVM and Android.
  Its common code is nearly all of it: `MapState` holds the runtime, the map,
  its gesture recognizer and the style catalog; `MapView` shows the map, and
  `mapGestures` turns Compose's pointer events into the recognizer's input,
  which moves the camera: a drag pans, two fingers pinch, twist and tilt, a
  right drag rotates, the wheel zooms, a double tap zooms in, and a release
  glides on. `App.kt` is the screen, with the style picker and the map's
  progress.
- Each platform renders the map its own way, in `MapSurface`. On Android, a
  session presents to the window of an `AndroidExternalSurface`, a
  `SurfaceView`, with the device's Vulkan or OpenGL ES, and the library paces
  its frames to the display. On the desktop, an offscreen session renders each
  frame, and the composable reads it back into an image that it draws: simple,
  and as portable as Compose's desktop, but a copy of each frame through the
  CPU. Presenting the frames as textures that Skia draws, as an IOSurface on
  macOS, is still to come.
- `desktopApp` is the desktop's window, and `androidApp` the Android app's
  activity, which sets the library up with `MapLibre.init`.

The example builds the binding from this checkout, an included build that its
settings substitute for the binding's coordinates. An app outside this
repository depends on the published library instead:

```kotlin
dependencies {
    implementation("org.maplibre:maplibre-native:<version>")
}
```

The desktop app loads the C library of Cargo's dev profile, which
`compose:run desktop` builds, unless `-Pmaplibre.mln.library` names another, and
runs on the JDK 25 that the tasks pin, with `--enable-native-access=ALL-UNNAMED`
for the binding's `java.lang.foreign`.
