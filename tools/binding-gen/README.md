# mln-rs-binding-gen

Extracts the binding surface of mln-rs's FFI runtime (`ffi/runtime/src/api`)
into `ffi/runtime/api.json`, the language-neutral model that the language
bindings are generated from, with the C API's names, and generates the bindings
from that model:

- C: the C library's headers of the model's modules
  (`ffi/c/include/maplibre_native_c`), and its exports, the Rust form of the
  headers' types, and a check of the exports' signatures against the headers'
  (`ffi/c/src/exports`), committed. tools/c-abi-gen binds the handwritten
  headers.
- Python: the `mln` package's extension module (`bindings/python/src/generated`)
  and its public API dump (`bindings/python/api.pyi`), committed, and its Python
  modules and stubs (`emit python --out <dir>`), which each build writes.
- Zig: the binding's public API dump (`bindings/zig/api.txt`), committed, and
  its source and errors (`emit zig --out <dir>`), which each build writes.
- C++: the binding's public API dump (`bindings/cpp/api.txt`), committed, and
  its headers (`emit cpp --out <dir>`), formatted with dprint's clang-format,
  which each build writes.
- Go: the binding's public API dump (`bindings/go/api.txt`), committed, and its
  sources (`emit go --out <dir>`), which `go generate` writes.
- .NET: the binding's public API dump (`bindings/dotnet/api.txt`), committed,
  and its C# (`emit dotnet --out <dir>`), which each build writes.
- Swift: the binding's public API dump (`bindings/swift/api.txt`), committed,
  and its sources (`emit swift --out <dir>`), which each build writes and
  formats with swift-format.
- Dart: the `maplibre_native` package's public API dump
  (`bindings/dart/api.txt`), committed, and its surface, `@Native` declarations
  and exceptions (`emit dart --out <dir>`), which each build writes.
- TypeScript: the `@maplibre/native` package's native module
  (`bindings/typescript/src/generated`) and its public API dump
  (`bindings/typescript/api.d.ts`), committed, and its TypeScript modules
  (`emit typescript --out <dir>`), which each build writes.
- Kotlin: the binding's JNI library, which Android calls
  (`bindings/kotlin/android/src/generated`), and its public API dump
  (`bindings/kotlin/api.txt`), committed, and its Kotlin, common and for the
  JVM, Kotlin/Native and JNI, the header that jextract binds for the JVM and
  Kotlin/Native's cinterop definition (`emit kotlin --out <dir>`), which each
  build writes and formats with ktlint.
- GObject: the `libmaplibre-gobject-0` library's adapter
  (`bindings/gobject/src/generated`) and its header, the public API dump
  (`bindings/gobject/api.h`), committed and formatted with dprint's
  clang-format; `emit gobject --out <dir>` writes the header that each build
  introspects.

The model's contracts, how each value, object and callback crosses, are
ffi/runtime/README.md's. Every binding that calls the C API directly lowers them
as `emit::c_abi` does, and `emit::text` holds what every emitter writes alike,
such as the error types of each language that each category of error maps to. An
emitter never fails on a shape that it can't project yet: it leaves the item out
and lists it with why in its binding's API dump.

`mise run generate:bindings` writes the committed files, and formats the Rust
among them with the nightly rustfmt that dprint runs (`mise run install-nightly`
installs it), so that `mise run check` keeps them formatted. The tests compare
the model of the fixture surface (`tests/fixtures/surface/expected.json`) and
each emitter's output for it with snapshots; `BINDING_GEN_BLESS=1` rewrites
them.

The fixture surface holds every shape of the model, which ffi/runtime's surface
may not use yet, and it compiles: `fixture` builds it as the binding surface,
with its generated C exports and their types over ffi/c's own modules, and its
tests call the exports as a C host does; `fixture-gobject`,
`fixture-kotlin-android`, `fixture-python` and `fixture-typescript` build its
GObject adapter, its Kotlin binding's JNI library and its Python and TypeScript
adapters over those bindings' runtimes; `mise run gobject:fixture` introspects
the GObject one and calls it from PyGObject, and `mise run typescript:fixture`
type-checks its TypeScript modules; the Zig binding's build
(`mise run zig:test`) compiles its Zig binding against its headers; the C++
binding's tests (`mise run cpp:test`) compile and run its C++ binding;
`mise run go:test` builds and vets its Go binding; the .NET binding's build
(`mise run dotnet:test`) compiles its C#; `mise run swift:fixture` type-checks
its Swift binding; the Dart binding's tests (`mise run dart:test`) compile its
Dart binding and use its values; and `mise run kotlin:fixture` compiles its
Kotlin binding for the JVM, Kotlin/Native and the JNI backend. A change to an
emitter shows in the snapshots' diff, and in these builds before any surface
relies on it.

Part of [mln-rs](https://github.com/maplibre/mln-rs), a MapLibre map renderer
written in Rust.
