//! `web.h`: the handles of the JavaScript objects that a browser app lends
//! the library, which name entries of the instance's table
//! (`mln_ffi_runtime::web`). The app's Rust code that links the library puts
//! its objects there with `mln_ffi_runtime::web::insert`.

use crate::generated::types::mln_web_object;

/// `mln_web_object_release()`. The other builds have no objects to release.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn mln_web_object_release(object: mln_web_object) {
    #[cfg(target_family = "wasm")]
    crate::export::catch_and_log(|| mln_ffi_runtime::web::release(object));
    #[cfg(not(target_family = "wasm"))]
    let _ = object;
}
