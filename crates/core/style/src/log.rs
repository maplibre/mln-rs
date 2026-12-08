//! Compact logging for `wasm32`.
//!
//! Native builds expand `log_error!` and `log_warn!` directly to
//! `tracing::error!` / `tracing::warn!` with full structured fields and source
//! locations. On `wasm32`, events dispatch directly to the single static sink
//! installed by `ffi/c/src/logging.rs`, avoiding `tracing_core`, `once_cell`,
//! and per-callsite metadata bloat while preserving `mln_log_set_callback`
//! target and severity routing.

#[cfg(target_family = "wasm")]
mod compact {
    use core::cell::Cell;

    pub const LEVEL_ERROR: u8 = 0;
    pub const LEVEL_WARN: u8 = 1;
    pub const LEVEL_INFO: u8 = 2;

    /// Callback installed by the C API host logger on `wasm32`.
    pub type WasmLogSink = fn(level: u8, target: &'static str, msg: &str);

    struct SinkCell(Cell<Option<WasmLogSink>>);

    #[expect(unsafe_code, reason = "wasm32 without atomics is single-threaded")]
    // SAFETY: `wasm32-unknown-unknown` without atomics has a single thread.
    unsafe impl Sync for SinkCell {}

    static SINK: SinkCell = SinkCell(Cell::new(None));

    /// Installs the `wasm32` log sink.
    pub fn set_wasm_log_sink(sink: WasmLogSink) {
        SINK.0.set(Some(sink));
    }

    /// Emits a log event directly to the installed `wasm32` sink.
    #[inline(never)]
    pub fn emit_wasm(level: u8, target: &'static str, msg: &str) {
        if let Some(sink) = SINK.0.get() {
            sink(level, target, msg);
        }
    }
}

#[cfg(target_family = "wasm")]
pub use compact::{LEVEL_ERROR, LEVEL_INFO, LEVEL_WARN, WasmLogSink, emit_wasm, set_wasm_log_sink};

#[cfg(target_family = "wasm")]
macro_rules! __emit_compact {
    ($target:expr, $level:expr, $msg:literal $(, $msg_arg:expr)* $(,)?) => {{
        $(let _ = &$msg_arg;)*
        $crate::log::emit_wasm($level, $target, $target)
    }};
    ($target:expr, $level:expr, $key:ident = %$val:expr, $($rest:tt)+) => {{
        let _ = &$val;
        $crate::log::__emit_compact!($target, $level, $($rest)+)
    }};
    ($target:expr, $level:expr, $key:ident = ?$val:expr, $($rest:tt)+) => {{
        let _ = &$val;
        $crate::log::__emit_compact!($target, $level, $($rest)+)
    }};
    ($target:expr, $level:expr, $key:ident = $val:expr, $($rest:tt)+) => {{
        let _ = &$val;
        $crate::log::__emit_compact!($target, $level, $($rest)+)
    }};
    ($target:expr, $level:expr, %$key:ident, $($rest:tt)+) => {{
        let _ = &$key;
        $crate::log::__emit_compact!($target, $level, $($rest)+)
    }};
    ($target:expr, $level:expr, $key:ident, $($rest:tt)+) => {{
        let _ = &$key;
        $crate::log::__emit_compact!($target, $level, $($rest)+)
    }};
}

#[cfg(target_family = "wasm")]
pub(crate) use __emit_compact;

#[cfg(not(target_family = "wasm"))]
macro_rules! log_error {
    (target: $target:expr, $($rest:tt)+) => {
        ::tracing::error!(target: $target, $($rest)+)
    };
}

#[cfg(target_family = "wasm")]
macro_rules! log_error {
    (target: $target:expr, $($rest:tt)+) => {
        $crate::log::__emit_compact!($target, $crate::log::LEVEL_ERROR, $($rest)+)
    };
}

#[cfg(not(target_family = "wasm"))]
macro_rules! log_warn {
    (target: $target:expr, $($rest:tt)+) => {
        ::tracing::warn!(target: $target, $($rest)+)
    };
}

#[cfg(target_family = "wasm")]
macro_rules! log_warn {
    (target: $target:expr, $($rest:tt)+) => {
        $crate::log::__emit_compact!($target, $crate::log::LEVEL_WARN, $($rest)+)
    };
}

pub(crate) use log_error;
pub(crate) use log_warn;
