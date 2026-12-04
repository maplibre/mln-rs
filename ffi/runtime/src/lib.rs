//! The internal runtime under every language adapter of mln-rs, such as the C
//! API in ffi/c.
//!
//! It owns the rules that every binding shares, over mln-rs's public Rust
//! API: what happens at process exit (`process_exit`), the thread that
//! parses for callers that wait (`parse_thread`), the network status that
//! every runtime follows (`network`), the default registry and its built-ins
//! (`registry`), the platform's setup (`platform`), the URL patterns and
//! header checks of resource routes and transforms (`url_rules`), and the
//! bridge from the library's log events to a host's handler (`logging`). An adapter owns what
//! is particular to its language: its handles, ABI types and delivery queues,
//! and the panic boundary of its exports. Its items take and return plain Rust
//! types, and fail with `mln_style::error::Error`.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

pub mod logging;
pub mod network;
pub mod parse_thread;
#[expect(unsafe_code, reason = "Android's setup takes the JNI pointers of the app's Java VM")]
pub mod platform;
#[cfg_attr(not(target_family = "wasm"), expect(unsafe_code, reason = "registers an atexit handler"))]
pub mod process_exit;
pub mod registry;
pub mod url_rules;

use mln_style::error::Error;

/// The failure of a call that a panic with `message` stopped.
#[must_use]
pub fn panicked(message: &str) -> Error {
    Error::failed(format!("a panic in the library stopped the call: {message}"))
}
