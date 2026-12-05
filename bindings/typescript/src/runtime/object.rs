//! Objects of the binding surface as JavaScript objects.
//!
//! Each object of the surface has one JavaScript object at a time, an
//! instance of its generated class, which wraps the object's [`Handle`].
//! A constructor adopts the instance that `new` made ([`Identity::adopt`]);
//! an object that the library returns gets an instance that the package's
//! `create` hook makes without running the constructor
//! ([`Identity::wrap`]). The class's [`Identity`] maps the surface's object,
//! which compares by identity, to a weak reference to its instance, per
//! environment, so that a result or an event that names an object gives the
//! host's own.
//!
//! A call that consumes the object retires its handle, as does a release or
//! dispose that succeeds, a scope's close, or the end of the teardown that it
//! started for an object with methods that take it after a release. Its
//! entry goes then, or when the instance is collected, so that only a live
//! handle keeps the object: a view ends as its scope closes, not once the
//! collector finds it.

use core::any::Any;
use core::hash::Hash;
use std::sync::{Arc, LazyLock};
use std::thread::ThreadId;

use mln_runtime::Completion;
use mln_style::error::Error;
use mln_style::hash::HashMap;
use parking_lot::Mutex;

use super::{Args, Cx, JsResult, Name, Ref, Throw, Value, throw};

/// What a JavaScript object of the module wraps: an object's handle, a
/// stream or a signal.
pub(crate) trait Wrappable: Any + Send + Sync {
    /// The handle, to downcast to its type.
    fn as_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;

    /// Whether the object is still live, so that a teardown has work to do.
    fn is_live(&self) -> bool;

    /// Ends the object now, as a scope's `close` does.
    fn close(&self);
}

/// What a wrapped object's finalization does besides dropping it.
pub(crate) type Finalize = Box<dyn FnOnce(&mut Cx) + Send>;

/// What a wrapped JavaScript object holds until it's collected: its handle,
/// and what its finalization does besides dropping it.
pub(crate) struct Wrapped {
    pub(crate) object: Arc<dyn Wrappable>,
    pub(crate) finalize: Option<Finalize>,
}

/// Removes a handle's entry from its class's [`Identity`].
type Forget = Box<dyn FnOnce() + Send>;

/// The object that a JavaScript object holds, until a call consumes it or
/// tears it down.
pub(crate) struct Handle<T> {
    /// The object, shared with the end of a teardown that retires it.
    shared: Arc<Shared<T>>,
    /// What errors call the object, such as "runtime".
    what: &'static str,
    /// The thread that the first thread-bound call came from.
    thread: Mutex<Option<ThreadId>>,
}

/// What a handle shares with the end of a teardown that retires it.
struct Shared<T> {
    slot: Mutex<Slot<T>>,
    /// Removes the handle's entry from its class's identities, once.
    forget: Mutex<Option<Forget>>,
}

impl<T> Shared<T> {
    /// Retires the handle, as `to` says, and drops its entry.
    fn retire(&self, to: Slot<T>) {
        let retired = core::mem::replace(&mut *self.slot.lock(), to);
        // Outside the lock: the object's drop may run its teardown.
        drop(retired);
        self.forget();
    }

    fn forget(&self) {
        let forget = self.forget.lock().take();
        if let Some(forget) = forget {
            forget();
        }
    }
}

/// What a call needs of the handle that it takes its object from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Access {
    /// The call belongs to the thread that made the first such call on the
    /// object, and throws "wrong-thread" on any other.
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
    /// A release or dispose of the object succeeded.
    Released,
}

