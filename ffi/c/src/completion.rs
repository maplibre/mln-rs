//! `mln_completion`: the callback that receives an asynchronous function's
//! result, exactly once, with its `user_data` released after it.
//!
//! A function checks its completion first ([`PendingCompletion::new`]) and
//! accepts it only once the call succeeds, so a failed call never runs it and
//! leaves `user_data` with the caller. An accepted [`Completion`] that is
//! dropped unresolved delivers `MLN_STATUS_CANCELLED`.
//!
//! A completion without a delivery queue runs on a library thread, never
//! inside the call that took it: a result that is there before the call
//! attaches the completion, such as one that was ready or whose runtime's
//! thread has ended, runs on the completion thread instead.

use core::cell::Cell;
use core::ffi::c_void;
use std::sync::Arc;

use mln_style::error::ErrorKind;

use crate::buffer::{LentText, Strided};
use crate::callback::{self, UserData};
use crate::delivery::{Call, Hold, Queue};
use crate::error::Error;
use crate::generated::types::{
    MLN_STATUS_CANCELLED, MLN_STATUS_OK, mln_buffer_view, mln_completion, mln_completion_result,
};
use crate::lend::Memory;
use crate::{abi, log_target, process_exit};

/// A completion's result: owned data that lends the callback the C items
/// that its function's header names, as `value`, until the callback returns.
pub(crate) trait CompletionValue: Send + 'static {
    /// The C type of `value`'s items.
    type Item;

    /// Calls `f` with the items. A result without a value lends none.
    fn lend<R>(&self, f: impl FnOnce(&[Self::Item]) -> R) -> R;
}

/// No value: `value` is null.
impl CompletionValue for () {
    type Item = ();

    fn lend<R>(&self, f: impl FnOnce(&[()]) -> R) -> R {
        f(&[])
    }
}

/// Text: `value` is one `mln_buffer_view`, which ends before a NUL.
impl CompletionValue for LentText {
    type Item = mln_buffer_view;

    fn lend<R>(&self, f: impl FnOnce(&[mln_buffer_view]) -> R) -> R {
        f(&[self.view()])
    }
}

/// One C struct of the header's result type: `value` points to a copy of
/// it.
pub(crate) struct Plain<T>(pub(crate) T);

impl<T: Send + 'static> CompletionValue for Plain<T> {
    type Item = T;

    fn lend<R>(&self, f: impl FnOnce(&[T]) -> R) -> R {
        f(core::slice::from_ref(&self.0))
    }
}

/// One C struct of the header's result type, or none: `value` points to a
/// copy of it, or is null.
impl<T: Send + 'static> CompletionValue for Option<Plain<T>> {
    type Item = T;

    fn lend<R>(&self, f: impl FnOnce(&[T]) -> R) -> R {
        f(self.as_ref().map_or(&[], |plain| core::slice::from_ref(&plain.0)))
    }
}

/// A fixed array of C structs of the header's result type: `value` points to
/// its elements.
impl<T: Send + 'static, const N: usize> CompletionValue for [T; N] {
    type Item = T;

    fn lend<R>(&self, f: impl FnOnce(&[T]) -> R) -> R {
        f(self)
    }
}

/// Items of the C type that the header names, with the memory they point
/// to: `value` points to the items, which with what they point to stay valid
/// until the callback returns. The exports build one for each form of value
/// ([`Lending::one`], [`Lending::optional`] and [`Lending::list`]).
pub(crate) struct Lending<T> {
    items: Vec<T>,
    memory: Memory,
}

// SAFETY: the items are C values that point only into `memory`, which is
// `Send`; nothing reads them but the callback that they're lent to.
unsafe impl<T> Send for Lending<T> {}

impl<T> Lending<T> {
    /// One value, which `encode` turns into its C item, copying what it
    /// points to into the memory it's given.
    pub(crate) fn one<V>(value: V, encode: impl FnOnce(V, &mut Memory) -> T) -> Self {
        let mut memory = Memory::default();
        let item = encode(value, &mut memory);
        Self { items: vec![item], memory }
    }

