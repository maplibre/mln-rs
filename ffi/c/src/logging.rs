//! `logging.h`: the process's log records, sent to a host's callback.
//!
//! The FFI runtime's log bridge (`mln_ffi_runtime::logging`) routes the
//! library's events; this module hands its records to the C callback, as the
//! `MLN_LOG_*` values of their severities and events.

use mln_ffi_runtime::logging::{self as bridge, LogEvent, LogHandler, LogSeverities, LogSeverity};

use crate::abi::{self, Fields};
use crate::buffer::LentText;
use crate::callback::Registration;
use crate::error::Error;
use crate::export::ForbidReentry;
use crate::generated::abi::KNOWN_LOG_SEVERITY_FLAGS;
use crate::generated::types::{
    MLN_LOG_EVENT_CRASH, MLN_LOG_EVENT_DATABASE, MLN_LOG_EVENT_GENERAL, MLN_LOG_EVENT_GLYPH,
    MLN_LOG_EVENT_GRAPHICS_BACKEND, MLN_LOG_EVENT_HTTP_REQUEST, MLN_LOG_EVENT_IMAGE, MLN_LOG_EVENT_PARSE_STYLE,
    MLN_LOG_EVENT_PARSE_TILE, MLN_LOG_EVENT_RENDER, MLN_LOG_EVENT_SETUP, MLN_LOG_EVENT_SPRITE, MLN_LOG_EVENT_STYLE,
    MLN_LOG_EVENT_TIMING, MLN_LOG_SEVERITY_ERROR, MLN_LOG_SEVERITY_FLAG_ERROR, MLN_LOG_SEVERITY_FLAG_INFO,
    MLN_LOG_SEVERITY_FLAG_WARNING, MLN_LOG_SEVERITY_INFO, MLN_LOG_SEVERITY_WARNING, mln_buffer_view, mln_diagnostic,
    mln_log_event, mln_log_handler, mln_log_severity, mln_log_severity_flags, mln_status,
};

/// A log callback can't call the library: the record's thread may hold the
/// log bridge's lock.
const REENTRY: &str = "the C API cannot be called from a log callback, wake, or release";

type Callback = unsafe extern "C" fn(*mut core::ffi::c_void, mln_log_severity, mln_log_event, i64, mln_buffer_view);

/// The header's value for a severity.
fn abi_severity(severity: LogSeverity) -> mln_log_severity {
    match severity {
        LogSeverity::Info => MLN_LOG_SEVERITY_INFO,
        LogSeverity::Warning => MLN_LOG_SEVERITY_WARNING,
        LogSeverity::Error => MLN_LOG_SEVERITY_ERROR,
    }
}

/// The header's value for an event.
fn abi_event(event: LogEvent) -> mln_log_event {
    match event {
        LogEvent::General => MLN_LOG_EVENT_GENERAL,
        LogEvent::Setup => MLN_LOG_EVENT_SETUP,
        LogEvent::ParseStyle => MLN_LOG_EVENT_PARSE_STYLE,
        LogEvent::ParseTile => MLN_LOG_EVENT_PARSE_TILE,
        LogEvent::Render => MLN_LOG_EVENT_RENDER,
        LogEvent::Style => MLN_LOG_EVENT_STYLE,
        LogEvent::Database => MLN_LOG_EVENT_DATABASE,
        LogEvent::HttpRequest => MLN_LOG_EVENT_HTTP_REQUEST,
        LogEvent::Sprite => MLN_LOG_EVENT_SPRITE,
        LogEvent::Image => MLN_LOG_EVENT_IMAGE,
        LogEvent::GraphicsBackend => MLN_LOG_EVENT_GRAPHICS_BACKEND,
        LogEvent::Crash => MLN_LOG_EVENT_CRASH,
        LogEvent::Glyph => MLN_LOG_EVENT_GLYPH,
        LogEvent::Timing => MLN_LOG_EVENT_TIMING,
    }
}

/// The severities of a mask of `MLN_LOG_SEVERITY_FLAG_*` bits.
fn severities(mask: mln_log_severity_flags) -> LogSeverities {
    [
        (MLN_LOG_SEVERITY_FLAG_INFO, LogSeverity::Info),
        (MLN_LOG_SEVERITY_FLAG_WARNING, LogSeverity::Warning),
        (MLN_LOG_SEVERITY_FLAG_ERROR, LogSeverity::Error),
    ]
    .into_iter()
    .filter_map(|(flag, severity)| (mask & flag != 0).then_some(severity))
    .collect()
}

