//! Objects of the binding surface as the Kotlin objects that hold them.
//!
//! Kotlin holds an object by its handle, a key of the binding's table, whose
//! entry holds the object in a [`Handle`] until Kotlin drops it, once its
//! Kotlin object is collected. A call that consumes the object retires its
//! [`Handle`], as does a release or dispose that succeeds, or the end of the
//! teardown that it started for an object with methods that take it after a
//! release. A handle never names another entry once its own is gone, so a
//! stale one fails the call that names it rather than reaching another
//! object.
//!
//! An object that Kotlin owns, such as a constructor's, is its owner's: the
//! table notes its handle by the object, which compares by identity, so that
//! an object that the library hands back, such as an event's map, names the
//! handle whose Kotlin object holds it, and Kotlin finds that object.

use core::any::{Any, TypeId};
use core::hash::Hash;
use std::sync::{Arc, LazyLock};
use std::thread::ThreadId;

use jni::EnvUnowned;
use jni::objects::JClass;
use mln_runtime::Completion;
use mln_style::error::Error;
use mln_style::hash::HashMap;
use parking_lot::Mutex;

use super::Failure;

/// An object of the binding surface: a clone shares it, and objects compare
/// by identity.
pub(crate) trait Object: Clone + Eq + Hash + Send + Sync + 'static {}

impl<T: Clone + Eq + Hash + Send + Sync + 'static> Object for T {}

/// The object that a handle holds, until a call consumes it or tears it
/// down.
pub(crate) struct Handle<T> {
    /// The handle's key in the table.
    key: i64,
    /// The object, shared with the end of a teardown that retires it.
    object: Arc<Mutex<Slot<T>>>,
    /// What errors call the object, such as "runtime".
    what: &'static str,
    /// The thread that the first thread-bound call came from.
    thread: Mutex<Option<ThreadId>>,
}

/// What a call needs of the handle that it takes its object from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Access {
    /// The call belongs to the thread that made the first such call on the
    /// object, and fails as from the wrong thread on any other.
    pub(crate) thread_bound: bool,
    /// The call takes an object whose release is pending.
    pub(crate) after_release: bool,
}

enum Slot<T> {
    Live(T),
    /// A call took the object.
    Consumed,
    /// A release of the object is pending, which only the calls that take
    /// it after a release still take it from.
    Releasing(T),
    /// A release or dispose of the object succeeded, or Kotlin closed it.
    Released,
}