    /// A value or none, as one item or none.
    pub(crate) fn optional<V>(value: Option<V>, encode: impl FnOnce(V, &mut Memory) -> T) -> Self {
        let mut memory = Memory::default();
        let items = value.map(|value| encode(value, &mut memory)).into_iter().collect();
        Self { items, memory }
    }

    /// A list, as an item for each value.
    pub(crate) fn list<V>(values: Vec<V>, mut encode: impl FnMut(V, &mut Memory) -> T) -> Self {
        let mut memory = Memory::default();
        let items = values.into_iter().map(|value| encode(value, &mut memory)).collect();
        Self { items, memory }
    }
}

impl<T: 'static> CompletionValue for Lending<T> {
    type Item = T;

    fn lend<R>(&self, f: impl FnOnce(&[T]) -> R) -> R {
        let _ = &self.memory;
        f(&self.items)
    }
}

/// A count or a level: `value` is one `uint32_t`.
impl CompletionValue for u32 {
    type Item = u32;

    fn lend<R>(&self, f: impl FnOnce(&[u32]) -> R) -> R {
        f(&[*self])
    }
}

type Callback = unsafe extern "C" fn(*mut c_void, *const mln_completion_result);

struct Sink {
    callback: Callback,
    user_data: UserData,
    release: crate::generated::types::mln_user_data_release,
    queue: Option<Arc<Queue>>,
    hold: Option<Hold>,
}

impl Sink {
    fn deliver<V: CompletionValue>(self, result: Result<V, Error>) {
        let Self { callback, user_data, release, queue, hold } = self;
        let run = move || {
            if process_exit::exiting() {
                return;
            }
            invoke(callback, user_data, &result);
            if let Some(release) = release
                && !process_exit::exiting()
            {
                // SAFETY: the host's release function, once, after the last
                // call of the completion.
                unsafe { release(user_data.get()) };
            }
        };
        match queue {
            None if ATTACHING.get() => run_later(Box::new(run)),
            None => run(),
            // A released queue refuses the call, and reported the user data
            // abandoned when it closed.
            Some(queue) => drop(queue.push_last(Call::new(run), hold)),
        }
    }
}

fn invoke<V: CompletionValue>(callback: Callback, user_data: UserData, result: &Result<V, Error>) {
    let (status, diagnostic) = match result {
        Ok(_) => (MLN_STATUS_OK, LentText::default()),
        Err(error) => (error.status(), LentText::new(error.message())),
    };
    let call = |items: &[V::Item]| {
        let value = Strided::new(items);
        let result = mln_completion_result {
            size: size_of::<mln_completion_result>() as u32,
            status,
            value_size: value.stride,
            diagnostic: diagnostic.view(),
            value: value.items,
            value_count: value.count,
        };
        // SAFETY: the host's completion callback with its user data, and a
        // result whose views stay valid until it returns.
        unsafe { callback(user_data.get(), &raw const result) };
    };
    match result {
        Ok(value) => value.lend(call),
        Err(_) => call(&[]),
    }
}

/// A checked completion that its function hasn't accepted yet. Dropping it
/// runs nothing and releases nothing.
pub(crate) struct PendingCompletion(Sink);

impl PendingCompletion {
    /// Checks a host's completion.
    ///
    /// # Safety
    ///
    /// `descriptor` is null or points to a readable `mln_completion` of the
    /// size it declares.
    pub(crate) unsafe fn new(descriptor: *const mln_completion) -> Result<Self, Error> {
        if descriptor.is_null() {
            return Err(Error::invalid_argument("completion must not be null"));
        }
        // SAFETY: the caller's contract.
        let descriptor = unsafe { abi::read_sized(descriptor) }?;
        let Some(callback) = descriptor.callback else {
            return Err(Error::invalid_argument("completion requires a callback"));
        };
        let queue = callback::resolve_queue(descriptor.queue)?;
        let user_data = UserData::new(descriptor.user_data);
        // The result owns the user data, even without a release, so a queue
        // that never runs it reports the user data abandoned.
        let hold = queue.as_ref().map(|queue| queue.hold(user_data)).transpose()?.flatten();
        Ok(Self(Sink { callback, user_data, release: descriptor.release_user_data, queue, hold }))
    }

