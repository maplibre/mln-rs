//! The TypeScript adapter that tools/binding-gen generates for its fixture
//! surface (`tests/fixtures/surface/typescript/adapter`), compiled over the
//! TypeScript binding's runtime (bindings/typescript/src/runtime) against
//! the fixture surface that tools/binding-gen/fixture compiles, so that every
//! shape of the model that the fixture holds and ffi/runtime doesn't yet
//! builds in TypeScript's terms before a surface relies on it.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(
    dead_code,
    unfulfilled_lint_expectations,
    reason = "the TypeScript binding's runtime expects lints of that binding, whose surface uses other parts of it"
)]
#![allow(
    clippy::large_types_passed_by_value,
    clippy::trivially_copy_pass_by_ref,
    reason = "as bindings/typescript/src/lib.rs expects them of the generated code and the runtime"
)]

#[path = "../../tests/fixtures/surface/typescript/adapter/mod.rs"]
mod generated;
#[path = "../../../../bindings/typescript/src/runtime/mod.rs"]
mod runtime;
