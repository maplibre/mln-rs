// Calls into the C library: the diagnostic that each call fills, the
// exception of a failing status, and the memory that a call's arguments
// take while it runs.
part of 'runtime.dart';

/// The diagnostic that every call from this isolate fills.
///
/// The library writes a failure's message as the call returns, and the
/// binding reads it before it makes another call, so one serves the isolate.
/// The first use checks that the library has the API epoch of the headers
/// that the binding was generated from.
Pointer<mln_diagnostic> get diagnostic => _diagnostic.pointer;

final _Diagnostic _diagnostic = _Diagnostic();

final class _Diagnostic implements Finalizable {
  _Diagnostic() : pointer = calloc<mln_diagnostic>() {
    pointer.ref.size = sizeOf<mln_diagnostic>();
    _free.attach(this, pointer.cast());
    final epoch = mln_c_version();
    if (epoch != apiEpoch) {
      throw UnsupportedException(
        'the library has API epoch $epoch, and this binding $apiEpoch',
      );
    }
  }

  static final NativeFinalizer _free = NativeFinalizer(calloc.nativeFree);

  final Pointer<mln_diagnostic> pointer;
}

/// The message of the last call from this isolate that failed.
String diagnosticMessage() {
  final message = _diagnostic.pointer.ref.message;
  final bytes = <int>[];
  for (var index = 0; index < diagnosticCapacity; index++) {
    final byte = message[index] & 0xff;
    if (byte == 0) break;
    bytes.add(byte);
  }
  // A message cut at its capacity can end inside a character.
  return utf8.decode(bytes, allowMalformed: true);
}

/// Throws the exception of `status` unless it is `MLN_STATUS_OK`, with the
/// message that the call wrote to [diagnostic].
void check(int status) {
  if (status != statusOk) throw exceptionOf(status, diagnosticMessage());
}

/// Runs `body` with an [Encoder] for a call's arguments, and frees what the
/// encoder allocated once it returns. When `body` throws before the call
/// succeeds, what the call would have handed the library is undone.
T encoding<T>(T Function(Encoder encoder) body) {
  final encoder = Encoder._();
  try {
    return body(encoder);
  } on Object {
    encoder._undoAll();
    rethrow;
  } finally {
    encoder._arena.releaseAll();
  }
}

/// The memory of a call's arguments, which lives until the call returns, and
/// what the call hands to the library only once it succeeds, such as a wake's
/// user data.
final class Encoder implements Allocator {
  Encoder._();

  final Arena _arena = Arena();
  final List<void Function()> _undo = [];

  @override
  Pointer<T> allocate<T extends NativeType>(int byteCount, {int? alignment}) {
    final pointer = _arena.allocate<T>(byteCount, alignment: alignment);
    // The library reads only what a struct's size covers, but zeroes keep
    // every field that the binding leaves unset at its none.
    pointer.cast<Uint8>().asTypedList(byteCount).fillRange(0, byteCount, 0);
    return pointer;
  }

  @override
  void free(Pointer<NativeType> pointer) {}

  /// Runs `undo` when the call fails: the library takes what the call hands
  /// it only when it succeeds.
  void onFailure(void Function() undo) => _undo.add(undo);

  /// As [check], undoing what the call would have handed the library first.
  ///
  /// A call that succeeds owns what it was handed from then on.
  void check(int status) {
    if (status == statusOk) {
      _undo.clear();
      return;
    }
    final exception = exceptionOf(status, diagnosticMessage());
    _undoAll();
    throw exception;
  }

  void _undoAll() {
    final undo = _undo.reversed.toList();
    _undo.clear();
    for (final step in undo) {
      step();
    }
  }

  /// Writes `value` as UTF-8 to `view`.
  void text(mln_buffer_view view, String value) {
    final bytes = utf8.encode(value);
    view.data = this.bytes(bytes).cast();
    view.size = bytes.length;
  }

  /// A view of `value` as UTF-8, for a parameter that takes one by value.
  mln_buffer_view textView(String value) {
    final view = this<mln_buffer_view>();
    text(view.ref, value);
    return view.ref;
  }

  /// Writes `value`, or empty text for null, to `view`.
  void optionalText(mln_buffer_view view, String? value) {
    if (value != null) text(view, value);
  }

  /// A view of `value`, or of empty text for null.
  mln_buffer_view optionalTextView(String? value) {
    final view = this<mln_buffer_view>();
    optionalText(view.ref, value);
    return view.ref;
  }

  /// Writes `value` as JSON text to `view`.
  void json(mln_buffer_view view, Object? value) =>
      text(view, _jsonText(value));

