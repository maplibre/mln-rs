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

/// A log callback, for [`set_callback`].
#[ffi::registration]
pub struct LogHandler {
    pub callback: Box<dyn LogCallback>,
    /// The severities that also go to the platform's log; none sends
    /// [`LogSeverities::ALL`] nowhere else.
    pub platform_severities: LogSeverities,
}

/// Sends log messages to a callback.
///
/// # Errors
///
/// - [`ErrorKind::InvalidArgument`] when `handler`'s severities name unknown
///   bits.
#[ffi::export]
#[ffi(name = "log_set_callback")]
pub fn set_callback(handler: LogHandler) -> Result<(), Error> {
    #[cfg(target_os = "android")]
    android_only();
    Ok(())
}

/// Not part of the surface.
pub fn helper() {}
