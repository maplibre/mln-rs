//! Forward tracing events to the host that subscribed when the event was
//! logged. A record holds its subscription until publication, including when
//! delivered on the native log thread. Unhandled records go to the platform.
//!
//! A library crate names an event's kind in its target, as
//! `<crate>::<event>`: `mln_style::parse_style` is
//! `LogEvent::ParseStyle` (see [`EVENTS`]). Other targets are general,
//! but wgpu's and naga's, which are about the graphics API. An event's `code`
//! field, such as an SQLite result code, is its code. The message the host
//! receives is the event's message followed by each other field as
//! ` name=value`.

use core::cell::Cell;
use core::fmt;
use std::sync::{Arc, Once, mpsc};

use mln_rpc::api::events::{LogEvent, LogOptions, LogRecord, LogSeverities, LogSeverity, Notice};
use parking_lot::{Mutex, RwLock};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record as SpanRecord};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_log::NormalizeEvent;

use crate::host::export::ForbidReentry;
use crate::host::mailbox::Host;

struct Handler {
    host: Host,
    options: LogOptions,
}

impl Handler {
    fn publish(&self, notice: &Notice) {
        // The logging thread may hold a renderer lock. A host can drain the
        // message immediately, but must schedule other calls for later.
        let _forbid = ForbidReentry::enter("only mailbox drains are allowed from a log wake", true);
        let previous = IN_CALLBACK.replace(true);
        self.host.notify(notice);
        IN_CALLBACK.set(previous);
    }
}

impl Drop for Handler {
    fn drop(&mut self) {
        self.publish(&Notice::LogsReleased(self.options.subscription));
    }
}

/// The host's handler, which each record takes when it is logged and keeps
/// until it is delivered. The lock is held only to read or replace it, never
/// during a call.
static HANDLER: RwLock<Option<Arc<Handler>>> = RwLock::new(None);

/// The handler that records logged now go to.
fn current() -> Option<Arc<Handler>> {
    HANDLER.read().clone()
}

thread_local! {
    /// Whether this thread is in a log wake, where a record that the
    /// host's code logs goes to the platform's log instead.
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
}

/// The events that the library's targets name: each target's name for it,
/// its value, and its name in the platform's log.
const EVENTS: [(&str, LogEvent, &str); 14] = [
    ("general", LogEvent::General, "General"),
    ("setup", LogEvent::Setup, "Setup"),
    ("parse_style", LogEvent::ParseStyle, "ParseStyle"),
    ("parse_tile", LogEvent::ParseTile, "ParseTile"),
    ("render", LogEvent::Render, "Render"),
    ("style", LogEvent::Style, "Style"),
    ("database", LogEvent::Database, "Database"),
    ("http_request", LogEvent::HttpRequest, "HttpRequest"),
    ("sprite", LogEvent::Sprite, "Sprite"),
    ("image", LogEvent::Image, "Image"),
    ("graphics_backend", LogEvent::GraphicsBackend, "GraphicsBackend"),
    ("crash", LogEvent::Crash, "Crash"),
    ("glyph", LogEvent::Glyph, "Glyph"),
    ("timing", LogEvent::Timing, "Timing"),
];

struct Record {
    handler: Arc<Handler>,
    log: LogRecord,
}

impl Record {
    fn deliver(self) {
        self.handler.publish(&Notice::Log(self.log));
    }
}

/// The severity of an event of `level`; debug events have none, and go to
/// the platform's log only.
fn severity(level: Level) -> Option<LogSeverity> {
    match level {
        Level::ERROR => Some(LogSeverity::Error),
        Level::WARN => Some(LogSeverity::Warning),
        Level::INFO => Some(LogSeverity::Info),
        Level::DEBUG | Level::TRACE => None,
    }
}

fn includes(levels: LogSeverities, severity: LogSeverity) -> bool {
    match severity {
        LogSeverity::Info => levels.info,
        LogSeverity::Warning => levels.warning,
        LogSeverity::Error => levels.error,
    }
}

