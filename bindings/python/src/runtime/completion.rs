//! A completion as the Rust future that a coroutine awaits.
//!
//! A method whose function returns a completion is an `async fn`, which pyo3
//! makes a coroutine on the running asyncio loop. The coroutine awaits
//! [`settle`], whose result arrives through the dispatcher: the library's
//! thread that resolves the completion posts it, and the dispatcher, which
//! holds the GIL, wakes the coroutine, which pyo3 schedules on its loop with
//! `call_soon_threadsafe`. The value is converted to Python's types on the
//! loop's thread as the coroutine resumes. A cancelled coroutine drops the
//! future, and its result with it.
//!
//! A command is sent as its method is called, which returns a [`Sent`]
//! ([`sent`]): awaiting it awaits the same future. A command whose `Sent`
//! is never awaited still runs, and its result, or its failure, is dropped.
//!
//! A function that returns an object at once, with the work that makes it
//! ready, returns a [`Started`] ([`started`]): awaiting it awaits the
//! readiness and returns the object, and its `object` is there before then,
//! for a caller whose own calls make the object ready.

use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::sync::Arc;

use mln_runtime::Completion;
use mln_style::error::Error;
use parking_lot::Mutex;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyType;

use super::dispatch;

/// The result of `completion`, once the library resolves it.
pub(crate) fn settle<T: Send + 'static>(completion: Completion<T>) -> Settled<T> {
    let slot = Arc::new(Mutex::new(Slot { result: None, waker: None }));
    let filled = Arc::clone(&slot);
    completion.on_complete(move |result| {
        dispatch::post(move |_| {
            let waker = {
                let mut slot = filled.lock();
                slot.result = Some(result);
                slot.waker.take()
            };
            // pyo3's waker takes the GIL, which the dispatcher holds.
            if let Some(waker) = waker {
                waker.wake();
            }
        });
    });
    Settled(slot)
}

struct Slot<T> {
    result: Option<Result<T, Error>>,
    waker: Option<Waker>,
}

/// The future of a completion's result ([`settle`]).
pub(crate) struct Settled<T>(Arc<Mutex<Slot<T>>>);

impl<T> Future for Settled<T> {
    type Output = Result<T, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut slot = self.0.lock();
        if let Some(result) = slot.result.take() {
            return Poll::Ready(result);
        }
        slot.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

/// What a [`Sent`] awaits: its command's value, in Python's types.
type Waiting = Pin<Box<dyn Future<Output = PyResult<Py<PyAny>>> + Send>>;

/// A command that its method sent, which awaiting returns the command's
/// value or raises its error. It can be awaited once.
#[pyclass(frozen, module = "mln")]
pub(crate) struct Sent(Mutex<Option<Waiting>>);

/// The awaitable of `completion`, a command's that its method sent, whose
/// value `encode` converts to Python's types as the awaiting coroutine
/// resumes.
pub(crate) fn sent<T: Send + 'static>(
    py: Python<'_>,
    completion: Completion<T>,
    encode: impl for<'py> FnOnce(Python<'py>, T) -> PyResult<Bound<'py, PyAny>> + Send + 'static,
) -> PyResult<Bound<'_, PyAny>> {
    let settled = settle(completion);
    let waiting = async move {
        let result = settled.await;
        Python::attach(|py| {
            let value = result.map_err(|error| super::raise(py, error))?;
            Ok(encode(py, value)?.unbind())
        })
    };
    Ok(Bound::new(py, Sent(Mutex::new(Some(Box::pin(waiting)))))?.into_any())
}

/// For the binding's own tests: an awaitable of `value`, whose completion
/// goes through the dispatcher as a library thread's does, without any of
/// the library's work.
#[pyfunction]
pub(crate) fn ready(py: Python<'_>, value: Py<PyAny>) -> PyResult<Bound<'_, PyAny>> {
    sent(py, Completion::ready(Ok(value)), |py, value| Ok(value.into_bound(py)))
}

#[pymethods]
impl Sent {
    /// Awaits the command, through a coroutine of [`Sent::wait`].
    fn __await__<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        slf.call_method0("_wait")?.call_method0("__await__")
    }

    /// The command's value, once it finishes.
    #[pyo3(name = "_wait")]
    async fn wait(&self) -> PyResult<Py<PyAny>> {
        let waiting = self.0.lock().take();
        let waiting = waiting.ok_or_else(|| PyRuntimeError::new_err("the command's result was awaited already"))?;
        waiting.await
    }
}

/// What a [`Started`] awaits: its work's readiness, then its object.
type Readying = Pin<Box<dyn Future<Output = PyResult<Py<PyAny>>> + Send>>;

/// An object that a function returned at once, with the work that makes it
/// ready: awaiting it returns the object once it's ready, or raises the
/// work's error. It can be awaited once, and its `object` taken any time.
#[pyclass(frozen, module = "mln", name = "Started")]
pub(crate) struct Started {
    object: Py<PyAny>,
    ready: Mutex<Option<Readying>>,
}

/// The [`Started`] of `object`, which `ready` makes ready.
pub(crate) fn started(object: Bound<'_, PyAny>, ready: Completion<()>) -> PyResult<Bound<'_, PyAny>> {
    let py = object.py();
    let settled = settle(ready);
    let result = object.clone().unbind();
    let readying = async move {
        let ready = settled.await;
        Python::attach(|py| {
            ready.map_err(|error| super::raise(py, error))?;
            Ok(result)
        })
    };
    Ok(Bound::new(py, Started { object: object.unbind(), ready: Mutex::new(Some(Box::pin(readying))) })?.into_any())
}

#[pymethods]
impl Started {
    /// `Started[T]`, for annotations.
    #[classmethod]
    fn __class_getitem__<'py>(cls: &Bound<'py, PyType>, item: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        cls.py().import("types")?.getattr("GenericAlias")?.call1((cls, item))
    }

    /// The object, which may not be ready yet.
    #[getter]
    fn object(&self, py: Python<'_>) -> Py<PyAny> {
        self.object.clone_ref(py)
    }

    /// Awaits the object's readiness, through a coroutine of
    /// [`Started::wait`].
    fn __await__<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        slf.call_method0("_wait")?.call_method0("__await__")
    }

    /// The object, once it's ready.
    #[pyo3(name = "_wait")]
    async fn wait(&self) -> PyResult<Py<PyAny>> {
        let readying = self.ready.lock().take();
        let readying = readying.ok_or_else(|| PyRuntimeError::new_err("the object's readiness was awaited already"))?;
        readying.await
    }
}
