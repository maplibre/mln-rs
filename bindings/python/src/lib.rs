//! `mln._native`, the extension module of mln-rs's Python binding, the `mln`
//! package (bindings/python).
//!
//! - `generated`: the binding surface (ffi/runtime/src/api) in Python's
//!   terms, which tools/binding-gen writes from ffi/runtime/api.json: a class
//!   for each object, a function for each free function, and the conversions
//!   of every value between Python's types and the surface's.
//! - `runtime`: what the generated code shares, which no item of the surface
//!   names: calls into the library, the thread that hands results to Python,
//!   completions as coroutines, streams as async iterators, objects and their
//!   identity, and the conversions of the binding vocabulary.
//!
//! The package's Python modules, which tools/binding-gen also writes, hold the
//! records, enums and exceptions as Python classes and re-export this
//! module's, each from the module that its item belongs to.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[expect(clippy::doc_markdown, reason = "its docs are Python's docstrings, in reStructuredText")]
#[expect(
    clippy::large_types_passed_by_value,
    reason = "its encoders consume the values they encode, a map's snapshot among them"
)]
mod generated;
mod runtime;

use pyo3::prelude::*;

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    runtime::init(module)?;
    generated::register(module)
}
