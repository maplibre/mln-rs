//! `binding_support.h`: what the bindings of maplibre-native-ffi use to tie a
//! handle's life to a host runtime's garbage collector, and to wake a Dart
//! isolate.

use core::ffi::c_void;

use mln_runtime::host::types::{mln_diagnostic, mln_status, mln_wake};
use mln_runtime::host::{self, Error};

/// A finalizer token: the owned handle that a host's finalizer disposes of.
struct OwnerToken {
    handle: u64,
}

/// `mln_binding_owner_token_create()`. The allocation can't fail: running out
/// of memory aborts the process.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn mln_binding_owner_token_create(handle: u64) -> *mut c_void {
    Box::into_raw(Box::new(OwnerToken { handle })).cast()
}

/// `mln_binding_owner_token_destroy()`.
///
/// # Safety
///
/// `token` is null, or a token from [`mln_binding_owner_token_create`] that
/// wasn't destroyed or finalized.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_binding_owner_token_destroy(token: *mut c_void) {
    // SAFETY: the caller's contract.
    let token = unsafe { take(token) };
    host::catch_and_log(|| drop(token));
}

/// `mln_binding_owner_finalize()`.
///
/// # Safety
///
/// As for [`mln_binding_owner_token_destroy`].
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_binding_owner_finalize(token: *mut c_void) {
    // SAFETY: the caller's contract.
    let Some(token) = (unsafe { take(token) }) else { return };
    host::finalize(token.handle);
}

/// The token behind `token`, which the caller owns from here on.
///
/// # Safety
///
/// As for [`mln_binding_owner_token_destroy`].
unsafe fn take(token: *mut c_void) -> Option<Box<OwnerToken>> {
    // SAFETY: the caller's contract: a non-null token came from
    // `Box::into_raw` in `mln_binding_owner_token_create`.
    (!token.is_null()).then(|| unsafe { Box::from_raw(token.cast::<OwnerToken>()) })
}

/// The integer message of Dart's native API, version 2: a `Dart_CObject` of
/// type `Dart_CObject_kInt64`. The union's size is the whole value union's,
/// whose largest member is five words.
#[repr(C)]
struct DartIntegerMessage {
    kind: i32,
    value: DartValue,
}

#[repr(C)]
#[derive(Clone, Copy)]
union DartValue {
    as_int64: i64,
    _reserved: [usize; 5],
}

/// `Dart_CObject_kInt64`.
const DART_INT64: i32 = 3;

/// `Dart_PostCObject`: posts a message to a port, and returns whether the
/// port took it.
type DartPost = unsafe extern "C" fn(port: i64, message: *mut DartIntegerMessage) -> bool;

/// A Dart wake's user data: where it posts.
struct DartPort {
    post: DartPost,
    port: i64,
}

impl DartPort {
    fn notify(&self, value: i64) {
        let mut message = DartIntegerMessage { kind: DART_INT64, value: DartValue { as_int64: value } };
        // SAFETY: `post` is `NativeApi.postCObject`, which the creator passed
        // and which lives as long as the process, and the message is a valid
        // integer message for the call. A closed port only drops it.
        let _ = unsafe { (self.post)(self.port, &raw mut message) };
    }
}

/// The wake's callback: posts 0.
unsafe extern "C" fn dart_wake(user_data: *mut c_void) {
    host::catch_and_log(|| {
        if user_data.is_null() {
            return;
        }
        // SAFETY: the wake's user data, a live `DartPort` until its release.
        unsafe { &*user_data.cast::<DartPort>() }.notify(0);
    });
}

/// The wake's release: posts 1, then frees the user data.
unsafe extern "C" fn dart_wake_release(user_data: *mut c_void) {
    host::catch_and_log(|| {
        if user_data.is_null() {
            return;
        }
        // SAFETY: the wake's user data, which `mln_binding_dart_wake_create`
        // made with `Box::into_raw` and which the library releases once.
        let port = unsafe { Box::from_raw(user_data.cast::<DartPort>()) };
        port.notify(1);
    });
}

/// `mln_binding_dart_wake_create()`.
///
/// # Safety
///
/// `post_cobject` is null or Dart's `NativeApi.postCObject`, and each other
/// pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_binding_dart_wake_create(
    post_cobject: *mut c_void,
    port: i64,
    out_wake: *mut mln_wake,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    let create = || {
        if post_cobject.is_null() || out_wake.is_null() {
            return Err(Error::invalid_argument("post_cobject and out_wake must not be null"));
        }
        if port == 0 {
            return Err(Error::invalid_argument("port must not be zero"));
        }
        // SAFETY: the caller's contract: a non-null `post_cobject` is the
        // address of a function of `DartPost`'s signature.
        let post = unsafe { core::mem::transmute::<*mut c_void, DartPost>(post_cobject) };
        let user_data = Box::into_raw(Box::new(DartPort { post, port }));
        let wake = mln_wake {
            callback: Some(dart_wake),
            user_data: user_data.cast(),
            release_user_data: Some(dart_wake_release),
            queue: 0,
        };
        // SAFETY: the caller's contract.
        unsafe { out_wake.write(wake) };
        Ok(())
    };
    // SAFETY: the caller lends the diagnostic for this call.
    unsafe { host::invoke(out_diagnostic, create) }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::DartIntegerMessage;

    #[test]
    fn the_integer_message_has_dart_s_layout() {
        assert_eq!(core::mem::offset_of!(DartIntegerMessage, value), 8);
        assert_eq!(size_of::<DartIntegerMessage>(), 48);
    }
}
