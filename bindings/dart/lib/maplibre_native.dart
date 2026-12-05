/// MapLibre Native for Dart: the binding of mln-rs's C API, a MapLibre map
/// renderer written in Rust.
///
/// Every call runs on the calling isolate. Work that the library finishes
/// later completes a `Future`, and its callbacks' calls are the items of a
/// `BoundedStream`, both on the isolate that made the call.
library;

export 'src/generated/api.dart';
export 'src/generated/status.dart';
export 'src/runtime/runtime.dart'
    show BoundedStream, Overflow, Signal, Started, WebObject;
