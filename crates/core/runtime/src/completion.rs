//! The result of a command that runs on a runtime's thread.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Waker};
use std::thread::ThreadId;

use mln_engine::exec::pool::Pool;
use mln_style::error::Error;
use parking_lot::{Condvar, Mutex};

type Callback<T> = Box<dyn FnOnce(Result<T, Error>) + Send>;

/// Where a callback goes that comes after its completion's result, so that
/// it runs where the result was delivered.
pub(crate) trait Redelivery: Send + Sync {
    /// Whether a result that this thread delivers now sends a callback that
    /// comes after it to [`redeliver`](Self::redeliver).
    fn holds_late_callbacks(&self) -> bool;

    /// Runs `callback` where the result was delivered. A [`LateCallback`]
    /// that never runs there runs as it drops.
    fn redeliver(&self, callback: LateCallback);
}

pub(crate) type Redeliver = Arc<dyn Redelivery>;

/// A callback with its completion's result, which runs once: when
/// [`run`](Self::run), or else as it drops.
pub(crate) struct LateCallback(Option<Box<dyn FnOnce() + Send>>);

impl LateCallback {
    pub(crate) fn run(mut self) {
        if let Some(callback) = self.0.take() {
            callback();
        }
    }
}

impl Drop for LateCallback {
    fn drop(&mut self) {
        if let Some(callback) = self.0.take() {
            callback();
        }
    }
}

enum State<T> {
    Pending {
        waker: Option<Waker>,
        callback: Option<Callback<T>>,
    },
    Ready(Result<T, Error>),
    /// The result went to its receiver.
    Taken,
}

/// The thread that resolves a completion, where waiting for it would never
/// end.
#[derive(Clone)]
pub(crate) enum Home {
    Anywhere,
    Thread(ThreadId),
    /// The runtime's thread, its worker pool, and any released core-worker
    /// session threads that an orderly runtime release joins before resolving.
    RuntimeRelease {
        thread: ThreadId,
        pool: Pool,
        #[cfg(not(target_family = "wasm"))]
        detached_session_ids: Arc<[ThreadId]>,
    },
    /// The thread that the cell names once it is set, and a thread whose
    /// work the result waits for on the way.
    Later(Arc<OnceLock<ThreadId>>, ThreadId),
}

impl Home {
    fn is_current(&self) -> bool {
        let current = std::thread::current().id();
        match self {
            Home::Anywhere => false,
            Home::Thread(thread) => *thread == current,
            Home::RuntimeRelease {
                thread,
                pool,
                #[cfg(not(target_family = "wasm"))]
                detached_session_ids,
            } => {
                #[cfg(not(target_family = "wasm"))]
                let in_session = detached_session_ids.contains(&current);
                #[cfg(target_family = "wasm")]
                let in_session = false;
                *thread == current || pool.is_worker() || in_session
            }
            Home::Later(thread, via) => thread.get() == Some(&current) || *via == current,
        }
    }
}

struct Shared<T> {
    state: Mutex<State<T>>,
    ready: Condvar,
    home: Home,
    /// Where a callback goes that comes after the result, if not to the
    /// thread that attaches it.
    redeliver: Option<Redeliver>,
    /// Whether the result was delivered where `redeliver` holds a callback
    /// that comes after it.
    holds_late_callbacks: AtomicBool,
}

/// The result of a command, which arrives once the command has run.
///
/// Receive it in one of three ways: await it (it is a [`Future`], with no
/// executor of its own), block on it with [`wait`](Self::wait), or pass a
/// callback to [`on_complete`](Self::on_complete). A command whose runtime
/// or map goes away before it runs completes with
/// [`ErrorKind::Cancelled`](mln_style::error::ErrorKind::Cancelled).
#[must_use = "a completion does nothing unless it is received"]
pub struct Completion<T> {
    /// `None` for a completion whose result is discarded, which acts as one
    /// whose result was taken.
    shared: Option<Arc<Shared<T>>>,
}

/// The sending side of a [`Completion`]. Dropping it unresolved cancels the
/// completion.
pub(crate) struct Resolver<T> {
    target: Target<T>,
}

enum Target<T> {
    Completion(Arc<Shared<T>>),
    /// The result is discarded, except for a failure, which goes here.
    Discard(fn(Error)),
    Resolved,
}

fn taken() -> Error {
    Error::invalid_state("the completion's result was already taken")
}

