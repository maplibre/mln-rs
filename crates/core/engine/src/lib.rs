//! The map engine: the map and camera (`map`, `camera`, `gestures`),
//! renderer and frames (`render`, `draw`), sources (`source`), tiles and
//! workers (`tile`, `tile_store`, `worker`), layers' layouts and buckets
//! (`layer`), placement, queries, text/images, and storage/offline caching.

#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

#[cfg(feature = "bench")]
#[doc(hidden)]
pub mod bench;
pub mod camera;
pub mod draw;
pub mod exec;
pub mod geo;
pub mod gestures;
pub mod image;
pub mod layer;
pub mod map;
mod map_mode;
#[cfg(feature = "sqlite-cache")]
pub mod offline;
pub mod placement;
pub mod plugin;
pub mod query;
mod registry;
pub(crate) mod render;
// Each layer type's programs and the engine's, public for the backends'
// tests, which compile them. Not API.
#[doc(hidden)]
pub mod shaders;
pub mod source;
pub mod storage;
pub mod text;
pub mod tile;
pub mod tile_store;
pub mod worker;

pub use map_mode::MapMode;
pub use registry::{Registry, RegistryBuilder, register_builtin_projections};
pub use render::events::{
    FontStack, GlyphRange, RenderMode, RendererEvent, RendererEvents, RenderingStats, TileOperation,
};
pub use render::renderer::{DrawnFrame, RenderTimings, Renderer, UpdatedFrame};
pub use render::update_parameters::UpdateParameters;
pub use render::update_slot::{Update, UpdateReader, UpdateSlot};

/// What the expansions of the crate's macros and of `#[derive(Wire)]` name,
/// so that a crate that invokes them needn't depend on it.
#[doc(hidden)]
pub mod __private {
    pub use mln_gfx;
    pub use mln_style;
    pub use mln_wire;

    #[cfg(target_family = "wasm")]
    #[inline]
    #[must_use]
    pub const fn wasm_err(kind: mln_style::error::ErrorKind) -> mln_style::error::Error {
        mln_style::error::Error::from_kind(kind)
    }

    #[cfg(target_family = "wasm")]
    #[cold]
    #[inline(never)]
    #[must_use]
    pub fn wasm_msg() -> String {
        String::from("error")
    }
}

/// Static-message [`mln_style::error::Error`]: full prose on native, compact
/// non-empty static tag on `wasm32`.
macro_rules! eng_err {
    ($kind:ident, $msg:expr) => {{
        #[cfg(target_family = "wasm")]
        {
            if false {
                let _ = $msg;
            }
            $crate::__private::wasm_err(mln_style::error::ErrorKind::$kind)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            mln_style::error::Error::new(mln_style::error::ErrorKind::$kind, $msg)
        }
    }};
}
pub(crate) use eng_err;

/// Formatted-message [`mln_style::error::Error`]: full formatted prose on
/// native, compact non-empty static tag on `wasm32` (skipping `core::fmt`).
macro_rules! eng_fmt {
    ($kind:ident, $($arg:tt)+) => {{
        #[cfg(target_family = "wasm")]
        {
            if false {
                let _ = format_args!($($arg)+);
            }
            $crate::__private::wasm_err(mln_style::error::ErrorKind::$kind)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            mln_style::error::Error::new(mln_style::error::ErrorKind::$kind, format!($($arg)+))
        }
    }};
}
pub(crate) use eng_fmt;

/// Diagnostic `String`: full formatted prose on native, compact static tag on
/// `wasm32` (skipping `core::fmt`).
macro_rules! eng_msg {
    ($($arg:tt)+) => {{
        #[cfg(target_family = "wasm")]
        {
            if false {
                let _ = format_args!($($arg)+);
            }
            $crate::__private::wasm_msg()
        }
        #[cfg(not(target_family = "wasm"))]
        {
            format!($($arg)+)
        }
    }};
}
pub(crate) use eng_msg;

/// Diagnostic [`mln_gfx::gpu::GpuError::Invalid`]: full formatted prose on
/// native, compact static tag on `wasm32`.
macro_rules! eng_gpu_invalid {
    ($($arg:tt)+) => {{
        #[cfg(target_family = "wasm")]
        {
            if false {
                let _ = format_args!($($arg)+);
            }
            mln_gfx::gpu::GpuError::wasm_invalid()
        }
        #[cfg(not(target_family = "wasm"))]
        {
            mln_gfx::gpu::GpuError::Invalid(format!($($arg)+))
        }
    }};
}
pub(crate) use eng_gpu_invalid;

/// The `tracing` targets of this crate's events. Each names the event that
/// `mln_c` reports it under (`mln_c::logging`).
mod log_target {
    pub(crate) const GENERAL: &str = "mln_engine::general";
    #[cfg_attr(not(feature = "sqlite-cache"), expect(dead_code, reason = "only the database logs"))]
    pub(crate) const DATABASE: &str = "mln_engine::database";
    pub(crate) const HTTP_REQUEST: &str = "mln_engine::http_request";
    pub(crate) const PARSE_TILE: &str = "mln_engine::parse_tile";
    pub(crate) const SPRITE: &str = "mln_engine::sprite";
    pub(crate) const SETUP: &str = "mln_engine::setup";
    pub(crate) const PARSE_STYLE: &str = "mln_engine::parse_style";
    pub(crate) const RENDER: &str = "mln_engine::render";
    pub(crate) const STYLE: &str = "mln_engine::style";
    pub(crate) const GLYPH: &str = "mln_engine::glyph";
    #[cfg(not(target_family = "wasm"))]
    pub(crate) const TIMING: &str = "mln_engine::timing";
}

// The tests' copy of mln_builtins' source types names this crate as its
// dependents do.
#[cfg(test)]
extern crate self as mln_engine;

#[cfg(test)]
mod tests;
