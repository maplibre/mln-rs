//! The Python adapter that tools/binding-gen generates for its fixture
//! surface (`tests/fixtures/surface/python/adapter`), compiled over the
//! Python binding's runtime (bindings/python/src/runtime) against the
//! fixture surface that tools/binding-gen/fixture compiles, so that every
//! shape of the model that the fixture holds and ffi/runtime doesn't yet
//! builds in Python's terms before a surface relies on it.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(
    dead_code,
    unfulfilled_lint_expectations,
    reason = "the Python binding's runtime expects lints of that binding, whose surface uses other parts of it"
)]

#[expect(clippy::doc_markdown, reason = "its docs are Python's docstrings, in reStructuredText")]
#[rustfmt::skip]
#[path = "../../tests/fixtures/surface/python/adapter/mod.rs"]
mod generated;
#[path = "../../../../bindings/python/src/runtime/mod.rs"]
mod runtime;

use pyo3::prelude::*;

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    runtime::init(module)?;
    generated::register(module)
}