/// The log thread's queue, once it has started.
static LOG_THREAD: Mutex<Option<mpsc::SyncSender<Record>>> = Mutex::new(None);

/// Sends `record` to the log thread, or returns it when the thread can't
/// start.
fn deliver_later(record: Record) -> Result<(), Record> {
    // The browser's instance has no other thread.
    if cfg!(target_family = "wasm") {
        return Err(record);
    }
    let mut thread = LOG_THREAD.lock();
    if thread.is_none() {
        let (sender, receiver) = mpsc::sync_channel::<Record>(1024);
        let started = mln_engine::exec::thread::spawn("mln-log", move || {
            for record in receiver {
                record.deliver();
            }
        });
        if started.is_err() {
            return Err(record);
        }
        *thread = Some(sender);
    }
    let Some(sender) = &*thread else { return Err(record) };
    let queued = sender.try_send(record);
    drop(thread);
    match queued {
        Ok(()) => Ok(()),
        Err(mpsc::TrySendError::Disconnected(record)) => Err(record),
        Err(mpsc::TrySendError::Full(record)) => {
            record.handler.publish(&Notice::Overflow(mln_rpc::api::events::NoticeOverflow { logs: 1, events: 0 }));
            Ok(())
        }
    }
}

/// Hands a record to the host's handler, if there is one, now or on the log
/// thread. Returns whether the record stays out of the platform's log.
fn forward(severity: LogSeverity, event: LogEvent, code: Option<i64>, message: &str) -> bool {
    if IN_CALLBACK.get() {
        return false;
    }
    let Some(handler) = current() else { return false };
    if !handler.host.is_open() {
        return false;
    }
    let platform = includes(handler.options.platform, severity);
    let asynchronous =
        handler.options.asynchronous.map_or(severity != LogSeverity::Error, |levels| includes(levels, severity));
    let log =
        LogRecord { subscription: handler.options.subscription, severity, event, code, message: message.to_owned() };
    let record = Record { handler, log };
    if asynchronous {
        if let Err(record) = deliver_later(record) {
            record.deliver();
        }
    } else {
        record.deliver();
    }
    !platform
}

/// Writes a record to the platform's log, stderr.
#[cfg_attr(not(test), expect(clippy::print_stderr, reason = "the platform log fallback writes to stderr"))]
fn platform_record(level: Level, event: &str, code: Option<i64>, message: &str) {
    eprintln!("{}", platform_line(level, event, code, message));
}

/// A record's line in the platform's log.
fn platform_line(level: Level, event: &str, code: Option<i64>, message: &str) -> String {
    let severity = match level {
        Level::ERROR => "ERROR",
        Level::WARN => "WARNING",
        Level::INFO => "INFO",
        Level::DEBUG | Level::TRACE => "DEBUG",
    };
    let thread = std::thread::current();
    let thread = thread.name().unwrap_or_default();
    let code = code.map_or_default(|code| format!("({code})"));
    let separator = if message.is_empty() { "" } else { ": " };
    format!("[{severity}] {{{thread}}}[{event}]{code}{separator}{message}")
}

/// The process's subscriber: it hands events to the host's handler, or to
/// the platform's log. It has no spans.
///
/// It takes the library's own events at every severity but debug, which it
/// prints in debug builds only, and other crates' warnings and errors: what
/// wgpu and naga log below that is detail about the graphics API that C hosts
/// haven't asked for.
struct Bridge;

/// The most detailed level of the library's own events.
const LIBRARY_LEVEL: Level = if cfg!(debug_assertions) { Level::DEBUG } else { Level::INFO };