  /// Writes `value` as JSON text, or empty text for null, to `view`.
  void optionalJson(mln_buffer_view view, Object? value) {
    if (value != null) json(view, value);
  }

  /// A view of `value` as JSON text.
  mln_buffer_view jsonView(Object? value) => textView(_jsonText(value));

  /// A view of `value` as JSON text, or of empty text for null.
  mln_buffer_view optionalJsonView(Object? value) =>
      value == null ? optionalTextView(null) : jsonView(value);

  /// A copy of `value`, or a null pointer for no bytes.
  Pointer<Uint8> bytes(List<int> value) {
    if (value.isEmpty) return nullptr;
    final pointer = this<Uint8>(value.length);
    pointer.asTypedList(value.length).setAll(0, value);
    return pointer;
  }

  /// Fails with [InvalidArgumentException] when `list`, a field that a
  /// struct holds in place, has more than `capacity` items.
  void checkCapacity(List<Object?> list, int capacity, String name) {
    if (list.length > capacity) {
      throw InvalidArgumentException(
        '$name holds ${list.length} items, and at most $capacity fit',
      );
    }
  }
}

/// `value` as JSON text, which fails with [InvalidArgumentException] for a
/// value that JSON has no form of.
String _jsonText(Object? value) {
  try {
    return jsonEncode(value);
  } on JsonUnsupportedObjectError catch (error) {
    throw InvalidArgumentException(
      'the value holds ${error.unsupportedObject}, which JSON has no form of',
    );
  }
}

/// The text of `view`, which the library lends.
String textOf(mln_buffer_view view) {
  if (view.size == 0 || view.data == nullptr) return '';
  return utf8.decode(view.data.cast<Uint8>().asTypedList(view.size));
}

/// The text of `view`, or null for empty text.
String? optionalTextOf(mln_buffer_view view) =>
    view.size == 0 ? null : textOf(view);

/// The JSON value of the text of `view`.
Object? jsonOf(mln_buffer_view view) => jsonDecode(textOf(view));

/// The JSON value of the text of `view`, or null for empty text.
Object? optionalJsonOf(mln_buffer_view view) =>
    view.size == 0 ? null : jsonOf(view);

/// A copy of the `count` bytes at `data`.
Uint8List bytesOf(Pointer<Uint8> data, int count) =>
    count == 0 || data == nullptr
    ? Uint8List(0)
    : Uint8List.fromList(data.asTypedList(count));

/// The item of `size` bytes at `index` of `items`, whose items are `stride`
/// bytes apart: a newer library's larger records make the stride greater
/// than this binding's size of them.
Pointer<T> itemAt<T extends NativeType>(
  Pointer<NativeType> items,
  int stride,
  int index,
) => Pointer<T>.fromAddress(items.address + stride * index);

/// The text that `call` writes to a buffer of the capacity that it's given,
/// with its length: it writes the text only when it fits with its NUL, and
/// always reports its length.
String readText(
  int Function(Pointer<Char> out, int capacity, Pointer<Size> length) call,
) {
  final length = malloc<Size>();
  var capacity = 256;
  try {
    while (true) {
      final buffer = malloc<Uint8>(capacity);
      try {
        check(call(buffer.cast(), capacity, length));
        if (length.value < capacity) {
          return utf8.decode(buffer.asTypedList(length.value));
        }
        capacity = length.value + 1;
      } finally {
        malloc.free(buffer);
      }
    }
  } finally {
    malloc.free(length);
  }
}

/// Whether `a` and `b` are equal values: lists, maps and JSON values by
/// their items, and anything else by `==`.
bool valueEquals(Object? a, Object? b) {
  if (identical(a, b)) return true;
  if (a is List && b is List) {
    if (a.length != b.length) return false;
    for (var index = 0; index < a.length; index++) {
      if (!valueEquals(a[index], b[index])) return false;
    }
    return true;
  }
  if (a is Map && b is Map) {
    if (a.length != b.length) return false;
    for (final entry in a.entries) {
      if (!b.containsKey(entry.key) ||
          !valueEquals(entry.value, b[entry.key])) {
        return false;
      }
    }
    return true;
  }
  return a == b;
}

/// A hash of `value` that agrees with [valueEquals].
int valueHash(Object? value) => switch (value) {
  final List<Object?> list => Object.hashAll(list.map(valueHash)),
  final Map<Object?, Object?> map => Object.hashAllUnordered(
    map.entries.map((entry) => Object.hash(entry.key, valueHash(entry.value))),
  ),
  _ => value.hashCode,
};
