//! A stream callback's calls as the signals of a `MapLibreStream`.
//!
//! `MapLibreStream` is the abstract base of each stream class that the
//! generated code declares, `MapLibre<Item>Stream`, which adds the typed
//! `item` signal. The generated callback sends each call, with its lent
//! values copied, as a record of the surface through its [`Sender`], with the
//! function that makes the record a `GValue`, on the library's thread; a
//! batch callback sends each item of its list. The queue holds at most the
//! stream's capacity, and a full queue drops the item that the stream's
//! overflow names and counts it in the `dropped` property, or, for a stream
//! that can't drop items, takes no more and emits `closed` with
//! `MAPLIBRE_ERROR_STREAM_OVERFLOW` once the items that wait are emitted.
//!
//! A send posts an idle source to the main context that was thread-default
//! where the stream was made ([`dispatch`](super::dispatch)), unless one is
//! pending already: its thread makes each item a `GValue` and emits `item`
//! for it, in order. A library thread never emits a signal. The sender's
//! drop, when the library drops the callback, emits `closed` without an
//! error once the queue is empty.
//!
//! A stream that a command registers ([`registered_by`]) waits for the
//! command before it closes, and emits `closed` with the command's error, if
//! any, after the items that wait.
//!
//! The host ends a stream with `maplibre_stream_close()`, or by dropping its
//! last reference: the queue empties, later calls are dropped uncopied, no
//! signal follows, and the registration's revocation runs, unless the
//! library dropped the callback already. [`register_revocable`] and the
//! revocation exclude each other, and a revocation runs only while its
//! registration is the latest of its [`Key`], so a revocation never removes
//! a registration that replaced its own, whose command the library applies
//! before the revocation's.

use core::hash::{Hash, Hasher};
use std::collections::{BTreeMap, VecDeque};
use std::hash::DefaultHasher;
use std::sync::Arc;

use glib::prelude::*;
use glib::subclass::Signal;
use glib::subclass::prelude::*;
use glib::translate::{FromGlibPtrBorrow as _, IntoGlib as _};
use mln_runtime::Completion;
use mln_style::error::Error;
use parking_lot::Mutex;

use super::dispatch::Context;

/// What a full stream does with another item.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Overflow {
    /// Drops the oldest waiting item, to make room for the new one.
    DropOldest,
    /// Drops the new item.
    DropNewest,
    /// Drops the new item and takes no more: the stream closes with
    /// `MAPLIBRE_ERROR_STREAM_OVERFLOW` after the items that wait.
    Fail,
}

/// An item as the stream queues it: what makes it the `GValue` that `item`
/// carries, on the stream's main context.
type Item = Box<dyn FnOnce() -> glib::Value + Send>;

struct Queue {
    items: VecDeque<Item>,
    /// Whether the sender dropped.
    closed: bool,
    /// Whether the host ended the stream, or `closed` was emitted.
    ended: bool,
    /// Whether a stream that can't drop items overflowed, which its host
    /// learns after the items that wait.
    overflowed: bool,
    /// Whether the command that registers the callback is still running,
    /// so that a sender's drop doesn't close the stream before its failure.
    registering: bool,
    /// The failure of the command that registers the callback, which its
    /// host learns after the items that wait.
    failure: Option<Error>,
    /// How many items a full queue dropped.
    dropped: u64,
    /// Whether an emission is posted to the stream's main context.
    posted: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    capacity: usize,
    overflow: Overflow,
    /// The main context where the stream emits.
    context: Context,
    stream: glib::WeakRef<Stream>,
}

/// What revokes a stream's registration.
type Revoke = Box<dyn FnOnce() + Send>;

/// Held by each call that registers a stream's callback and by each
/// revocation: the latest registration of each revocation's key.
static REGISTRATIONS: Mutex<Registrations> = Mutex::new(Registrations { serial: 0, latest: BTreeMap::new() });

struct Registrations {
    serial: u64,
    latest: BTreeMap<Key, u64>,
}

/// What a revocation ends: its function, and the object that it takes, if
/// any, by identity.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key {
    revoke: &'static str,
    receiver: u64,
}

impl Key {
    /// The key of `revoke`, a function of no object.
    pub(crate) const fn of(revoke: &'static str) -> Self {
        Self { revoke, receiver: 0 }
    }

    /// The key of `revoke` on `receiver`, an object of the surface, which
    /// hashes by its identity.
    pub(crate) fn on(revoke: &'static str, receiver: &impl Hash) -> Self {
        let mut hasher = DefaultHasher::new();
        receiver.hash(&mut hasher);
        Self { revoke, receiver: hasher.finish() }
    }
}

/// One stream's registration under its revocation's key.
pub(crate) struct Registration {
    key: Key,
    serial: u64,
}

/// Runs `call`, which hands a stream's callback to the library, with no
/// revocation running.
pub(crate) fn register<T>(call: impl FnOnce() -> T) -> T {
    let _registering = REGISTRATIONS.lock();
    call()
}