impl<T: Send + 'static> Completion<T> {
    /// A completion that a resolver on the thread `home` resolves.
    pub(crate) fn new(home: Option<ThreadId>) -> (Completion<T>, Resolver<T>) {
        Completion::at(home.map_or(Home::Anywhere, Home::Thread))
    }

    /// A completion that a resolver on the thread `home` resolves.
    pub(crate) fn at(home: Home) -> (Completion<T>, Resolver<T>) {
        Completion::redelivered(home, None)
    }

    /// A completion that a resolver on the thread `home` resolves, and
    /// whose callbacks that come after its result go to `redeliver`.
    pub(crate) fn redelivered(home: Home, redeliver: Option<Redeliver>) -> (Completion<T>, Resolver<T>) {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::Pending { waker: None, callback: None }),
            ready: Condvar::new(),
            home,
            redeliver,
            holds_late_callbacks: AtomicBool::new(false),
        });
        (Completion { shared: Some(Arc::clone(&shared)) }, Resolver { target: Target::Completion(shared) })
    }

    /// A completion whose result is discarded: the completion acts as one
    /// whose result was taken, and the resolver passes a failure,
    /// cancellations included, to `on_failure` on the thread that resolves
    /// it. It allocates nothing.
    pub(crate) fn discarded(on_failure: fn(Error)) -> (Completion<T>, Resolver<T>) {
        (Completion { shared: None }, Resolver { target: Target::Discard(on_failure) })
    }

    /// A completion that the returned function resolves, on any thread.
    /// Dropping the function unresolved completes it with
    /// [`ErrorKind::Cancelled`](mln_style::error::ErrorKind::Cancelled).
    pub fn channel() -> (Completion<T>, impl FnOnce(Result<T, Error>) + Send + 'static) {
        let (completion, resolver) = Completion::new(None);
        (completion, move |result| resolver.resolve(result))
    }

    /// A completion that already has its result.
    pub fn ready(result: Result<T, Error>) -> Completion<T> {
        let (completion, resolver) = Completion::new(None);
        resolver.resolve(result);
        completion
    }

    /// Whether the result has arrived.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.shared.as_ref().is_none_or(|shared| !matches!(*shared.state.lock(), State::Pending { .. }))
    }

    /// Blocks until the result arrives, and returns it.
    ///
    /// A wait on the thread that resolves the completion would never end,
    /// such as the runtime's own thread, or the thread that runs a render
    /// session's [`DriverWork`](crate::DriverWork). A render session's
    /// completions wait for its map's runtime too, as a resize or a detach
    /// does, so their wait on the runtime's thread would never end either.
    /// Such a wait fails with
    /// [`ErrorKind::InvalidState`](mln_style::error::ErrorKind::InvalidState) instead,
    /// unless the result is already there, and so does every wait in the
    /// browser, whose instance has one thread: await the completion there,
    /// or pass it a callback.
    pub fn wait(self) -> Result<T, Error> {
        let Some(shared) = &self.shared else { return Err(taken()) };
        let mut state = shared.state.lock();
        loop {
            match std::mem::replace(&mut *state, State::Taken) {
                State::Ready(result) => return result,
                pending @ State::Pending { .. } => {
                    *state = pending;
                    // The browser's one thread runs everything that would
                    // resolve it, after this returns.
                    if shared.home.is_current() || cfg!(target_family = "wasm") {
                        return Err(Error::invalid_state(
                            "a completion can't be waited for on the thread that resolves it",
                        ));
                    }
                    shared.ready.wait(&mut state);
                }
                State::Taken => return Err(taken()),
            }
        }
    }

    /// Calls `callback` with the result once it arrives, on the thread that
    /// resolves the completion. When the result is already there, the
    /// completion of a runtime's or map's command that the runtime's thread
    /// delivered calls back on that thread, after the work sent to it
    /// before, unless the runtime's thread has ended. A render session's
    /// completion that a driver call delivered calls back in the session's
    /// next driver call, or where the session's work drops once the session
    /// has ended. Otherwise it calls back at once on this thread.
    pub fn on_complete(self, callback: impl FnOnce(Result<T, Error>) + Send + 'static) {
        let shared = self.shared.clone();
        if let Some((callback, result)) = self.on_complete_unless_ready(callback) {
            let redeliver = shared
                .filter(|shared| shared.holds_late_callbacks.load(Ordering::SeqCst))
                .and_then(|shared| shared.redeliver.clone());
            match redeliver {
                Some(redeliver) => redeliver.redeliver(LateCallback(Some(Box::new(move || callback(result))))),
                None => callback(result),
            }
        }
    }

    /// A completion of `f`'s value of this one's success, which arrives with
    /// this one's result, on the thread that resolves it. A failure passes
    /// through as it is. A completion whose result is discarded maps to one
    /// whose result is discarded.
    pub fn map<U: Send + 'static>(self, f: impl FnOnce(T) -> U + Send + 'static) -> Completion<U> {
        let Some(shared) = &self.shared else { return Completion { shared: None } };
        let (completion, resolver) = Completion::redelivered(shared.home.clone(), shared.redeliver.clone());
        self.on_complete(move |result| resolver.resolve(result.map(f)));
        completion
    }

    /// As [`map`](Self::map), with an `f` that can fail: the completion
    /// resolves with its failure.
    pub fn and_then<U: Send + 'static>(self, f: impl FnOnce(T) -> Result<U, Error> + Send + 'static) -> Completion<U> {
        let Some(shared) = &self.shared else { return Completion { shared: None } };
        let (completion, resolver) = Completion::redelivered(shared.home.clone(), shared.redeliver.clone());
        self.on_complete(move |result| resolver.resolve(result.and_then(f)));
        completion
    }

    /// As [`on_complete`](Self::on_complete), except that a result that is
    /// already there comes back with the callback, for the caller to run.
    pub(crate) fn on_complete_unless_ready<F: FnOnce(Result<T, Error>) + Send + 'static>(
        self,
        callback: F,
    ) -> Option<(F, Result<T, Error>)> {
        let Some(shared) = &self.shared else { return Some((callback, Err(taken()))) };
        let mut state = shared.state.lock();
        match std::mem::replace(&mut *state, State::Taken) {
            State::Ready(result) => Some((callback, result)),
            State::Pending { waker, .. } => {
                *state = State::Pending { waker, callback: Some(Box::new(callback)) };
                None
            }
            State::Taken => Some((callback, Err(taken()))),
        }
    }
}