impl Subscriber for Bridge {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        let floor = if library_crate(metadata.target()).is_some() { LIBRARY_LEVEL } else { Level::WARN };
        *metadata.level() <= floor
    }

    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        Some(LIBRARY_LEVEL.into())
    }

    fn event(&self, event: &Event<'_>) {
        // A `log` record's metadata names `log` as its target; the normalized
        // metadata has the record's own.
        let normalized = event.normalized_metadata();
        let metadata = normalized.as_ref().unwrap_or_else(|| event.metadata());
        if !self.enabled(metadata) {
            return;
        }
        let (kind, name) = self::event(metadata.target());
        let mut fields = EventFields::default();
        event.record(&mut fields);
        let level = *metadata.level();
        let (code, message) = fields.text();
        if severity(level).is_some_and(|severity| forward(severity, kind, code, &message)) {
            return;
        }
        platform_record(level, name, code, &message);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &SpanRecord<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// An event's message, which is the event's message and then each other field
/// as ` name=value`, and its `code` field.
///
/// The fields `tracing-log` adds to a `log` record's event, which are named
/// `log.`, are the record's metadata, and are left out.
#[derive(Default)]
struct EventFields {
    message: String,
    code: Option<i64>,
    /// The ` name=value` text of the fields other than the message and the
    /// code, in the order the event lists them.
    fields: String,
}

impl EventFields {
    /// The text that goes to the host's callback and the platform's log.
    fn text(mut self) -> (Option<i64>, String) {
        self.message.push_str(&self.fields);
        (self.code, self.message)
    }

    /// Adds `field` with `value`, as Display or Debug text.
    fn push(&mut self, field: &Field, value: impl fmt::Display) {
        use fmt::Write;
        let name = field.name();
        if name != "code" && !name.starts_with("log.") {
            let _ = write!(self.fields, " {name}={value}");
        }
    }
}

impl Visit for EventFields {
    fn record_i64(&mut self, field: &Field, value: i64) {
        if field.name() == "code" {
            self.code = Some(value);
        } else {
            self.push(field, value);
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "code" {
            self.code = Some(i64::try_from(value).unwrap_or(i64::MAX));
        } else {
            self.push(field, value);
        }
    }

    fn record_i128(&mut self, field: &Field, value: i128) {
        self.push(field, value);
    }

    fn record_u128(&mut self, field: &Field, value: u128) {
        self.push(field, value);
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.push(field, value);
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.push(field, value);
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            value.clone_into(&mut self.message);
        } else {
            self.push(field, value);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.push(field, format_args!("{value:?}"));
        }
    }
}

/// The rest of `target` after its crate's name, if the crate is one of the
/// library's.
fn library_crate(target: &str) -> Option<&str> {
    let (krate, rest) = target.split_once("::").unwrap_or((target, ""));
    krate.starts_with("mln_").then_some(rest)
}

/// The event kind that `target` names, and its name in the platform's log.
fn event(target: &str) -> (LogEvent, &'static str) {
    let name = match library_crate(target) {
        Some(event) => event,
        None if target.starts_with("wgpu") || target.starts_with("naga") => "graphics_backend",
        None => "general",
    };
    let (_, event, name) = EVENTS.iter().find(|(known, ..)| *known == name).unwrap_or(&EVENTS[0]);
    (*event, name)
}

/// Makes [`Bridge`] the process's subscriber, `log`'s records its events, and
/// [`report_panic`] part of the panic hook, once, before the library first
/// logs: when an entry point first runs. A Rust program that links the library
/// and installed a subscriber of its own keeps it, and reads the library's
/// events there.
pub(crate) fn install_logger() {
    static LOGGER: Once = Once::new();
    // The panic hook can't change on a thread that is panicking, as one that
    // first calls the library from a `Drop` may be, so a later call installs.
    if std::thread::panicking() {
        return;
    }
    LOGGER.call_once(|| {
        if tracing::subscriber::set_global_default(Bridge).is_ok() {
            // Only wgpu's and naga's warnings and errors reach the handler.
            let _ = tracing_log::LogTracer::init_with_filter(tracing_log::log::LevelFilter::Warn);
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                report_panic(info);
                previous(info);
            }));
        }
    });
}