    /// As [`Self::new`], for a command, which takes null when its caller
    /// doesn't need the result.
    ///
    /// # Safety
    ///
    /// As for [`Self::new`].
    pub(crate) unsafe fn optional(descriptor: *const mln_completion) -> Result<Option<Self>, Error> {
        if descriptor.is_null() {
            return Ok(None);
        }
        // SAFETY: the caller's contract.
        unsafe { Self::new(descriptor) }.map(Some)
    }

    /// Commits to running the completion once.
    pub(crate) fn accept(self) -> Completion {
        Completion(Some(self.0))
    }
}

/// An accepted completion, which runs once: with the result that
/// [`Self::complete`] gives it, or cancelled when it is dropped. Either may
/// run the host's callback on this thread, so drop no library lock while
/// holding it.
pub(crate) struct Completion(Option<Sink>);

impl Completion {
    /// Delivers the result: to the callback now, or through its queue.
    pub(crate) fn complete<V: CompletionValue>(mut self, result: Result<V, Error>) {
        if let Some(sink) = self.0.take() {
            sink.deliver(result);
        }
    }
}

/// Delivers the result of a runtime command to `sink` once it arrives:
/// `finish` turns it into the completion's result, on the thread that
/// resolves it. Without a sink, a failure that isn't a cancellation is
/// logged as one warning, so it isn't lost.
pub(crate) fn forward<T: Send + 'static, V: CompletionValue>(
    completion: mln_runtime::Completion<T>,
    sink: Option<Completion>,
    finish: impl FnOnce(Result<T, mln_style::error::Error>) -> Result<V, Error> + Send + 'static,
) {
    let _attaching = Attaching::enter();
    completion.on_complete(move |result| complete_or_log(sink, finish(result)));
}

thread_local! {
    /// Whether this thread is attaching a completion to its result, where a
    /// result that is already there would run the host's callback inside
    /// the host's call.
    static ATTACHING: Cell<bool> = const { Cell::new(false) };
}

/// Marks this thread as attaching a completion until it drops.
struct Attaching {
    previous: bool,
}

impl Attaching {
    fn enter() -> Self {
        Self { previous: ATTACHING.replace(true) }
    }
}

impl Drop for Attaching {
    fn drop(&mut self) {
        ATTACHING.set(self.previous);
    }
}

type Later = Box<dyn FnOnce() + Send>;

/// Runs `call` on the completion thread, after the calls sent there before,
/// or on this thread when that thread can't start. The thread starts with
/// the first call and never ends, so it outlives every runtime, and nothing
/// waits for it at exit.
#[cfg(not(target_family = "wasm"))]
fn run_later(call: Later) {
    use std::sync::mpsc;

    static CALLS: parking_lot::Mutex<Option<mpsc::Sender<Later>>> = parking_lot::Mutex::new(None);
    let sender = {
        let mut calls = CALLS.lock();
        if calls.is_none() {
            let (sender, receiver) = mpsc::channel::<Later>();
            let started = mln_engine::exec::thread::spawn("mln-completion", move || {
                for call in receiver {
                    crate::export::catch_and_log(call);
                }
            });
            match started {
                Ok(_) => *calls = Some(sender),
                Err(error) => {
                    tracing::warn!(target: log_target::GENERAL, error = %error, "the completion thread didn't start");
                }
            }
        }
        calls.clone()
    };
    match sender {
        // The thread catches its calls' panics, so it never ends.
        Some(sender) => {
            if let Err(mpsc::SendError(call)) = sender.send(call) {
                call();
            }
        }
        None => call(),
    }
}

/// Runs `call` now: the browser's instance has one thread, the library's.
#[cfg(target_family = "wasm")]
fn run_later(call: Later) {
    call();
}