/// Runs `call`, which hands a stream's callback to the library, with no
/// revocation running, and notes the callback as the latest registration of
/// `key` once `call` succeeds.
pub(crate) fn register_revocable<T, E>(key: Key, call: impl FnOnce() -> Result<T, E>) -> Result<(T, Registration), E> {
    let mut registrations = REGISTRATIONS.lock();
    let value = call()?;
    registrations.serial += 1;
    let serial = registrations.serial;
    registrations.latest.insert(key, serial);
    Ok((value, Registration { key, serial }))
}

/// The sending side of a stream, which the generated callback holds.
pub(crate) struct Sender(Arc<Shared>);

/// Opens `stream`, a new instance of a stream class, for at most `capacity`
/// waiting items, which it emits on the calling thread's thread-default main
/// context, and returns its sender.
pub(crate) fn open(stream: &Stream, capacity: usize, overflow: Overflow) -> Sender {
    let shared = Arc::new(Shared {
        queue: Mutex::new(Queue {
            items: VecDeque::new(),
            closed: false,
            ended: false,
            overflowed: false,
            registering: false,
            failure: None,
            dropped: 0,
            posted: false,
        }),
        capacity,
        overflow,
        context: Context::current(),
        stream: stream.downgrade(),
    });
    let _ = stream.imp().shared.set(Arc::clone(&shared));
    Sender(shared)
}

impl Sender {
    /// Whether the stream still takes items, so that a call is worth
    /// copying.
    pub(crate) fn is_open(&self) -> bool {
        let queue = self.0.queue.lock();
        !queue.ended && !queue.overflowed
    }

    /// Queues `value`, which `encode` makes the `GValue` of the `item`
    /// signal on the stream's main context.
    pub(crate) fn send<T: Send + 'static>(&self, value: T, encode: fn(T) -> glib::Value) {
        self.push(Box::new(move || encode(value)));
    }

    fn push(&self, item: Item) {
        let mut queue = self.0.queue.lock();
        if queue.ended || queue.overflowed {
            return;
        }
        if queue.items.len() >= self.0.capacity {
            queue.dropped += 1;
            match self.0.overflow {
                Overflow::DropOldest => drop(queue.items.pop_front()),
                Overflow::DropNewest => return,
                Overflow::Fail => {
                    queue.overflowed = true;
                    drop(queue);
                    post(&self.0);
                    return;
                }
            }
        }
        queue.items.push_back(item);
        drop(queue);
        post(&self.0);
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.0.queue.lock().closed = true;
        post(&self.0);
    }
}

/// Posts an emission to the stream's main context, unless one is pending.
fn post(shared: &Arc<Shared>) {
    {
        let mut queue = shared.queue.lock();
        if queue.posted || queue.ended {
            return;
        }
        queue.posted = true;
    }
    let emitting = Arc::clone(shared);
    shared.context.post(move || emit(&emitting));
}

/// What the stream's main context emits next.
enum Next {
    Item(Item),
    Closed(Option<glib::Error>),
    Done,
}

/// Emits what waits, on the stream's main context: each item, then
/// `closed` once the stream ended.
fn emit(shared: &Shared) {
    loop {
        let next = {
            let mut queue = shared.queue.lock();
            match queue.items.pop_front() {
                _ if queue.ended => Next::Done,
                Some(item) => Next::Item(item),
                None if queue.overflowed => {
                    queue.ended = true;
                    Next::Closed(Some(glib::Error::new(
                        crate::generated::errors::ErrorCode::StreamOverflow,
                        "the stream's consumer fell behind, and the stream can't drop items",
                    )))
                }
                None if queue.failure.is_some() => {
                    queue.ended = true;
                    Next::Closed(queue.failure.take().map(|error| super::to_glib(&error)))
                }
                None if queue.closed && !queue.registering => {
                    queue.ended = true;
                    Next::Closed(None)
                }
                None => {
                    queue.posted = false;
                    Next::Done
                }
            }
        };
        let stream = shared.stream.upgrade();
        match (next, stream) {
            (Next::Done, _) => return,
            (Next::Item(item), Some(stream)) => stream.emit_by_name::<()>("item", &[&item()]),
            (Next::Closed(error), Some(stream)) => stream.emit_by_name::<()>("closed", &[&error]),
            // The stream is gone: what waits goes with it.
            (Next::Item(_) | Next::Closed(_), None) => {}
        }
    }
}

/// Makes `stream`'s registration revocable: `revoke` ends `registration`,
/// its callback's, when the host ends the stream.
pub(crate) fn revoked_by(stream: &Stream, registration: Registration, revoke: impl FnOnce() + Send + 'static) {
    *stream.imp().revoke.lock() = Some((registration, Box::new(revoke)));
}

