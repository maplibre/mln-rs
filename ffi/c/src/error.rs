//! The failure that a C entry point reports as an `mln_status` and a
//! diagnostic message.

use std::borrow::Cow;

use mln_style::error::ErrorKind;

use crate::generated::types::{
    MLN_STATUS_ALREADY_EXISTS, MLN_STATUS_BUSY, MLN_STATUS_CANCELLED, MLN_STATUS_INVALID_ARGUMENT,
    MLN_STATUS_INVALID_STATE, MLN_STATUS_NATIVE_ERROR, MLN_STATUS_NOT_FOUND, MLN_STATUS_TARGET_LOST,
    MLN_STATUS_UNSUPPORTED, MLN_STATUS_WRONG_THREAD, mln_status,
};

/// The `mln_status` that reports a failure of `kind`.
#[cfg(not(target_family = "wasm"))]
pub(crate) const fn status(kind: ErrorKind) -> mln_status {
    match kind {
        ErrorKind::InvalidArgument => MLN_STATUS_INVALID_ARGUMENT,
        ErrorKind::InvalidState => MLN_STATUS_INVALID_STATE,
        ErrorKind::Unsupported => MLN_STATUS_UNSUPPORTED,
        ErrorKind::Failed => MLN_STATUS_NATIVE_ERROR,
        ErrorKind::Cancelled => MLN_STATUS_CANCELLED,
        ErrorKind::Busy => MLN_STATUS_BUSY,
        ErrorKind::TargetLost => MLN_STATUS_TARGET_LOST,
        ErrorKind::NotFound => MLN_STATUS_NOT_FOUND,
        ErrorKind::AlreadyExists => MLN_STATUS_ALREADY_EXISTS,
    }
}

/// What kind of failure an [`Error`] is.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Core(ErrorKind),
    /// A call on a thread other than the one that an object belongs to,
    /// which no core error reports.
    WrongThread,
}

#[cfg(not(target_family = "wasm"))]
impl Kind {
    /// The `mln_status` that reports a failure of this kind.
    pub(crate) const fn status(self) -> mln_status {
        match self {
            Self::Core(kind) => status(kind),
            Self::WrongThread => MLN_STATUS_WRONG_THREAD,
        }
    }
}

/// A failure: its kind, which gives the status a C function returns or a
/// completion carries, and the message its diagnostic shows.
///
/// On `wasm32`, stored as a 1-byte `Copy` kind tag (`WasmStatus`, non-zero
/// niche so `Result<(), Error>` is also 1 byte) with static per-kind
/// diagnostics and zero `Drop` glue or heap allocation.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub(crate) struct Error {
    kind: Kind,
    message: Cow<'static, str>,
}

#[cfg(target_family = "wasm")]
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WasmStatus {
    InvalidArgument = 1,
    InvalidState = 2,
    Unsupported = 3,
    Failed = 4,
    Cancelled = 5,
    Busy = 6,
    TargetLost = 7,
    NotFound = 8,
    AlreadyExists = 9,
    WrongThread = 10,
}

#[cfg(target_family = "wasm")]
impl WasmStatus {
    const fn from_kind(kind: ErrorKind) -> Self {
        match kind {
            ErrorKind::InvalidArgument => Self::InvalidArgument,
            ErrorKind::InvalidState => Self::InvalidState,
            ErrorKind::Unsupported => Self::Unsupported,
            ErrorKind::Failed => Self::Failed,
            ErrorKind::Cancelled => Self::Cancelled,
            ErrorKind::Busy => Self::Busy,
            ErrorKind::TargetLost => Self::TargetLost,
            ErrorKind::NotFound => Self::NotFound,
            ErrorKind::AlreadyExists => Self::AlreadyExists,
        }
    }

    const fn as_mln_status(self) -> mln_status {
        match self {
            Self::InvalidArgument => MLN_STATUS_INVALID_ARGUMENT,
            Self::InvalidState => MLN_STATUS_INVALID_STATE,
            Self::Unsupported => MLN_STATUS_UNSUPPORTED,
            Self::Failed => MLN_STATUS_NATIVE_ERROR,
            Self::Cancelled => MLN_STATUS_CANCELLED,
            Self::Busy => MLN_STATUS_BUSY,
            Self::TargetLost => MLN_STATUS_TARGET_LOST,
            Self::NotFound => MLN_STATUS_NOT_FOUND,
            Self::AlreadyExists => MLN_STATUS_ALREADY_EXISTS,
            Self::WrongThread => MLN_STATUS_WRONG_THREAD,
        }
    }

    const fn message(self) -> &'static str {
        match self {
            Self::InvalidArgument => "invalid argument",
            Self::InvalidState => "invalid state",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Busy => "busy",
            Self::TargetLost => "target lost",
            Self::NotFound => "not found",
            Self::AlreadyExists => "already exists",
            Self::WrongThread => "wrong thread",
        }
    }
}

#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Error(WasmStatus);

#[cfg(target_family = "wasm")]
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.0.message())
    }
}

#[cfg(target_family = "wasm")]
impl std::error::Error for Error {}

