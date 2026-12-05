# mln-rs-package

Builds the C library (`ffi/c`) for one target and packages it as
`maplibre-native-c-<version>-<platform>.tar.gz`:

```text
maplibre-native-c-<version>-<platform>/
  manifest.json                 version, commit, API epoch, target, OS floor,
                                files, static link flags, crates built from
  include/                      the C API's headers
  lib/                          shared and static library (bin/ for a DLL)
  lib/pkgconfig/maplibre-native-c.pc
  licenses/                     mln-rs's license and each crate's license files
```

```sh
mise run package:native                     # this host
mise run package:native linux-x64 --out dist
mise -E target-apple run package:native ios-simulator-arm64
cargo run -p mln-rs-package -- --list       # the targets
```

The version is the workspace's. Each target has a fixed OS floor: macOS 14.0,
iOS 15.0 and visionOS 1.0 through their deployment targets, glibc 2.17 through
cargo-zigbuild's stubs, and on Android the API level of the target-android
environment's compilers. Cross targets build in the mise environment that
provides their compilers, as their tests do.

The tool fails unless both libraries make exactly the functions that the headers
declare with `MLN_API` visible:

- The shared library links through the tool itself, which narrows the export
  list that rustc gives the linker to the `mln_*` functions (`src/linker.rs`).
  rustc would otherwise also export other crates' `#[no_mangle]` statics.
- The static library is merged into one object whose other symbols are local
  (`src/static_lib.rs`), so a program can link it beside another Rust library or
  its own SQLite. Windows' static library stays as Cargo writes it.

The merge needs the Rust toolchain's `llvm-tools` component, which the mise task
installs, and Xcode on Apple platforms.
