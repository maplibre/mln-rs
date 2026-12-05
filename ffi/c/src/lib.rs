//! The MapLibre Native C API, as a C library (`libmaplibre_native_c`, shared
//! and static). The README says who uses it and how to change it.
//!
//! The headers in `include/` define the API. Most of them, and the functions
//! that they declare, tools/binding-gen generates from the binding surface
//! (ffi/runtime/src/api, `mise run generate:bindings`), in `exports`: each
//! export decodes its C arguments, calls the surface and encodes its results,
//! over this crate's primitives; `exports::types` declares the headers'
//! types in Rust, `exports::signatures` checks that each export has its
//! header's signature, and `exports::trampolines` holds the browser build's
//! trampolines of the headers' callbacks.
//!
//! The rest of the API is handwritten: the native-only plugin headers, C's
//! own primitives and the inline helpers for C callers. `src/generated` comes
//! from those (`mise run generate:c-abi`): their types, a stub for each of
//! their functions that this crate doesn't define, which fails with
//! `MLN_STATUS_UNSUPPORTED`, a check that each function this crate defines
//! has its header's signature, and their callbacks' trampolines. To implement
//! one, define it outside `generated/` and `exports/` as
//! `#[unsafe(no_mangle)] pub unsafe extern "C" fn` with the header's
//! signature and regenerate. Each handwritten function lives in the module of
//! its header's name, which reads the caller's structs, checks their fields
//! and views, and owns the handles.
//!
//! The modules the headers share hold the C-only rules: `export!` bodies,
//! `handles`, whose reservations and leases an export takes before the call
//! so that storing a new handle or a result's lent memory can't fail after
//! the call has acted, and whose pending releases keep a handle for the
//! methods that take it after a release until its teardown ends, struct
//! versioning (`abi`), `buffer`s, the memory that a returned value points to
//! (`lend`), `callback` registrations, `delivery` queues and `completion`s,
//! and the headers' geometry values (`geo`). Tests of the API go in this
//! crate, and maplibre-native-ffi's ABI suite also runs against the library
//! (`mise run test:c-abi`).
//!
//! The rules that every language binding shares live in `mln_ffi_runtime`
//! (ffi/runtime): resource routes' and transforms' URL rules, the log bridge,
//! gesture recognizers bound to a map, standalone expressions' parsing and
//! evaluation, GeoJSON geometries, the checks on offline regions'
//! definitions, and the process-wide services (process exit, the parse
//! thread, the network status, the default registry and platform setup).
//!
//! In the browser, the library is a wasm-bindgen package per backend (`mise
//! run c-web:build webgpu` or `gl`): its instance's exports are the raw
//! functions and its memory, and `web` holds what a JavaScript host needs
//! beside them, such as the object handles of `web.h` and the lookup of the
//! callback trampolines that the generators write. Everything runs on the
//! thread that loaded the module, and nothing waits.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]
#![expect(unsafe_code, reason = "every export takes raw pointers from C callers")]
// Whether a cast between C's types is trivial depends on the target, so
// no `expect` holds on every one.
#![allow(
    trivial_numeric_casts,
    reason = "a cast between C's types can be to the same type on one platform only: `c_char` is signed on some and unsigned on others, `c_ulong` 32 or 64 bits"
)]

#[macro_use]
mod export;

mod abi;
mod acquired_frame;
mod android;
mod base;
mod binding_support;
mod buffer;
mod callback;
mod completion;
#[cfg(test)]
#[cfg(backend_d3d12)]
mod d3d12_tests;
mod delivery;
mod diagnostic;
mod error;
// As tools/binding-gen writes it, whose encoders take the values they
// encode, a map's snapshot among them.
#[expect(clippy::large_types_passed_by_value, reason = "an encoder consumes the value it encodes")]
mod exports;
mod geo;
mod gesture;
mod gpu_device;
mod handles;
mod lend;
mod logging;
mod map;
mod plugin_expression;
mod plugin_layer;
mod plugin_projection;
mod plugin_source;
#[cfg(test)]
mod plugin_tests;
mod projection;
mod registry;
mod render_session;
#[cfg(test)]
#[cfg(any(target_os = "linux", target_env = "ohos"))]
mod render_target;
mod resources;
mod runtime;
mod style_expression;
mod web;
#[cfg(test)]
#[cfg(windows)]
mod wgl_tests;

pub(crate) use mln_ffi_runtime::process_exit;

/// Extracted engine [`mln_engine::Registry`] paired with the C registry
/// entry's keep-alive ownership (such as registered plugin source callbacks).
///
/// Keep this guard alive for as long as maps may instantiate plugin sources
/// from the registry.
#[doc(hidden)]
pub struct ExtractedRegistry(mln_ffi_runtime::api::registry::Registry);

impl ExtractedRegistry {
    /// Returns a cloned [`std::sync::Arc`] to the engine registry.
    #[must_use]
    pub fn registry(&self) -> std::sync::Arc<mln_engine::Registry> {
        std::sync::Arc::clone(self.0.registry())
    }
}

/// Resolves an `mln_registry` handle to its underlying engine [`mln_engine::Registry`],
/// retaining plugin source callbacks for as long as the returned guard lives.
///
/// Exposed for in-repo validation suites (`ffi/plugin-c`) that construct
/// a registry through the C plugin ABI and feed it to `tools/render-test`.
#[doc(hidden)]
#[must_use]
pub fn extract_registry(handle: u64) -> Option<ExtractedRegistry> {
    handles::resolve(handle).ok().map(ExtractedRegistry)
}

/// Registers only the MapLibre Style Spec built-ins (`mln_builtins`) on an
/// `mln_registry_builder` handle, omitting `libmaplibre_native_c`'s bundled
/// layer plugins (`org.maplibre.location-puck`).
///
/// Exposed for in-repo validation suites (`ffi/plugin-c`) that test
/// registering a bundled plugin through the C Plugin ABI (`plugin_layer.h`).
#[doc(hidden)]
pub fn register_style_spec_builtins(builder: u64) -> Result<(), String> {
    registry::register_style_spec_builtins(builder).map_err(|err| err.to_string())
}

/// The `tracing` targets of this crate's events. Each names the event that
/// the FFI runtime's log bridge reports it under
/// (`mln_ffi_runtime::logging`).
mod log_target {
    pub(crate) const GENERAL: &str = "mln_c::general";
    pub(crate) const CRASH: &str = "mln_c::crash";
}

#[rustfmt::skip]
mod generated {
    // An allow, not an expect: which lints the generated code trips changes
    // with the headers and the build's target.
    #![allow(
        dead_code,
        non_camel_case_types,
        non_snake_case,
        non_upper_case_globals,
        unreachable_pub,
        unused_variables,
        clippy::all,
        clippy::pedantic,
        reason = "tools/c-abi-gen declares every handwritten item of the C headers, with C's names"
    )]
    pub(crate) mod abi;
    pub(crate) mod types;
    mod stubs;
    mod signatures;
    #[cfg(target_family = "wasm")]
    pub(crate) mod trampolines;
}