impl Error {
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn new(kind: ErrorKind, message: impl Into<Cow<'static, str>>) -> Self {
        Self { kind: Kind::Core(kind), message: message.into() }
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn new(kind: ErrorKind, _message: impl Into<Cow<'static, str>>) -> Self {
        Self(WasmStatus::from_kind(kind))
    }

    /// Compact `Copy` constructor for `wasm32`: preserves the exact `mln_status`
    /// with a short non-empty static diagnostic.
    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) const fn kind(kind: ErrorKind) -> Self {
        Self(WasmStatus::from_kind(kind))
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub(crate) fn invalid_argument(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorKind::InvalidArgument, message)
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn invalid_state(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorKind::InvalidState, message)
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn failed(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorKind::Failed, message)
    }

    #[cfg_attr(target_family = "wasm", inline)]
    #[cfg_attr(target_family = "wasm", expect(clippy::needless_pass_by_value, reason = "consumed on native"))]
    pub(crate) fn wrong_thread(message: impl Into<Cow<'static, str>>) -> Self {
        #[cfg(not(target_family = "wasm"))]
        {
            Self { kind: Kind::WrongThread, message: message.into() }
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = message;
            Self(WasmStatus::WrongThread)
        }
    }

    /// The status, never `MLN_STATUS_OK`.
    #[cfg_attr(
        target_family = "wasm",
        expect(clippy::trivially_copy_pass_by_ref, reason = "Error is non-Copy on native")
    )]
    pub(crate) fn status(&self) -> mln_status {
        #[cfg(not(target_family = "wasm"))]
        {
            self.kind.status()
        }
        #[cfg(target_family = "wasm")]
        {
            self.0.as_mln_status()
        }
    }

    pub(crate) fn message(&self) -> &str {
        #[cfg(not(target_family = "wasm"))]
        {
            &self.message
        }
        #[cfg(target_family = "wasm")]
        {
            self.0.message()
        }
    }
}

/// Static-message error: full prose on native, compact non-empty static
/// message on `wasm32` (preserving exact `mln_status`).
macro_rules! c_err {
    ($kind:ident, $msg:expr) => {{
        #[cfg(target_family = "wasm")]
        {
            $crate::error::Error::kind(mln_style::error::ErrorKind::$kind)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            $crate::error::Error::new(mln_style::error::ErrorKind::$kind, $msg)
        }
    }};
}
pub(crate) use c_err;

/// Formatted-message error: full formatted prose on native, compact non-empty
/// static message on `wasm32` (skipping `core::fmt` machinery).
macro_rules! c_fmt {
    ($kind:ident, $($arg:tt)+) => {{
        #[cfg(target_family = "wasm")]
        {
            if false {
                let _ = format_args!($($arg)+);
            }
            $crate::error::Error::kind(mln_style::error::ErrorKind::$kind)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            $crate::error::Error::new(mln_style::error::ErrorKind::$kind, format!($($arg)+))
        }
    }};
}
pub(crate) use c_fmt;

impl From<mln_style::error::Error> for Error {
    #[cold]
    #[inline(never)]
    fn from(error: mln_style::error::Error) -> Self {
        #[cfg(target_family = "wasm")]
        {
            Self::kind(error.kind)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            Self::new(error.kind, error.message)
        }
    }
}

impl From<mln_gfx::Error> for Error {
    #[cold]
    #[inline(never)]
    fn from(error: mln_gfx::Error) -> Self {
        let kind = match error.kind {
            mln_gfx::ErrorKind::InvalidArgument => ErrorKind::InvalidArgument,
            mln_gfx::ErrorKind::InvalidState => ErrorKind::InvalidState,
            mln_gfx::ErrorKind::Unsupported => ErrorKind::Unsupported,
            mln_gfx::ErrorKind::Failed => ErrorKind::Failed,
            mln_gfx::ErrorKind::NotFound => ErrorKind::NotFound,
        };
        #[cfg(target_family = "wasm")]
        {
            Self::kind(kind)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            Self::new(kind, error.message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_maps_to_its_status() {
        let kinds = [
            (ErrorKind::InvalidArgument, MLN_STATUS_INVALID_ARGUMENT),
            (ErrorKind::InvalidState, MLN_STATUS_INVALID_STATE),
            (ErrorKind::Unsupported, MLN_STATUS_UNSUPPORTED),
            (ErrorKind::Failed, MLN_STATUS_NATIVE_ERROR),
            (ErrorKind::Cancelled, MLN_STATUS_CANCELLED),
            (ErrorKind::Busy, MLN_STATUS_BUSY),
            (ErrorKind::TargetLost, MLN_STATUS_TARGET_LOST),
            (ErrorKind::NotFound, MLN_STATUS_NOT_FOUND),
            (ErrorKind::AlreadyExists, MLN_STATUS_ALREADY_EXISTS),
        ];
        for (kind, expected) in kinds {
            assert_eq!(status(kind), expected);
            assert_eq!(Error::new(kind, "message").status(), expected);
        }
        assert_eq!(Error::wrong_thread("message").status(), MLN_STATUS_WRONG_THREAD);
    }

    #[test]
    fn a_core_error_keeps_its_kind_and_message() {
        let error = Error::from(mln_style::error::Error::not_found("no layer"));
        assert_eq!((error.status(), error.message()), (MLN_STATUS_NOT_FOUND, "no layer"));
        let error = Error::from(mln_gfx::Error::unsupported("no Vulkan"));
        assert_eq!((error.status(), error.message()), (MLN_STATUS_UNSUPPORTED, "no Vulkan"));
    }
}
