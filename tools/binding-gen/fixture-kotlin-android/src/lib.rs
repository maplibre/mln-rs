//! The Kotlin binding's JNI library that tools/binding-gen generates for its
//! fixture surface (`tests/fixtures/surface/kotlin-jni`), compiled over that
//! library's runtime (bindings/kotlin/android/src/runtime) against the
//! fixture surface that tools/binding-gen/fixture compiles, so that every
//! shape of the model that the fixture holds and ffi/runtime doesn't yet
//! builds in JNI's terms before a surface relies on it.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(
    dead_code,
    unfulfilled_lint_expectations,
    reason = "the JNI library's runtime expects lints of that library, whose surface uses other parts of it"
)]

#[path = "../../tests/fixtures/surface/kotlin-jni/mod.rs"]
mod generated;
#[path = "../../../../bindings/kotlin/android/src/runtime/mod.rs"]
mod runtime;

mod log_target {
    pub(crate) const GENERAL: &str = "mln_kotlin::general";
}