/// Delivers a command's result to `sink`. Without a sink, a failure that
/// isn't a cancellation is logged as one warning, so it isn't lost.
pub(crate) fn complete_or_log<V: CompletionValue>(sink: Option<Completion>, result: Result<V, Error>) {
    match sink {
        Some(sink) => sink.complete(result),
        None => {
            if let Err(error) = result {
                log_discarded(&error);
            }
        }
    }
}

/// Logs the failure of a command whose caller passed no completion as one
/// warning, so it isn't lost. A cancellation isn't logged.
pub(crate) fn log_discarded(error: &Error) {
    let status = error.status();
    if status != MLN_STATUS_CANCELLED {
        tracing::warn!(target: log_target::GENERAL, status, error = error.message(), "discarded command failed");
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        if let Some(sink) = self.0.take() {
            let cancelled = Error::new(ErrorKind::Cancelled, "asynchronous work was abandoned");
            sink.deliver::<()>(Err(cancelled));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use parking_lot::Mutex;

    use super::*;
    use crate::delivery::tests::{Log, queue, queue_with_abandon};
    use crate::delivery::{mln_delivery_queue_dispatch, mln_delivery_queue_release};
    use crate::generated::types::{
        MLN_LOG_EVENT_GENERAL, MLN_LOG_SEVERITY_WARNING, MLN_STATUS_INVALID_STATE, MLN_STATUS_NOT_FOUND, mln_status,
    };

    /// What a completion callback saw.
    #[derive(Debug, PartialEq)]
    struct Seen {
        status: mln_status,
        diagnostic: String,
        terminated: bool,
        values: Vec<u64>,
        value_size: u32,
    }

    static SEEN: Mutex<Vec<(usize, Seen)>> = Mutex::new(Vec::new());

    unsafe extern "C" fn record(user_data: *mut c_void, result: *const mln_completion_result) {
        // SAFETY: the library's result, valid for this call.
        let result = unsafe { &*result };
        let diagnostic = result.diagnostic;
        // SAFETY: the lent diagnostic and its terminator.
        let bytes = unsafe { core::slice::from_raw_parts(diagnostic.data.cast::<u8>(), diagnostic.size + 1) };
        let values = (0..result.value_count)
            .map(|index| {
                // SAFETY: `value_count` items, `value_size` bytes apart.
                unsafe {
                    result.value.cast::<u8>().add(index * result.value_size as usize).cast::<u64>().read_unaligned()
                }
            })
            .collect();
        let seen = Seen {
            status: result.status,
            diagnostic: String::from_utf8(bytes[..diagnostic.size].to_vec()).unwrap(),
            terminated: bytes[diagnostic.size] == 0,
            values,
            value_size: result.value_size,
        };
        SEEN.lock().push((user_data as usize, seen));
        Log::record(UserData::new(user_data), 'c');
    }

    fn seen(user_data: *mut c_void) -> Vec<Seen> {
        let mut all = SEEN.lock();
        let (mine, others) = core::mem::take(&mut *all).into_iter().partition(|(key, _)| *key == user_data as usize);
        *all = others;
        mine.into_iter().map(|(_, seen)| seen).collect::<Vec<_>>()
    }

    struct Values(Vec<u64>);

    impl CompletionValue for Values {
        type Item = u64;

        fn lend<R>(&self, f: impl FnOnce(&[u64]) -> R) -> R {
            f(&self.0)
        }
    }

    fn descriptor(user_data: *mut c_void, queue: u64) -> mln_completion {
        mln_completion {
            size: size_of::<mln_completion>() as u32,
            callback: Some(record),
            user_data,
            release_user_data: Some(Log::release),
            queue,
        }
    }

    fn pending(descriptor: &mln_completion) -> PendingCompletion {
        // SAFETY: a local descriptor.
        unsafe { PendingCompletion::new(descriptor) }.ok().unwrap()
    }

    #[test]
    fn an_accepted_completion_runs_and_releases_exactly_once() {
        let log = Log::new();
        let user_data = log.pointer('1');
        pending(&descriptor(user_data, 0)).accept().complete(Ok(Values(vec![7, 8])));
        assert_eq!(log.take(), "1c1r");
        assert_eq!(
            seen(user_data),
            [Seen {
                status: MLN_STATUS_OK,
                diagnostic: String::new(),
                terminated: true,
                values: vec![7, 8],
                value_size: 8,
            }]
        );
    }

    #[test]
    fn a_failure_lends_its_terminated_message() {
        let log = Log::new();
        let user_data = log.pointer('1');
        let error = Error::new(ErrorKind::NotFound, "no such layer");
        pending(&descriptor(user_data, 0)).accept().complete::<()>(Err(error));
        let [seen] = <[Seen; 1]>::try_from(seen(user_data)).unwrap();
        assert_eq!(
            (seen.status, seen.diagnostic.as_str(), seen.terminated),
            (MLN_STATUS_NOT_FOUND, "no such layer", true)
        );
        assert_eq!((seen.values.len(), seen.value_size), (0, 0));
    }

    #[test]
    fn a_dropped_completion_is_cancelled() {
        let log = Log::new();
        let user_data = log.pointer('1');
        drop(pending(&descriptor(user_data, 0)).accept());
        assert_eq!(log.take(), "1c1r");
        assert_eq!(seen(user_data)[0].status, MLN_STATUS_CANCELLED);
    }

    /// The general warnings that `body` logs on this thread with "discarded
    /// command failed".
    pub(crate) fn discard_warnings(body: impl FnOnce()) -> Vec<String> {
        use crate::logging::tests::{LogState, Probe, handler, set, set_async};
        let _state = LogState::take();
        assert_eq!(set_async(0), MLN_STATUS_OK);
        let probe = Probe::new("discarded command failed");
        assert_eq!(set(&handler(&probe)), MLN_STATUS_OK);
        body();
        let here = std::thread::current().id();
        let records = probe.records().into_iter().filter(|seen| seen.thread == here);
        records
            .filter(|seen| (seen.severity, seen.event) == (MLN_LOG_SEVERITY_WARNING, MLN_LOG_EVENT_GENERAL))
            .map(|seen| seen.message)
            .collect()
    }

    #[test]
    fn a_command_without_a_completion_logs_its_failure_as_a_warning() {
        let finish = |result: Result<(), mln_style::error::Error>| result.map_err(Error::from);
        let warnings = discard_warnings(|| {
            forward(mln_runtime::Completion::ready(Ok(())), None, finish);
            let failed = mln_style::error::Error::new(ErrorKind::InvalidState, "map has no open command group");
            forward(mln_runtime::Completion::ready(Err(failed)), None, finish);
            let cancelled = mln_style::error::Error::new(ErrorKind::Cancelled, "the map was released");
            forward(mln_runtime::Completion::ready(Err(cancelled)), None, finish);
        });
        assert_eq!(
            [format!("discarded command failed status={MLN_STATUS_INVALID_STATE} error=map has no open command group")],
            warnings.as_slice()
        );
    }

    unsafe extern "C" fn report_thread(user_data: *mut c_void, _: *const mln_completion_result) {
        // SAFETY: the test's sender, which `drop_sender` frees after this.
        let sender = unsafe { &*user_data.cast::<std::sync::mpsc::Sender<std::thread::ThreadId>>() };
        sender.send(std::thread::current().id()).unwrap();
    }

    unsafe extern "C" fn drop_sender(user_data: *mut c_void) {
        // SAFETY: the box that the test leaked into the user data.
        drop(unsafe { Box::from_raw(user_data.cast::<std::sync::mpsc::Sender<std::thread::ThreadId>>()) });
    }

    /// The completion of a runtime's release, once the runtime's thread has
    /// ended.
    fn released_after_its_thread_ended() -> mln_runtime::Completion<()> {
        thread_local! {
            static ENDING: Cell<Option<std::sync::mpsc::Sender<()>>> = const { Cell::new(None) };
        }
        let runtime = mln_runtime::Runtime::new(&mln_runtime::RuntimeOptions::default()).unwrap();
        let (ending, ended) = std::sync::mpsc::channel();
        // Commands' callbacks run on the runtime's thread, which drops the
        // sender as it ends.
        runtime.clear_event_handler().unwrap().on_complete(move |_| ENDING.set(Some(ending)));
        let released = runtime.release().unwrap();
        assert!(ended.recv().is_err());
        released
    }

    #[test]
    fn a_result_that_arrives_before_the_call_attaches_its_completion_runs_on_a_library_thread() {
        let cases = [
            ("released runtime", released_after_its_thread_ended()),
            ("ready", mln_runtime::Completion::ready(Ok(()))),
        ];
        for (case, started) in cases {
            let (sender, threads) = std::sync::mpsc::channel();
            let descriptor = mln_completion {
                size: size_of::<mln_completion>() as u32,
                callback: Some(report_thread),
                user_data: Box::into_raw(Box::new(sender)).cast(),
                release_user_data: Some(drop_sender),
                queue: 0,
            };
            forward(started, Some(pending(&descriptor).accept()), |result| result.map_err(Error::from));
            assert_ne!(std::thread::current().id(), threads.recv().unwrap(), "{case}");
        }
    }

    #[test]
    fn a_rejected_completion_leaves_its_user_data_with_the_caller() {
        let log = Log::new();
        let (queue, _) = queue_with_abandon(Some(Log::abandon));
        drop(pending(&descriptor(log.pointer('1'), 0)));
        drop(pending(&descriptor(log.pointer('2'), queue)));
        mln_delivery_queue_release(queue);
        assert_eq!(log.take(), "");
    }

    #[test]
    fn completions_check_their_members() {
        let log = Log::new();
        let check = |descriptor: &mln_completion| {
            // SAFETY: a local descriptor.
            unsafe { PendingCompletion::new(descriptor) }.err().unwrap().message().to_owned()
        };
        let valid = descriptor(log.pointer('1'), 0);
        assert_eq!(check(&mln_completion { size: 4, ..valid }), "mln_completion.size is too small");
        assert_eq!(check(&mln_completion { callback: None, ..valid }), "completion requires a callback");
        let released = queue();
        mln_delivery_queue_release(released);
        assert!(check(&mln_completion { queue: released, ..valid }).contains("stale"));
        // SAFETY: null.
        unsafe {
            assert_eq!(
                PendingCompletion::new(core::ptr::null()).err().unwrap().message(),
                "completion must not be null"
            );
            assert!(PendingCompletion::optional(core::ptr::null()).unwrap().is_none());
        }
        assert_eq!(log.take(), "");
    }

    #[test]
    fn a_queued_completion_runs_in_dispatch_with_a_copy_of_its_value() {
        let log = Log::new();
        let queue = queue();
        let user_data = log.pointer('1');
        pending(&descriptor(user_data, queue)).accept().complete(Ok(Values(vec![5])));
        assert_eq!(log.take(), "");
        // SAFETY: a null diagnostic.
        assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, core::ptr::null_mut()) }, MLN_STATUS_OK);
        assert_eq!(log.take(), "1c1r");
        assert_eq!(seen(user_data)[0].values, [5]);
        mln_delivery_queue_release(queue);
    }

    #[test]
    fn a_released_queue_abandons_its_completions() {
        let log = Log::new();
        let (queue, _) = queue_with_abandon(Some(Log::abandon));
        // Queued, and accepted but unresolved; neither has a release.
        let queued = mln_completion { release_user_data: None, ..descriptor(log.pointer('1'), queue) };
        pending(&queued).accept().complete(Ok(()));
        let in_flight =
            pending(&mln_completion { release_user_data: None, ..descriptor(log.pointer('2'), queue) }).accept();
        mln_delivery_queue_release(queue);
        let mut reports: Vec<char> = log.take().chars().collect();
        reports.sort_unstable();
        assert_eq!(reports.into_iter().collect::<String>(), "12aa");
        drop(in_flight);
        assert_eq!(log.take(), "");
    }
}