/// Ties `stream` to `completion`, of the command that registers its
/// callback, which closes it with its failure, after the items that wait.
/// Until the command finishes, the library's drop of the callback doesn't
/// close the stream.
pub(crate) fn registered_by(stream: &Stream, completion: Completion<()>) {
    let Some(shared) = stream.imp().shared.get().map(Arc::clone) else { return };
    shared.queue.lock().registering = true;
    completion.on_complete(move |result| {
        {
            let mut queue = shared.queue.lock();
            queue.registering = false;
            if let Err(error) = result
                && !queue.ended
            {
                queue.failure = Some(error);
            }
        }
        post(&shared);
    });
}

mod imp {
    use std::sync::{Arc, LazyLock, OnceLock};

    use glib::prelude::*;
    use glib::subclass::Signal;
    use glib::subclass::prelude::*;
    use parking_lot::Mutex;

    use super::{REGISTRATIONS, Registration, Revoke, Shared};

    #[derive(Default)]
    pub(crate) struct Stream {
        pub(super) shared: OnceLock<Arc<Shared>>,
        pub(super) revoke: Mutex<Option<(Registration, Revoke)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Stream {
        const NAME: &'static str = "MapLibreStream";
        const ABSTRACT: bool = true;
        type Type = super::Stream;
    }

    impl ObjectImpl for Stream {
        fn signals() -> &'static [Signal] {
            static SIGNALS: LazyLock<Vec<Signal>> = LazyLock::new(|| {
                vec![Signal::builder("closed").param_types([glib::Error::static_type()]).run_last().build()]
            });
            &SIGNALS
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: LazyLock<Vec<glib::ParamSpec>> =
                LazyLock::new(|| vec![glib::ParamSpecUInt64::builder("dropped").read_only().build()]);
            &PROPERTIES
        }

        fn property(&self, _id: usize, _pspec: &glib::ParamSpec) -> glib::Value {
            self.dropped().to_value()
        }

        fn dispose(&self) {
            self.end();
        }
    }

    impl Stream {
        /// How many items the stream dropped because it was full.
        pub(super) fn dropped(&self) -> u64 {
            self.shared.get().map_or(0, |shared| shared.queue.lock().dropped)
        }

        /// Ends the stream for its host: drops what waits, and revokes the
        /// registration unless the library dropped the callback already.
        /// Later calls do nothing.
        pub(super) fn end(&self) {
            let items = self.shared.get().map(|shared| {
                let mut queue = shared.queue.lock();
                queue.ended = true;
                core::mem::take(&mut queue.items)
            });
            // Outside the lock: the revocation drops the callback, whose
            // sender takes it.
            drop(items);
            let revoke = self.revoke.lock().take();
            if let Some((registration, revoke)) = revoke {
                let mut registrations = REGISTRATIONS.lock();
                // A later registration replaced this one, which the library
                // drops on its own.
                if registrations.latest.get(&registration.key) != Some(&registration.serial) {
                    return;
                }
                registrations.latest.remove(&registration.key);
                // The library dropped the callback already, as when it
                // released the callback's object.
                let registered = self.shared.get().is_some_and(|shared| !shared.queue.lock().closed);
                if registered {
                    // The revocation is the binding's own call; one that
                    // panics leaves the callback registered, and its calls
                    // dropped.
                    let _ = mln_engine::exec::panic::catch(revoke);
                }
            }
        }
    }
}

glib::wrapper! {
    /// The base of the stream classes.
    pub(crate) struct Stream(ObjectSubclass<imp::Stream>);
}

/// What a stream class implements: nothing beyond its own `item` signal.
pub(crate) trait StreamImpl: ObjectImpl + ObjectSubclass<Type: IsA<Stream>> {}

// SAFETY: the class adds no virtual methods, and a subclass's class and
// instance structs begin with the stream's.
unsafe impl<T: StreamImpl> IsSubclassable<T> for Stream {}

/// The signals of a stream class whose items are of `item`, a boxed type.
pub(crate) fn item_signals(item: glib::Type) -> Vec<Signal> {
    vec![Signal::builder("item").param_types([item]).run_last().build()]
}

/// `maplibre_stream_get_type()`.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn maplibre_stream_get_type() -> glib::ffi::GType {
    super::export_infallible(|| Stream::static_type().into_glib())
}

/// `maplibre_stream_close()`: ends the stream.
///
/// # Safety
///
/// `stream` is null or a live `GTypeInstance`.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn maplibre_stream_close(stream: super::object::Ptr<Stream>) {
    super::export_infallible(|| {
        if !stream.is_null() {
            // SAFETY: the caller vouches for a live instance.
            let stream = unsafe { Stream::from_glib_borrow(stream) };
            stream.imp().end();
        }
    });
}

/// `maplibre_stream_get_dropped()`: how many items the stream dropped
/// because it was full.
///
/// # Safety
///
/// `stream` is null or a live `GTypeInstance`.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn maplibre_stream_get_dropped(stream: super::object::Ptr<Stream>) -> u64 {
    super::export_infallible(|| {
        if stream.is_null() {
            return 0;
        }
        // SAFETY: the caller vouches for a live instance.
        let stream = unsafe { Stream::from_glib_borrow(stream) };
        stream.imp().dropped()
    })
}
