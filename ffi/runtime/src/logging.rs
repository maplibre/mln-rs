//! The process's log records, sent to a host's [`LogHandler`].
//!
//! The library logs through `tracing`. [`install`] makes `Bridge` the
//! process's subscriber, which forwards events to the host's handler: on the
//! thread that logged them, or, for the async severities, on a log thread of
//! its own, in the order they were logged. An event that no handler takes, or
//! whose severity the handler's platform severities name, goes to the
//! platform's log. wgpu and naga log through `log`, whose records
//! `tracing-log` turns into events.
//!
//! A library crate names an event's kind in its target, as
//! `<crate>::<event>`: `mln_style::parse_style` is [`LogEvent::ParseStyle`]
//! (see `EVENTS`). Other targets are general, but wgpu's and naga's, which
//! are about the graphics API. An event's `code` field, such as an SQLite
//! result code, is its code. The message the host receives is the event's
//! message followed by each other field as ` name=value`.

use core::cell::Cell;
use core::fmt;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Once, mpsc};

use parking_lot::{Mutex, RwLock};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record as SpanRecord};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_log::NormalizeEvent;

/// A log record's severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LogSeverity {
    Info,
    Warning,
    Error,
}

/// A set of log severities.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LogSeverities(u8);

impl LogSeverities {
    /// No severity.
    pub const NONE: Self = Self(0);
    /// Info and warning: the severities that go to the log thread until a
    /// host chooses others.
    pub const DEFAULT: Self = Self(Self::of(LogSeverity::Info).0 | Self::of(LogSeverity::Warning).0);
    /// Every severity.
    pub const ALL: Self = Self(Self::DEFAULT.0 | Self::of(LogSeverity::Error).0);

    /// The set of `severity` alone.
    #[must_use]
    pub const fn of(severity: LogSeverity) -> Self {
        Self(1 << severity as u8)
    }

    /// Whether the set holds `severity`.
    #[must_use]
    pub const fn contains(self, severity: LogSeverity) -> bool {
        self.0 & Self::of(severity).0 != 0
    }

    /// Adds `severity` to the set.
    pub fn insert(&mut self, severity: LogSeverity) {
        self.0 |= Self::of(severity).0;
    }
}

impl FromIterator<LogSeverity> for LogSeverities {
    fn from_iter<I: IntoIterator<Item = LogSeverity>>(severities: I) -> Self {
        let mut set = Self::NONE;
        severities.into_iter().for_each(|severity| set.insert(severity));
        set
    }
}

/// The kind of event that a log record is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LogEvent {
    General,
    Setup,
    ParseStyle,
    ParseTile,
    Render,
    Style,
    Database,
    HttpRequest,
    Sprite,
    Image,
    GraphicsBackend,
    Crash,
    Glyph,
    Timing,
}

impl LogEvent {
    /// The event's name in the platform's log.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Setup => "Setup",
            Self::ParseStyle => "ParseStyle",
            Self::ParseTile => "ParseTile",
            Self::Render => "Render",
            Self::Style => "Style",
            Self::Database => "Database",
            Self::HttpRequest => "HttpRequest",
            Self::Sprite => "Sprite",
            Self::Image => "Image",
            Self::GraphicsBackend => "GraphicsBackend",
            Self::Crash => "Crash",
            Self::Glyph => "Glyph",
            Self::Timing => "Timing",
        }
    }
}

/// A host's receiver of log records.
pub trait LogHandler: Send + Sync {
    /// Takes a record: its severity, event, code (`-1` for none) and message.
    /// The record's thread may hold this module's lock, so the handler can't
    /// replace itself; a record that it logs goes to the platform's log.
    fn log(&self, severity: LogSeverity, event: LogEvent, code: i64, message: &str);
}

struct Handler {
    handler: Box<dyn LogHandler>,
    platform_severities: LogSeverities,
}

/// The host's handler. Calls hold it for reading, so a replacement waits for
/// the calls that are running and no call runs after it returns.
static HANDLER: RwLock<Option<Handler>> = RwLock::new(None);

/// The severities that go to the log thread.
static ASYNC_SEVERITIES: AtomicU8 = AtomicU8::new(LogSeverities::DEFAULT.0);

thread_local! {
    /// Whether this thread is in a log callback, where a record that the
    /// host's code logs goes to the platform's log instead.
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
}

/// The events that the library's targets name: each target's name for it,
/// and the event.
const EVENTS: [(&str, LogEvent); 14] = [
    ("general", LogEvent::General),
    ("setup", LogEvent::Setup),
    ("parse_style", LogEvent::ParseStyle),
    ("parse_tile", LogEvent::ParseTile),
    ("render", LogEvent::Render),
    ("style", LogEvent::Style),
    ("database", LogEvent::Database),
    ("http_request", LogEvent::HttpRequest),
    ("sprite", LogEvent::Sprite),
    ("image", LogEvent::Image),
    ("graphics_backend", LogEvent::GraphicsBackend),
    ("crash", LogEvent::Crash),
    ("glyph", LogEvent::Glyph),
    ("timing", LogEvent::Timing),
];

