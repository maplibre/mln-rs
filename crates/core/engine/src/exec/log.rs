//! Compact logging for `wasm32`.
//!
//! Native builds expand `log_error!`, `log_warn!`, and `log_info!`
//! directly to `tracing::event!` with full structured fields and source
//! locations. On `wasm32`, these macros forward directly to
//! `mln_style::log::emit_wasm`, avoiding `tracing_core`, `once_cell`, and
//! per-callsite metadata tables while preserving target and severity routing
//! to `ffi/c/src/logging.rs`.

#[cfg(target_family = "wasm")]
pub use mln_style::log::{LEVEL_ERROR, LEVEL_INFO, LEVEL_WARN};

#[cfg(any(target_family = "wasm", test))]
fn target_tag(target: &str) -> &str {
    match target.split_once("::").map_or(target, |(_, rest)| rest) {
        tag @ ("setup" | "parse_style" | "parse_tile" | "render" | "style" | "http_request" | "sprite" | "image"
        | "glyph" | "graphics_backend" | "crash" | "timing") => tag,
        _ => "general",
    }
}

/// Dispatches a log event for `(target, level)` directly to the installed
/// `wasm32` sink with its target tag as the message.
#[cfg(target_family = "wasm")]
#[inline(never)]
pub fn emit(target: &'static str, level: u8) {
    mln_style::log::emit_wasm(level, target, target_tag(target));
}

/// Internal macro helper for `wasm32`: type-checks all log arguments under a
/// dead branch so LLVM strips `core::fmt` formatting and prose literals while
/// still dispatching the log event with the exact `(target, level)`.
#[doc(hidden)]
#[macro_export]
macro_rules! __emit_compact {
    ($target:expr, $level:expr, [$($field_arg:expr,)*], $msg:literal $(, $msg_arg:expr)* $(,)?) => {{
        if false {
            let _ = ::core::format_args!($msg $(, $msg_arg)*);
            $(let _ = &$field_arg;)*
        }
        $crate::exec::log::emit($target, $level)
    }};
    ($target:expr, $level:expr, [$($field_arg:expr,)*], $key:ident = %$val:expr, $($rest:tt)+) => {
        $crate::__emit_compact!($target, $level, [$($field_arg,)* $val,], $($rest)+)
    };
    ($target:expr, $level:expr, [$($field_arg:expr,)*], $key:ident = ?$val:expr, $($rest:tt)+) => {
        $crate::__emit_compact!($target, $level, [$($field_arg,)* $val,], $($rest)+)
    };
    ($target:expr, $level:expr, [$($field_arg:expr,)*], $key:ident = $val:expr, $($rest:tt)+) => {
        $crate::__emit_compact!($target, $level, [$($field_arg,)* $val,], $($rest)+)
    };
    ($target:expr, $level:expr, [$($field_arg:expr,)*], $key:ident, $($rest:tt)+) => {
        $crate::__emit_compact!($target, $level, [$($field_arg,)* $key,], $($rest)+)
    };
}

/// Emits a `tracing` error event, using the compact `wasm32` sink on Wasm.
#[cfg(not(target_family = "wasm"))]
#[macro_export]
macro_rules! log_error {
    (target: $target:expr, $($rest:tt)+) => {
        ::tracing::error!(target: $target, $($rest)+)
    };
}

/// Emits a `tracing` error event, using the compact `wasm32` sink on Wasm.
#[cfg(target_family = "wasm")]
#[macro_export]
macro_rules! log_error {
    (target: $target:expr, $($rest:tt)+) => {
        $crate::__emit_compact!($target, $crate::exec::log::LEVEL_ERROR, [], $($rest)+)
    };
}

/// Emits a `tracing` warning event, using the compact `wasm32` sink on Wasm.
#[cfg(not(target_family = "wasm"))]
#[macro_export]
macro_rules! log_warn {
    (target: $target:expr, $($rest:tt)+) => {
        ::tracing::warn!(target: $target, $($rest)+)
    };
}

/// Emits a `tracing` warning event, using the compact `wasm32` sink on Wasm.
#[cfg(target_family = "wasm")]
#[macro_export]
macro_rules! log_warn {
    (target: $target:expr, $($rest:tt)+) => {
        $crate::__emit_compact!($target, $crate::exec::log::LEVEL_WARN, [], $($rest)+)
    };
}

/// Emits a `tracing` info event, using the compact `wasm32` sink on Wasm.
#[cfg(not(target_family = "wasm"))]
#[macro_export]
macro_rules! log_info {
    (target: $target:expr, $($rest:tt)+) => {
        ::tracing::info!(target: $target, $($rest)+)
    };
}

/// Emits a `tracing` info event, using the compact `wasm32` sink on Wasm.
#[cfg(target_family = "wasm")]
#[macro_export]
macro_rules! log_info {
    (target: $target:expr, $($rest:tt)+) => {
        $crate::__emit_compact!($target, $crate::exec::log::LEVEL_INFO, [], $($rest)+)
    };
}

#[cfg(test)]
mod tests {
    use super::target_tag;

    #[test]
    fn compact_target_tag_routes_known_and_unknown_targets() {
        assert_eq!(target_tag("mln_runtime::render"), "render");
        assert_eq!(target_tag("mln_engine::parse_style"), "parse_style");
        assert_eq!(target_tag("mln_engine::unknown"), "general");
    }
}
