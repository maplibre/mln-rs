//! A stream callback's calls as an async iterator.
//!
//! The generated callback sends each call, with its lent values copied, as
//! a record of the surface through its [`Sender`], with the function that
//! makes the record a Python object, on the library's thread and without the
//! GIL; a batch callback sends each item of its list. The queue holds at
//! most the stream's capacity, and a full queue drops the item that the
//! stream's overflow names and counts it, or, for a stream that can't drop
//! items, takes no more and ends the iteration with `StreamOverflowError`
//! once the consumer has the items that wait. Only a send that finds a
//! consumer waiting wakes it: through the dispatcher, which schedules the
//! delivery on the consumer's loop with `call_soon_threadsafe`, where the
//! item becomes a Python object. The sender's drop, when the library drops
//! the callback, ends the iteration once the queue is empty.
//!
//! A stream that a command registers ([`Stream::registered_by`]) waits
//! for the command before it ends, and raises the command's error, if any,
//! after the items that wait.
//!
//! The consumer ends a stream with `aclose`, or by dropping it: the queue
//! empties, later calls are dropped uncopied, and the registration's
//! revocation runs, unless the library dropped the callback already.
//! [`register`] and the revocation exclude each other, and a revocation
//! runs only while its registration is the latest of its [`Key`], so a
//! revocation never removes a registration that replaced its own, whose
//! command the library applies before the revocation's.

use core::hash::{Hash, Hasher};
use std::collections::{BTreeMap, VecDeque};
use std::hash::DefaultHasher;
use std::sync::Arc;

use mln_runtime::Completion;
use mln_style::error::Error;
use parking_lot::Mutex;
use pyo3::exceptions::{PyRuntimeError, PyStopAsyncIteration};
use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyTuple, PyType};

use super::dispatch;

/// An item as the stream queues it.
trait Item: Send {
    /// The item as the Python object that the iterator yields.
    fn into_py(self: Box<Self>, py: Python<'_>) -> PyResult<Py<PyAny>>;
}

/// A value of the surface and what makes it a Python object.
struct Encoded<T> {
    value: T,
    encode: Encode<T>,
}

/// What makes a value of the surface a Python object, such as a record's
/// generated `encode_<record>`.
pub(crate) type Encode<T> = for<'py> fn(Python<'py>, T) -> PyResult<Bound<'py, PyAny>>;

impl<T: Send> Item for Encoded<T> {
    fn into_py(self: Box<Self>, py: Python<'_>) -> PyResult<Py<PyAny>> {
        (self.encode)(py, self.value).map(Bound::unbind)
    }
}

/// What a full stream does with another item.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Overflow {
    /// Drops the oldest waiting item, to make room for the new one.
    DropOldest,
    /// Drops the new item.
    DropNewest,
    /// Drops the new item and takes no more: the iteration ends with
    /// `StreamOverflowError` after the items that wait.
    Fail,
}

struct Queue {
    items: VecDeque<Box<dyn Item>>,
    /// Whether the sender dropped.
    closed: bool,
    /// Whether the consumer ended the stream, or has its overflow's error.
    ended: bool,
    /// Whether a stream that can't drop items overflowed, which its
    /// consumer learns after the items that wait.
    overflowed: bool,
    /// Whether the command that registers the callback is still running,
    /// so that a sender's drop doesn't end the stream before its failure.
    registering: bool,
    /// The failure of the command that registers the callback, which its
    /// consumer learns after the items that wait.
    failure: Option<Error>,
    /// How many items a full queue dropped.
    dropped: u64,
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

/// A new stream of at most `capacity` waiting items, and its sender.
pub(crate) fn channel(capacity: usize, overflow: Overflow) -> (Sender, Stream) {
    let shared = Arc::new(Shared {
        queue: Mutex::new(Queue {
            items: VecDeque::new(),
            closed: false,
            ended: false,
            overflowed: false,
            registering: false,
            failure: None,
            dropped: 0,
            waiter: None,
        }),
        capacity,
        overflow,
    });
    (Sender(Arc::clone(&shared)), Stream { shared, revoke: Mutex::new(None) })
}

impl Sender {
    /// Whether the stream still takes items, so that a call is worth
    /// copying.
    pub(crate) fn is_open(&self) -> bool {
        let queue = self.0.queue.lock();
        !queue.ended && !queue.overflowed
    }

    /// Queues `value`, which `encode` makes a Python object once the
    /// consumer takes it, without the GIL.
    pub(crate) fn send<T: Send + 'static>(&self, value: T, encode: Encode<T>) {
        self.push(Box::new(Encoded { value, encode }));
    }

    fn push(&self, item: Box<dyn Item>) {
        let waiter = {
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
                        // A consumer that waits has every item already.
                        let waiter = queue.waiter.take();
                        drop(queue);
                        wake(&self.0, waiter);
                        return;
                    }
                }
            }
            queue.items.push_back(item);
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

