//! A host's wake as a Python callable.
//!
//! A wake tells the host that the library has work ready for it, from any of
//! the library's threads. The binding calls the host's callable with no
//! arguments on the event loop that was running when the function that took
//! it was called, through the dispatcher and that loop's
//! `call_soon_threadsafe`, so that the callable runs as the loop's other
//! callbacks do. Wakes coalesce: while a call waits to run, further wakes
//! add none, as one call stands for all the work that's ready.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mln_ffi_runtime::vocab::Wake;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyTuple};

use super::{Name, dispatch, value};

/// The loop and the callable that a wake calls.
struct Target {
    event_loop: Py<PyAny>,
    callable: Py<PyAny>,
    /// Whether a call waits to run, which later wakes join.
    pending: AtomicBool,
}

/// The wake that `value`, a callable or none, names: one that calls it on
/// the running loop, or one that's off.
pub(crate) fn decode(value: Option<&Bound<'_, PyAny>>, name: Name<'_>) -> PyResult<Wake> {
    let Some(value) = value.filter(|value| !value.is_none()) else { return Ok(Wake::off()) };
    if !value.is_callable() {
        return Err(value::type_error(value, name, "a callable or None"));
    }
    let event_loop = value
        .py()
        .import("asyncio")?
        .call_method0("get_running_loop")
        .map_err(|_| PyRuntimeError::new_err(format!("{name} needs a running event loop to call it on")))?;
    let target = Arc::new(Target {
        event_loop: event_loop.unbind(),
        callable: value.clone().unbind(),
        pending: AtomicBool::new(false),
    });
    Ok(Wake::new(move || {
        if target.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let target = Arc::clone(&target);
        dispatch::post(move |py| schedule(py, target));
    }))
}

/// Schedules `target`'s call on its loop, with the GIL.
fn schedule(py: Python<'_>, target: Arc<Target>) {
    let scheduler = target.event_loop.clone_ref(py);
    let call = PyCFunction::new_closure(
        py,
        None,
        None,
        move |args: &Bound<'_, PyTuple>, _: Option<&Bound<'_, PyDict>>| -> PyResult<()> {
            // A wake from now on calls again, after this call.
            target.pending.store(false, Ordering::Release);
            target.callable.call0(args.py()).map(drop)
        },
    );
    // A loop that closed has no host left to wake.
    let _ = call.and_then(|call| scheduler.call_method1(py, "call_soon_threadsafe", (call,)));
}

/// For the binding's own tests: a wake, as a function that takes one makes
/// it, which `notify` calls as the library would.
#[pyclass(frozen, module = "mln")]
pub(crate) struct Notifier(Wake);

#[pymethods]
impl Notifier {
    /// Calls the wake, with the GIL released, as a library thread would.
    fn notify(&self, py: Python<'_>) {
        py.detach(|| self.0.notify());
    }
}

/// For the binding's own tests: the wake of `callable`, which may be none.
#[pyfunction]
#[pyo3(signature = (callable))]
pub(crate) fn wake(callable: &Bound<'_, PyAny>) -> PyResult<Notifier> {
    decode(Some(callable), Name::Arg("callable")).map(Notifier)
}
