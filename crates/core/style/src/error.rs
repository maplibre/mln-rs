//! The error type of the library's fallible calls.
//!
//! An [`Error`] pairs an [`ErrorKind`], which callers branch on, with a
//! message for people. The kinds are maplibre-native-ffi's `mln_status`
//! values, so a C binding maps one to the other. Failures that callers handle
//! case by case have their own types instead, such as a style's load error or
//! a resource request's error.

/// What went wrong, as a caller would react to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, mln_wire::Wire)]
pub enum ErrorKind {
    /// An argument is invalid, such as malformed JSON or a value out of range.
    InvalidArgument,
    /// The call doesn't fit the current state, such as adding a layer to a
    /// style that hasn't loaded.
    InvalidState,
    /// The platform, the build or the render target lacks the feature.
    Unsupported,
    /// The library or the platform hit an error, such as a malformed tile or
    /// a failed graphics driver call.
    Failed,
    /// The work stopped before it finished, such as when its owner went away.
    Cancelled,
    /// Another call is still using the same object.
    Busy,
    /// The render target can't be drawn to anymore.
    TargetLost,
    /// Nothing has the given ID.
    NotFound,
    /// Something already has the given ID.
    AlreadyExists,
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

    #[must_use]
    #[expect(clippy::unused_self, clippy::trivially_copy_pass_by_ref, reason = "matches String::is_empty(&self)")]
    pub const fn is_empty(&self) -> bool {
        false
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
#[derive(Clone, Debug, PartialEq, Eq, Hash, thiserror::Error, mln_wire::Wire)]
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

#[cfg(target_family = "wasm")]
impl mln_wire::Wire for Error {
    fn write(&self, out: &mut mln_wire::Writer<'_>) {
        self.kind.write(out);
    }

    fn read(input: &mut mln_wire::Reader<'_>) -> Option<Self> {
        Some(Self::from_kind(ErrorKind::read(input)?))
    }
}

impl Error {
    #[cfg(target_family = "wasm")]
    #[must_use]
    pub const fn from_kind(kind: ErrorKind) -> Self {
        Error { kind, message: WasmMessage }
    }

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
                ErrorKind::Cancelled => "cancelled",
                ErrorKind::Busy => "busy",
                ErrorKind::TargetLost => "target lost",
                ErrorKind::NotFound => "not found",
                ErrorKind::AlreadyExists => "already exists",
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
            Error::from_kind(kind)
        }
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
    pub fn cancelled(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::Cancelled, message)
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn busy(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::Busy, message)
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn target_lost(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::TargetLost, message)
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn not_found(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::NotFound, message)
    }

    #[cfg_attr(target_family = "wasm", inline)]
    pub fn already_exists(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::AlreadyExists, message)
    }
}

/// What parsing an enum from its name fails with: the string names none of
/// the enum's values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[error("unknown enumeration value")]
pub struct ParseEnumError;

/// Formats a full diagnostic on native targets and emits a compact static
/// message on `wasm32`, omitting verbose prose and `core::fmt` formatting glue
/// from browser builds while preserving native error messages verbatim.
#[cfg(not(target_family = "wasm"))]
macro_rules! diag {
    ($short:literal, $($arg:tt)+) => {
        ::std::format!($($arg)+)
    };
}

#[cfg(target_family = "wasm")]
macro_rules! diag {
    ($short:literal, $($arg:tt)+) => {
        $short
    };
}

/// Like [`diag!`], always producing an owned `String` when required by a
/// `Result<_, String>` or `Vec<String>` signature.
#[cfg(not(target_family = "wasm"))]
macro_rules! diag_owned {
    ($short:literal, $($arg:tt)+) => {
        ::std::format!($($arg)+)
    };
}

#[cfg(target_family = "wasm")]
macro_rules! diag_owned {
    ($short:literal, $($arg:tt)+) => {
        ::std::string::String::from($short)
    };
}

/// Returns the full static diagnostic on native targets and a compact static
/// message on `wasm32`.
#[cfg(not(target_family = "wasm"))]
macro_rules! diag_str {
    ($short:literal, $full:expr) => {
        $full
    };
}

#[cfg(target_family = "wasm")]
macro_rules! diag_str {
    ($short:literal, $full:expr) => {
        $short
    };
}

pub(crate) use diag;
pub(crate) use diag_owned;
pub(crate) use diag_str;