/// What a consumer's wait gets: an item, the end of the stream, its
/// overflow, its registration's failure, or nothing yet, when it waits.
enum Next {
    Item(Box<dyn Item>),
    End,
    Overflow,
    Failed(Error),
    Wait,
}

/// The next item for `future`, or the end, or else `future` as the waiter.
fn next(queue: &mut Queue, event_loop: &Bound<'_, PyAny>, future: &Bound<'_, PyAny>) -> Next {
    match queue.items.pop_front() {
        Some(item) => Next::Item(item),
        // The overflow ends the stream: the next wait gets its end.
        None if queue.overflowed && !queue.ended => {
            queue.ended = true;
            Next::Overflow
        }
        // So does the registration's failure.
        None if queue.failure.is_some() && !queue.ended => {
            queue.ended = true;
            queue.failure.take().map_or(Next::End, Next::Failed)
        }
        None if queue.ended || (queue.closed && !queue.registering) => Next::End,
        None => {
            queue.waiter = Some(Waiter { event_loop: event_loop.clone().unbind(), future: future.clone().unbind() });
            Next::Wait
        }
    }
}

/// Settles `future` on its loop's thread with the next item, the end of the
/// stream, or, when another call took the item first, a wait for the next.
fn deliver(shared: &Shared, py: Python<'_>, future: &Bound<'_, PyAny>, event_loop: &Bound<'_, PyAny>) -> PyResult<()> {
    if is_done(future) {
        return Ok(());
    }
    let next = next(&mut shared.queue.lock(), event_loop, future);
    settle(py, future, next)
}

/// Settles `future` with `next`: an item, or the end of the stream.
fn settle(py: Python<'_>, future: &Bound<'_, PyAny>, next: Next) -> PyResult<()> {
    match next {
        Next::Item(item) => match item.into_py(py) {
            Ok(item) => future.call_method1("set_result", (item,)).map(drop),
            Err(error) => future.call_method1("set_exception", (error.value(py),)).map(drop),
        },
        Next::End => future.call_method1("set_exception", (PyStopAsyncIteration::new_err(()).value(py),)).map(drop),
        Next::Overflow => {
            let message = "the stream's consumer fell behind, and the stream can't drop items";
            let error = py.import("mln.errors")?.getattr("StreamOverflowError")?.call1((message,))?;
            future.call_method1("set_exception", (error,)).map(drop)
        }
        Next::Failed(error) => future.call_method1("set_exception", (super::raise(py, error).value(py),)).map(drop),
        Next::Wait => Ok(()),
    }
}

/// Whether a consumer stopped waiting on `future`, as when its task was
/// cancelled.
fn is_done(future: &Bound<'_, PyAny>) -> bool {
    future.call_method0("done").and_then(|done| done.is_truthy()).unwrap_or(true)
}

/// The calls of a callback, as an async iterator of its stream's items.
#[pyclass(frozen, module = "mln")]
pub(crate) struct Stream {
    shared: Arc<Shared>,
    revoke: Mutex<Option<(Registration, Revoke)>>,
}

impl Stream {
    /// The stream, with `revoke` as what ends `registration`, its callback's,
    /// when the consumer ends the stream.
    pub(crate) fn revoked_by(self, registration: Registration, revoke: impl FnOnce() + Send + 'static) -> Self {
        *self.revoke.lock() = Some((registration, Box::new(revoke)));
        self
    }

    /// The stream, which `completion`, of the command that registers its
    /// callback, ends with its failure, after the items that wait. Until the
    /// command finishes, the library's drop of the callback doesn't end the
    /// stream.
    pub(crate) fn registered_by(self, completion: Completion<()>) -> Self {
        self.shared.queue.lock().registering = true;
        let shared = Arc::clone(&self.shared);
        completion.on_complete(move |result| {
            let waiter = {
                let mut queue = shared.queue.lock();
                queue.registering = false;
                if let Err(error) = result
                    && !queue.ended
                {
                    queue.failure = Some(error);
                }
                queue.waiter.take()
            };
            wake(&shared, waiter);
        });
        self
    }

