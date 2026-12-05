//! Objects of the binding surface as Python objects.
//!
//! A generated class holds its object in a [`Handle`], which a call that
//! consumes the object retires, as does a release or dispose that succeeds,
//! or the end of the teardown that it started for an object with methods
//! that take it after a release. Each object has one Python object at a time:
//! its class's [`Identity`] maps the surface's object, which compares by
//! identity, to a weak reference to the Python object, so that a result or
//! an event that names an object gives the host's own. The entry goes when
//! the Python object is finalized, which drops the class's clone of the
//! object, and dropping one never blocks.

use core::hash::Hash;
use std::sync::{Arc, LazyLock};
use std::thread::ThreadId;

use mln_runtime::Completion;
use mln_style::error::Error;
use mln_style::hash::HashMap;
use parking_lot::Mutex;
use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyTuple, PyWeakrefReference};
use pyo3::{PyClass, PyTypeInfo};

/// The object that a Python object holds, until a call consumes it or
/// tears it down.
pub(crate) struct Handle<T> {
    /// The object, shared with the end of a teardown that retires it.
    object: Arc<Mutex<Slot<T>>>,
    /// What errors call the object, such as "runtime".
    what: &'static str,
    /// The thread that the first thread-bound call came from.
    #[expect(dead_code, reason = "no method of the surface is thread-bound or taken after a release yet")]
    thread: Mutex<Option<ThreadId>>,
}

/// What a call needs of the handle that it takes its object from.
#[derive(Clone, Copy, Debug)]
#[expect(dead_code, reason = "no method of the surface is thread-bound or taken after a release yet")]
pub(crate) struct Access {
    /// The call belongs to the thread that made the first such call on the
    /// object, and raises `WrongThreadError` on any other.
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
    #[expect(dead_code, reason = "no method of the surface is thread-bound or taken after a release yet")]
    Releasing(T),
    /// A release or dispose of the object succeeded.
    Released,
}

impl<T: Clone> Handle<T> {
    pub(crate) fn new(object: T, what: &'static str) -> Self {
        Self { object: Arc::new(Mutex::new(Slot::Live(object))), what, thread: Mutex::new(None) }
    }

    /// The object, for a call.
    pub(crate) fn get(&self, py: Python<'_>) -> PyResult<T> {
        match &*self.object.lock() {
            Slot::Live(object) => Ok(object.clone()),
            retired => Err(self.retired(py, retired)),
        }
    }

