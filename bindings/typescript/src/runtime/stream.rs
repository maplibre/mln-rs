//! A stream callback's calls as an async iterator.
//!
//! The generated callback sends each call, with its lent values copied, as
//! a record of the surface through its [`Sender`], with the function that
//! makes the record a JavaScript value, on the library's thread; a batch
//! callback sends each item of its list. The queue holds at most the
//! stream's capacity, and a full queue drops the item that the stream's
//! overflow names and counts it, or, for a stream that can't drop items,
//! takes no more and ends the iteration with a `MapLibreError` with kind
//! "stream-overflow" once the consumer has the items that wait. Only a send
//! that finds a consumer waiting wakes it, through the environment's
//! dispatcher, where the item becomes a JavaScript value. The waiting
//! `next()` stays in the queue until that job settles it, on the
//! environment's thread, so that a later `next()` can't take an item before
//! it, nor wait in its place. A waiting stream
//! doesn't keep the environment's loop alive. The sender's drop, when the
//! library drops the callback, ends the iteration once the queue is empty.
//!
//! A stream that a command registers ([`Stream::registered_by`]) waits for
//! the command before it ends, and throws the command's error, if any,
//! after the items that wait.
//!
//! The consumer ends a stream with `return()`, as a `break` out of its loop
//! does, or its disposal, or by letting it be collected: the queue empties,
//! later calls are dropped uncopied, and the registration's revocation runs,
//! unless the library dropped the callback already. [`register`] and the
//! revocation exclude each other, and a revocation runs only while its
//! registration is the latest of its [`Key`], so a revocation never removes
//! a registration that replaced its own, whose command the library applies
//! before the revocation's.

use core::any::Any;
use core::hash::{Hash, Hasher};
use std::collections::{BTreeMap, VecDeque};
use std::hash::DefaultHasher;
use std::sync::Arc;

use mln_runtime::Completion;
use mln_style::error::Error;
use parking_lot::Mutex;

use super::object::{Wrappable, Wrapped};
use super::{Args, Cx, Deferred, JsResult, Poster, Value, throw};

/// An item as the stream queues it.
trait Item: Send {
    /// The item as the JavaScript value that the iterator yields.
    fn into_js(self: Box<Self>, cx: &mut Cx) -> JsResult<Value>;
}

/// A value of the surface and what makes it a JavaScript value.
struct Encoded<T> {
    value: T,
    encode: Encode<T>,
}

/// What makes a value of the surface a JavaScript value, such as a record's
/// generated `encode_<record>`.
pub(crate) type Encode<T> = fn(&mut Cx, T) -> JsResult<Value>;

impl<T: Send> Item for Encoded<T> {
    fn into_js(self: Box<Self>, cx: &mut Cx) -> JsResult<Value> {
        (self.encode)(cx, self.value)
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
    /// "stream-overflow" after the items that wait.
    Fail,
}

struct Queue {
    items: VecDeque<Box<dyn Item>>,
    /// Whether the sender dropped.
    closed: bool,
    /// Whether the consumer ended the stream, or has its overflow's error.
    ended: bool,
    /// Whether a stream that can't drop items overflowed.
    overflowed: bool,
    /// Whether the command that registers the callback is still running.
    registering: bool,
    /// The failure of the command that registers the callback.
    failure: Option<Error>,
    /// How many items a full queue dropped.
    dropped: u64,
    /// The consumer's pending `next()`.
    waiter: Option<Waiter>,
    /// Whether a job that settles the waiter is posted and hasn't run yet.
    settling: bool,
}

impl Queue {
    /// What posts the job that settles the waiter, if one waits and no job
    /// that settles it is posted yet.
    fn notify(&mut self) -> Option<Poster> {
        if self.settling {
            return None;
        }
        let poster = self.waiter.as_ref()?.poster.clone();
        self.settling = true;
        Some(poster)
    }
}

/// A pending `next()`: its promise, on its environment's thread, which holds
/// the environment's loop until it settles.
struct Waiter {
    deferred: Deferred,
    poster: Poster,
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
            settling: false,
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

