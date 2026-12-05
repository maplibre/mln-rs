//! libmaplibre-gobject-0, mln-rs's `GObject` binding: the C API of
//! maplibre-gobject.h, whose `GObject` classes, boxed types and enums
//! `GObject` introspection gives to every language that has it (bindings/gobject).
//!
//! - `generated`: the binding surface (ffi/runtime/src/api) in `GObject`'s
//!   terms, which tools/binding-gen writes from ffi/runtime/api.json: a class
//!   for each object and options, a boxed type for each record and union, a
//!   `GEnum` or `GFlags` for each enum and flags, and an export for each
//!   function of the header.
//! - `runtime`: what the generated code shares, which no item of the surface
//!   names: the exports' errors and panics, the main contexts that results
//!   reach, completions as `GTask`s, streams and wakes as signals, objects
//!   and their identity, and the conversions of the binding vocabulary.

//!
//! Both build only with the `system-glib` feature, which links the system's
//! `GLib`: without it the library is empty.

#![cfg_attr(
    feature = "system-glib",
    expect(unsafe_code, reason = "the library's exports are C functions over GLib's C API")
)]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[cfg(feature = "system-glib")]
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "a decoder borrows its mirror, as the generated code holds it, whatever its size"
)]
#[expect(
    clippy::large_types_passed_by_value,
    reason = "its encoders consume the values they encode, a map's snapshot among them"
)]
mod generated;
#[cfg(feature = "system-glib")]
mod runtime;
