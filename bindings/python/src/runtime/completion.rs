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

use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::sync::Arc;

use mln_runtime::Completion;
use mln_style::error::Error;
use parking_lot::Mutex;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;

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
