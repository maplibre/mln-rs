//! The internal runtime under every language adapter of mln-rs, such as the C
//! API in ffi/c.
//!
//! It owns the rules that every binding shares, over mln-rs's public Rust
//! API:
//!
//! - `url_rules`: the URL patterns and header checks of resource routes and
//!   transforms;
//! - `logging`: the bridge from the library's log events to a host's handler;
//! - `gesture`: gesture recognizers that move a map's camera;
//! - `style_expression`: style expressions parsed and evaluated without a
//!   map;
//! - `geometry`: the GeoJSON geometries that callers pass as text;
//! - `query`: the filters of feature queries;
//! - `map`: a map's fallback font faces, the state of its features, its
//!   snapshot and its views;
//! - `camera`: the camera's values, checked, and the camera that shows a
//!   tile;
//! - `projection`: projections of a map's views;
//! - `style`: the images, GeoJSON source options and transitions that
//!   callers give a map's style, and what it reports of its sources, layers
//!   and images;
//! - `geojson_source`: the cluster properties of a GeoJSON source;
//! - `custom_source`: the options of custom sources, whose tiles a host
//!   supplies, and the GeoJSON it answers a tile with;
//! - `plugin_host`: the host side of the plugin ABI (`maplibre_plugin_abi.h`),
//!   which loads compiled plugins, natively from shared libraries and entry
//!   functions and in the browser from their own WebAssembly modules, and
//!   serves their calls;
//! - `plugin_source`: the plugin sources of maps' styles, as the commands
//!   that reload their tiles reach them;
//! - `offline`: the checks on an offline region's definition;
//! - `render_target`: the checks of the render targets that callers
//!   describe, and the runtime's targets of them, with the platform's
//!   objects that they name;
//! - `render_session`: render sessions' attaches, their frame pacing, and
//!   the driver work that a host's thread services;
//! - `gpu_device`: the backends that this build draws with, and the GPU
//!   devices that render sessions render on, which the library creates or
//!   wraps;
//! - `web`: in a browser, the JavaScript objects that the host lends the
//!   library;
//! - the process-wide services: what happens at process exit
//!   (`process_exit`), the thread that parses for callers that wait
//!   (`parse_thread`), the network status that every runtime follows
//!   (`network`), the default registry and its built-ins (`registry`), and
//!   the platform's setup (`platform`).
//!
//! `api` is the binding surface: the types and functions that every binding
//! presents, annotated with the attributes of ffi/macros and made of the
//! binding vocabulary (`vocab`). tools/binding-gen extracts it into
//! `api.json`, which the bindings are generated from. The modules above
//! implement it.
//!
//! An adapter owns what is particular to its language: its handles, ABI types
//! and delivery queues, and the panic boundary of its exports. This crate's
//! items take and return plain Rust types, but for the platform handles that
//! a platform's setup takes (`platform`), and fail with
//! `mln_style::error::Error`.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

pub mod api;
mod camera;
pub mod custom_source;
pub mod geojson_source;
pub mod geometry;
pub mod gesture;
#[cfg_attr(
    any(backend_vulkan, backend_metal, backend_d3d12, backend_gl),
    expect(unsafe_code, reason = "a wrapped device takes the host's device objects, which the adapter vouches for")
)]
pub mod gpu_device;
pub mod logging;
pub mod map;
pub mod network;
pub mod offline;
pub mod parse_thread;
#[expect(unsafe_code, reason = "Android's setup takes the JNI pointers of the app's Java VM")]
pub mod platform;
#[expect(
    unsafe_code,
    reason = "the plugin ABI's calls take the plugin's pointers and function pointers, which it vouches for"
)]
pub mod plugin_host;
pub mod plugin_source;
#[cfg_attr(not(target_family = "wasm"), expect(unsafe_code, reason = "registers an atexit handler"))]
pub mod process_exit;
mod projection;
pub mod query;
pub mod registry;
#[cfg_attr(
    any(target_os = "macos", target_os = "ios", target_os = "tvos"),
    expect(unsafe_code, reason = "a frame pacer follows the display of a host's view")
)]
mod render_session;
#[expect(
    unsafe_code,
    reason = "a target names the host's windows, surfaces and textures, which the adapter vouches for"
)]
pub mod render_target;
pub mod style;
pub mod style_expression;
pub mod url_rules;
pub mod vocab;
#[cfg(target_family = "wasm")]
pub mod web;

use mln_ffi_macros as ffi;
use mln_style::error::Error;

/// The `tracing` targets of this crate's events.
mod log_target {
    pub(crate) const GENERAL: &str = "mln_ffi_runtime::general";
}

/// The failure of a call that a panic with `message` stopped.
#[must_use]
pub fn panicked(message: &str) -> Error {
    Error::failed(format!("a panic in the library stopped the call: {message}"))
}
