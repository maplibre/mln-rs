//! Log messages from the library.

use crate::ffi;

/// The severity of a log message.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum LogSeverity {
    Info = 1,
    Warning = 2,
    Error = 3,
}

/// A set of [`LogSeverity`] values.
#[ffi::flags(of = LogSeverity, offset = 0, constants(
    /// The severities that [`set_callback`] logs on a background thread.
    DEFAULT = [Info, Warning],
    ALL = [Info, Warning, Error],
))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogSeverities(u32);

/// The most messages that wait for a [`LogCallback`].
#[ffi::constant]
pub const MAX_QUEUED_MESSAGES: u32 = 1024;

/// Receives a log message, of the [`MAX_QUEUED_MESSAGES`] that wait.
///
/// # Threads
///
/// Runs on the thread that logged the message.
#[ffi::callback(reentrant = false, stream(capacity = 1024, overflow = drop_oldest, item = LogMessage))]
pub trait LogCallback: Send + Sync {
    fn log(&self, severity: LogSeverity, code: Option<i64>, message: &str);
}

/// A log message, as a [`LogCallback`]'s stream yields it.
#[ffi::record]
pub struct LogMessage {
    /// How severe the message is.
    pub severity: LogSeverity,
    /// The code of the event that the message reports, if it has one.
    #[ffi(bit = 0)]
    pub code: Option<i64>,
    pub message: String,
}

mod handler;

pub use handler::*;

#[cfg(test)]
mod tests;