/// Sends a panic, a bug in the library, to the host's mailbox as a crash, on
/// this thread whatever the configured severities: a release build aborts the process
/// next. The previous hook prints it to stderr, the platform's log, so a
/// handler doesn't send it there again, and a panic in a log wake goes
/// there only.
fn report_panic(info: &std::panic::PanicHookInfo<'_>) {
    if IN_CALLBACK.get() {
        return;
    }
    let Some(handler) = current() else { return };
    let payload = info.payload_as_str().unwrap_or("a panic without a message");
    let message = match info.location() {
        Some(location) => format!("The library panicked at {location}: {payload}"),
        None => format!("The library panicked: {payload}"),
    };
    handler.publish(&Notice::Log(LogRecord {
        subscription: handler.options.subscription,
        severity: LogSeverity::Error,
        event: LogEvent::Crash,
        code: None,
        message,
    }));
}

pub(crate) fn replace(subscription: Option<(Host, LogOptions)>) {
    let next = subscription.map(|(host, options)| {
        crate::host::process_exit::watch();
        Arc::new(Handler { host, options })
    });
    let previous = core::mem::replace(&mut *HANDLER.write(), next);
    // Its final notice may wake the host.
    drop(previous);
}

#[cfg(test)]
pub(crate) mod tests {
    use parking_lot::MutexGuard;

    use super::*;
    use crate::host::gpu_device::mln_gpu_device_create;
    use crate::host::mailbox::client::Client;
    use crate::host::types::MLN_STATUS_OK;

    pub(crate) struct LogState(
        #[expect(dead_code, reason = "serializes process-global subscriptions")] MutexGuard<'static, ()>,
    );

    impl LogState {
        pub(crate) fn take() -> Self {
            static TURN: Mutex<()> = Mutex::new(());
            Self(TURN.lock())
        }
    }

    impl Drop for LogState {
        fn drop(&mut self) {
            replace(None);
        }
    }

    const ALL: LogSeverities = LogSeverities { info: true, warning: true, error: true };

    fn subscribe(options: LogOptions) -> Client {
        let mut client = Client::new();
        assert_eq!(client.command("set_logging", 0, &Some(options)), MLN_STATUS_OK);
        client
    }

    pub(crate) fn synchronous() -> Client {
        subscribe(LogOptions { asynchronous: Some(LogSeverities::default()), ..LogOptions::default() })
    }

