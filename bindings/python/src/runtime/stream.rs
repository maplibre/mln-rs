//! A stream callback's calls as an async iterator.
//!
//! The generated callback sends each call, with its lent values copied, as
//! an [`Item`] through its [`Sender`], on the library's thread and without
//! the GIL. The queue holds at most the stream's capacity, and a full queue
//! drops the item that the stream's overflow names. Only a send that finds a
//! consumer waiting wakes it: through the dispatcher, which schedules the
//! delivery on the consumer's loop with `call_soon_threadsafe`, where the
//! item becomes a Python object. The sender's drop, when the library drops
//! the callback, ends the iteration once the queue is empty.

use std::collections::VecDeque;
use std::sync::Arc;

use parking_lot::Mutex;
use pyo3::exceptions::{PyRuntimeError, PyStopAsyncIteration};
use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyTuple};

use super::dispatch;

/// A call of a stream callback, as the stream queues it.
pub(crate) trait Item: Send + 'static {
    /// The item as the Python object that the iterator yields.
    fn into_py(self: Box<Self>, py: Python<'_>) -> PyResult<Py<PyAny>>;
}

/// Which item a full stream drops.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Overflow {
    /// The oldest waiting item, to make room for the new one.
    DropOldest,
    /// The new item.
    #[expect(dead_code, reason = "no stream of the surface drops its newest item yet")]
    DropNewest,
}

struct Queue {
    items: VecDeque<Box<dyn Item>>,
    /// Whether the sender dropped.
    closed: bool,
    /// The future of the consumer's pending `__anext__`, on its loop.
    waiter: Option<Waiter>,
}

struct Waiter {
    event_loop: Py<PyAny>,
    future: Py<PyAny>,
}

struct Shared {
    queue: Mutex<Queue>,
    capacity: usize,
    overflow: Overflow,
}

/// The sending side of a stream, which the generated callback holds.
pub(crate) struct Sender(Arc<Shared>);

/// A new stream of at most `capacity` waiting items, and its sender.
pub(crate) fn channel(capacity: usize, overflow: Overflow) -> (Sender, Stream) {
    let shared = Arc::new(Shared {
        queue: Mutex::new(Queue { items: VecDeque::new(), closed: false, waiter: None }),
        capacity,
        overflow,
    });
    (Sender(Arc::clone(&shared)), Stream(shared))
}

impl Sender {
    /// Queues `item`, without the GIL.
    pub(crate) fn send(&self, item: impl Item) {
        let waiter = {
            let mut queue = self.0.queue.lock();
            if queue.items.len() >= self.0.capacity {
                match self.0.overflow {
                    Overflow::DropOldest => drop(queue.items.pop_front()),
                    Overflow::DropNewest => return,
                }
            }
            queue.items.push_back(Box::new(item));
            queue.waiter.take()
        };
        wake(&self.0, waiter);
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        let waiter = {
            let mut queue = self.0.queue.lock();
            queue.closed = true;
            queue.waiter.take()
        };
        wake(&self.0, waiter);
    }
}

/// Has the dispatcher schedule a delivery to `waiter`, if any, on its loop.
fn wake(shared: &Arc<Shared>, waiter: Option<Waiter>) {
    let Some(waiter) = waiter else { return };
    let shared = Arc::clone(shared);
    dispatch::post(move |py| {
        let Waiter { event_loop, future } = waiter;
        let scheduler = event_loop.clone_ref(py);
        let deliver = PyCFunction::new_closure(
            py,
            None,
            None,
            move |args: &Bound<'_, PyTuple>, _: Option<&Bound<'_, PyDict>>| -> PyResult<()> {
                deliver(&shared, args.py(), future.bind(args.py()), event_loop.bind(args.py()))
            },
        );
        // A loop that closed has no consumer left to deliver to.
        let _ = deliver.and_then(|deliver| scheduler.call_method1(py, "call_soon_threadsafe", (deliver,)));
    });
}

/// Settles `future` on its loop's thread with the next item, the end of the
/// stream, or, when another call took the item first, a wait for the next.
fn deliver(shared: &Shared, py: Python<'_>, future: &Bound<'_, PyAny>, event_loop: &Bound<'_, PyAny>) -> PyResult<()> {
    if future.call_method0("done")?.is_truthy()? {
        return Ok(());
    }
    let next = {
        let mut queue = shared.queue.lock();
        match queue.items.pop_front() {
            Some(item) => Some(Ok(item)),
            None if queue.closed => Some(Err(())),
            None => {
                queue.waiter =
                    Some(Waiter { event_loop: event_loop.clone().unbind(), future: future.clone().unbind() });
                None
            }
        }
    };
    settle(py, future, next)
}

/// Settles `future` with `next`: an item, or the end of the stream.
fn settle(py: Python<'_>, future: &Bound<'_, PyAny>, next: Option<Result<Box<dyn Item>, ()>>) -> PyResult<()> {
    match next {
        Some(Ok(item)) => match item.into_py(py) {
            Ok(item) => future.call_method1("set_result", (item,)).map(drop),
            Err(error) => future.call_method1("set_exception", (error.value(py),)).map(drop),
        },
        Some(Err(())) => future.call_method1("set_exception", (PyStopAsyncIteration::new_err(()).value(py),)).map(drop),
        None => Ok(()),
    }
}

/// The calls of a callback, as an async iterator of its stream's items.
#[pyclass(frozen, module = "mln._native")]
pub(crate) struct Stream(Arc<Shared>);

#[pymethods]
impl Stream {
    fn __aiter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    /// The next item, as a future on the running loop.
    fn __anext__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let event_loop = py.import("asyncio")?.call_method0("get_running_loop")?;
        let future = event_loop.call_method0("create_future")?;
        // Checked without the lock, which Python code must never wait for.
        let previous = self.0.queue.lock().waiter.take();
        if let Some(previous) = previous
            && !waiter_done(py, &previous)
        {
            self.0.queue.lock().waiter = Some(previous);
            return Err(PyRuntimeError::new_err("another call is already waiting for the stream's next item"));
        }
        let next = {
            let mut queue = self.0.queue.lock();
            match queue.items.pop_front() {
                Some(item) => Some(Ok(item)),
                None if queue.closed => Some(Err(())),
                None => {
                    queue.waiter =
                        Some(Waiter { event_loop: event_loop.clone().unbind(), future: future.clone().unbind() });
                    None
                }
            }
        };
        settle(py, &future, next)?;
        Ok(future)
    }
}

/// Whether the consumer stopped waiting, as when its task was cancelled.
fn waiter_done(py: Python<'_>, waiter: &Waiter) -> bool {
    waiter.future.call_method0(py, "done").and_then(|done| done.is_truthy(py)).unwrap_or(true)
}
