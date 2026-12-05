//! Objects of the binding surface as `GObject`s.
//!
//! A generated class keeps its object in a [`Holder`], which its constructor
//! fills and which a call that consumes the object retires, as does a release
//! or dispose that succeeds. Each object has one `GObject` at a time: its
//! class's [`Identity`] maps the surface's object, which compares by
//! identity, to a `GWeakRef` of its `GObject`, so that a result or an item
//! that names an object gives the host's own. The entry goes as the `GObject`
//! is finalized, which drops the class's clone of the object, and dropping
//! one never blocks. A scope's object, which ends as its last clone drops,
//! drops the class's clones as its `close()` ends it.

use core::hash::Hash;
use std::sync::{Arc, LazyLock, OnceLock};
use std::thread::ThreadId;

use glib::prelude::*;
use glib::translate::{Borrowed, IntoGlib as _};
use mln_runtime::Completion;
use mln_style::error::Error;
use mln_style::hash::HashMap;
use parking_lot::Mutex;

use super::Name;

/// A pointer to an instance of the class `T`, as an export takes and returns
/// it.
pub(crate) type Ptr<T> = *mut <T as ObjectType>::GlibType;

/// The class `T`'s instance at `pointer`, for an export's call: an error
/// for null, or an instance of another class.
///
/// # Safety
///
/// `pointer` is null or a live `GTypeInstance`.
pub(crate) unsafe fn borrow<T>(pointer: Ptr<T>, name: Name<'_>) -> Result<Borrowed<T>, Error>
where
    T: ObjectType + StaticType + glib::translate::FromGlibPtrBorrow<Ptr<T>>,
{
    if pointer.is_null() {
        return Err(Error::invalid_argument(format!("{name} must not be NULL")));
    }
    // SAFETY: the caller vouches for a live instance.
    let instance =
        unsafe { glib::gobject_ffi::g_type_check_instance_is_a(pointer.cast(), T::static_type().into_glib()) };
    if instance == glib::ffi::GFALSE {
        return Err(Error::invalid_argument(format!("{name} isn't a {}", T::static_type().name())));
    }
    // SAFETY: a live instance of `T`.
    Ok(unsafe { T::from_glib_borrow(pointer) })
}

/// The class `T`'s instance at `pointer`, or none for null.
///
/// # Safety
///
/// As for [`borrow`].
pub(crate) unsafe fn borrow_optional<T>(pointer: Ptr<T>, name: Name<'_>) -> Result<Option<Borrowed<T>>, Error>
where
    T: ObjectType + StaticType + glib::translate::FromGlibPtrBorrow<Ptr<T>>,
{
    if pointer.is_null() {
        return Ok(None);
    }
    // SAFETY: as the caller vouches.
    unsafe { borrow(pointer, name) }.map(Some)
}

/// The object that a `GObject` holds, from its constructor on, until a call
/// consumes it or tears it down.
pub(crate) struct Holder<T>(OnceLock<Handle<T>>);

impl<T> Default for Holder<T> {
    fn default() -> Self {
        Self(OnceLock::new())
    }
}

impl<T: Clone> Holder<T> {
    /// Fills the holder of a new `GObject` with `object`, which errors call
    /// `what`, such as "runtime".
    pub(crate) fn fill(&self, object: T, what: &'static str) {
        let _ = self.0.set(Handle::new(object, what));
    }

    /// The handle, or the error of an instance that no constructor made, as
    /// `g_object_new()` makes one.
    pub(crate) fn handle(&self) -> Result<&Handle<T>, Error> {
        self.0.get().ok_or_else(|| Error::invalid_state("the object wasn't made by one of its constructors"))
    }

    /// The object, for a call.
    pub(crate) fn get(&self) -> Result<T, Error> {
        self.handle()?.get()
    }

    /// The object that the `GObject` stands for, whatever happened to it
    /// since: the key of its class's [`Identity`], until a scope's `close()`
    /// ends it.
    pub(crate) fn identity(&self) -> Option<T> {
        self.0.get()?.identity.lock().clone()
    }
}

/// The object that a `GObject` holds.
pub(crate) struct Handle<T> {
    /// The object, shared with the end of a teardown that retires it.
    object: Arc<Mutex<Slot<T>>>,
    /// The object that the `GObject` stands for, which its class's
    /// [`Identity`] maps to it until it's finalized, or a scope's `close()`
    /// ends it.
    identity: Mutex<Option<T>>,
    /// What errors call the object, such as "runtime".
    what: &'static str,
    /// The thread that the first thread-bound call came from.
    thread: Mutex<Option<ThreadId>>,
}

enum Slot<T> {
    Live(T),
    /// A call took the object.
    Consumed,
    /// A release of the object is pending, which only the calls that take
    /// it after a release still take it from.
    Releasing(T),
    /// A release or dispose of the object succeeded.
    Released,
}

/// The error of a thread-bound call from another thread than the object's.
#[derive(Debug)]
pub(crate) struct WrongThread(pub(crate) String);

impl<T: Clone> Handle<T> {
    fn new(object: T, what: &'static str) -> Self {
        Self {
            identity: Mutex::new(Some(object.clone())),
            object: Arc::new(Mutex::new(Slot::Live(object))),
            what,
            thread: Mutex::new(None),
        }
    }

    /// The object, for a call.
    pub(crate) fn get(&self) -> Result<T, Error> {
        match &*self.object.lock() {
            Slot::Live(object) => Ok(object.clone()),
            retired => Err(self.retired(retired)),
        }
    }

    /// The object, for a call that also takes it while its release is
    /// pending.
    pub(crate) fn get_after_release(&self) -> Result<T, Error> {
        match &*self.object.lock() {
            Slot::Live(object) | Slot::Releasing(object) => Ok(object.clone()),
            retired => Err(self.retired(retired)),
        }
    }

    /// The object while it's live or its release is pending, as a dispose
    /// wants, which does nothing otherwise.
    pub(crate) fn live(&self) -> Option<T> {
        match &*self.object.lock() {
            Slot::Live(object) | Slot::Releasing(object) => Some(object.clone()),
            Slot::Consumed | Slot::Released => None,
        }
    }

    /// Checks that a thread-bound call comes from the object's thread: the
    /// first that made one.
    pub(crate) fn check_thread(&self) -> Result<(), WrongThread> {
        let current = std::thread::current().id();
        if *self.thread.lock().get_or_insert(current) == current {
            return Ok(());
        }
        Err(WrongThread(format!(
            "the {} belongs to the thread that first called one of its thread-bound methods",
            self.what
        )))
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

    /// The object, for a call that consumes it: the handle is retired
    /// whatever the call returns.
    pub(crate) fn take(&self) -> Result<T, Error> {
        let taken = core::mem::replace(&mut *self.object.lock(), Slot::Consumed);
        match taken {
            Slot::Live(object) => Ok(object),
            retired => {
                let error = self.retired(&retired);
                *self.object.lock() = retired;
                Err(error)
            }
        }
    }

    /// The completion of `ended`, a release that retires the handle once it
    /// ends, whatever its result.
    pub(crate) fn released_by(&self, ended: Completion<()>) -> Completion<()>
    where
        T: Send + 'static,
    {
        let slot = Arc::clone(&self.object);
        let (completion, resolve) = Completion::channel();
        ended.on_complete(move |result| {
            let released = core::mem::replace(&mut *slot.lock(), Slot::Released);
            // Outside the lock: the object's drop may run its teardown.
            drop(released);
            resolve(result);
        });
        completion
    }

    /// Retires the handle once a call that retires its object succeeds, so
    /// that later calls fail.
    pub(crate) fn consume(&self) {
        let consumed = core::mem::replace(&mut *self.object.lock(), Slot::Consumed);
        // Outside the lock: the object's drop may run its teardown.
        drop(consumed);
    }

    /// Retires the handle once a release or dispose of its object succeeds,
    /// so that later calls fail.
    pub(crate) fn release(&self) {
        let released = core::mem::replace(&mut *self.object.lock(), Slot::Released);
        // Outside the lock: the object's drop may run its teardown.
        drop(released);
    }

    fn retired(&self, slot: &Slot<T>) -> Error {
        let message = match slot {
            Slot::Released | Slot::Releasing(_) => format!("the {} was released", self.what),
            _ => format!("the {} was consumed by an earlier call", self.what),
        };
        Error::invalid_state(message)
    }
}

/// Clones of the class `T`'s `count` instances at `pointer`, which the
/// caller lends.
///
/// # Safety
///
/// `pointer` is null or points to `count` pointers, each null or a live
/// `GTypeInstance`.
#[expect(dead_code, reason = "the surface's records take no list of objects from a host yet")]
pub(crate) unsafe fn borrow_list<T>(pointer: *const Ptr<T>, count: usize, name: Name<'_>) -> Result<Vec<T>, Error>
where
    T: ObjectType + StaticType + glib::translate::FromGlibPtrBorrow<Ptr<T>>,
{
    // SAFETY: as the caller vouches.
    let pointers = unsafe { super::value::list(pointer, count, name) }?;
    pointers
        .into_iter()
        .enumerate()
        // SAFETY: as the caller vouches.
        .map(|(index, item)| unsafe { borrow::<T>(item, Name::Item(&name, index)) }.map(|object| (*object).clone()))
        .collect()
}

/// The `GObject`s of a record's list, which the caller borrows, in an array
/// that the caller frees with `g_free()`, with their length in `count`.
///
/// # Safety
///
/// `count` is null or writable.
#[expect(dead_code, reason = "the surface's records return no list of objects yet")]
pub(crate) unsafe fn lend_list<T: ObjectType>(objects: &[T], count: *mut usize) -> *mut Ptr<T> {
    let pointers: Vec<Ptr<T>> = objects.iter().map(ObjectType::as_ptr).collect();
    // SAFETY: as the caller vouches.
    unsafe { super::value::list_out(&pointers, count) }
}

/// The object of a record's field, which a record that crosses into the
/// library must hold.
pub(crate) fn field<'a, W>(object: Option<&'a W>, name: Name<'_>) -> Result<&'a W, Error> {
    object.ok_or_else(|| Error::invalid_argument(format!("{name} must not be NULL")))
}

/// The `GObject`s of a class's objects, by object.
pub(crate) struct Identity<T, W: ObjectType> {
    objects: LazyLock<Mutex<HashMap<T, glib::WeakRef<W>>>>,
}

impl<T: Clone + Eq + Hash + Send + Sync + 'static, W: ObjectType + Send + Sync> Identity<T, W> {
    pub(crate) const fn new() -> Self {
        Self { objects: LazyLock::new(|| Mutex::new(HashMap::default())) }
    }

    /// The `GObject` of `object`: the one that holds it already, or
    /// `make`'s, which becomes its `GObject`.
    pub(crate) fn wrap(&'static self, object: T, make: impl FnOnce(T) -> W) -> W {
        let mut objects = self.objects.lock();
        if let Some(existing) = objects.get(&object).and_then(glib::WeakRef::upgrade) {
            return existing;
        }
        let created = make(object.clone());
        let replaced = objects.insert(object, created.downgrade());
        drop(objects);
        // Outside the lock: the stale entry's object may run its teardown.
        drop(replaced);
        created
    }

    /// Ends a scope's object, whose last clone's drop ends it: retires
    /// `handle`, and drops its clone and the class's own, which would keep
    /// it.
    pub(crate) fn end(&self, handle: &Handle<T>) {
        let identity = handle.identity.lock().take();
        let removed = identity.as_ref().and_then(|object| self.objects.lock().remove_entry(object));
        handle.release();
        // Outside the lock: the object's drop runs its end.
        drop((removed, identity));
    }

    /// Removes `object`'s entry as its `GObject` is finalized, unless another
    /// `GObject` holds it by now.
    pub(crate) fn forget(&self, object: &T) {
        let (removed, holder) = {
            let mut objects = self.objects.lock();
            // The holder's strong reference outlives the lock: if it's the
            // last one, its finalize forgets its object, which takes the lock.
            let holder = objects.get(object).map(glib::WeakRef::upgrade);
            let removed = match holder {
                Some(None) => objects.remove_entry(object),
                _ => None,
            };
            (removed, holder)
        };
        // Outside the lock: the object's drop may run its teardown, and the
        // holder's its finalize.
        drop((removed, holder));
    }
}