impl<T: Clone + Send + 'static> Handle<T> {
    fn new(object: T, what: &'static str, forget: Forget) -> Self {
        let shared = Shared { slot: Mutex::new(Slot::Live(object)), forget: Mutex::new(Some(forget)) };
        Self { shared: Arc::new(shared), what, thread: Mutex::new(None) }
    }

    /// The object, for a call.
    pub(crate) fn get(&self, cx: &mut Cx) -> JsResult<T> {
        match &*self.shared.slot.lock() {
            Slot::Live(object) => Ok(object.clone()),
            retired => Err(self.retired(cx, retired)),
        }
    }

    /// The object, for a call that needs `access`.
    pub(crate) fn get_as(&self, cx: &mut Cx, access: Access) -> JsResult<T> {
        let object = match &*self.shared.slot.lock() {
            Slot::Live(object) => object.clone(),
            Slot::Releasing(object) if access.after_release => object.clone(),
            retired => return Err(self.retired(cx, retired)),
        };
        if access.thread_bound {
            let current = std::thread::current().id();
            if *self.thread.lock().get_or_insert(current) != current {
                let message = format!(
                    "the {} belongs to the thread that first called one of its thread-bound methods",
                    self.what
                );
                return Err(cx.library_error("wrong-thread", &message));
            }
        }
        Ok(object)
    }

    /// The object, unless a call retired it, as a dispose wants, which does
    /// nothing then.
    pub(crate) fn live(&self) -> Option<T> {
        match &*self.shared.slot.lock() {
            Slot::Live(object) | Slot::Releasing(object) => Some(object.clone()),
            Slot::Consumed | Slot::Released => None,
        }
    }

    /// Marks the object's release as pending, once its release starts: only
    /// the calls that take it after a release take it until it ends.
    pub(crate) fn begin_release(&self) {
        let mut slot = self.shared.slot.lock();
        if let Slot::Live(object) = &*slot {
            *slot = Slot::Releasing(object.clone());
        }
    }

    /// The object, for a dispose whose teardown ends later, which marks the
    /// object's release as pending. `None` when a release or dispose is
    /// pending already, or a call retired the object, which leaves nothing
    /// to do.
    pub(crate) fn begin_dispose(&self) -> Option<T> {
        let mut slot = self.shared.slot.lock();
        let Slot::Live(object) = &*slot else { return None };
        let object = object.clone();
        *slot = Slot::Releasing(object.clone());
        Some(object)
    }

    /// Retires the handle once `ended`, the teardown that a dispose started,
    /// ends.
    pub(crate) fn release_when(&self, ended: Completion<()>) {
        let shared = Arc::clone(&self.shared);
        ended.on_complete(move |_| shared.retire(Slot::Released));
    }

    /// `released`, a release's completion, which retires the handle once it
    /// completes, whatever its result.
    pub(crate) fn release_after<U: Send + 'static>(&self, released: Completion<U>) -> Completion<U> {
        let shared = Arc::clone(&self.shared);
        let (completion, complete) = Completion::channel();
        released.on_complete(move |result| {
            shared.retire(Slot::Released);
            complete(result);
        });
        completion
    }

    /// The object, for a call that consumes it: the handle is retired
    /// whatever the call returns.
    pub(crate) fn take(&self, cx: &mut Cx) -> JsResult<T> {
        let taken = core::mem::replace(&mut *self.shared.slot.lock(), Slot::Consumed);
        match taken {
            Slot::Live(object) => {
                self.shared.forget();
                Ok(object)
            }
            retired => {
                let error = self.retired(cx, &retired);
                *self.shared.slot.lock() = retired;
                Err(error)
            }
        }
    }

    /// Retires the handle once a call that ends its object succeeds.
    pub(crate) fn consume(&self) {
        self.shared.retire(Slot::Consumed);
    }

    /// Retires the handle once a release or dispose of its object succeeds.
    pub(crate) fn release(&self) {
        self.shared.retire(Slot::Released);
    }

    fn retired(&self, cx: &mut Cx, slot: &Slot<T>) -> Throw {
        let message = match slot {
            Slot::Released | Slot::Releasing(_) => format!("the {} was released", self.what),
            _ => format!("the {} was consumed by an earlier call", self.what),
        };
        throw(cx, Error::invalid_state(message))
    }
}

impl<T: Clone + Send + Sync + 'static> Wrappable for Handle<T> {
    fn as_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }

    fn is_live(&self) -> bool {
        matches!(*self.shared.slot.lock(), Slot::Live(_))
    }

    fn close(&self) {
        self.release();
    }
}

