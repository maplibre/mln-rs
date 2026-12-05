// The C handles of the binding's objects, which a native finalizer ties to
// the objects' lives.
part of 'runtime.dart';

/// The C handle of an object of the binding's, which disposes of the
/// object's state if the object is collected before it ends.
///
/// An object holds its handle from when the library makes it until the
/// object ends: a release, dispose or retiring method that the library
/// accepts, or a call that consumes it, after which the library owns the
/// rest of the teardown and the handle is [retired]. Until then a native
/// finalizer disposes of the handle once the object is unreachable, on any
/// thread, also as the isolate ends.
final class NativeHandle {
  /// The handle of an object that the library made for this isolate, which
  /// [attach] ties to `owner`.
  NativeHandle(this.handle) {
    if (handle == 0) {
      throw const FailedException('the library returned no object');
    }
  }

  static final NativeFinalizer _finalizer = NativeFinalizer(
    Native.addressOf<NativeFunction<Void Function(Pointer<Void>)>>(
      mln_binding_owner_finalize,
    ).cast(),
  );

  /// The objects that hold their handles, by handle, which a value that names
  /// one of them by its handle resolves to.
  static final Map<int, WeakReference<Object>> _objects = {};

  static final Finalizer<int> _forget = Finalizer(_objects.remove);

  /// The C handle.
  final int handle;

  Pointer<Void> _token = nullptr;
  bool _retired = false;

  /// Whether the object ended: the library owns or ended its teardown.
  bool get retired => _retired;

  /// Ties the handle to `owner`, the object that holds it: once `owner` is
  /// unreachable, the library disposes of the handle.
  void attach(Finalizable owner) {
    _token = mln_binding_owner_token_create(handle);
    _finalizer.attach(owner, _token, detach: this);
    _objects[handle] = WeakReference(owner);
    _forget.attach(owner, handle, detach: this);
    _handles[owner] = this;
  }

  /// Notes that the library retired the handle or owns its teardown, so that
  /// the object's collection disposes of nothing.
  void retire() {
    if (_retired) return;
    _retired = true;
    _finalizer.detach(this);
    _forget.detach(this);
    _objects.remove(handle);
    mln_binding_owner_token_destroy(_token);
    _token = nullptr;
  }

  /// Disposes of the handle now, as the object's collection would.
  void dispose() {
    if (_retired) return;
    _retired = true;
    _finalizer.detach(this);
    _forget.detach(this);
    _objects.remove(handle);
    mln_binding_owner_finalize(_token);
    _token = nullptr;
  }

  /// The object of this isolate's that holds `handle`, which the library
  /// lends in a value, or null when no live object holds it.
  static T? lookup<T extends Object>(int handle) {
    if (handle == 0) return null;
    final object = _objects[handle]?.target;
    return object is T ? object : null;
  }

  /// As [lookup], for a value that always names an object, which fails with
  /// [FailedException] when no live object of the isolate's holds it.
  static T lent<T extends Object>(int handle) =>
      lookup<T>(handle) ??
      (throw FailedException(
        'the library named a $T that this isolate holds no object of',
      ));

  /// Disposes of the object that holds `handle`, if a live one does.
  static void disposeOf(int handle) {
    final object = _objects[handle]?.target;
    if (object == null) return;
    _handles[object]?.dispose();
  }

  static final Expando<NativeHandle> _handles = Expando();
}
