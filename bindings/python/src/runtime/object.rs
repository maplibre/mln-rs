//! Objects of the binding surface as Python objects.
//!
//! A generated class holds its object in a [`Handle`], which a call that
//! consumes the object retires. Each object has one Python object at a time:
//! its class's [`Identity`] maps the surface's object, which compares by
//! identity, to a weak reference to the Python object, so that a result or
//! an event that names an object gives the host's own. The entry goes when
//! the Python object is finalized, which drops the class's clone of the
//! object, and dropping one never blocks.

use core::hash::Hash;
use std::sync::LazyLock;

use mln_style::error::Error;
use mln_style::hash::HashMap;
use parking_lot::Mutex;
use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyTuple, PyWeakrefReference};
use pyo3::{PyClass, PyTypeInfo};

/// The object that a Python object holds, until a call consumes it.
pub(crate) struct Handle<T> {
    object: Mutex<Option<T>>,
    /// What errors call the object, such as "runtime".
    what: &'static str,
}

impl<T: Clone> Handle<T> {
    pub(crate) fn new(object: T, what: &'static str) -> Self {
        Self { object: Mutex::new(Some(object)), what }
    }

    /// The object, for a call.
    pub(crate) fn get(&self, py: Python<'_>) -> PyResult<T> {
        self.object.lock().clone().ok_or_else(|| self.consumed(py))
    }

    /// The object, for a call that consumes it: the handle is retired
    /// whatever the call returns.
    #[expect(dead_code, reason = "no function of the surface consumes an object yet")]
    pub(crate) fn take(&self, py: Python<'_>) -> PyResult<T> {
        let taken = self.object.lock().take();
        taken.ok_or_else(|| self.consumed(py))
    }

    fn consumed(&self, py: Python<'_>) -> PyErr {
        super::raise(py, Error::invalid_state(format!("the {} was consumed by an earlier call", self.what)))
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
    #[expect(dead_code, reason = "no function of the surface returns an object but a constructor yet")]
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
