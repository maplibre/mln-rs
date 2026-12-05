//! `libmln_kotlin`, the JNI library of mln-rs's Kotlin binding
//! (bindings/kotlin), which its Android target, and the desktop JVM target
//! `:jni-host` of its tests, call through JNI.
//!
//! - `generated`: an export of each function of the binding's `NativeApi`
//!   over the binding surface (ffi/runtime/src/api), and the conversions of
//!   its values to and from bytes, which tools/binding-gen writes from
//!   ffi/runtime/api.json.
//! - `runtime`: what the generated code shares, which no item of the surface
//!   names: the Java VM and the library's threads, the exports' arguments and
//!   errors, the table of the objects that Kotlin holds, and the Kotlin
//!   objects that the library calls back.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod android;
mod generated;
mod runtime;

mod log_target {
    pub(crate) const GENERAL: &str = "mln_kotlin::general";
}
