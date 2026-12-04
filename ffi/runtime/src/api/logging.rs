//! Log messages from the library.

use crate::{ffi, logging};

/// The severity of a log message.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum LogSeverity {
    Info = 1,
    Warning = 2,
    Error = 3,
}

/// A set of log severities.
#[ffi::flags(of = LogSeverity, offset = 0, constants(
    /// The severities logged on a background thread until
    /// [`set_async_severity_mask`] changes them.
    DEFAULT = [Info, Warning],
    ALL = [Info, Warning, Error],
))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LogSeverities(u32);

/// The part of the library that logged a message.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum LogEvent {
    General = 0,
    Setup = 1,
    ParseStyle = 3,
    ParseTile = 4,
    Render = 5,
    Style = 6,
    Database = 7,
    HttpRequest = 8,
    Sprite = 9,
    Image = 10,
    GraphicsBackend = 11,
    Crash = 14,
    Glyph = 15,
    Timing = 16,
}

/// Receives a log message.
///
/// # Threads
///
/// Runs on the thread that logged the message, or on a background thread for
/// the severities that [`set_async_severity_mask`] selects. The callback can't
/// call the library.
///
/// # Lifetimes
///
/// `message` stays valid until the callback returns.
#[ffi::callback(reentrant = false, stream(capacity = 1024, overflow = drop_oldest))]
pub trait LogCallback: Send + Sync {
    /// Takes a message: its severity, event, code (`-1` for none) and text.
    fn log(&self, severity: LogSeverity, event: LogEvent, code: i64, message: &str);
}

/// A log callback, for [`set_callback`].
#[ffi::registration]
pub struct LogHandler {
    pub callback: Box<dyn LogCallback>,
    /// The severities that also go to the platform's log, as they do without a
    /// callback. 0 sends none. A message of these severities goes to the
    /// platform's log even when the handler's queue can't accept it.
    pub platform_severities: LogSeverities,
}

/// Sends the log messages of every runtime in the process to a callback.
///
/// The callback replaces the one set before.
#[ffi::export]
#[ffi(c_name = "log_set_callback")]
pub fn set_callback(handler: LogHandler) {
    let replaced = logging::set_handler(handler.callback, handler.platform_severities);
    // After the bridge's lock is released, which a callback's drop could need.
    drop(replaced);
}

/// Sends log messages to the platform's log again, instead of a callback.
#[ffi::export]
#[ffi(c_name = "log_clear_callback")]
pub fn clear_callback() {
    let removed = logging::clear_handler();
    // After the bridge's lock is released, which a callback's drop could need.
    drop(removed);
}

/// Selects the severities that the library logs on a background thread.
///
/// The library logs other severities on the thread that logged them. `mask`
/// applies to every runtime in the process.
#[ffi::export]
#[ffi(c_name = "log_set_async_severity_mask")]
pub fn set_async_severity_mask(mask: LogSeverities) {
    logging::set_async_severities(mask);
}
