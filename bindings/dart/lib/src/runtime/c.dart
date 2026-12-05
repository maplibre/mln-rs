// The C API's own primitives, which the generated binding builds on: its
// statuses' diagnostic, text views, completions, delivery queues, wakes and
// the support for tying handles to Dart's garbage collector, as base.h,
// completion.h, delivery.h, wake.h and binding_support.h declare them. The
// generated `ffi.dart` declares the rest of the C API.
// The declarations take the C names, which the headers document.
// ignore_for_file: camel_case_types, non_constant_identifier_names
// ignore_for_file: public_member_api_docs

@DefaultAsset(nativeAsset)
library;

import 'dart:ffi';

/// The id of the code asset that holds the C library, which hook/build.dart
/// supplies.
const String nativeAsset = 'package:maplibre_native/maplibre_native_c';

/// `MLN_DIAGNOSTIC_MESSAGE_CAPACITY`.
const int diagnosticCapacity = 4096;

/// `MLN_STATUS_OK`.
const int statusOk = 0;

/// `MLN_STATUS_BUSY`.
const int statusBusy = -7;

final class mln_diagnostic extends Struct {
  @Uint32()
  external int size;
  @Array(diagnosticCapacity)
  external Array<Char> message;
}

final class mln_buffer_view extends Struct {
  external Pointer<Void> data;
  @Size()
  external int size;
}

typedef mln_user_data_releaseFunction = Void Function(Pointer<Void> user_data);
typedef mln_user_data_release =
    Pointer<NativeFunction<mln_user_data_releaseFunction>>;

final class mln_completion_result extends Struct {
  @Uint32()
  external int size;
  @Int32()
  external int status;
  @Uint32()
  external int value_size;
  external mln_buffer_view diagnostic;
  external Pointer<Void> value;
  @Size()
  external int value_count;
}

typedef mln_completion_callbackFunction =
    Void Function(
      Pointer<Void> user_data,
      Pointer<mln_completion_result> result,
    );

final class mln_completion extends Struct {
  @Uint32()
  external int size;
  external Pointer<NativeFunction<mln_completion_callbackFunction>> callback;
  external Pointer<Void> user_data;
  external mln_user_data_release release_user_data;
  @Uint64()
  external int queue;
}

typedef mln_wake_callbackFunction = Void Function(Pointer<Void> user_data);

final class mln_wake extends Struct {
  external Pointer<NativeFunction<mln_wake_callbackFunction>> callback;
  external Pointer<Void> user_data;
  external mln_user_data_release release_user_data;
  @Uint64()
  external int queue;
}

final class mln_delivery_queue_options extends Struct {
  @Uint32()
  external int size;
  external mln_wake wake;
  external mln_user_data_release release_abandoned_user_data;
}

@Native<Uint32 Function()>()
external int mln_c_version();

@Native<
  Int32 Function(
    Pointer<mln_delivery_queue_options>,
    Pointer<Uint64>,
    Pointer<mln_diagnostic>,
  )
>()
external int mln_delivery_queue_create(
  Pointer<mln_delivery_queue_options> options,
  Pointer<Uint64> out_queue,
  Pointer<mln_diagnostic> out_diagnostic,
);

@Native<Int32 Function(Uint64, Pointer<mln_diagnostic>)>()
external int mln_delivery_queue_dispatch(
  int queue,
  Pointer<mln_diagnostic> out_diagnostic,
);

@Native<Pointer<Void> Function(Uint64)>()
external Pointer<Void> mln_binding_owner_token_create(int handle);

@Native<Void Function(Pointer<Void>)>()
external void mln_binding_owner_token_destroy(Pointer<Void> token);

@Native<Void Function(Pointer<Void>)>()
external void mln_binding_owner_finalize(Pointer<Void> token);

@Native<
  Int32 Function(
    Pointer<Void>,
    Int64,
    Pointer<mln_wake>,
    Pointer<mln_diagnostic>,
  )
>()
external int mln_binding_dart_wake_create(
  Pointer<Void> post_cobject,
  int port,
  Pointer<mln_wake> out_wake,
  Pointer<mln_diagnostic> out_diagnostic,
);