impl<T: Clone + Eq + Hash + Send + 'static> Handle<T> {
    fn new(key: i64, object: T, what: &'static str) -> Self {
        Self { key, object: Arc::new(Mutex::new(Slot::Live(object))), what, thread: Mutex::new(None) }
    }

    /// The object, for a call.
    pub(crate) fn get(&self) -> Result<T, Failure> {
        match &*self.object.lock() {
            Slot::Live(object) => Ok(object.clone()),
            retired => Err(self.retired(retired)),
        }
    }

    /// The object, for a call that needs `access`.
    pub(crate) fn get_as(&self, access: Access) -> Result<T, Failure> {
        let object = match &*self.object.lock() {
            Slot::Live(object) => object.clone(),
            Slot::Releasing(object) if access.after_release => object.clone(),
            retired => return Err(self.retired(retired)),
        };
        if access.thread_bound {
            let current = std::thread::current().id();
            if *self.thread.lock().get_or_insert(current) != current {
                return Err(Failure::WrongThread(format!(
                    "the {} belongs to the thread that first called one of its thread-bound methods",
                    self.what
                )));
            }
        }
        Ok(object)
    }

    /// The object, unless a call retired it, as a dispose wants, which does
    /// nothing then.
    pub(crate) fn live(&self) -> Option<T> {
        match &*self.object.lock() {
            Slot::Live(object) | Slot::Releasing(object) => Some(object.clone()),
            Slot::Consumed | Slot::Released => None,
        }
    }

    /// Marks the object's release as pending, once its release starts: only
    /// the calls that take it after a release take it until
    /// [`release`](Self::release).
    pub(crate) fn begin_release(&self) {
        let mut slot = self.object.lock();
        if let Slot::Live(object) = &*slot {
            *slot = Slot::Releasing(object.clone());
        }
    }

    /// The object, for a dispose whose teardown ends later, which marks the
    /// object's release as pending as [`begin_release`](Self::begin_release)
    /// does. `None` when a release or dispose is pending already, or a call
    /// retired the object, which leaves nothing to do.
    pub(crate) fn begin_dispose(&self) -> Option<T> {
        let mut slot = self.object.lock();
        let Slot::Live(object) = &*slot else { return None };
        let object = object.clone();
        *slot = Slot::Releasing(object.clone());
        Some(object)
    }

    /// Retires the handle once `ended`, the teardown that a release or
    /// dispose started, ends: until then, only the calls that take the
    /// object after a release take it.
    pub(crate) fn release_when<V: Send + 'static>(&self, ended: Completion<V>) -> Completion<V>
    where
        T: Send + 'static,
    {
        let (slot, key) = (Arc::clone(&self.object), self.key);
        let (completion, resolve) = Completion::channel();
        ended.on_complete(move |result| {
            let released = core::mem::replace(&mut *slot.lock(), Slot::Released);
            retire(key, released);
            resolve(result);
        });
        completion
    }

    /// The object, for a call that consumes it: the handle is retired
    /// whatever the call returns.
    pub(crate) fn take(&self) -> Result<T, Failure> {
        let taken = core::mem::replace(&mut *self.object.lock(), Slot::Consumed);
        match taken {
            Slot::Live(object) => {
                forget_owner(&object, self.key);
                Ok(object)
            }
            retired => {
                let error = self.retired(&retired);
                *self.object.lock() = retired;
                Err(error)
            }
        }
    }

    /// Retires the handle once a call that ends its object succeeds, so that
    /// later calls fail as they do after a consuming call.
    pub(crate) fn consume(&self) {
        let consumed = core::mem::replace(&mut *self.object.lock(), Slot::Consumed);
        retire(self.key, consumed);
    }

    /// Retires the handle once a release or dispose of its object succeeds,
    /// or Kotlin closes it, so that later calls fail.
    pub(crate) fn release(&self) {
        let released = core::mem::replace(&mut *self.object.lock(), Slot::Released);
        retire(self.key, released);
    }

    fn retired(&self, slot: &Slot<T>) -> Failure {
        let message = match slot {
            Slot::Released | Slot::Releasing(_) => format!("the {} was released", self.what),
            _ => format!("the {} was consumed by an earlier call", self.what),
        };
        Error::invalid_state(message).into()
    }
}

/// Drops the object of `slot`, which handle `key` retired, and forgets it
/// as its owner's. Outside the slot's lock: the object's drop may run its
/// teardown.
fn retire<T: Eq + Hash + Send + 'static>(key: i64, slot: Slot<T>) {
    if let Slot::Live(object) | Slot::Releasing(object) = slot {
        forget_owner(&object, key);
    }
}

/// Forgets handle `key` as the owner of `object`, if it is.
fn forget_owner<T: Eq + Hash + Send + 'static>(object: &T, key: i64) {
    TABLE.lock().owners.forget(object, key);
}

/// What the table holds of an entry, whatever its object's type.
trait Entry: Send + Sync {
    fn as_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;

    /// Retires the object, as Kotlin's close of a single-phase object does.
    fn close(&self);

    /// Forgets the entry's object as its owner's, if it is, as the entry
    /// goes.
    fn forget(&self, owners: &mut Owners);
}

impl<T: Object> Entry for Handle<T> {
    fn as_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }

    fn close(&self) {
        self.release();
    }

    fn forget(&self, owners: &mut Owners) {
        if let Some(object) = self.live() {
            owners.forget(&object, self.key);
        }
    }
}

/// The handles of the objects that Kotlin owns, by object, for each type.
#[derive(Default)]
struct Owners(HashMap<TypeId, Box<dyn Any + Send>>);

