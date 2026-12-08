//! The events that a backend logs through `tracing`, for its tests of what
//! it logs.

use std::fmt::{self, Write as _};
use std::sync::OnceLock;

use parking_lot::Mutex;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::{Layer, registry};

/// An event that [`capture`] caught: its level, its target, and its
/// message followed by each other field as ` name=value`.
pub type Caught = (Level, String, String);

/// Events caught for one [`capture`] call on the current thread.
struct Sink {
    krate: &'static str,
    caught: Vec<Caught>,
}

thread_local! {
    static SINK: Mutex<Option<Sink>> = const { Mutex::new(None) };
}

/// Routes events on a thread with an active [`capture`] into its [`SINK`].
///
/// Installed once as the process's global default so `tracing`'s shared
/// callsite interest cache never records `Interest::never()` when another
/// thread hits a callsite first without a thread-local subscriber.
struct Catcher;

impl<S: Subscriber> Layer<S> for Catcher {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let metadata = event.metadata();
        let active = SINK.with(|slot| slot.lock().as_ref().map(|sink| sink.krate));
        if active.is_none_or(|krate| metadata.target().split("::").next() != Some(krate)) {
            return;
        }
        let mut line = Line::default();
        event.record(&mut line);
        let caught = (*metadata.level(), metadata.target().to_owned(), format!("{}{}", line.message, line.fields));
        SINK.with(|slot| {
            if let Some(sink) = slot.lock().as_mut() {
                sink.caught.push(caught);
            }
        });
    }
}

/// Restores the thread's previous [`SINK`] when a [`capture`] ends or unwinds.
struct SinkGuard {
    previous: Option<Sink>,
    active: bool,
}

impl SinkGuard {
    fn install(krate: &'static str) -> SinkGuard {
        let previous = SINK.with(|slot| slot.lock().replace(Sink { krate, caught: Vec::new() }));
        SinkGuard { previous, active: true }
    }

    fn finish(mut self) -> Vec<Caught> {
        self.active = false;
        let current = SINK.with(|slot| std::mem::replace(&mut *slot.lock(), self.previous.take()));
        current.map_or_else(Vec::new, |sink| sink.caught)
    }
}

impl Drop for SinkGuard {
    fn drop(&mut self) {
        if self.active {
            SINK.with(|slot| *slot.lock() = self.previous.take());
        }
    }
}

/// An event's message, and its other fields as ` name=value`.
#[derive(Default)]
struct Line {
    message: String,
    fields: String,
}

impl Visit for Line {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_debug(field, &format_args!("{value}"));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }
}

/// Runs `f` and returns its result with the events that it logged on this
/// thread under the targets of the crate `krate`, such as `"mln_mtl"`.
pub fn capture<T>(krate: &'static str, f: impl FnOnce() -> T) -> (T, Vec<Caught>) {
    static GLOBAL: OnceLock<bool> = OnceLock::new();
    let global = *GLOBAL.get_or_init(|| tracing::subscriber::set_global_default(registry().with(Catcher)).is_ok());
    let _local = (!global).then(|| tracing::subscriber::set_default(registry().with(Catcher)));
    let guard = SinkGuard::install(krate);
    let result = f();
    let caught = guard.finish();
    (result, caught)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use super::*;

    fn emit_from_fresh_callsite(value: &str) {
        tracing::info!(target: "mln_capture_test::render", value, "captured");
    }

    #[test]
    fn capture_still_sees_callsite_registered_first_on_another_thread() {
        let entered = Arc::new(Barrier::new(2));
        let registered = Arc::new(Barrier::new(2));
        let other_entered = Arc::clone(&entered);
        let other_registered = Arc::clone(&registered);
        let other = std::thread::spawn(move || {
            other_entered.wait();
            emit_from_fresh_callsite("other");
            other_registered.wait();
        });

        let ((), caught) = capture("mln_capture_test", || {
            entered.wait();
            registered.wait();
            emit_from_fresh_callsite("mine");
        });
        other.join().unwrap();

        assert_eq!(caught, [(Level::INFO, "mln_capture_test::render".to_owned(), "captured value=mine".to_owned())]);
    }
}
