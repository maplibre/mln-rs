//! A host's wake as a `MapLibreWake`, whose `wake` signal stands for the
//! library's wakes.
//!
//! The host sets a `MapLibreWake` where the binding surface takes a wake,
//! such as an options property, and the binding gives the library a wake of
//! its own that feeds it, from any of the library's threads. A wake posts an
//! emission to the main context that was thread-default where the
//! `MapLibreWake` was made ([`dispatch`](super::dispatch)), unless one is
//! pending already: one emission stands for every wake that came since the
//! last. A library thread never emits, nor touches the `GObject`. Once
//! closed, or gone, it emits nothing more.

use std::sync::Arc;

use glib::prelude::*;
use glib::subclass::Signal as SignalSpec;
use glib::subclass::prelude::*;
use glib::translate::{FromGlibPtrBorrow as _, IntoGlib as _};
use mln_ffi_runtime::vocab::Wake as LibraryWake;
use parking_lot::Mutex;

use super::dispatch::Context;

struct State {
    /// Whether an emission is posted to the object's main context.
    pending: bool,
    closed: bool,
}

/// What the library's wakes hold of a `MapLibreWake`.
struct Shared {
    state: Mutex<State>,
    context: Context,
    object: glib::WeakRef<Wake>,
}

impl Shared {
    /// Posts an emission, unless one is pending or the object is closed.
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
            if !closed && let Some(object) = shared.object.upgrade() {
                object.emit_by_name::<()>("wake", &[]);
            }
        });
    }
}

/// The wake that `object` names: one that feeds it, or, for none, one that's
/// off.
pub(crate) fn wake(object: Option<&Wake>) -> LibraryWake {
    let Some(shared) = object.and_then(|object| object.imp().shared.get().map(Arc::clone)) else {
        return LibraryWake::off();
    };
    LibraryWake::new(move || shared.wake())
}

mod imp {
    use std::sync::{Arc, LazyLock, OnceLock};

    use glib::subclass::prelude::*;

    use super::{Shared, SignalSpec};

    #[derive(Default)]
    pub(crate) struct Wake {
        pub(super) shared: OnceLock<Arc<Shared>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Wake {
        const NAME: &'static str = "MapLibreWake";
        type Type = super::Wake;
    }

    impl ObjectImpl for Wake {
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
                object: self.obj().downgrade(),
            };
            let _ = self.shared.set(Arc::new(shared));
        }

        fn dispose(&self) {
            self.close();
        }
    }

    impl Wake {
        /// Ends the object: later wakes emit nothing.
        pub(super) fn close(&self) {
            if let Some(shared) = self.shared.get() {
                shared.state.lock().closed = true;
            }
        }
    }
}

glib::wrapper! {
    /// `MapLibreWake`.
    pub(crate) struct Wake(ObjectSubclass<imp::Wake>);
}

// SAFETY: the instance keeps its state behind a lock, and GObject's
// references are atomic.
unsafe impl Send for Wake {}
// SAFETY: as for `Send`.
unsafe impl Sync for Wake {}

/// `maplibre_wake_get_type()`.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn maplibre_wake_get_type() -> glib::ffi::GType {
    super::export_infallible(|| Wake::static_type().into_glib())
}

/// `maplibre_wake_new()`: a `MapLibreWake` that no wake feeds yet, which emits on
/// the calling thread's thread-default main context.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn maplibre_wake_new() -> super::object::Ptr<Wake> {
    super::export_infallible(|| glib::translate::IntoGlibPtr::into_glib_ptr(glib::Object::new::<Wake>()))
}

/// `maplibre_wake_close()`: ends the object.
///
/// # Safety
///
/// `object` is null or a live `GTypeInstance`.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn maplibre_wake_close(object: super::object::Ptr<Wake>) {
    super::export_infallible(|| {
        if !object.is_null() {
            // SAFETY: the caller vouches for a live instance.
            let object = unsafe { Wake::from_glib_borrow(object) };
            object.imp().close();
        }
    });
}
