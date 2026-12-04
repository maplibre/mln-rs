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
#[ffi::callback(reentrant = false, stream(capacity = 1024, overflow = drop_oldest, item = LogMessage))]
pub trait LogCallback: Send + Sync {
    /// A message: its severity, event, code, or none when the event has
    /// none, and text.
    fn log(&self, severity: LogSeverity, event: LogEvent, code: Option<i64>, message: &str);
}

/// A log message, as a [`LogCallback`]'s stream yields it.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogMessage {
    /// How severe the message is.
    pub severity: LogSeverity,
    /// The event that the message reports.
    pub event: LogEvent,
    /// The event's code, or none when the event has none.
    #[ffi(bit = 0)]
    pub code: Option<i64>,
    /// The message's text.
    pub message: String,
}

/// A log handler, for [`set_callback`].
#[ffi::registration(revoke = clear_callback)]
pub struct LogHandler {
    pub callback: Box<dyn LogCallback>,
    /// The severities whose messages also go to the platform's log, as every
    /// message does while no handler is set. They reach the platform's log
    /// even when the handler never receives them. An empty set sends the
    /// handler's messages nowhere else.
    pub platform_severities: LogSeverities,
}

/// Sends the log messages of every runtime in the process to a handler.
///
/// The handler replaces the one set before.
#[ffi::export]
#[ffi(c_name = "log_set_callback", stream = "messages")]
pub fn set_callback(handler: LogHandler) {
    let replaced = logging::set_handler(handler.callback, handler.platform_severities);
    // After the bridge's lock is released, which a callback's drop could need.
    drop(replaced);
}

/// Sends log messages to the platform's log again, instead of to a handler.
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