    pub(crate) fn records(client: &mut Client, marker: &str) -> Vec<LogRecord> {
        client
            .notices()
            .into_iter()
            .filter_map(|notice| match notice {
                Notice::Log(log) if log.message.contains(marker) => Some(log),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_platform_severities_go_to_the_platform_log_too() {
        let _state = LogState::take();
        let mut client = subscribe(LogOptions {
            platform: LogSeverities { info: true, warning: false, error: true },
            asynchronous: Some(LogSeverities::default()),
            ..LogOptions::default()
        });
        let kept_out = |severity| forward(severity, LogEvent::General, None, "platform marker");
        assert!(!kept_out(LogSeverity::Info));
        assert!(kept_out(LogSeverity::Warning));
        assert!(!kept_out(LogSeverity::Error));
        assert_eq!(records(&mut client, "platform marker").len(), 3);
        drop(client);
        assert!(!kept_out(LogSeverity::Warning));
    }

    #[test]
    fn replacing_a_subscription_delivers_its_queued_records_before_release() {
        let _state = LogState::take();
        let mut first = subscribe(LogOptions { subscription: 123, asynchronous: Some(ALL), ..LogOptions::default() });
        tracing::info!(target: "mln_engine::general", "replaced handler");
        let mut second = synchronous();
        first.wait_for(&Notice::LogsReleased(123));
        let notices = first.notices();
        assert_eq!(notices.last(), Some(&Notice::LogsReleased(123)));
        assert!(
            notices
                .iter()
                .any(|n| matches!(n, Notice::Log(r) if r.subscription == 123 && r.message == "replaced handler"))
        );
        assert_eq!(records(&mut second, "replaced handler"), []);
    }

    #[test]
    fn a_panic_publishes_a_crash_before_unwinding_even_with_asynchronous_errors() {
        let _state = LogState::take();
        let mut client = subscribe(LogOptions { asynchronous: Some(ALL), ..LogOptions::default() });
        assert!(mln_engine::exec::panic::catch(|| panic!("crash marker")).is_err());
        let seen = records(&mut client, "crash marker");
        assert_eq!(seen.len(), 1);
        assert_eq!((seen[0].severity, seen[0].event, seen[0].code), (LogSeverity::Error, LogEvent::Crash, None));
        assert!(seen[0].message.starts_with("The library panicked at "), "{}", seen[0].message);
        assert!(seen[0].message.ends_with(": crash marker"), "{}", seen[0].message);
    }

    #[test]
    fn a_first_call_while_the_thread_panics_unwinds_on() {
        struct CallsOnDrop;
        impl Drop for CallsOnDrop {
            fn drop(&mut self) {
                install_logger();
            }
        }
        let unwound = std::panic::catch_unwind(|| {
            let _calls = CallsOnDrop;
            panic!("a host's panic");
        });
        assert!(unwound.is_err());
    }

    #[test]
    fn log_records_arrive_under_the_event_their_target_names() {
        let _state = LogState::take();
        let mut client = synchronous();
        tracing::info!(target: "mln_gl::render", "bridge: render");
        tracing::error!(target: "mln_gl::graphics_backend", kind = "backend", "bridge");
        tracing::warn!(target: "mln_style::parse_style", "bridge: style");
        tracing::error!(target: "mln_engine::database", code = 11, "bridge: database");
        tracing::warn!(target: "mln_engine::general", code = -5, "bridge: negative");
        tracing::info!(target: "mln_gl::gpu", "bridge: general");
        tracing_log::log::warn!(target: "wgpu_hal::vulkan::instance", "bridge: wgpu");
        tracing_log::log::info!(target: "wgpu_core::device", "bridge: wgpu info");
        tracing::error!(target: "other", "bridge: other");
        let records: Vec<_> = records(&mut client, "bridge")
            .into_iter()
            .map(|seen| (seen.severity, seen.event, seen.code, seen.message))
            .collect();
        assert_eq!(
            records,
            [
                (LogSeverity::Info, LogEvent::Render, None, "bridge: render".to_owned()),
                (LogSeverity::Error, LogEvent::GraphicsBackend, None, "bridge kind=backend".to_owned()),
                (LogSeverity::Warning, LogEvent::ParseStyle, None, "bridge: style".to_owned()),
                (LogSeverity::Error, LogEvent::Database, Some(11), "bridge: database".to_owned()),
                (LogSeverity::Warning, LogEvent::General, Some(-5), "bridge: negative".to_owned()),
                (LogSeverity::Info, LogEvent::General, None, "bridge: general".to_owned()),
                (LogSeverity::Warning, LogEvent::GraphicsBackend, None, "bridge: wgpu".to_owned()),
                (LogSeverity::Error, LogEvent::General, None, "bridge: other".to_owned()),
            ]
        );
    }

    /// The code and text that the bridge renders for one event.
    type Line = (Option<i64>, String);

    /// The code and text that the bridge would send for each event that `log`
    /// emits under a subscriber of this kind.
    struct Rendered(Arc<Mutex<Vec<Line>>>);

    impl Subscriber for Rendered {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _: &Id, _: &SpanRecord<'_>) {}

        fn record_follows_from(&self, _: &Id, _: &Id) {}

        fn event(&self, event: &Event<'_>) {
            let mut fields = EventFields::default();
            event.record(&mut fields);
            self.0.lock().push(fields.text());
        }

        fn enter(&self, _: &Id) {}

        fn exit(&self, _: &Id) {}
    }

    /// What the bridge renders for the events that `emit` logs.
    fn rendered(emit: impl FnOnce()) -> Vec<Line> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        tracing::subscriber::with_default(Rendered(Arc::clone(&seen)), emit);
        seen.lock().clone()
    }

    #[test]
    fn an_events_fields_follow_its_message() {
        struct Shown;
        impl fmt::Display for Shown {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("displayed")
            }
        }
        impl fmt::Debug for Shown {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Debugged")
            }
        }
        let lines = rendered(|| {
            tracing::warn!("plain");
            tracing::warn!(shown = %Shown, "display");
            tracing::warn!(shown = ?Shown, "debug");
            tracing::warn!(name = "roads", "str");
            tracing::warn!(count = 3_i32, size = 7_u64, ratio = 0.5, ok = true, "numbers");
            tracing::warn!(a = 1, b = "two", c = %Shown, "order");
        });
        let texts: Vec<_> = lines.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "plain",
                "display shown=displayed",
                "debug shown=Debugged",
                "str name=roads",
                "numbers count=3 size=7 ratio=0.5 ok=true",
                "order a=1 b=two c=displayed",
            ]
        );
    }

    #[test]
    fn the_code_field_is_the_code_and_not_in_the_text() {
        let lines = rendered(|| {
            tracing::error!(code = 11, path = "a.db", "open failed");
            tracing::error!(code = 5_u64, "busy");
            tracing::error!(code = -5, "negative");
            tracing::error!(code = i64::MIN, "minimum");
            tracing::error!("no code");
        });
        assert_eq!(
            lines,
            [
                (Some(11), "open failed path=a.db".to_owned()),
                (Some(5), "busy".to_owned()),
                (Some(-5), "negative".to_owned()),
                (Some(i64::MIN), "minimum".to_owned()),
                (None, "no code".to_owned()),
            ]
        );
    }

    #[test]
    fn a_log_records_metadata_stays_out_of_its_message() {
        let lines = rendered(|| {
            let record = tracing_log::log::Record::builder()
                .args(format_args!("adapter lost"))
                .level(tracing_log::log::Level::Warn)
                .target("wgpu_hal::vulkan")
                .module_path(Some("wgpu_hal::vulkan"))
                .file(Some("vulkan.rs"))
                .line(Some(3))
                .build();
            tracing_log::format_trace(&record).unwrap();
        });
        assert_eq!(lines, [(None, "adapter lost".to_owned())]);
    }

    #[test]
    fn the_platform_log_names_the_severity_thread_event_and_code() {
        let line = std::thread::Builder::new()
            .name("logger".to_owned())
            .spawn(|| {
                [
                    platform_line(Level::ERROR, "Database", Some(11), "Can't open"),
                    platform_line(Level::WARN, "General", Some(-5), "Failed"),
                    platform_line(Level::WARN, "General", None, ""),
                ]
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(
            line,
            [
                "[ERROR] {logger}[Database](11): Can't open",
                "[WARNING] {logger}[General](-5): Failed",
                "[WARNING] {logger}[General]"
            ]
        );
    }

    #[test]
    fn every_event_has_its_own_target() {
        for (name, value, platform) in EVENTS {
            assert_eq!(event(&format!("mln_engine::{name}")), (value, platform));
        }
        assert_eq!(event("mln_engine::transform"), (LogEvent::General, "General"));
        assert_eq!(event("naga::front"), (LogEvent::GraphicsBackend, "GraphicsBackend"));
    }

    #[test]
    fn a_library_device_logs_the_gpu_it_is_on() {
        let _state = LogState::take();
        let mut client = synchronous();
        let mut device = 0;
        // SAFETY: null options, a local handle and a null diagnostic.
        if unsafe { mln_gpu_device_create(core::ptr::null(), &raw mut device, core::ptr::null_mut()) } != MLN_STATUS_OK
        {
            eprintln!("skipped: no GPU device");
            return;
        }
        crate::host::base::tests::dispose(device);
        let records = records(&mut client, "graphics device uses ");
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(
            (records[0].severity, records[0].event, records[0].code),
            (LogSeverity::Info, LogEvent::Render, None)
        );
    }
}
