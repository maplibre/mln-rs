//! Log messages from the library.

use crate::ffi;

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
    /// Info and warning: the severities logged on a background thread until a
    /// host selects others.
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