/// One record, as the log thread carries it.
struct Record {
    severity: LogSeverity,
    event: LogEvent,
    code: i64,
    message: String,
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

/// Marks this thread as in the host's handler while it lives, even if the
/// handler panics.
struct InCallback(bool);

impl InCallback {
    fn enter() -> Self {
        Self(IN_CALLBACK.replace(true))
    }
}

impl Drop for InCallback {
    fn drop(&mut self) {
        IN_CALLBACK.set(self.0);
    }
}

/// Sends `record` to the host's handler, if there is one.
fn deliver(record: &Record) {
    let handler = HANDLER.read();
    let Some(handler) = &*handler else { return };
    let _in_callback = InCallback::enter();
    handler.handler.log(record.severity, record.event, record.code, &record.message);
}

/// The log thread's queue, once it has started.
static LOG_THREAD: Mutex<Option<mpsc::Sender<Record>>> = Mutex::new(None);

/// Sends `record` to the log thread, or returns it when the thread can't
/// start.
fn deliver_later(record: Record) -> Result<(), Record> {
    // The browser's instance has no other thread.
    if cfg!(target_family = "wasm") {
        return Err(record);
    }
    let mut thread = LOG_THREAD.lock();
    if thread.is_none() {
        let (sender, receiver) = mpsc::channel::<Record>();
        // A handler that panics loses its record, and the thread goes on.
        let started = mln_engine::exec::thread::builder("mln-log").spawn(move || {
            for record in receiver {
                let _ = mln_engine::exec::panic::catch(|| deliver(&record));
            }
        });
        if started.is_err() {
            return Err(record);
        }
        *thread = Some(sender);
    }
    match &*thread {
        Some(sender) => sender.send(record).map_err(|mpsc::SendError(record)| record),
        None => Err(record),
    }
}

/// Hands a record to the host's handler, if there is one, now or on the log
/// thread. Returns whether the record stays out of the platform's log.
fn forward(severity: LogSeverity, event: LogEvent, code: i64, message: &str) -> bool {
    if IN_CALLBACK.get() {
        return false;
    }
    let platform = {
        let handler = HANDLER.read();
        match &*handler {
            Some(handler) => handler.platform_severities.contains(severity),
            None => return false,
        }
    };
    let record = Record { severity, event, code, message: message.to_owned() };
    if LogSeverities(ASYNC_SEVERITIES.load(Ordering::Acquire)).contains(severity) {
        if let Err(record) = deliver_later(record) {
            deliver(&record);
        }
    } else {
        deliver(&record);
    }
    !platform
}

/// Writes a record to the platform's log, stderr.
#[cfg_attr(not(test), expect(clippy::print_stderr, reason = "the platform log fallback writes to stderr"))]
fn platform_record(level: Level, event: &str, code: i64, message: &str) {
    eprintln!("{}", platform_line(level, event, code, message));
}

/// A record's line in the platform's log.
fn platform_line(level: Level, event: &str, code: i64, message: &str) -> String {
    let severity = match level {
        Level::ERROR => "ERROR",
        Level::WARN => "WARNING",
        Level::INFO => "INFO",
        Level::DEBUG | Level::TRACE => "DEBUG",
    };
    let thread = std::thread::current();
    let thread = thread.name().unwrap_or_default();
    let code = if code >= 0 { format!("({code})") } else { String::new() };
    let separator = if message.is_empty() { "" } else { ": " };
    format!("[{severity}] {{{thread}}}[{event}]{code}{separator}{message}")
}

/// The process's subscriber: it hands events to the host's handler, or to
/// the platform's log. It has no spans.
///
/// It takes the library's own events at every severity but debug, which it
/// prints in debug builds only, and other crates' warnings and errors: what
/// wgpu and naga log below that is detail about the graphics API that hosts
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
        let kind = self::event(metadata.target());
        let mut fields = EventFields::default();
        event.record(&mut fields);
        let level = *metadata.level();
        let (code, message) = fields.text();
        if severity(level).is_some_and(|severity| forward(severity, kind, code, &message)) {
            return;
        }
        platform_record(level, kind.name(), code, &message);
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
struct EventFields {
    message: String,
    code: i64,
    /// The ` name=value` text of the fields other than the message and the
    /// code, in the order the event lists them.
    fields: String,
}

impl Default for EventFields {
    fn default() -> Self {
        EventFields { message: String::new(), code: -1, fields: String::new() }
    }
}

impl EventFields {
    /// The text that goes to the host's callback and the platform's log.
    fn text(mut self) -> (i64, String) {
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
            self.code = value;
        } else {
            self.push(field, value);
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "code" {
            self.code = i64::try_from(value).unwrap_or(i64::MAX);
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

/// The event kind that `target` names.
fn event(target: &str) -> LogEvent {
    let name = match library_crate(target) {
        Some(event) => event,
        None if target.starts_with("wgpu") || target.starts_with("naga") => "graphics_backend",
        None => "general",
    };
    EVENTS.iter().find(|(known, _)| *known == name).map_or(LogEvent::General, |&(_, event)| event)
}

/// Makes `Bridge` the process's subscriber, and `log`'s records its events,
/// once. An adapter calls it as each of its entry points starts, before the
/// library first logs. A Rust program that links the library and installed a
/// subscriber of its own keeps it, and reads the library's events there.
pub fn install() {
    static LOGGER: Once = Once::new();
    LOGGER.call_once(|| {
        if tracing::subscriber::set_global_default(Bridge).is_ok() {
            // Only wgpu's and naga's warnings and errors reach the handler.
            let _ = tracing_log::LogTracer::init_with_filter(tracing_log::log::LevelFilter::Warn);
        }
    });
}

/// Makes `handler` the host's handler, whose records of
/// `platform_severities` go to the platform's log too, and returns the one it
/// replaces. The caller drops that one, after no record reaches it.
#[must_use = "the replaced handler is dropped wherever the caller drops it"]
pub fn set_handler(handler: Box<dyn LogHandler>, platform_severities: LogSeverities) -> Option<Box<dyn LogHandler>> {
    // Before the log thread can call the host.
    crate::process_exit::watch();
    replace(Some(Handler { handler, platform_severities }))
}

/// Removes the host's handler, and returns it. Records go to the platform's
/// log until a host sets another.
#[must_use = "the removed handler is dropped wherever the caller drops it"]
pub fn clear_handler() -> Option<Box<dyn LogHandler>> {
    replace(None)
}

fn replace(handler: Option<Handler>) -> Option<Box<dyn LogHandler>> {
    core::mem::replace(&mut *HANDLER.write(), handler).map(|previous| previous.handler)
}

/// Sends the records of `severities` to the handler on the log thread, and
/// the others on the thread that logged them. The default is
/// [`LogSeverities::DEFAULT`].
pub fn set_async_severities(severities: LogSeverities) {
    ASYNC_SEVERITIES.store(severities.0, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    type Records = Arc<Mutex<Vec<(LogSeverity, LogEvent, i64, String)>>>;

    /// A handler that keeps the records with its marker.
    struct Probe {
        marker: &'static str,
        records: Records,
    }

    impl LogHandler for Probe {
        fn log(&self, severity: LogSeverity, event: LogEvent, code: i64, message: &str) {
            if message.contains(self.marker) {
                self.records.lock().push((severity, event, code, message.to_owned()));
            }
        }
    }

    #[test]
    fn the_platform_severities_go_to_the_platform_log_too() {
        // The handler is the process's; this is the only test that sets it.
        set_async_severities(LogSeverities::NONE);
        let records = Records::default();
        let probe = Probe { marker: "platform", records: Arc::clone(&records) };
        let platform = [LogSeverity::Error, LogSeverity::Info].into_iter().collect();
        assert!(set_handler(Box::new(probe), platform).is_none());
        // The bridge prints the records that `forward` doesn't keep out.
        let kept_out = |severity| forward(severity, LogEvent::General, -1, "platform");
        assert!(!kept_out(LogSeverity::Info));
        assert!(kept_out(LogSeverity::Warning));
        assert!(!kept_out(LogSeverity::Error));
        assert_eq!(records.lock().len(), 3);
        assert!(clear_handler().is_some());
        assert!(!kept_out(LogSeverity::Warning));
        set_async_severities(LogSeverities::DEFAULT);
    }

    /// The code and text that the bridge would send for each event that `log`
    /// emits under a subscriber of this kind.
    struct Rendered(Arc<Mutex<Vec<(i64, String)>>>);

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
    fn rendered(emit: impl FnOnce()) -> Vec<(i64, String)> {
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
            tracing::error!("no code");
        });
        assert_eq!(
            lines,
            [(11, "open failed path=a.db".to_owned()), (5, "busy".to_owned()), (-1, "no code".to_owned())]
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
        assert_eq!(lines, [(-1, "adapter lost".to_owned())]);
    }

    #[test]
    fn the_platform_log_names_the_severity_thread_event_and_code() {
        let line = std::thread::Builder::new()
            .name("logger".to_owned())
            .spawn(|| {
                [
                    platform_line(Level::ERROR, "Database", 11, "Can't open"),
                    platform_line(Level::WARN, "General", -1, ""),
                ]
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(line, ["[ERROR] {logger}[Database](11): Can't open", "[WARNING] {logger}[General]"]);
    }

    #[test]
    fn every_event_has_its_own_target() {
        let events = [
            ("general", "General"),
            ("setup", "Setup"),
            ("parse_style", "ParseStyle"),
            ("parse_tile", "ParseTile"),
            ("render", "Render"),
            ("style", "Style"),
            ("database", "Database"),
            ("http_request", "HttpRequest"),
            ("sprite", "Sprite"),
            ("image", "Image"),
            ("graphics_backend", "GraphicsBackend"),
            ("crash", "Crash"),
            ("glyph", "Glyph"),
            ("timing", "Timing"),
        ];
        assert_eq!(events.len(), EVENTS.len());
        for (target, platform) in events {
            assert_eq!(event(&format!("mln_engine::{target}")).name(), platform);
        }
        assert_eq!(event("mln_engine::transform"), LogEvent::General);
        assert_eq!(event("naga::front"), LogEvent::GraphicsBackend);
    }
}
