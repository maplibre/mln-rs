//! The Android target's own: `MapLibre.init(context)`, the library's setup
//! in an Android app, and `AndroidSurface`, the native window of a
//! `Surface`, which a render session presents to.

use jni::EnvUnowned;
use jni::objects::{JClass, JObject};
use jni::sys::jlong;

use crate::runtime::{self, Failure};

/// Sets the library up with the app's `context`, as
/// [`mln_ffi_runtime::platform::android_init`] does; it fails as unsupported
/// off Android.
#[unsafe(no_mangle)]
#[expect(unsafe_code, reason = "a JNI export, by its Java name")]
extern "system" fn Java_org_maplibre_mln_JniRuntime_androidInit<'local>(
    env: EnvUnowned<'local>,
    _: JClass<'local>,
    context: JObject<'local>,
) {
    let raw = env.as_raw();
    runtime::run(env, |_| {
        // SAFETY: the calling thread's environment, and a live reference to
        // the app's context, which Kotlin passes.
        unsafe { mln_ffi_runtime::platform::android_init(raw.cast(), context.as_raw().cast()) }.map_err(Failure::from)
    });
}

/// The `ANativeWindow*` of `surface`, an `android.view.Surface`, with a
/// reference of its own, which [`releaseNativeWindow`] gives back; 0 when it
/// throws. Fails as an invalid argument for a surface that has no window, as
/// once it's released, and as unsupported off Android.
///
/// [`releaseNativeWindow`]: Java_org_maplibre_mln_JniRuntime_releaseNativeWindow
#[unsafe(no_mangle)]
#[expect(unsafe_code, reason = "a JNI export, by its Java name")]
extern "system" fn Java_org_maplibre_mln_JniRuntime_nativeWindowFromSurface<'local>(
    env: EnvUnowned<'local>,
    _: JClass<'local>,
    surface: JObject<'local>,
) -> jlong {
    let raw = env.as_raw();
    let mut window = 0;
    runtime::run(env, |_| {
        // SAFETY: the calling thread's environment, and a live reference to
        // a `Surface`, which Kotlin passes.
        window = unsafe { window::from_surface(raw.cast(), surface.as_raw().cast()) }?;
        Ok(())
    });
    window
}

/// Gives back the reference to a window that
/// [`Java_org_maplibre_mln_JniRuntime_nativeWindowFromSurface`] took.
#[unsafe(no_mangle)]
#[expect(unsafe_code, reason = "a JNI export, by its Java name")]
extern "system" fn Java_org_maplibre_mln_JniRuntime_releaseNativeWindow<'local>(
    env: EnvUnowned<'local>,
    _: JClass<'local>,
    window: jlong,
) {
    runtime::run(env, |_| {
        // SAFETY: Kotlin gives back each window that it took once.
        unsafe { window::release(window) };
        Ok(())
    });
}

#[cfg(target_os = "android")]
#[expect(unsafe_code, reason = "the NDK's native window functions")]
mod window {
    use core::ffi::c_void;

    use jni::sys::jlong;
    use mln_style::error::Error;

    use crate::runtime::Failure;

    #[link(name = "android")]
    unsafe extern "C" {
        fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
        fn ANativeWindow_release(window: *mut c_void);
    }

    /// The window of `surface`, with a reference of its own.
    ///
    /// # Safety
    ///
    /// `env` is the calling thread's `JNIEnv*`, and `surface` a live
    /// reference to a `Surface`.
    pub(super) unsafe fn from_surface(env: *mut c_void, surface: *mut c_void) -> Result<jlong, Failure> {
        // SAFETY: the caller's contract.
        let window = unsafe { ANativeWindow_fromSurface(env, surface) };
        if window.is_null() {
            return Err(Error::invalid_argument("the surface has no window, as once it's released").into());
        }
        Ok(window as usize as jlong)
    }

    /// Gives back the reference of a window that [`from_surface`] took.
    ///
    /// # Safety
    ///
    /// `window` is one that [`from_surface`] gave, whose reference this
    /// gives back once.
    pub(super) unsafe fn release(window: jlong) {
        // SAFETY: the caller's contract.
        unsafe { ANativeWindow_release(window as usize as *mut c_void) };
    }
}

#[cfg(not(target_os = "android"))]
#[expect(unsafe_code, reason = "the same functions as Android's")]
mod window {
    use core::ffi::c_void;

    use jni::sys::jlong;
    use mln_style::error::Error;

    use crate::runtime::Failure;

    /// Fails: only Android has native windows.
    ///
    /// # Safety
    ///
    /// None: it reads neither pointer.
    pub(super) unsafe fn from_surface(_: *mut c_void, _: *mut c_void) -> Result<jlong, Failure> {
        Err(Error::unsupported("this platform has no Android surfaces").into())
    }

    /// Does nothing: [`from_surface`] gives no windows here.
    ///
    /// # Safety
    ///
    /// None.
    pub(super) unsafe fn release(_: jlong) {}
}