impl<T> Future for Completion<T> {
    type Output = Result<T, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let Some(shared) = &self.shared else { return Poll::Ready(Err(taken())) };
        let mut state = shared.state.lock();
        match std::mem::replace(&mut *state, State::Taken) {
            State::Ready(result) => Poll::Ready(result),
            State::Pending { callback, .. } => {
                *state = State::Pending { waker: Some(cx.waker().clone()), callback };
                Poll::Pending
            }
            State::Taken => Poll::Ready(Err(taken())),
        }
    }
}

impl<T> std::fmt::Debug for Completion<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let complete = self.shared.as_ref().is_none_or(|shared| !matches!(*shared.state.lock(), State::Pending { .. }));
        f.debug_struct("Completion").field("complete", &complete).finish()
    }
}

impl<T> Resolver<T> {
    /// Delivers `result`: to the callback, if one is waiting, or to the
    /// receiver. Nothing is locked while the callback or waker runs.
    pub(crate) fn resolve(mut self, result: Result<T, Error>) {
        self.deliver(result);
    }

    /// Whether the result is discarded, so that a success has nowhere to go.
    pub(crate) fn discards(&self) -> bool {
        matches!(self.target, Target::Discard(_))
    }

    fn deliver(&mut self, result: Result<T, Error>) {
        match std::mem::replace(&mut self.target, Target::Resolved) {
            Target::Completion(shared) => Self::deliver_to(&shared, result),
            Target::Discard(on_failure) => {
                if let Err(error) = result {
                    on_failure(error);
                }
            }
            Target::Resolved => {}
        }
    }

