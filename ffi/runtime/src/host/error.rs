//! Maps [`mln_style::error::Error`] to the C API's `mln_status` codes.

use std::borrow::Cow;

use mln_style::error::ErrorKind;

use crate::host::types::{
    MLN_STATUS_ALREADY_EXISTS, MLN_STATUS_BUSY, MLN_STATUS_CANCELLED, MLN_STATUS_INVALID_ARGUMENT,
    MLN_STATUS_INVALID_STATE, MLN_STATUS_NATIVE_ERROR, MLN_STATUS_NOT_FOUND, MLN_STATUS_TARGET_LOST,
    MLN_STATUS_UNSUPPORTED, MLN_STATUS_WRONG_THREAD, mln_status,
};

/// The `mln_status` that reports a failure of `kind`, never `MLN_STATUS_OK`.
#[must_use]
pub(crate) const fn status(kind: ErrorKind) -> mln_status {
    match kind {
        ErrorKind::InvalidArgument => MLN_STATUS_INVALID_ARGUMENT,
        ErrorKind::InvalidState => MLN_STATUS_INVALID_STATE,
        ErrorKind::WrongThread => MLN_STATUS_WRONG_THREAD,
        ErrorKind::Unsupported => MLN_STATUS_UNSUPPORTED,
        ErrorKind::Failed => MLN_STATUS_NATIVE_ERROR,
        ErrorKind::Cancelled => MLN_STATUS_CANCELLED,
        ErrorKind::Busy => MLN_STATUS_BUSY,
        ErrorKind::TargetLost => MLN_STATUS_TARGET_LOST,
        ErrorKind::NotFound => MLN_STATUS_NOT_FOUND,
        ErrorKind::AlreadyExists => MLN_STATUS_ALREADY_EXISTS,
    }
}

/// A failure: a transparent wrapper around the boxed [`mln_style::error::Error`]
/// so `Result<(), Error>` stays one pointer wide across the runtime.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
#[repr(transparent)]
pub struct Error(pub mln_style::error::Error);

impl Error {
    #[cold]
    pub(crate) fn new(kind: ErrorKind, message: impl Into<Cow<'static, str>>) -> Self {
        Self(mln_style::error::Error::new(kind, message))
    }

    #[cold]
    pub fn invalid_argument(message: impl Into<Cow<'static, str>>) -> Self {
        Self(mln_style::error::Error::invalid_argument(message))
    }

    #[cold]
    pub(crate) fn invalid_state(message: impl Into<Cow<'static, str>>) -> Self {
        Self(mln_style::error::Error::invalid_state(message))
    }

    #[cold]
    pub(crate) fn failed(message: impl Into<Cow<'static, str>>) -> Self {
        Self(mln_style::error::Error::failed(message))
    }

    #[cold]
    pub(crate) fn wrong_thread(message: impl Into<Cow<'static, str>>) -> Self {
        Self(mln_style::error::Error::wrong_thread(message))
    }

    /// What went wrong.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.0.kind()
    }

    /// The status, never `MLN_STATUS_OK`.
    #[must_use]
    pub fn status(&self) -> mln_status {
        status(self.0.kind())
    }

    #[must_use]
    pub fn message(&self) -> &str {
        self.0.message()
    }

    #[must_use]
    pub fn into_message(self) -> String {
        self.0.into_message()
    }
}

impl From<mln_style::error::Error> for Error {
    fn from(error: mln_style::error::Error) -> Self {
        Self(error)
    }
}

impl From<mln_gfx::Error> for Error {
    #[cold]
    fn from(error: mln_gfx::Error) -> Self {
        let kind = match error.kind() {
            mln_gfx::ErrorKind::InvalidArgument => ErrorKind::InvalidArgument,
            mln_gfx::ErrorKind::InvalidState => ErrorKind::InvalidState,
            mln_gfx::ErrorKind::Unsupported => ErrorKind::Unsupported,
            mln_gfx::ErrorKind::Failed => ErrorKind::Failed,
            mln_gfx::ErrorKind::NotFound => ErrorKind::NotFound,
        };
        Self::new(kind, error.into_message())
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
            (ErrorKind::WrongThread, MLN_STATUS_WRONG_THREAD),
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
