use super::{LogCallback, LogSeverities, LogSeverity};
use crate::api::runtime::Runtime;
use crate::ffi;
use crate::vocab::Error;

/// A log handler, for [`set_callback`].
#[ffi::registration(revoke = reset)]
pub struct LogHandler {
    pub callback: Box<dyn LogCallback>,
    /// The severities that also go to the platform's log; none sends
    /// [`LogSeverities::ALL`] nowhere else.
    pub platform_severities: LogSeverities,
}

/// Sends log messages to a handler.
///
/// # Errors
///
/// - [`ErrorKind::InvalidArgument`] when [`LogHandler::platform_severities`]
///   names unknown bits.
#[ffi::export]
#[ffi(c_name = "log_set_callback", stream = "messages")]
pub fn set_callback(handler: LogHandler) -> Result<(), Error> {
    #[cfg(target_os = "android")]
    android_only();
    drop(handler);
    Ok(())
}

#[cfg(target_os = "android")]
fn android_only() {}

/// Stops logging; [`reset`] is this one, and [`runtime::reset`] another.
#[ffi::export]
pub fn reset() {}

/// Not part of the surface.
pub fn helper() {}

#[ffi::export]
impl Runtime {
    /// Sets the least [severity](LogSeverity) that the runtime's maps log.
    pub fn set_log_severity(&self, severity: LogSeverity) -> Result<(), Error> {
        let _ = (self, severity);
        Ok(())
    }
}