    /// Queues `value`, which `encode` makes a JavaScript value once the
    /// consumer takes it.
    pub(crate) fn send<T: Send + 'static>(&self, value: T, encode: Encode<T>) {
        let poster = {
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
                        let poster = queue.notify();
                        drop(queue);
                        settle(&self.0, poster);
                        return;
                    }
                }
            }
            queue.items.push_back(Box::new(Encoded { value, encode }));
            queue.notify()
        };
        settle(&self.0, poster);
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        let poster = {
            let mut queue = self.0.queue.lock();
            queue.closed = true;
            queue.notify()
        };
        settle(&self.0, poster);
    }
}

/// Has `poster`, if any, which [`Queue::notify`] gave, settle the waiting
/// `next()` on its environment's thread with what the queue holds by then.
fn settle(shared: &Arc<Shared>, poster: Option<Poster>) {
    let Some(poster) = poster else { return };
    let shared = Arc::clone(shared);
    poster.post(move |cx| {
        let (Waiter { deferred, poster }, next) = {
            let mut queue = shared.queue.lock();
            queue.settling = false;
            // The consumer ended the stream, and settled the wait, first.
            let Some(waiter) = queue.waiter.take() else { return };
            let next = next_of(&mut queue);
            if matches!(next, Next::Wait) {
                queue.waiter = Some(waiter);
                return;
            }
            (waiter, next)
        };
        poster.release(cx);
        let _ = match result(cx, next) {
            Ok(value) => cx.resolve(deferred, value),
            Err(error) => cx.reject(deferred, error),
        };
    });
}