    /// The object, for a call that needs `access`.
    #[expect(dead_code, reason = "no method of the surface is thread-bound or taken after a release yet")]
    pub(crate) fn get_as(&self, py: Python<'_>, access: Access) -> PyResult<T> {
        let object = match &*self.object.lock() {
            Slot::Live(object) => object.clone(),
            Slot::Releasing(object) if access.after_release => object.clone(),
            retired => return Err(self.retired(py, retired)),
        };
        if access.thread_bound {
            let current = std::thread::current().id();
            if *self.thread.lock().get_or_insert(current) != current {
                let message = format!(
                    "the {} belongs to the thread that first called one of its thread-bound methods",
                    self.what
                );
                return Err(PyErr::from_value(
                    py.import("mln.errors")?.getattr("WrongThreadError")?.call1((message,))?,
                ));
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
    #[expect(dead_code, reason = "no method of the surface is thread-bound or taken after a release yet")]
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
    #[expect(dead_code, reason = "no method of the surface is thread-bound or taken after a release yet")]
    pub(crate) fn begin_dispose(&self) -> Option<T> {
        let mut slot = self.object.lock();
        let Slot::Live(object) = &*slot else { return None };
        let object = object.clone();
        *slot = Slot::Releasing(object.clone());
        Some(object)
    }

    /// Retires the handle once `ended`, the teardown that a dispose started,
    /// ends: until then, only the calls that take the object after a release
    /// take it.
    #[expect(dead_code, reason = "no method of the surface is thread-bound or taken after a release yet")]
    pub(crate) fn release_when(&self, ended: Completion<()>)
    where
        T: Send + 'static,
    {
        let slot = Arc::clone(&self.object);
        ended.on_complete(move |_| {
            let released = core::mem::replace(&mut *slot.lock(), Slot::Released);
            // Outside the lock: the object's drop may run its teardown.
            drop(released);
        });
    }

    /// The object, for a call that consumes it: the handle is retired
    /// whatever the call returns.
    pub(crate) fn take(&self, py: Python<'_>) -> PyResult<T> {
        let taken = core::mem::replace(&mut *self.object.lock(), Slot::Consumed);
        match taken {
            Slot::Live(object) => Ok(object),
            retired => {
                let error = self.retired(py, &retired);
                *self.object.lock() = retired;
                Err(error)
            }
        }
    }

    /// Retires the handle once a release or dispose of its object succeeds,
    /// so that later calls fail, and a context's exit has nothing left to
    /// release.
    pub(crate) fn release(&self) {
        let released = core::mem::replace(&mut *self.object.lock(), Slot::Released);
        // Outside the lock: the object's drop may run its teardown.
        drop(released);
    }

    /// Whether the object is still the handle's.
    pub(crate) fn is_live(&self) -> bool {
        matches!(*self.object.lock(), Slot::Live(_))
    }

    fn retired(&self, py: Python<'_>, slot: &Slot<T>) -> PyErr {
        let message = match slot {
            Slot::Released | Slot::Releasing(_) => format!("the {} was released", self.what),
            _ => format!("the {} was consumed by an earlier call", self.what),
        };
        super::raise(py, Error::invalid_state(message))
    }
}

/// The Python objects of a class's objects, by object.
pub(crate) struct Identity<T> {
    objects: LazyLock<Mutex<HashMap<T, Py<PyWeakrefReference>>>>,
}

impl<T: Clone + Eq + Hash + Send + Sync + 'static> Identity<T> {
    pub(crate) const fn new() -> Self {
        Self { objects: LazyLock::new(|| Mutex::new(HashMap::default())) }
    }

    /// The Python object of `object`: the one that holds it already, or
    /// `make`'s, which becomes its Python object.
    pub(crate) fn wrap<'py, C: PyClass + PyTypeInfo>(
        &'static self,
        py: Python<'py>,
        object: T,
        make: impl FnOnce(T) -> C,
    ) -> PyResult<Bound<'py, C>>
    where
        PyClassInitializer<C>: From<C>,
    {
        // The lock is never held while Python code runs, which could
        // finalize another of the class's objects and take it again.
        let known = self.objects.lock().get(&object).map(|weak| weak.clone_ref(py));
        if let Some(existing) = known.and_then(|weak| weak.bind(py).upgrade_as::<C>().ok().flatten()) {
            return Ok(existing);
        }
        let created = Bound::new(py, make(object.clone()))?;
        self.register(&created, object)?;
        Ok(created)
    }

    /// Makes `python` the Python object of `object`, as a constructor's
    /// `__init__` does for the object it made.
    pub(crate) fn register<C: PyClass>(&'static self, python: &Bound<'_, C>, object: T) -> PyResult<()> {
        let py = python.py();
        let key = object.clone();
        let forget = PyCFunction::new_closure(
            py,
            None,
            None,
            move |args: &Bound<'_, PyTuple>, _: Option<&Bound<'_, PyDict>>| -> PyResult<()> {
                let weak = args.get_item(0)?;
                self.forget(&key, &weak);
                Ok(())
            },
        )?;
        let weak = PyWeakrefReference::new_with(python.as_any(), forget)?;
        let replaced = self.objects.lock().insert(object, weak.unbind());
        // Outside the lock: a weak reference's drop may run Python code.
        drop(replaced);
        Ok(())
    }

    /// Removes `object`'s entry, as its Python object `weak` names is
    /// finalized, unless another Python object holds it by now.
    fn forget(&self, object: &T, weak: &Bound<'_, PyAny>) {
        let removed = {
            let mut objects = self.objects.lock();
            let current = objects.get(object).is_some_and(|known| known.as_ptr() == weak.as_ptr());
            if current { objects.remove_entry(object) } else { None }
        };
        // Outside the lock: the object's drop may run its teardown.
        drop(removed);
    }
}
