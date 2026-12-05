//! A host's wake as a `MapLibreSignal`, whose `wake` signal stands for the
//! library's wakes.
//!
//! The host sets a signal where the binding surface takes a wake, such as an
//! options property, and the binding gives the library a wake of its own
//! that feeds it, from any of the library's threads. A wake posts an
//! emission to the main context that was thread-default where the signal
//! was made ([`dispatch`](super::dispatch)), unless one is pending already:
//! one emission stands for every wake that came since the last. A library
//! thread never emits, nor touches the signal's `GObject`. Once closed, or
//! gone, the signal emits nothing more.

use std::sync::Arc;

use glib::prelude::*;
use glib::subclass::Signal as SignalSpec;
use glib::subclass::prelude::*;
use glib::translate::{FromGlibPtrBorrow as _, IntoGlib as _};
use mln_ffi_runtime::vocab::Wake;
use parking_lot::Mutex;

use super::dispatch::Context;

struct State {
    /// Whether an emission is posted to the signal's main context.
    pending: bool,
    closed: bool,
}

/// What the library's wakes hold of a signal.
struct Shared {
    state: Mutex<State>,
    context: Context,
    signal: glib::WeakRef<Signal>,
}

impl Shared {
    /// Posts an emission, unless one is pending or the signal is closed.
    fn wake(self: &Arc<Self>) {
        {
            let mut state = self.state.lock();
            if state.pending || state.closed {
                return;
            }
            state.pending = true;
        }
        let shared = Arc::clone(self);
        self.context.post(move || {
            let closed = {
                let mut state = shared.state.lock();
                state.pending = false;
                state.closed
            };
            if !closed && let Some(signal) = shared.signal.upgrade() {
                signal.emit_by_name::<()>("wake", &[]);
            }
        });
    }
}

/// The wake that `signal` names: one that feeds it, or, for none, one that's
/// off.
pub(crate) fn wake(signal: Option<&Signal>) -> Wake {
    let Some(shared) = signal.and_then(|signal| signal.imp().shared.get().map(Arc::clone)) else {
        return Wake::off();
    };
    Wake::new(move || shared.wake())
}

mod imp {
    use std::sync::{Arc, LazyLock, OnceLock};

    use glib::subclass::prelude::*;

    use super::{Shared, SignalSpec};

    #[derive(Default)]
    pub(crate) struct Signal {
        pub(super) shared: OnceLock<Arc<Shared>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Signal {
        const NAME: &'static str = "MapLibreSignal";
        type Type = super::Signal;
    }

    impl ObjectImpl for Signal {
        fn signals() -> &'static [SignalSpec] {
            static SIGNALS: LazyLock<Vec<SignalSpec>> =
                LazyLock::new(|| vec![SignalSpec::builder("wake").run_last().build()]);
            &SIGNALS
        }

        fn constructed(&self) {
            self.parent_constructed();
            let shared = Shared {
                state: parking_lot::Mutex::new(super::State { pending: false, closed: false }),
                context: super::Context::current(),
                signal: self.obj().downgrade(),
            };
            let _ = self.shared.set(Arc::new(shared));
        }

        fn dispose(&self) {
            self.close();
        }
    }

    impl Signal {
        /// Ends the signal: later wakes emit nothing.
        pub(super) fn close(&self) {
            if let Some(shared) = self.shared.get() {
                shared.state.lock().closed = true;
            }
        }
    }
}

glib::wrapper! {
    /// `MapLibreSignal`.
    pub(crate) struct Signal(ObjectSubclass<imp::Signal>);
}

// SAFETY: the instance keeps its state behind a lock, and GObject's
// references are atomic.
unsafe impl Send for Signal {}
// SAFETY: as for `Send`.
unsafe impl Sync for Signal {}

/// `maplibre_signal_get_type()`.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn maplibre_signal_get_type() -> glib::ffi::GType {
    super::export_infallible(|| Signal::static_type().into_glib())
}

/// `maplibre_signal_new()`: a signal that no wake feeds yet, which emits on
/// the calling thread's thread-default main context.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn maplibre_signal_new() -> super::object::Ptr<Signal> {
    super::export_infallible(|| glib::translate::IntoGlibPtr::into_glib_ptr(glib::Object::new::<Signal>()))
}

/// `maplibre_signal_close()`: ends the signal.
///
/// # Safety
///
/// `signal` is null or a live `GTypeInstance`.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn maplibre_signal_close(signal: super::object::Ptr<Signal>) {
    super::export_infallible(|| {
        if !signal.is_null() {
            // SAFETY: the caller vouches for a live instance.
            let signal = unsafe { Signal::from_glib_borrow(signal) };
            signal.imp().close();
        }
    });
}
