//! `MapLibre.init(context)`: the library's setup in an Android app.

use jni::EnvUnowned;
use jni::objects::{JClass, JObject};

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