    /// Ends the stream for its consumer: drops what waits, and revokes the
    /// registration unless the library dropped the callback already.
    /// Returns the pending wait, which a delivery ends. Later calls do
    /// nothing.
    fn end(&self) -> Option<Waiter> {
        let (items, waiter) = {
            let mut queue = self.shared.queue.lock();
            queue.ended = true;
            (core::mem::take(&mut queue.items), queue.waiter.take())
        };
        // Outside the lock: the revocation drops the callback, whose sender
        // takes it.
        drop(items);
        let revoke = self.revoke.lock().take();
        if let Some((registration, revoke)) = revoke {
            let mut registrations = REGISTRATIONS.lock();
            // A later registration replaced this one, which the library
            // drops on its own.
            if registrations.latest.get(&registration.key) != Some(&registration.serial) {
                return waiter;
            }
            registrations.latest.remove(&registration.key);
            // The library dropped the callback already, as when it released
            // the callback's object.
            let registered = !self.shared.queue.lock().closed;
            if registered {
                // The revocation is the module's own call; one that panics
                // leaves the callback registered, and its calls dropped.
                let _ = mln_engine::exec::panic::catch(revoke);
            }
        }
        waiter
    }
}

impl Stream {
    /// Ends the stream for its consumer, as `aclose` does.
    pub(crate) fn close(&self) {
        let waiter = self.end();
        wake(&self.shared, waiter);
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let waiter = self.end();
        wake(&self.shared, waiter);
    }
}

#[pymethods]
impl Stream {
    /// `Stream[T]`, for annotations.
    #[classmethod]
    fn __class_getitem__(cls: &Bound<'_, PyType>, item: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let py = cls.py();
        Ok(py.import("types")?.getattr("GenericAlias")?.call1((cls, item))?.unbind())
    }

    fn __aiter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    /// The next item, as a future on the running loop.
    pub(crate) fn __anext__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let event_loop = py.import("asyncio")?.call_method0("get_running_loop")?;
        let future = event_loop.call_method0("create_future")?;
        loop {
            // The waiter stays in place while it is checked, so that a send
            // meanwhile finds and wakes it; Python code never runs with the
            // lock held.
            let previous = self.shared.queue.lock().waiter.as_ref().map(|waiter| waiter.future.clone_ref(py));
            if let Some(previous) = &previous
                && !is_done(previous.bind(py))
            {
                return Err(PyRuntimeError::new_err("another call is already waiting for the stream's next item"));
            }
            let next = {
                let mut queue = self.shared.queue.lock();
                let current = queue.waiter.as_ref().map(|waiter| waiter.future.as_ptr());
                if current != previous.as_ref().map(Py::as_ptr) {
                    // A delivery replaced the waiter meanwhile: check again.
                    continue;
                }
                queue.waiter = None;
                next(&mut queue, &event_loop, &future)
            };
            settle(py, &future, next)?;
            return Ok(future);
        }
    }

    /// Ends the stream, and revokes its registration: later calls of the
    /// callback are dropped, and a pending wait ends.
    #[expect(clippy::unused_async, reason = "Python awaits `aclose`")]
    async fn aclose(slf: Py<Self>) {
        slf.get().close();
    }

    /// Returns the stream.
    #[expect(clippy::unused_async, clippy::unused_async_trait_impl, reason = "Python awaits `__aenter__`")]
    async fn __aenter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    /// Ends the stream, as `aclose` does.
    async fn __aexit__(slf: Py<Self>, _exc_type: Py<PyAny>, _exc: Py<PyAny>, _traceback: Py<PyAny>) {
        Self::aclose(slf).await;
    }

    /// How many items the stream dropped because it was full.
    #[getter]
    fn dropped(&self) -> u64 {
        self.shared.queue.lock().dropped
    }
}

/// A stream of `items`, for the binding's own tests: a source that sends
/// each item at once, into a stream of `capacity` that overflows as
/// `overflow`, `"drop_oldest"`, `"drop_newest"` or `"fail"`, names, and then
/// ends.
#[pyfunction]
pub(crate) fn synthetic(capacity: usize, overflow: &str, items: Vec<Py<PyAny>>) -> PyResult<Stream> {
    let overflow = match overflow {
        "drop_oldest" => Overflow::DropOldest,
        "drop_newest" => Overflow::DropNewest,
        "fail" => Overflow::Fail,
        _ => return Err(pyo3::exceptions::PyValueError::new_err("overflow is drop_oldest, drop_newest or fail")),
    };
    let (sender, stream) = channel(capacity, overflow);
    for item in items {
        sender.send(item, |py, item| Ok(item.into_bound(py)));
    }
    Ok(stream)
}

/// A stream of `items`, for the binding's own tests, whose callback a
/// command registered and the library dropped since: the command succeeded,
/// or failed with `failure`.
#[pyfunction]
#[pyo3(signature = (items, failure = None))]
pub(crate) fn registered(items: Vec<Py<PyAny>>, failure: Option<String>) -> Stream {
    let (sender, stream) = channel(items.len().max(1), Overflow::Fail);
    for item in items {
        sender.send(item, |py, item| Ok(item.into_bound(py)));
    }
    drop(sender);
    let result = failure.map_or(Ok(()), |message| Err(Error::failed(message)));
    stream.registered_by(Completion::ready(result))
}