/// The JavaScript objects of a class's objects, by environment and object.
pub(crate) struct Identity<T> {
    /// The class's id, which the package's `create` hook makes an instance
    /// of.
    id: &'static str,
    /// What errors call the object, such as "runtime".
    what: &'static str,
    objects: LazyLock<Mutex<HashMap<(usize, T), Entry>>>,
}

/// A JavaScript object's weak reference, which its finalizer deletes, and
/// which registration made it.
struct Entry {
    reference: Ref,
    serial: u64,
}

/// Each registration's serial, so that a retired or collected object
/// removes only its own entry.
static SERIAL: Mutex<u64> = Mutex::new(0);

impl<T: Clone + Eq + Hash + Send + Sync + 'static> Identity<T> {
    pub(crate) const fn new(id: &'static str, what: &'static str) -> Self {
        Self { id, what, objects: LazyLock::new(|| Mutex::new(HashMap::default())) }
    }

    /// The JavaScript object of `object`: the one that holds it already, or
    /// a new instance of its class.
    pub(crate) fn wrap(&'static self, cx: &mut Cx, object: T) -> JsResult<Value> {
        let key = (cx.env_id(), object.clone());
        let known = self.objects.lock().get(&key).map(|entry| Ref::alias(&entry.reference));
        // The entry goes before its finalizer deletes the reference, both on
        // this thread, so a reference that the map holds is live.
        if let Some(known) = known
            && let Some(value) = cx.deref(&known)?
        {
            return Ok(value);
        }
        let instance = cx.create(self.id)?;
        self.adopt(cx, &instance, object)?;
        Ok(instance)
    }

    /// Makes `instance` the JavaScript object of `object`, as a constructor
    /// does for the object it made.
    pub(crate) fn adopt(&'static self, cx: &mut Cx, instance: &Value, object: T) -> JsResult<()> {
        let env = cx.env_id();
        let serial = {
            let mut serial = SERIAL.lock();
            *serial += 1;
            *serial
        };
        let key = (env, object.clone());
        let forget = Box::new(move || self.forget(&key, serial));
        let handle = Arc::new(Handle::new(object.clone(), self.what, forget));
        let reference = cx.reference(*instance, false)?;
        let alias = Ref::alias(&reference);
        let shared = Arc::clone(&handle.shared);
        let finalize = Box::new(move |cx: &mut Cx| {
            shared.forget();
            cx.delete(reference);
        });
        if let Err(error) = cx.wrap(*instance, Wrapped { object: handle, finalize: Some(finalize) }) {
            cx.delete(alias);
            return Err(error);
        }
        self.objects.lock().insert((env, object), Entry { reference: alias, serial });
        Ok(())
    }

    /// The handle that `value`, an instance of the class, holds.
    pub(crate) fn handle(&'static self, cx: &mut Cx, value: &Value, name: Name<'_>) -> JsResult<Arc<Handle<T>>> {
        let wrapped = cx.unwrap(*value)?.and_then(|wrapped| wrapped.as_any().downcast::<Handle<T>>().ok());
        wrapped.ok_or_else(|| super::value::type_error(cx, name, &format!("a {}", self.what)))
    }

    /// Removes `key`'s entry, as its handle retires or its JavaScript object
    /// is collected, unless another registration holds it by now.
    fn forget(&self, key: &(usize, T), serial: u64) {
        let removed = {
            let mut objects = self.objects.lock();
            let current = objects.get(key).is_some_and(|entry| entry.serial == serial);
            if current { objects.remove_entry(key) } else { None }
        };
        // Outside the lock: the key's object may run its teardown as it
        // drops.
        drop(removed);
    }
}

/// `objectIsLive(object)`: whether `object` still holds its object, so
/// that a teardown has work to do.
pub(crate) fn is_live(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let live = cx.unwrap(args.get(0))?.is_some_and(|wrapped| wrapped.is_live());
    cx.boolean(live)
}

/// `objectClose(object)`: ends `object` now, as a scope's `close` does.
pub(crate) fn close(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    if let Some(wrapped) = cx.unwrap(args.get(0))? {
        wrapped.close();
    }
    cx.undefined()
}