/// A host's log callback, its user data and its queue.
struct CLogHandler {
    callback: Callback,
    registration: Registration,
}

impl LogHandler for CLogHandler {
    fn log(&self, severity: LogSeverity, event: LogEvent, code: i64, message: &str) {
        let callback = self.callback;
        let _forbid = ForbidReentry::enter(REENTRY);
        let message = LentText::new(message);
        let (severity, event) = (abi_severity(severity), abi_event(event));
        // A record that the handler's released queue refuses is dropped.
        let _ = self.registration.deliver(move |user_data| {
            // SAFETY: the host's callback, with its user data and a message
            // that lives until it returns.
            unsafe { callback(user_data.get(), severity, event, code, message.view()) };
        });
    }
}

/// Releases a handler that the bridge no longer calls as a log callback's
/// release runs: unable to call the library.
fn release(previous: Option<Box<dyn LogHandler>>) {
    let _forbid = ForbidReentry::enter(REENTRY);
    drop(previous);
}

/// `mln_log_set_callback()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_log_set_callback(
    handler: *const mln_log_handler,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        if handler.is_null() {
            return Err(Error::invalid_argument("log handler must not be null"));
        }
        // SAFETY: the caller's contract.
        let handler = unsafe { abi::read_sized(handler) }?;
        Fields::new(handler.platform_severities, KNOWN_LOG_SEVERITY_FLAGS, "log handler platform_severities")?;
        let Some(callback) = handler.callback else {
            return Err(Error::invalid_argument("log handler requires a callback"));
        };
        let registration =
            Registration::new("log handler", true, handler.user_data, handler.release_user_data, handler.queue)?;
        registration.accept();
        let platform = severities(handler.platform_severities);
        release(bridge::set_handler(Box::new(CLogHandler { callback, registration }), platform));
        Ok(())
    })
}

/// `mln_log_clear_callback()`.
///
/// # Safety
///
/// `out_diagnostic` is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_log_clear_callback(out_diagnostic: *mut mln_diagnostic) -> mln_status {
    export!(out_diagnostic, {
        release(bridge::clear_handler());
        Ok(())
    })
}

