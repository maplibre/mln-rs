//! `mln_js`, the native module of mln-rs's TypeScript binding, the
//! `@maplibre/native` package (bindings/typescript).
//!
//! - `generated`: the binding surface (ffi/runtime/src/api) in TypeScript's
//!   terms, which tools/binding-gen writes from ffi/runtime/api.json: a
//!   function of the native table for each function of the surface, and the
//!   conversions of every value between JavaScript's types and the
//!   surface's.
//! - `runtime`: what the generated code shares, which no item of the surface
//!   names, over each host's backend: calls into the library, the
//!   dispatcher that hands results to JavaScript, completions as promises,
//!   streams as async iterators, objects and their identity, and the
//!   conversions of the binding vocabulary.
//!
//! The package's TypeScript, which tools/binding-gen also writes, holds the
//! classes, which call the native table's functions.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[expect(
    clippy::large_types_passed_by_value,
    reason = "its encoders consume the values they encode, a map's snapshot among them"
)]
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "a value is a handle that Node-API's backend copies and a browser's would clone, so the code that the \
              hosts share takes it by reference"
)]
mod generated;
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "a value is a handle that Node-API's backend copies and a browser's would clone, so the code that the \
              hosts share takes it by reference"
)]
mod runtime;