impl Owners {
    fn of<T: Eq + Hash + Send + 'static>(&mut self) -> &mut HashMap<T, i64> {
        let map = self.0.entry(TypeId::of::<T>()).or_insert_with(|| Box::new(HashMap::<T, i64>::default()));
        // The map under `T`'s type is always a map of `T`s.
        map.downcast_mut().unwrap_or_else(|| unreachable!("the owners of a type hold its objects"))
    }

    fn forget<T: Eq + Hash + Send + 'static>(&mut self, object: &T, handle: i64) {
        let owners = self.of::<T>();
        if owners.get(object) == Some(&handle) {
            owners.remove(object);
        }
    }
}

#[derive(Default)]
struct Table {
    /// The last handle given out; handles start at 1, so that 0 names none.
    last: i64,
    entries: HashMap<i64, Arc<dyn Entry>>,
    owners: Owners,
}

static TABLE: LazyLock<Mutex<Table>> = LazyLock::new(|| Mutex::new(Table::default()));

impl Table {
    fn insert<T: Object>(&mut self, object: T, what: &'static str) -> i64 {
        self.last += 1;
        self.entries.insert(self.last, Arc::new(Handle::new(self.last, object, what)));
        self.last
    }
}

/// The handle of the object of entry `handle`.
pub(crate) fn handle<T: Object>(handle: i64) -> Result<Arc<Handle<T>>, Failure> {
    let entry = TABLE.lock().entries.get(&handle).map(Arc::clone);
    let entry = entry.ok_or_else(|| Error::invalid_state("the object was released"))?;
    entry.as_any().downcast().map_err(|_| Error::invalid_argument("an object of another type").into())
}

/// A new entry of `object`, which Kotlin owns: its owner's handle, if
/// another entry is, and its own, which becomes the owner's otherwise.
pub(crate) fn own<T: Object>(object: T, what: &'static str) -> (i64, i64) {
    let mut table = TABLE.lock();
    let owner = table.owners.of::<T>().get(&object).copied().unwrap_or(0);
    let handle = table.insert(object.clone(), what);
    if owner == 0 {
        table.owners.of::<T>().insert(object, handle);
    }
    (owner, handle)
}

/// A new entry of `object`, which Kotlin gets lent: its owner's handle, if
/// any, and its own.
pub(crate) fn lend<T: Object>(object: T, what: &'static str) -> (i64, i64) {
    let mut table = TABLE.lock();
    let owner = table.owners.of::<T>().get(&object).copied().unwrap_or(0);
    (owner, table.insert(object, what))
}

/// Drops the entry of `handle`, whose Kotlin object is gone.
#[unsafe(no_mangle)]
#[expect(unsafe_code, reason = "a JNI export, by its Java name")]
extern "system" fn Java_org_maplibre_mln_JniRuntime_dropHandle<'local>(
    _: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
) {
    let dropped = mln_engine::exec::panic::catch(|| {
        let entry = {
            let mut table = TABLE.lock();
            let entry = table.entries.remove(&handle);
            if let Some(entry) = &entry {
                entry.forget(&mut table.owners);
            }
            entry
        };
        // Outside the lock: the object's drop may run its teardown.
        drop(entry);
    });
    if let Err(message) = dropped {
        tracing::error!(target: crate::log_target::GENERAL, message, "a panic stopped a handle's drop");
    }
}

/// Retires the object of `handle`, as Kotlin's close of a single-phase
/// object does.
#[unsafe(no_mangle)]
#[expect(unsafe_code, reason = "a JNI export, by its Java name")]
extern "system" fn Java_org_maplibre_mln_JniRuntime_closeHandle<'local>(
    _: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
) {
    let closed = mln_engine::exec::panic::catch(|| {
        let entry = TABLE.lock().entries.get(&handle).map(Arc::clone);
        if let Some(entry) = entry {
            entry.close();
        }
    });
    if let Err(message) = closed {
        tracing::error!(target: crate::log_target::GENERAL, message, "a panic stopped a handle's close");
    }
}
