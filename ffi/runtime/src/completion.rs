//! The result of a command that runs on a runtime's thread.

#[cfg(not(target_family = "wasm"))]
mod imp {
    use std::any::Any;
    use std::marker::PhantomData;
    use std::pin::Pin;
    use std::sync::{Arc, OnceLock};
    use std::task::{Context, Poll, Waker};
    use std::thread::ThreadId;

    use mln_engine::exec::pool::Pool;
    use mln_engine::exec::sync::{Condvar, Mutex};
    use mln_style::error::Error;

    pub(crate) type BoxedValue = Box<dyn Any + Send>;
    pub(crate) type ErasedCallback = Box<dyn FnOnce(Result<BoxedValue, Error>) + Send>;

    enum State {
        Pending {
            waker: Option<Waker>,
            callback: Option<ErasedCallback>,
        },
        Ready(Result<BoxedValue, Error>),
        /// The result went to its receiver.
        Taken,
    }

    /// The thread that resolves a completion, where waiting for it would never
    /// end.
    pub(crate) enum Home {
        Anywhere,
        Thread(ThreadId),
        /// The runtime's thread, its worker pool, and any released core-worker
        /// session threads that an orderly runtime release joins before resolving.
        RuntimeRelease {
            thread: ThreadId,
            pool: Pool,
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
                Home::RuntimeRelease { thread, pool, detached_session_ids } => {
                    *thread == current || pool.is_worker() || detached_session_ids.contains(&current)
                }
                Home::Later(thread, via) => thread.get() == Some(&current) || *via == current,
            }
        }
    }

    struct Shared {
        state: Mutex<State>,
        ready: Condvar,
        home: Home,
    }

    pub(crate) struct CompletionInner {
        /// `None` for a completion whose result is discarded, which acts as one
        /// whose result was taken.
        shared: Option<Arc<Shared>>,
    }

    enum Target {
        Completion(Arc<Shared>),
        /// The result is discarded, except for a failure, which goes here.
        Discard(fn(Error)),
        Resolved,
    }

    pub(crate) struct ResolverInner {
        target: Target,
    }

    #[cold]
    #[inline(never)]
    fn taken() -> Error {
        crate::rt_err!(InvalidState, "the completion's result was already taken")
    }

    #[cold]
    #[inline(never)]
    fn wrong_type(value: BoxedValue) -> Error {
        drop(value);
        taken()
    }

    #[inline(never)]
    pub(crate) fn box_result<T: Send + 'static>(result: Result<T, Error>) -> Result<BoxedValue, Error> {
        match result {
            Ok(value) => Ok(Box::new(value)),
            Err(error) => Err(error),
        }
    }

    #[inline(never)]
    fn downcast_result<T: 'static>(result: Result<BoxedValue, Error>) -> Result<T, Error> {
        match result {
            Ok(value) => value.downcast::<T>().map(|boxed| *boxed).map_err(wrong_type),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn erase_callback<T: Send + 'static>(
        callback: impl FnOnce(Result<T, Error>) + Send + 'static,
    ) -> ErasedCallback {
        Box::new(move |result| callback(downcast_result(result)))
    }

    impl CompletionInner {
        #[inline(never)]
        pub(crate) fn at(home: Home) -> (Self, ResolverInner) {
            let shared = Arc::new(Shared {
                state: Mutex::new(State::Pending { waker: None, callback: None }),
                ready: Condvar::new(),
                home,
            });
            (
                CompletionInner { shared: Some(Arc::clone(&shared)) },
                ResolverInner { target: Target::Completion(shared) },
            )
        }

        pub(crate) fn discarded(on_failure: fn(Error)) -> (Self, ResolverInner) {
            (CompletionInner { shared: None }, ResolverInner { target: Target::Discard(on_failure) })
        }

        pub(crate) fn is_complete(&self) -> bool {
            self.shared.as_ref().is_none_or(|shared| !matches!(*shared.state.lock(), State::Pending { .. }))
        }

        #[inline(never)]
        fn wait(self) -> Result<BoxedValue, Error> {
            let Some(shared) = &self.shared else { return Err(taken()) };
            let mut state = shared.state.lock();
            loop {
                match std::mem::replace(&mut *state, State::Taken) {
                    State::Ready(result) => return result,
                    pending @ State::Pending { .. } => {
                        *state = pending;
                        if shared.home.is_current() {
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

        #[inline(never)]
        pub(crate) fn on_complete_erased(self, callback: ErasedCallback) {
            if let Some((callback, result)) = self.take_or_install_erased(callback) {
                callback(result);
            }
        }

        #[inline(never)]
        pub(crate) fn take_or_install_erased(
            self,
            callback: ErasedCallback,
        ) -> Option<(ErasedCallback, Result<BoxedValue, Error>)> {
            let Some(shared) = &self.shared else { return Some((callback, Err(taken()))) };
            let mut state = shared.state.lock();
            match std::mem::replace(&mut *state, State::Taken) {
                State::Ready(result) => Some((callback, result)),
                State::Pending { waker, .. } => {
                    *state = State::Pending { waker, callback: Some(callback) };
                    None
                }
                State::Taken => Some((callback, Err(taken()))),
            }
        }

        #[inline(never)]
        fn poll_inner(&self, cx: &mut Context<'_>) -> Poll<Result<BoxedValue, Error>> {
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

    impl ResolverInner {
        pub(crate) fn resolve(mut self, result: Result<BoxedValue, Error>) {
            self.deliver(result);
        }

        pub(crate) fn discards(&self) -> bool {
            matches!(self.target, Target::Discard(_))
        }

        fn deliver(&mut self, result: Result<BoxedValue, Error>) {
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

        fn deliver_to(shared: &Shared, result: Result<BoxedValue, Error>) {
            let (callback, waker) = {
                let mut state = shared.state.lock();
                match std::mem::replace(&mut *state, State::Taken) {
                    State::Pending { callback: Some(callback), .. } => (Some((callback, result)), None),
                    State::Pending { waker, callback: None } => {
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

    impl Drop for ResolverInner {
        fn drop(&mut self) {
            if matches!(self.target, Target::Resolved) {
                return;
            }
            // A command whose work panicked drops its resolver as the panic
            // unwinds.
            #[cfg(not(panic = "abort"))]
            let error = if std::thread::panicking() {
                crate::rt_err!(Failed, "a panic in the library stopped the command")
            } else {
                crate::rt_err!(Cancelled, "the command was dropped before it ran")
            };
            #[cfg(panic = "abort")]
            let error = crate::rt_err!(Cancelled, "the command was dropped before it ran");
            self.deliver(Err(error));
        }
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
        inner: CompletionInner,
        _marker: PhantomData<fn() -> T>,
    }

    /// The sending side of a [`Completion`]. Dropping it unresolved cancels the
    /// completion.
    pub(crate) struct Resolver<T> {
        inner: ResolverInner,
        _marker: PhantomData<fn(T)>,
    }

    /// Type-erased [`Completion`] handle for non-generic FFI trampolines.
    #[doc(hidden)]
    pub struct ErasedCompletion(pub(crate) CompletionInner);

    impl ErasedCompletion {
        /// Calls `callback` with the type-erased result (`Box<dyn Any + Send>`).
        pub fn on_complete(self, callback: ErasedCallback) {
            self.0.on_complete_erased(callback);
        }
    }

    impl<T> Completion<T> {
        pub(crate) fn from_inner(inner: CompletionInner) -> Self {
            Self { inner, _marker: PhantomData }
        }

        /// Erases the completion's value type for non-generic FFI bridges.
        #[doc(hidden)]
        #[inline]
        #[must_use]
        pub fn into_erased(self) -> ErasedCompletion {
            ErasedCompletion(self.inner)
        }
    }

    impl<T> Resolver<T> {
        pub(crate) fn from_inner(inner: ResolverInner) -> Self {
            Self { inner, _marker: PhantomData }
        }

        pub(crate) fn into_inner(self) -> ResolverInner {
            self.inner
        }
    }

    impl<T: Send + 'static> Completion<T> {
        /// A completion that a resolver on the thread `home` resolves.
        pub(crate) fn new(home: Option<ThreadId>) -> (Completion<T>, Resolver<T>) {
            Completion::at(home.map_or(Home::Anywhere, Home::Thread))
        }

        /// A completion that a resolver on the thread `home` resolves.
        pub(crate) fn at(home: Home) -> (Completion<T>, Resolver<T>) {
            let (inner, resolver) = CompletionInner::at(home);
            (Completion::from_inner(inner), Resolver::from_inner(resolver))
        }

        /// A completion whose result is discarded: the completion acts as one
        /// whose result was taken, and the resolver passes a failure,
        /// cancellations included, to `on_failure` on the thread that resolves
        /// it. It allocates nothing.
        pub(crate) fn discarded(on_failure: fn(Error)) -> (Completion<T>, Resolver<T>) {
            let (inner, resolver) = CompletionInner::discarded(on_failure);
            (Completion::from_inner(inner), Resolver::from_inner(resolver))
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
            self.inner.is_complete()
        }

        /// Blocks until the result arrives, and returns it.
        pub fn wait(self) -> Result<T, Error> {
            downcast_result(self.inner.wait())
        }

        /// Calls `callback` with the result once it arrives: on the thread that
        /// resolves the completion, or at once on this thread when the result is
        /// already there.
        pub fn on_complete(self, callback: impl FnOnce(Result<T, Error>) + Send + 'static) {
            self.inner.on_complete_erased(Box::new(move |result| callback(downcast_result(result))));
        }

        /// Calls `callback` with the type-erased result (`Box<dyn Any + Send>` holding `T`).
        #[doc(hidden)]
        pub fn on_complete_erased(self, callback: ErasedCallback) {
            self.inner.on_complete_erased(callback);
        }
    }

    impl<T: 'static> Future for Completion<T> {
        type Output = Result<T, Error>;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            self.inner.poll_inner(cx).map(downcast_result)
        }
    }

    impl<T> std::fmt::Debug for Completion<T> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Completion").field("complete", &self.inner.is_complete()).finish()
        }
    }

    impl<T: Send + 'static> Resolver<T> {
        /// Delivers `result`: to the callback, if one is waiting, or to the
        /// receiver. Nothing is locked while the callback or waker runs.
        pub(crate) fn resolve(self, result: Result<T, Error>) {
            self.inner.resolve(box_result(result));
        }
    }
}

#[cfg(target_family = "wasm")]
mod imp {
    use std::any::Any;
    use std::marker::PhantomData;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Waker};

    use mln_engine::exec::sync::Mutex;
    use mln_style::error::{Error, ErrorKind};

    pub(crate) type BoxedValue = Box<dyn Any + Send>;
    pub(crate) type ErasedCallback = Box<dyn FnOnce(Result<BoxedValue, Error>) + Send>;

    enum State {
        Pending { waker: Option<Waker>, callback: Option<ErasedCallback> },
        Ready(Result<BoxedValue, Error>),
        Taken,
    }

    pub(crate) struct CompletionInner(Option<Arc<Mutex<State>>>);

    enum Target {
        Completion(Arc<Mutex<State>>),
        Discard(fn(Error)),
        Resolved,
    }

    pub(crate) struct ResolverInner {
        target: Target,
    }

    #[cold]
    #[inline(never)]
    fn taken() -> Error {
        crate::err::kind(ErrorKind::InvalidState)
    }

    #[cold]
    #[inline(never)]
    fn wrong_type(value: BoxedValue) -> Error {
        drop(value);
        crate::err::kind(ErrorKind::Failed)
    }

    pub(crate) fn box_result<T: Send + 'static>(result: Result<T, Error>) -> Result<BoxedValue, Error> {
        match result {
            Ok(value) => Ok(Box::new(value)),
            Err(error) => Err(error),
        }
    }

    fn downcast_result<T: 'static>(result: Result<BoxedValue, Error>) -> Result<T, Error> {
        match result {
            Ok(value) => value.downcast::<T>().map(|boxed| *boxed).map_err(wrong_type),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn erase_callback<T: Send + 'static>(
        callback: impl FnOnce(Result<T, Error>) + Send + 'static,
    ) -> ErasedCallback {
        Box::new(move |result| callback(downcast_result(result)))
    }

    impl CompletionInner {
        #[inline(never)]
        pub(crate) fn pending() -> (CompletionInner, ResolverInner) {
            let shared = Arc::new(Mutex::new(State::Pending { waker: None, callback: None }));
            (CompletionInner(Some(Arc::clone(&shared))), ResolverInner { target: Target::Completion(shared) })
        }

        #[inline(never)]
        pub(crate) fn discarded(on_failure: fn(Error)) -> (CompletionInner, ResolverInner) {
            (CompletionInner(None), ResolverInner { target: Target::Discard(on_failure) })
        }

        #[inline]
        pub(crate) fn discarded_ready() -> CompletionInner {
            CompletionInner(None)
        }

        #[inline(never)]
        pub(crate) fn ready(result: Result<BoxedValue, Error>) -> CompletionInner {
            CompletionInner(Some(Arc::new(Mutex::new(State::Ready(result)))))
        }

        #[inline(never)]
        fn is_complete(&self) -> bool {
            self.0.as_ref().is_none_or(|shared| !matches!(*shared.lock(), State::Pending { .. }))
        }

        #[inline(never)]
        fn wait(self) -> Result<BoxedValue, Error> {
            let Some(shared) = &self.0 else { return Err(taken()) };
            let mut state = shared.lock();
            match std::mem::replace(&mut *state, State::Taken) {
                State::Ready(result) => result,
                pending @ State::Pending { .. } => {
                    *state = pending;
                    Err(taken())
                }
                State::Taken => Err(taken()),
            }
        }

        #[inline(never)]
        pub(crate) fn on_complete_erased(self, callback: ErasedCallback) {
            let immediate = match &self.0 {
                None => Err(taken()),
                Some(shared) => {
                    let mut state = shared.lock();
                    match std::mem::replace(&mut *state, State::Taken) {
                        State::Ready(result) => result,
                        State::Pending { waker, .. } => {
                            *state = State::Pending { waker, callback: Some(callback) };
                            return;
                        }
                        State::Taken => Err(taken()),
                    }
                }
            };
            callback(immediate);
        }

        #[inline(never)]
        fn poll(&self, cx: &mut Context<'_>) -> Poll<Result<BoxedValue, Error>> {
            let Some(shared) = &self.0 else { return Poll::Ready(Err(taken())) };
            let mut state = shared.lock();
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

    impl ResolverInner {
        pub(crate) fn discards(&self) -> bool {
            matches!(self.target, Target::Discard(_))
        }

        #[inline(never)]
        pub(crate) fn resolve(mut self, result: Result<BoxedValue, Error>) {
            self.deliver(result);
        }

        #[inline(never)]
        fn deliver(&mut self, result: Result<BoxedValue, Error>) {
            match std::mem::replace(&mut self.target, Target::Resolved) {
                Target::Completion(shared) => {
                    let (callback, waker) = {
                        let mut state = shared.lock();
                        match std::mem::replace(&mut *state, State::Taken) {
                            State::Pending { callback: Some(callback), .. } => (Some((callback, result)), None),
                            State::Pending { waker, callback: None } => {
                                *state = State::Ready(result);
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
                Target::Discard(on_failure) => {
                    if let Err(error) = result {
                        on_failure(error);
                    }
                }
                Target::Resolved => {}
            }
        }
    }

    impl Drop for ResolverInner {
        #[inline(never)]
        fn drop(&mut self) {
            if !matches!(self.target, Target::Resolved) {
                self.deliver(Err(crate::err::kind(ErrorKind::Cancelled)));
            }
        }
    }

    /// The result of a command, which arrives once the command has run.
    #[must_use = "a completion does nothing unless it is received"]
    pub struct Completion<T> {
        inner: CompletionInner,
        _type: PhantomData<fn() -> T>,
    }

    /// The sending side of a [`Completion`]. Dropping it unresolved cancels the
    /// completion.
    pub(crate) struct Resolver<T> {
        inner: ResolverInner,
        _type: PhantomData<fn(T)>,
    }

    /// Type-erased [`Completion`] handle for non-generic FFI trampolines.
    #[doc(hidden)]
    pub struct ErasedCompletion(pub(crate) CompletionInner);

    impl ErasedCompletion {
        /// Calls `callback` with the type-erased result (`Box<dyn Any + Send>`).
        pub fn on_complete(self, callback: ErasedCallback) {
            self.0.on_complete_erased(callback);
        }
    }

    impl<T> Completion<T> {
        #[inline]
        pub(crate) fn from_inner(inner: CompletionInner) -> Self {
            Self { inner, _type: PhantomData }
        }

        /// Erases the completion's value type for non-generic FFI bridges.
        #[doc(hidden)]
        #[inline]
        #[must_use]
        pub fn into_erased(self) -> ErasedCompletion {
            ErasedCompletion(self.inner)
        }
    }

    impl<T: Send + 'static> Completion<T> {
        /// An asynchronous completion resolved later by the returned [`Resolver`].
        pub(crate) fn pending() -> (Completion<T>, Resolver<T>) {
            let (inner, resolver) = CompletionInner::pending();
            (Completion { inner, _type: PhantomData }, Resolver { inner: resolver, _type: PhantomData })
        }

        /// A completion whose result is discarded; failures go to `on_failure`.
        pub(crate) fn discarded(on_failure: fn(Error)) -> (Completion<T>, Resolver<T>) {
            let (inner, resolver) = CompletionInner::discarded(on_failure);
            (Completion { inner, _type: PhantomData }, Resolver { inner: resolver, _type: PhantomData })
        }

        /// A completion that already has its result.
        pub fn ready(result: Result<T, Error>) -> Completion<T> {
            Completion { inner: CompletionInner::ready(box_result(result)), _type: PhantomData }
        }

        /// Whether the result has arrived.
        #[must_use]
        pub fn is_complete(&self) -> bool {
            self.inner.is_complete()
        }

        /// Returns the result if already ready; fails with `InvalidState` when
        /// still pending on the single browser thread.
        pub fn wait(self) -> Result<T, Error> {
            downcast_result(self.inner.wait())
        }

        /// Calls `callback` with the result once it arrives, or immediately when
        /// already ready.
        pub fn on_complete(self, callback: impl FnOnce(Result<T, Error>) + Send + 'static) {
            self.inner.on_complete_erased(erase_callback(callback));
        }

        /// Calls `callback` with the type-erased result (`Box<dyn Any + Send>` holding `T`).
        #[doc(hidden)]
        pub fn on_complete_erased(self, callback: ErasedCallback) {
            self.inner.on_complete_erased(callback);
        }
    }

    impl<T: 'static> Future for Completion<T> {
        type Output = Result<T, Error>;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            self.inner.poll(cx).map(downcast_result)
        }
    }

    impl<T> std::fmt::Debug for Completion<T> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Completion").field("complete", &self.inner.is_complete()).finish()
        }
    }

    impl<T: Send + 'static> Resolver<T> {
        pub(crate) fn into_inner(self) -> ResolverInner {
            self.inner
        }

        /// Delivers `result` without holding the state lock across callbacks or wakers.
        pub(crate) fn resolve(self, result: Result<T, Error>) {
            self.inner.resolve(box_result(result));
        }
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) use imp::Home;
pub(crate) use imp::{
    BoxedValue, CompletionInner, ErasedCallback, Resolver, ResolverInner, box_result, erase_callback,
};
pub use imp::{Completion, ErasedCompletion};

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::task::{Context, Poll, Wake, Waker};

    use mln_style::error::{Error, ErrorKind};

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
    fn a_dropped_resolver_cancels() {
        let (completion, resolver) = Completion::<()>::new(None);
        drop(resolver);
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
