//! The library's setup on platforms that hand it their own services.

use core::ffi::c_void;

use mln_style::error::Error;

/// Sets the library up in an Android app: what it needs of the app is the
/// Java VM, whose `HttpURLConnection` fetches HTTP(S) and whose `android.icu`
/// formats numbers and compares strings for the locale-sensitive expressions,
/// the context's assets, which `asset://` URLs load when the runtime has no
/// asset path, and the app's languages, which the system fonts are looked up
/// for. Fails as unsupported on every other platform.
///
/// # Safety
///
/// `jni_env` is null or the calling thread's `JNIEnv*`, and `context` null or
/// a live reference to an Android `Context`, such as the application.
pub unsafe fn android_init(jni_env: *mut c_void, context: *mut c_void) -> Result<(), Error> {
    if jni_env.is_null() || context.is_null() {
        return Err(Error::invalid_argument("jni_env and context must not be null"));
    }
    #[cfg(target_os = "android")]
    {
        // SAFETY: the caller's contract.
        unsafe { mln_engine::text::system_fonts::android::init(jni_env) };
        // SAFETY: the caller's contract.
        unsafe { mln_engine::storage::android::init(jni_env, context) }
    }
    #[cfg(not(target_os = "android"))]
    Err(Error::unsupported("Android initialization is not supported"))
}