    fn deliver_to(shared: &Shared<T>, result: Result<T, Error>) {
        let (callback, waker) = {
            let mut state = shared.state.lock();
            match std::mem::replace(&mut *state, State::Taken) {
                State::Pending { callback: Some(callback), .. } => (Some((callback, result)), None),
                State::Pending { waker, callback: None } => {
                    if shared.redeliver.as_ref().is_some_and(|redeliver| redeliver.holds_late_callbacks()) {
                        shared.holds_late_callbacks.store(true, Ordering::SeqCst);
                    }
                    *state = State::Ready(result);
                    shared.ready.notify_all();
                    (None, waker)
                }
                done => {
                    *state = done;
                    (None, None)
                }
            }
        };
        if let Some((callback, result)) = callback {
            callback(result);
        }
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Drop for Resolver<T> {
    fn drop(&mut self) {
        if matches!(self.target, Target::Resolved) {
            return;
        }
        // A command whose work panicked drops its resolver as the panic
        // unwinds.
        let error = if std::thread::panicking() {
            Error::failed("a panic in the library stopped the command")
        } else {
            Error::cancelled("the command was dropped before it ran")
        };
        self.deliver(Err(error));
    }
}

#[cfg(test)]
mod tests {
    use std::task::Wake;

    use mln_style::error::ErrorKind;

    use super::*;

    #[test]
    fn wait_receives_a_result_from_another_thread() {
        let (completion, resolver) = Completion::new(None);
        let thread = std::thread::spawn(move || resolver.resolve(Ok(7)));
        assert_eq!(Ok(7), completion.wait());
        thread.join().unwrap();
    }

    #[test]
    fn a_callback_runs_once_with_the_result() {
        let (completion, resolver) = Completion::<u32>::new(None);
        let (tx, rx) = std::sync::mpsc::channel();
        completion.on_complete(move |result| tx.send(result).unwrap());
        assert!(rx.try_recv().is_err());
        resolver.resolve(Ok(3));
        assert_eq!(Ok(3), rx.recv().unwrap());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_callback_on_a_ready_completion_runs_at_once() {
        let (tx, rx) = std::sync::mpsc::channel();
        Completion::ready(Ok("done")).on_complete(move |result| tx.send(result).unwrap());
        assert_eq!(Ok("done"), rx.try_recv().unwrap());
    }

    #[test]
    fn a_mapped_completion_carries_the_value_or_the_failure() {
        assert_eq!(Ok(6), Completion::ready(Ok(3)).map(|value| value * 2).wait());
        let (completion, resolver) = Completion::<u32>::new(None);
        let mapped = completion.map(|value| value.to_string());
        assert!(!mapped.is_complete());
        resolver.resolve(Ok(4));
        assert_eq!(Ok("4".to_owned()), mapped.wait());
        let (completion, resolver) = Completion::<u32>::new(None);
        let mapped = completion.map(|value| value + 1);
        drop(resolver);
        assert_eq!(ErrorKind::Cancelled, mapped.wait().unwrap_err().kind);
    }

    #[test]
    fn a_completion_and_then_carries_either_failure() {
        let checked = |value: u32| if value > 0 { Ok(value * 2) } else { Err(Error::invalid_argument("zero")) };
        assert_eq!(Ok(6), Completion::ready(Ok(3)).and_then(checked).wait());
        assert_eq!(ErrorKind::InvalidArgument, Completion::ready(Ok(0)).and_then(checked).wait().unwrap_err().kind);
        let (completion, resolver) = Completion::<u32>::new(None);
        let chained = completion.and_then(checked);
        assert!(!chained.is_complete());
        drop(resolver);
        assert_eq!(ErrorKind::Cancelled, chained.wait().unwrap_err().kind);
    }

    #[test]
    fn a_dropped_resolver_cancels() {
        let (completion, resolver) = Completion::<()>::new(None);
        drop(resolver);
        assert_eq!(ErrorKind::Cancelled, completion.wait().unwrap_err().kind);
    }

    #[test]
    fn a_channel_completes_with_what_its_function_gives_or_cancels_when_dropped() {
        let (completion, resolve) = Completion::channel();
        std::thread::spawn(move || resolve(Ok(5))).join().unwrap();
        assert_eq!(Ok(5), completion.wait());
        let (completion, resolve) = Completion::<u32>::channel();
        drop(resolve);
        assert_eq!(ErrorKind::Cancelled, completion.wait().unwrap_err().kind);
    }

    #[test]
    fn waiting_on_the_resolving_thread_fails_instead_of_hanging() {
        let (completion, resolver) = Completion::<()>::new(Some(std::thread::current().id()));
        assert_eq!(ErrorKind::InvalidState, completion.wait().unwrap_err().kind);
        drop(resolver);
    }

    #[test]
    #[expect(clippy::disallowed_types, reason = "single-threaded test harness")]
    fn a_discarded_completion_passes_on_only_failures() {
        thread_local! {
            static FAILURES: std::cell::RefCell<Vec<ErrorKind>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let on_failure: fn(Error) = |error| FAILURES.with_borrow_mut(|failures| failures.push(error.kind));
        let (completion, resolver) = Completion::<u32>::discarded(on_failure);
        assert!(completion.is_complete());
        assert_eq!(ErrorKind::InvalidState, completion.wait().unwrap_err().kind);
        resolver.resolve(Ok(1));
        let (_, resolver) = Completion::<u32>::discarded(on_failure);
        resolver.resolve(Err(Error::invalid_argument("bad")));
        let (_, resolver) = Completion::<u32>::discarded(on_failure);
        drop(resolver);
        assert_eq!(vec![ErrorKind::InvalidArgument, ErrorKind::Cancelled], FAILURES.take());
    }

    struct Flag(AtomicBool);

    impl Wake for Flag {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn polling_wakes_when_the_result_arrives() {
        let (mut completion, resolver) = Completion::new(None);
        let flag = Arc::new(Flag(AtomicBool::new(false)));
        let waker = Waker::from(Arc::clone(&flag));
        let mut cx = Context::from_waker(&waker);
        assert!(Pin::new(&mut completion).poll(&mut cx).is_pending());
        resolver.resolve(Ok(1));
        assert!(flag.0.load(Ordering::SeqCst));
        assert_eq!(Poll::Ready(Ok(1)), Pin::new(&mut completion).poll(&mut cx));
    }
}
