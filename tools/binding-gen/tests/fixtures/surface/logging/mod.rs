//! Log messages from the library.

use crate::ffi;

/// The severity of a log message.
#[ffi::enumeration]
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
pub struct LogSeverities(u32);

/// Receives a log message.
///
/// # Threads
///
/// Runs on the thread that logged the message.
///
/// # Lifetimes
///
/// `message` stays valid until the callback returns.
#[ffi::callback(reentrant = false, stream(capacity = 1024, overflow = drop_oldest))]
pub trait LogCallback: Send + Sync {
    fn log(&self, severity: LogSeverity, code: i64, message: &str);
}

mod handler;

#[cfg(test)]
mod tests;
