//! `logging.h`'s tests. Its functions are the binding surface's
//! (`mln_ffi_runtime::api::logging`), whose exports tools/binding-gen
//! generates in `crate::exports::logging`.

#[cfg(test)]
pub(crate) mod tests {
    use core::ffi::c_void;
    use std::sync::Arc;
    use std::thread::ThreadId;

    use mln_ffi_runtime::api::logging::{LogEvent, LogSeverities, LogSeverity};
    use mln_ffi_runtime::vocab::Enumeration;
    use parking_lot::{Mutex, MutexGuard};

    use crate::exports::gpu_device::mln_gpu_device_release;
    use crate::exports::logging::{mln_log_clear_callback, mln_log_set_async_severity_mask, mln_log_set_callback};
    use crate::generated::types::{
        MLN_LOG_EVENT_CRASH, MLN_LOG_EVENT_DATABASE, MLN_LOG_EVENT_GENERAL, MLN_LOG_EVENT_GLYPH,
        MLN_LOG_EVENT_GRAPHICS_BACKEND, MLN_LOG_EVENT_HTTP_REQUEST, MLN_LOG_EVENT_IMAGE, MLN_LOG_EVENT_PARSE_STYLE,
        MLN_LOG_EVENT_PARSE_TILE, MLN_LOG_EVENT_RENDER, MLN_LOG_EVENT_SETUP, MLN_LOG_EVENT_SPRITE, MLN_LOG_EVENT_STYLE,
        MLN_LOG_EVENT_TIMING, MLN_LOG_SEVERITY_ERROR, MLN_LOG_SEVERITY_FLAG_ALL, MLN_LOG_SEVERITY_FLAG_DEFAULT,
        MLN_LOG_SEVERITY_FLAG_ERROR, MLN_LOG_SEVERITY_FLAG_INFO, MLN_LOG_SEVERITY_FLAG_WARNING, MLN_LOG_SEVERITY_INFO,
        MLN_LOG_SEVERITY_WARNING, MLN_STATUS_OK, mln_buffer_view, mln_diagnostic, mln_log_event, mln_log_handler,
        mln_log_severity, mln_log_severity_flags, mln_status,
    };
    use crate::gpu_device::mln_gpu_device_create;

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
        pub(crate) code: Option<i64>,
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
        code: *const i64,
        message: mln_buffer_view,
    ) {
        // SAFETY: every test's user data is a `Probe` from `handler`.
        let probe = unsafe { &*user_data.cast::<Probe>() };
        // SAFETY: the library's code, if any, lives until the callback returns.
        let code = unsafe { code.as_ref() }.copied();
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
            assert_eq!(severity.value(), value);
            assert_eq!(LogSeverities::of(severity).bits(), flag);
        }
        assert_eq!(LogSeverities::DEFAULT.bits(), MLN_LOG_SEVERITY_FLAG_DEFAULT);
        assert_eq!(LogSeverities::ALL.bits(), MLN_LOG_SEVERITY_FLAG_ALL);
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
            assert_eq!(event.value(), value);
        }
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
                (MLN_LOG_SEVERITY_INFO, MLN_LOG_EVENT_RENDER, None, "bridge: render".to_owned()),
                (MLN_LOG_SEVERITY_ERROR, MLN_LOG_EVENT_GRAPHICS_BACKEND, None, "bridge kind=backend".to_owned()),
                (MLN_LOG_SEVERITY_WARNING, MLN_LOG_EVENT_PARSE_STYLE, None, "bridge: style".to_owned()),
                (MLN_LOG_SEVERITY_ERROR, MLN_LOG_EVENT_DATABASE, Some(11), "bridge: database".to_owned()),
                (MLN_LOG_SEVERITY_INFO, MLN_LOG_EVENT_GENERAL, None, "bridge: general".to_owned()),
                (MLN_LOG_SEVERITY_WARNING, MLN_LOG_EVENT_GRAPHICS_BACKEND, None, "bridge: wgpu".to_owned()),
                (MLN_LOG_SEVERITY_ERROR, MLN_LOG_EVENT_GENERAL, None, "bridge: other".to_owned()),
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
            (MLN_LOG_SEVERITY_INFO, MLN_LOG_EVENT_RENDER, None)
        );
    }
}