/// Has the dispatcher settle `waiter`, if any, the wait of an ended stream,
/// with the end, on its environment's thread.
fn finish(waiter: Option<Waiter>) {
    let Some(Waiter { deferred, poster }) = waiter else { return };
    let again = poster.clone();
    poster.post(move |cx| {
        again.release(cx);
        let done = cx.undefined().and_then(|value| iterator_result(cx, value, true));
        let _ = match done {
            Ok(value) => cx.resolve(deferred, value),
            Err(error) => cx.reject(deferred, error),
        };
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

/// The next item, or the end; `Wait` when the consumer waits.
fn next_of(queue: &mut Queue) -> Next {
    match queue.items.pop_front() {
        Some(item) => Next::Item(item),
        None if queue.overflowed && !queue.ended => {
            queue.ended = true;
            Next::Overflow
        }
        None if queue.failure.is_some() && !queue.ended => {
            queue.ended = true;
            queue.failure.take().map_or(Next::End, Next::Failed)
        }
        None if queue.ended || (queue.closed && !queue.registering) => Next::End,
        None => Next::Wait,
    }
}

/// The iterator's result of `next`, or its error.
fn result(cx: &mut Cx, next: Next) -> JsResult<Value> {
    match next {
        Next::Item(item) => {
            let value = item.into_js(cx)?;
            iterator_result(cx, value, false)
        }
        Next::End | Next::Wait => {
            let value = cx.undefined()?;
            iterator_result(cx, value, true)
        }
        Next::Overflow => {
            let message = "the stream's consumer fell behind, and the stream can't drop items";
            Err(cx.library_error("stream-overflow", message))
        }
        Next::Failed(error) => Err(throw(cx, error)),
    }
}

/// `{ value, done }`.
fn iterator_result(cx: &mut Cx, value: Value, done: bool) -> JsResult<Value> {
    let result = cx.object()?;
    cx.set(result, "value", value)?;
    let done = cx.boolean(done)?;
    cx.set(result, "done", done)?;
    Ok(result)
}

/// The calls of a callback, as an async iterator of its stream's items.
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
    /// callback, ends with its failure, after the items that wait.
    pub(crate) fn registered_by(self, completion: Completion<()>) -> Self {
        self.shared.queue.lock().registering = true;
        let shared = Arc::clone(&self.shared);
        completion.on_complete(move |result| {
            let poster = {
                let mut queue = shared.queue.lock();
                queue.registering = false;
                if let Err(error) = result
                    && !queue.ended
                {
                    queue.failure = Some(error);
                }
                queue.notify()
            };
            settle(&shared, poster);
        });
        self
    }

    /// Ends the stream for its consumer: drops what waits, and revokes the
    /// registration unless the library dropped the callback already.
    /// Returns the pending wait. Later calls do nothing.
    fn end(&self) -> Option<Waiter> {
        let (items, waiter) = {
            let mut queue = self.shared.queue.lock();
            queue.ended = true;
            (core::mem::take(&mut queue.items), queue.waiter.take())
        };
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
            let registered = !self.shared.queue.lock().closed;
            if registered {
                // The revocation is the module's own call; one that panics
                // leaves the callback registered, and its calls dropped.
                let _ = mln_engine::exec::panic::catch(revoke);
            }
        }
        waiter
    }

    /// Ends the stream on its environment's thread, and settles a pending
    /// wait with the end.
    fn close_in(&self, cx: &mut Cx) -> JsResult<()> {
        if let Some(Waiter { deferred, poster }) = self.end() {
            poster.release(cx);
            let value = cx.undefined()?;
            let done = iterator_result(cx, value, true)?;
            cx.resolve(deferred, done)?;
        }
        Ok(())
    }

    /// The next item, now, or a promise of it.
    fn next_in(&self, cx: &mut Cx) -> JsResult<Value> {
        let next = {
            let mut queue = self.shared.queue.lock();
            if queue.waiter.is_some() {
                drop(queue);
                let error = Error::invalid_state("another call is already waiting for the stream's next item");
                return Err(throw(cx, error));
            }
            let next = next_of(&mut queue);
            if matches!(next, Next::Wait) {
                let (deferred, promise) = cx.promise()?;
                let poster = cx.poster()?;
                poster.hold(cx);
                queue.waiter = Some(Waiter { deferred, poster });
                return Ok(promise);
            }
            next
        };
        result(cx, next)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        finish(self.end());
    }
}

impl Wrappable for Stream {
    fn as_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync> {
        self
    }

    fn is_live(&self) -> bool {
        !self.shared.queue.lock().ended
    }

    fn close(&self) {
        finish(self.end());
    }
}

/// `stream` as a new `Stream` of the package.
pub(crate) fn open(cx: &mut Cx, stream: Stream) -> JsResult<Value> {
    let instance = cx.create("stream")?;
    cx.wrap(instance, Wrapped { object: Arc::new(stream), finalize: None })?;
    Ok(instance)
}

/// The stream that `value`, a `Stream` or `Signal`, holds.
fn stream_of(cx: &mut Cx, value: Value) -> JsResult<Arc<dyn AsStream>> {
    let wrapped = cx.unwrap(value)?.map(Wrappable::as_any);
    let stream: Option<Arc<dyn AsStream>> = match wrapped {
        Some(any) => match any.downcast::<Stream>() {
            Ok(stream) => Some(stream),
            Err(any) => any.downcast::<super::wake::Signal>().ok().map(|signal| -> Arc<dyn AsStream> { signal }),
        },
        None => None,
    };
    stream.ok_or_else(|| cx.type_error("the receiver must be a Stream or Signal"))
}

/// What holds a stream: a stream itself, or a signal.
pub(crate) trait AsStream: Send + Sync {
    fn stream(&self) -> &Stream;
}

impl AsStream for Stream {
    fn stream(&self) -> &Stream {
        self
    }
}

/// `streamNext(stream)`: the next item's iterator result, or a promise of
/// it.
pub(crate) fn next(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let stream = stream_of(cx, args.get(0))?;
    stream.stream().next_in(cx)
}

/// `streamReturn(stream)`: ends the stream, and revokes its registration.
pub(crate) fn close(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let stream = stream_of(cx, args.get(0))?;
    stream.stream().close_in(cx)?;
    let value = cx.undefined()?;
    iterator_result(cx, value, true)
}

/// `streamDropped(stream)`: how many items the stream dropped because it
/// was full.
pub(crate) fn dropped(cx: &mut Cx, args: &Args) -> JsResult<Value> {
    let stream = stream_of(cx, args.get(0))?;
    let dropped = stream.stream().shared.queue.lock().dropped;
    cx.number(dropped as f64)
}
