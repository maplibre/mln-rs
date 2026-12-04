//! tools/binding-gen's fixture surface (`tests/fixtures/surface`), compiled
//! as the binding surface that its generated bindings call, so that every
//! shape of the model that the fixture holds and ffi/runtime doesn't yet is
//! built and run before a surface relies on it.
//!
//! The crate is its own `mln_ffi_runtime`: `api` is the fixture surface, and
//! `vocab` ffi/runtime's binding vocabulary, which the attribute macros name
//! as `crate::vocab`. Beside them it compiles the fixture's generated C
//! exports (`tests/fixtures/surface/c/exports`) over the C library's own
//! modules (ffi/c/src) that the exports use, and the types of the fixture's
//! headers that tools/c-abi-gen generates (`src/generated`, `mise run
//! generate:c-abi`), with a check of each export's signature against its
//! header. `tests/c_exports.rs` calls the exports as a C host would, and the
//! Zig binding's build compiles the fixture's Zig binding against the
//! fixture's headers.
//!
//! A change to an emitter changes the fixture's snapshots
//! (`BINDING_GEN_BLESS=1`), and then the generated types here, which
//! `mise run generate:c-abi` rewrites.

// The library's own test build holds nothing: the C library's modules carry
// unit tests that need the rest of that library.
#![cfg(not(test))]
#![expect(unsafe_code, reason = "the exports take raw pointers from C callers")]
#![allow(
    clippy::must_use_candidate,
    clippy::needless_pass_by_value,
    clippy::unnecessary_wraps,
    clippy::unused_self,
    dead_code,
    unfulfilled_lint_expectations,
    unreachable_pub,
    trivial_numeric_casts,
    reason = "the C library's modules expect lints of that library, which uses more of them and fewer of the \
              surface's shapes; the fixture's signatures are the shapes it holds, whatever its bodies do; and its \
              state is read only by the tests"
)]

extern crate self as mln_ffi_runtime;

/// The fixture surface.
#[path = "../../tests/fixtures/surface/mod.rs"]
pub mod api;

/// ffi/runtime's binding vocabulary.
#[path = "../../../../ffi/runtime/src/vocab.rs"]
pub mod vocab;

/// Another crate's types, which the fixture's remote items mirror.
pub mod upstream {
    /// A maintenance action, which the fixture's `CacheDatabaseOperation`
    /// mirrors.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum CacheDatabaseOperation {
        Clear,
        Reset,
    }
}

pub use ffi_runtime::{logging, panicked, process_exit};
use mln_ffi_macros as ffi;

#[macro_use]
#[path = "../../../../ffi/c/src/export.rs"]
mod export;

#[path = "../../../../ffi/c/src/abi.rs"]
mod abi;
#[path = "../../../../ffi/c/src/buffer.rs"]
mod buffer;
#[path = "../../../../ffi/c/src/callback.rs"]
mod callback;
#[path = "../../../../ffi/c/src/completion.rs"]
mod completion;
#[path = "../../../../ffi/c/src/delivery.rs"]
mod delivery;
#[path = "../../../../ffi/c/src/diagnostic.rs"]
mod diagnostic;
#[path = "../../../../ffi/c/src/error.rs"]
mod error;
#[path = "../../../../ffi/c/src/handles.rs"]
mod handles;
#[path = "../../../../ffi/c/src/lend.rs"]
mod lend;

/// The fixture's generated C exports.
#[rustfmt::skip]
#[path = "../../tests/fixtures/surface/c/exports/mod.rs"]
mod exports;

mod objects;

/// The `tracing` targets of the C library's modules.
mod log_target {
    pub(crate) const GENERAL: &str = "mln_binding_fixture::general";
    pub(crate) const CRASH: &str = "mln_binding_fixture::crash";
}

/// The types of the fixture's headers, and the checks of the exports'
/// signatures.
#[rustfmt::skip]
pub mod generated {
    #![allow(
        dead_code,
        non_camel_case_types,
        non_snake_case,
        non_upper_case_globals,
        unreachable_pub,
        unused_variables,
        clippy::all,
        clippy::pedantic,
        reason = "tools/c-abi-gen declares every item of the C headers, with C's names"
    )]

    #[path = "types.rs"]
    mod header_types;

    /// The headers' types, and those of the C library's other headers that
    /// its modules use.
    pub mod types {
        pub use super::header_types::*;

        /// `mln_unit_bezier`, which the C library's `abi` decodes, from
        /// `map.h`, whose other items the fixture's own would clash with.
        #[repr(C)]
        #[derive(Debug, Copy, Clone)]
        pub struct mln_unit_bezier {
            pub x1: f64,
            pub y1: f64,
            pub x2: f64,
            pub y2: f64,
        }
    }

    mod abi;
    mod signatures;
}

/// What the tests reach beside the exports.
pub mod testing {
    use crate::api::runtime::Runtime;
    use crate::api::values::Map;
    use crate::handles;

    /// The runtime that `handle` names, as the exports resolve it.
    #[must_use]
    pub fn runtime(handle: u64) -> Option<Runtime> {
        handles::resolve(handle).ok()
    }

    /// The map that `handle` names, as the exports resolve it.
    #[must_use]
    pub fn map(handle: u64) -> Option<Map> {
        handles::resolve(handle).ok()
    }
}
