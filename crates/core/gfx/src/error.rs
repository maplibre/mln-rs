//! The error of the calls that make devices and render targets.
//!
//! An [`Error`] pairs an [`ErrorKind`], which callers branch on, with a
//! message for people. The [`Gpu`](crate::gpu::Gpu) calls fail with
//! [`GpuError`](crate::gpu::GpuError) instead.

/// What went wrong, as a caller would react to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// An argument is invalid, such as a size the device can't make.
    InvalidArgument,
    /// The call doesn't fit the current state, such as a read before the
    /// first frame.
    InvalidState,
    /// The platform, the build or the render target lacks the feature.
    Unsupported,
    /// The platform or the graphics driver failed.
    Failed,
    /// Nothing matches what the call names, such as a device on a GPU the
    /// host doesn't have.
    NotFound,
}

/// Zero-sized placeholder for [`Error::message`] on `wasm32`, keeping `Error` a
/// 1-byte `Copy` value with no `Drop` glue while remaining source-compatible
/// with callers that read or format `error.message`.
#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WasmMessage;

#[cfg(target_family = "wasm")]
impl WasmMessage {
    #[must_use]
    #[expect(clippy::unused_self, clippy::trivially_copy_pass_by_ref, reason = "matches String::as_str(&self)")]
    pub const fn as_str(&self) -> &'static str {
        "error"
    }
}

#[cfg(target_family = "wasm")]
impl std::fmt::Display for WasmMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("error")
    }
}

#[cfg(target_family = "wasm")]
impl From<WasmMessage> for String {
    fn from(_: WasmMessage) -> Self {
        String::from("error")
    }
}

#[cfg(target_family = "wasm")]
impl AsRef<str> for WasmMessage {
    #[expect(clippy::unnecessary_literal_bound, reason = "trait method AsRef<str>::as_ref(&self) -> &str")]
    fn as_ref(&self) -> &str {
        "error"
    }
}

/// A failed call: its [`ErrorKind`] and a message that says what failed.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

/// A failed call on `wasm32`: 1-byte `Copy` value storing only [`ErrorKind`]
/// with static per-kind diagnostics and zero `Drop` glue.
#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: WasmMessage,
}

#[cfg(target_family = "wasm")]
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

#[cfg(target_family = "wasm")]
impl std::error::Error for Error {}

impl Error {
    #[must_use]
    pub fn message(&self) -> &str {
        #[cfg(not(target_family = "wasm"))]
        {
            &self.message
        }
        #[cfg(target_family = "wasm")]
        {
            match self.kind {
                ErrorKind::InvalidArgument => "invalid argument",
                ErrorKind::InvalidState => "invalid state",
                ErrorKind::Unsupported => "unsupported",
                ErrorKind::Failed => "failed",
                ErrorKind::NotFound => "not found",
            }
        }
    }

    #[cfg_attr(target_family = "wasm", inline)]
    #[cfg_attr(
        target_family = "wasm",
        expect(clippy::needless_pass_by_value, reason = "signature matches native Error::new")
    )]
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        #[cfg(not(target_family = "wasm"))]
        {
            Error { kind, message: message.into() }
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = message;
            Error::wasm_kind(kind)
        }
    }

    #[cfg(target_family = "wasm")]
    #[doc(hidden)]
    #[inline]
    #[must_use]
    pub const fn wasm_kind(kind: ErrorKind) -> Self {
        Error { kind, message: WasmMessage }
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::InvalidArgument, message)
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn invalid_state(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::InvalidState, message)
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn unsupported(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::Unsupported, message)
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn failed(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::Failed, message)
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn not_found(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::NotFound, message)
    }
}

/// Static-message [`Error`]: full prose on native, compact non-empty static
/// tag on `wasm32` (preserving exact [`ErrorKind`]).
macro_rules! gfx_err {
    ($kind:ident, $msg:expr) => {{
        #[cfg(target_family = "wasm")]
        {
            if false {
                let _ = $msg;
            }
            $crate::error::Error::wasm_kind($crate::error::ErrorKind::$kind)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            $crate::error::Error::new($crate::error::ErrorKind::$kind, $msg)
        }
    }};
}
pub(crate) use gfx_err;

/// Formatted-message [`Error`]: full formatted prose on native, compact
/// non-empty static tag on `wasm32` (skipping `core::fmt`).
macro_rules! gfx_fmt {
    ($kind:ident, $($arg:tt)+) => {{
        #[cfg(target_family = "wasm")]
        {
            if false {
                let _ = format_args!($($arg)+);
            }
            $crate::error::Error::wasm_kind($crate::error::ErrorKind::$kind)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            $crate::error::Error::new($crate::error::ErrorKind::$kind, format!($($arg)+))
        }
    }};
}
pub(crate) use gfx_fmt;