/// `mln_log_set_async_severity_mask()`.
///
/// # Safety
///
/// `out_diagnostic` is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_log_set_async_severity_mask(
    mask: mln_log_severity_flags,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        Fields::new(mask, KNOWN_LOG_SEVERITY_FLAGS, "log async severity mask")?;
        bridge::set_async_severities(severities(mask));
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use core::ffi::c_void;
    use std::sync::Arc;
    use std::thread::ThreadId;

    use parking_lot::{Mutex, MutexGuard};

    use super::*;
    use crate::generated::types::{
        MLN_LOG_EVENT_ANDROID, MLN_LOG_EVENT_JNI, MLN_LOG_EVENT_SHADER, MLN_LOG_SEVERITY_FLAG_ALL,
        MLN_LOG_SEVERITY_FLAG_DEFAULT, MLN_STATUS_OK,
    };
    use crate::gpu_device::{mln_gpu_device_create, mln_gpu_device_release};

    const NULL_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    /// The log state is the process's, so its tests take turns, and each
    /// restores the defaults when it ends.
    pub(crate) struct LogState(#[expect(dead_code, reason = "held for its lifetime")] MutexGuard<'static, ()>);

    impl LogState {
        pub(crate) fn take() -> Self {
            static TURN: Mutex<()> = Mutex::new(());
            Self(TURN.lock())
        }
    }

    impl Drop for LogState {
        fn drop(&mut self) {
            // SAFETY: null diagnostics.
            unsafe {
                mln_log_clear_callback(NULL_DIAGNOSTIC);
                mln_log_set_async_severity_mask(MLN_LOG_SEVERITY_FLAG_DEFAULT, NULL_DIAGNOSTIC);
            }
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct Seen {
        pub(crate) severity: mln_log_severity,
        pub(crate) event: mln_log_event,
        pub(crate) code: i64,
        pub(crate) message: String,
        pub(crate) thread: ThreadId,
    }

    /// What a handler saw: the records with this test's marker.
    #[derive(Default)]
    pub(crate) struct Probe {
        marker: String,
        records: Mutex<Vec<Seen>>,
    }

    impl Probe {
        pub(crate) fn new(marker: &str) -> Arc<Self> {
            Arc::new(Self { marker: marker.to_owned(), ..Self::default() })
        }

        pub(crate) fn records(&self) -> Vec<Seen> {
            self.records.lock().clone()
        }
    }

    unsafe extern "C" fn record(
        user_data: *mut c_void,
        severity: mln_log_severity,
        event: mln_log_event,
        code: i64,
        message: mln_buffer_view,
    ) {
        // SAFETY: every test's user data is a `Probe` from `handler`.
        let probe = unsafe { &*user_data.cast::<Probe>() };
        // SAFETY: the library's message lives until the callback returns.
        let bytes = unsafe { core::slice::from_raw_parts(message.data.cast::<u8>(), message.size) };
        let message = String::from_utf8_lossy(bytes).into_owned();
        if message.contains(&probe.marker) {
            let thread = std::thread::current().id();
            probe.records.lock().push(Seen { severity, event, code, message, thread });
        }
    }

    unsafe extern "C" fn release(user_data: *mut c_void) {
        // SAFETY: the `Arc` that `handler` leaked, released once.
        drop(unsafe { Arc::from_raw(user_data.cast_const().cast::<Probe>()) });
    }

    /// A handler that records into `probe` on the logging thread.
    pub(crate) fn handler(probe: &Arc<Probe>) -> mln_log_handler {
        mln_log_handler {
            size: size_of::<mln_log_handler>() as u32,
            callback: Some(record),
            user_data: Arc::into_raw(Arc::clone(probe)).cast_mut().cast(),
            release_user_data: Some(release),
            queue: 0,
            platform_severities: 0,
        }
    }

    pub(crate) fn set(handler: &mln_log_handler) -> mln_status {
        // SAFETY: a local handler and a null diagnostic.
        unsafe { mln_log_set_callback(handler, NULL_DIAGNOSTIC) }
    }

    pub(crate) fn set_async(mask: mln_log_severity_flags) -> mln_status {
        // SAFETY: a null diagnostic.
        unsafe { mln_log_set_async_severity_mask(mask, NULL_DIAGNOSTIC) }
    }

    #[test]
    fn severities_events_and_flags_have_their_header_values() {
        let severities_table = [
            (LogSeverity::Info, MLN_LOG_SEVERITY_INFO, MLN_LOG_SEVERITY_FLAG_INFO),
            (LogSeverity::Warning, MLN_LOG_SEVERITY_WARNING, MLN_LOG_SEVERITY_FLAG_WARNING),
            (LogSeverity::Error, MLN_LOG_SEVERITY_ERROR, MLN_LOG_SEVERITY_FLAG_ERROR),
        ];
        for (severity, value, flag) in severities_table {
            assert_eq!(abi_severity(severity), value);
            assert_eq!(severities(flag), LogSeverities::of(severity));
        }
        assert_eq!(severities(0), LogSeverities::NONE);
        assert_eq!(severities(MLN_LOG_SEVERITY_FLAG_DEFAULT), LogSeverities::DEFAULT);
        assert_eq!(severities(MLN_LOG_SEVERITY_FLAG_ALL), LogSeverities::ALL);
        let events = [
            (LogEvent::General, MLN_LOG_EVENT_GENERAL),
            (LogEvent::Setup, MLN_LOG_EVENT_SETUP),
            (LogEvent::ParseStyle, MLN_LOG_EVENT_PARSE_STYLE),
            (LogEvent::ParseTile, MLN_LOG_EVENT_PARSE_TILE),
            (LogEvent::Render, MLN_LOG_EVENT_RENDER),
            (LogEvent::Style, MLN_LOG_EVENT_STYLE),
            (LogEvent::Database, MLN_LOG_EVENT_DATABASE),
            (LogEvent::HttpRequest, MLN_LOG_EVENT_HTTP_REQUEST),
            (LogEvent::Sprite, MLN_LOG_EVENT_SPRITE),
            (LogEvent::Image, MLN_LOG_EVENT_IMAGE),
            (LogEvent::GraphicsBackend, MLN_LOG_EVENT_GRAPHICS_BACKEND),
            (LogEvent::Crash, MLN_LOG_EVENT_CRASH),
            (LogEvent::Glyph, MLN_LOG_EVENT_GLYPH),
            (LogEvent::Timing, MLN_LOG_EVENT_TIMING),
        ];
        for (event, value) in events {
            assert_eq!(abi_event(event), value);
        }
        // The header's other events are ones the library doesn't log.
        let unused = [MLN_LOG_EVENT_SHADER, MLN_LOG_EVENT_JNI, MLN_LOG_EVENT_ANDROID];
        assert!(events.iter().all(|(_, value)| !unused.contains(value)));
    }

    #[test]
    fn log_records_arrive_under_the_event_their_target_names() {
        let _state = LogState::take();
        assert_eq!(set_async(0), MLN_STATUS_OK);
        let probe = Probe::new("bridge");
        assert_eq!(set(&handler(&probe)), MLN_STATUS_OK);
        tracing::info!(target: "mln_gl::render", "bridge: render");
        tracing::error!(target: "mln_gl::graphics_backend", kind = "backend", "bridge");
        tracing::warn!(target: "mln_style::parse_style", "bridge: style");
        tracing::error!(target: "mln_engine::database", code = 11, "bridge: database");
        tracing::info!(target: "mln_gl::gpu", "bridge: general");
        tracing_log::log::warn!(target: "wgpu_hal::vulkan::instance", "bridge: wgpu");
        tracing_log::log::info!(target: "wgpu_core::device", "bridge: wgpu info");
        tracing::error!(target: "other", "bridge: other");
        let here = std::thread::current().id();
        let records: Vec<_> = probe
            .records()
            .into_iter()
            .filter(|seen| seen.thread == here)
            .map(|seen| (seen.severity, seen.event, seen.code, seen.message))
            .collect();
        assert_eq!(
            records,
            [
                (MLN_LOG_SEVERITY_INFO, MLN_LOG_EVENT_RENDER, -1, "bridge: render".to_owned()),
                (MLN_LOG_SEVERITY_ERROR, MLN_LOG_EVENT_GRAPHICS_BACKEND, -1, "bridge kind=backend".to_owned()),
                (MLN_LOG_SEVERITY_WARNING, MLN_LOG_EVENT_PARSE_STYLE, -1, "bridge: style".to_owned()),
                (MLN_LOG_SEVERITY_ERROR, MLN_LOG_EVENT_DATABASE, 11, "bridge: database".to_owned()),
                (MLN_LOG_SEVERITY_INFO, MLN_LOG_EVENT_GENERAL, -1, "bridge: general".to_owned()),
                (MLN_LOG_SEVERITY_WARNING, MLN_LOG_EVENT_GRAPHICS_BACKEND, -1, "bridge: wgpu".to_owned()),
                (MLN_LOG_SEVERITY_ERROR, MLN_LOG_EVENT_GENERAL, -1, "bridge: other".to_owned()),
            ]
        );
    }

    #[test]
    fn a_library_device_logs_the_gpu_it_is_on() {
        let _state = LogState::take();
        assert_eq!(set_async(0), MLN_STATUS_OK);
        let probe = Probe::new("graphics device uses ");
        assert_eq!(set(&handler(&probe)), MLN_STATUS_OK);
        let mut device = 0;
        // SAFETY: null options, a local handle and a null diagnostic.
        if unsafe { mln_gpu_device_create(core::ptr::null(), &raw mut device, NULL_DIAGNOSTIC) } != MLN_STATUS_OK {
            eprintln!("skipped: no GPU device");
            return;
        }
        mln_gpu_device_release(device);
        // Other tests' devices log on their own threads.
        let here = std::thread::current().id();
        let records: Vec<_> = probe.records().into_iter().filter(|seen| seen.thread == here).collect();
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(
            (records[0].severity, records[0].event, records[0].code),
            (MLN_LOG_SEVERITY_INFO, MLN_LOG_EVENT_RENDER, -1)
        );
    }
}
