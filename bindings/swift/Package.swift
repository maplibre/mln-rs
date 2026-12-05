// swift-tools-version: 6.2

// The Swift binding of mln-rs's C API (README.md).
//
// `CMapLibreNative` imports the C library's headers through pkg-config's
// `maplibre-native-c`, which an extracted native archive holds in
// `lib/pkgconfig`: put that directory on `PKG_CONFIG_PATH`. The binding's
// generated sources come from `binding-gen emit swift`, which
// `mise run swift:test` runs first.

import PackageDescription

/// The extracted native archive whose shared library the tests load, which
/// `MLN_NATIVE` names.
let native = Context.environment["MLN_NATIVE"]

let package = Package(
  name: "MapLibreNative",
  platforms: [.macOS(.v15), .iOS(.v18), .tvOS(.v18), .visionOS(.v2)],
  products: [
    .library(name: "MapLibreNative", targets: ["MapLibreNative"])
  ],
  targets: [
    .systemLibrary(name: "CMapLibreNative", pkgConfig: "maplibre-native-c"),
    .target(name: "MapLibreNative", dependencies: ["CMapLibreNative"]),
    .testTarget(
      name: "MapLibreNativeTests",
      dependencies: ["MapLibreNative", "CMapLibreNative"],
      linkerSettings: native.map { native in
        [.unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "\(native)/lib"])]
      } ?? []
    ),
  ],
  swiftLanguageModes: [.v6]
)
