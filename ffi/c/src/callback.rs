//! Callback registrations: the host's function pointers, the `user_data` they
//! take, and the `release_user_data` that frees it exactly once, after the
//! last call. A registration that names a delivery queue runs its calls and
//! its release from the queue's dispatch instead of on library threads.
//!
//! A registration is created unaccepted: dropping it then releases nothing,
//! because the function that took it failed and the caller still owns its
//! `user_data`. Accepting it hands that ownership to the library. A call
//! that sends a command which might fail takes it through a [`Claim`]
//! instead, which gives it back unless the call commits.

use core::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::delivery::{self, Call, Hold, Queue};
use crate::error::Error;
use crate::generated::types::{mln_delivery_queue, mln_user_data_release, mln_wake, mln_wake_callback};
use crate::{handles, process_exit};

/// A host's `user_data`, which the library passes back to the host's
/// callbacks on whichever thread runs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct UserData(*mut c_void);

// SAFETY: the headers let a registration's callbacks run on any thread, so
// making `user_data` safe to use there is the host's contract; the library
// only carries the pointer and never reads through it.
unsafe impl Send for UserData {}
// SAFETY: as for `Send`.
unsafe impl Sync for UserData {}

impl UserData {
    pub(crate) fn new(pointer: *mut c_void) -> Self {
        Self(pointer)
    }

    /// The pointer. Closures that run elsewhere call this rather than reading
    /// the field, so that they capture the `Send` wrapper.
    pub(crate) fn get(self) -> *mut c_void {
        self.0
    }
}

/// Whether the library owns a host's `user_data`: the host keeps it until
/// then, and the library releases it on drop once it is owned.
#[derive(Default)]
pub(crate) struct Ownership(AtomicBool);

impl Ownership {
    /// Takes ownership for good, once everything that could fail has not.
    pub(crate) fn accept(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Takes ownership now, and gives it back when the claim drops
    /// uncommitted.
    pub(crate) fn claim(&self) -> Claim<'_> {
        debug_assert!(!self.owned(), "user data claimed while already owned");
        self.0.store(true, Ordering::Release);
        Claim { ownership: self, kept: false }
    }

    fn give_back(&self) {
        self.0.store(false, Ordering::Release);
    }

    pub(crate) fn owned(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    /// For a `Drop` impl.
    pub(crate) fn is_owned(&mut self) -> bool {
        *self.0.get_mut()
    }
}

/// Ownership taken before a command goes out. Dropping it without
/// [`commit`](Self::commit) gives the user data back to the caller, so that
/// a command that failed releases nothing.
#[must_use = "a claim that drops gives the user data back"]
pub(crate) struct Claim<'a> {
    ownership: &'a Ownership,
    kept: bool,
}

impl Claim<'_> {
    /// Keeps the ownership for good.
    pub(crate) fn commit(mut self) {
        self.kept = true;
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.ownership.give_back();
        }
    }
}

/// A [`Claim`] on a wake that holds the wake's `Arc`, for a caller that must
/// let go of its own references before the command finishes. Dropping it
/// uncommitted gives the user data back before it lets go of the wake.
#[must_use = "a claim that drops gives the user data back"]
pub(crate) struct WakeClaim(Option<Arc<Wake>>);

impl WakeClaim {
    /// Keeps the ownership for good, and lets go of the wake.
    pub(crate) fn commit(mut self) {
        self.0.take();
    }
}

impl Drop for WakeClaim {
    fn drop(&mut self) {
        if let Some(wake) = self.0.take() {
            wake.ownership.give_back();
        }
    }
}

/// Calls `release` with `user_data`, unless the process is exiting.
fn call_release(release: unsafe extern "C" fn(*mut c_void), user_data: UserData) {
    if process_exit::exiting() {
        return;
    }
    // SAFETY: the host's release function, called once with the user data it
    // was registered with, as the headers promise.
    unsafe { release(user_data.get()) }
}

/// Frees an accepted registration's user data: now, or as the last call of
/// its queue, which reports it abandoned instead when it is released first.
fn retire(user_data: UserData, release: mln_user_data_release, queue: Option<&Arc<Queue>>, hold: Option<Hold>) {
    let Some(release) = release else { return };
    match queue {
        None => call_release(release, user_data),
        Some(queue) => {
            // A released queue refuses the call, and reported the user data
            // abandoned when it closed.
            let _ = queue.push_last(Call::new(move || call_release(release, user_data)), hold);
        }
    }
}

/// Resolves a registration's `queue` member: none for the null handle.
pub(crate) fn resolve_queue(queue: mln_delivery_queue) -> Result<Option<Arc<Queue>>, Error> {
    if queue == handles::NULL { Ok(None) } else { delivery::resolve(queue).map(Some) }
}

/// A registration whose calls take its user data, such as a resource
/// provider or an event handler.
pub(crate) struct Registration {
    user_data: UserData,
    release: mln_user_data_release,
    queue: Option<Arc<Queue>>,
    hold: Option<Hold>,
    ownership: Ownership,
}

impl Registration {
    /// Checks a registration's members: `name` names it in diagnostics, and
    /// `callback` is the one it needs, which comes back with it.
    pub(crate) fn new<C: Copy>(
        name: &str,
        callback: Option<C>,
        user_data: *mut c_void,
        release: mln_user_data_release,
        queue: mln_delivery_queue,
    ) -> Result<(C, Self), Error> {
        let Some(callback) = callback else {
            return Err(Error::invalid_argument(format!("{name} requires a callback")));
        };
        let queue = resolve_queue(queue)?;
        let user_data = UserData::new(user_data);
        let hold = match (&queue, release) {
            (Some(queue), Some(_)) => queue.hold(user_data)?,
            _ => None,
        };
        Ok((callback, Self { user_data, release, queue, hold, ownership: Ownership::default() }))
    }

    /// Takes ownership of the user data: dropping the registration from here
    /// on releases it.
    pub(crate) fn accept(&self) {
        self.ownership.accept();
    }

    /// Takes the user data now, and gives it back when the claim drops
    /// uncommitted.
    pub(crate) fn claim(&self) -> Claim<'_> {
        self.ownership.claim()
    }

    /// Runs `call` with the user data: on this thread now, or from the queue's
    /// dispatch. Returns false when the released queue refuses it. Once the
    /// process is exiting, `call` doesn't run.
    pub(crate) fn deliver(&self, call: impl FnOnce(UserData) + Send + 'static) -> bool {
        let user_data = self.user_data;
        match &self.queue {
            None => {
                if !process_exit::exiting() {
                    call(user_data);
                }
                true
            }
            Some(queue) => queue.push(Call::new(move || call(user_data))).is_ok(),
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if self.ownership.is_owned() {
            retire(self.user_data, self.release, self.queue.as_ref(), self.hold.take());
        }
    }
}

/// A queued wake's call is in its queue.
const QUEUED: u8 = 1 << 0;
/// A queued wake's call still has work to announce when it runs.
const WANTED: u8 = 1 << 1;

/// A host's `mln_wake`: tells the host that work is ready. One that names a
/// queue pushes a call there instead, with at most one call pending, which
/// runs the callback only if the host hasn't taken the work by then
/// ([`withdraw`](Self::withdraw)).
pub(crate) struct Wake {
    callback: mln_wake_callback,
    user_data: UserData,
    release: mln_user_data_release,
    queue: Option<Arc<Queue>>,
    hold: Option<Hold>,
    /// For a queued wake, its [`QUEUED`] and [`WANTED`] bits.
    state: Arc<AtomicU8>,
    ownership: Ownership,
    closed: AtomicBool,
}

impl Wake {
    /// Checks a host's wake. A wake without a callback is off, and then must
    /// neither retain user data nor name a queue.
    pub(crate) fn new(wake: &mln_wake) -> Result<Self, Error> {
        let queue = match wake.callback {
            None if wake.release_user_data.is_some() => {
                return Err(Error::invalid_argument("a disabled wake must not retain user data"));
            }
            None if wake.queue != handles::NULL => {
                return Err(Error::invalid_argument("a disabled wake must not name a queue"));
            }
            None => None,
            Some(_) => resolve_queue(wake.queue)?,
        };
        let user_data = UserData::new(wake.user_data);
        let hold = match (&queue, wake.release_user_data) {
            (Some(queue), Some(_)) => queue.hold(user_data)?,
            _ => None,
        };
        Ok(Self {
            callback: wake.callback,
            user_data,
            release: wake.release_user_data,
            queue,
            hold,
            state: Arc::new(AtomicU8::new(0)),
            ownership: Ownership::default(),
            closed: AtomicBool::new(false),
        })
    }

    /// Takes ownership of the user data, and turns the wake on.
    pub(crate) fn accept(&self) {
        self.ownership.accept();
    }

    /// Takes the user data now, and gives it back when the claim drops
    /// uncommitted.
    pub(crate) fn claim_shared(this: &Arc<Self>) -> WakeClaim {
        debug_assert!(!this.ownership.owned(), "user data claimed while already owned");
        this.ownership.0.store(true, Ordering::Release);
        WakeClaim(Some(Arc::clone(this)))
    }

    /// Turns the wake off for good. A call already running finishes.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    pub(crate) fn notify(&self) {
        if !self.ownership.owned() || self.closed.load(Ordering::Acquire) {
            return;
        }
        let Some(callback) = self.callback else { return };
        let user_data = self.user_data;
        let Some(queue) = &self.queue else {
            if !process_exit::exiting() {
                // SAFETY: the host's wake callback, with its user data.
                unsafe { callback(user_data.get()) };
            }
            return;
        };
        if self.state.fetch_or(QUEUED | WANTED, Ordering::AcqRel) & QUEUED != 0 {
            return;
        }
        let state = Arc::clone(&self.state);
        let call = Call::new(move || {
            // Cleared before the callback, so that a notify from inside it
            // queues the next call.
            if state.fetch_and(!(QUEUED | WANTED), Ordering::AcqRel) & WANTED != 0 {
                // SAFETY: as above.
                unsafe { callback(user_data.get()) };
            }
        });
        if queue.push(call).is_err() {
            self.state.store(0, Ordering::Release);
        }
    }

    /// Whether the wake names a delivery queue.
    pub(crate) fn is_queued(&self) -> bool {
        self.queue.is_some()
    }

    /// Withdraws the queued call that hasn't run yet, for a host that is about
    /// to take the work it announces: the call then runs nothing, unless a
    /// notify after this puts its work back. Returns whether it withdrew one,
    /// which a [`notify`](Self::notify) puts back. A wake without a queue
    /// has no call to withdraw.
    pub(crate) fn withdraw(&self) -> bool {
        self.state.fetch_and(!WANTED, Ordering::AcqRel) & WANTED != 0
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        if self.ownership.is_owned() {
            retire(self.user_data, self.release, self.queue.as_ref(), self.hold.take());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delivery::mln_delivery_queue_dispatch;
    use crate::delivery::tests::{Log, queue, queue_with_abandon};
    use crate::generated::types::MLN_STATUS_OK;

    fn dispatch(queue: mln_delivery_queue) {
        // SAFETY: a null diagnostic.
        assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, core::ptr::null_mut()) }, MLN_STATUS_OK);
    }

    #[test]
    fn a_direct_registration_calls_now_and_releases_once_on_drop() {
        let log = Log::new();
        let registration =
            Registration::new("handler", Some(()), log.pointer('h'), Some(Log::release), handles::NULL).unwrap().1;
        registration.accept();
        assert!(registration.deliver(|user_data| Log::record(user_data, 'c')));
        assert_eq!(log.take(), "hc");
        drop(registration);
        assert_eq!(log.take(), "hr");
    }

    #[test]
    fn a_claim_releases_nothing_unless_committed() {
        let log = Log::new();
        let ((), uncommitted) =
            Registration::new("handler", Some(()), log.pointer('h'), Some(Log::release), handles::NULL).unwrap();
        let claim = uncommitted.claim();
        drop(claim);
        drop(uncommitted);
        assert_eq!(log.take(), "");
        let ((), committed) =
            Registration::new("handler", Some(()), log.pointer('h'), Some(Log::release), handles::NULL).unwrap();
        committed.claim().commit();
        drop(committed);
        assert_eq!(log.take(), "hr");
    }

    #[test]
    fn claimed_wakes_release_nothing_unless_committed() {
        let log = Log::new();
        let wake = |token| {
            Arc::new(
                Wake::new(&mln_wake {
                    callback: Some(Log::wake),
                    user_data: log.pointer(token),
                    release_user_data: Some(Log::release),
                    queue: handles::NULL,
                })
                .unwrap(),
            )
        };
        let dropped = [wake('a'), wake('b')];
        let claims = dropped.each_ref().map(Wake::claim_shared);
        drop(dropped);
        drop(claims);
        assert_eq!(log.take(), "");
        let committed = [wake('c'), wake('d')];
        let claims = committed.each_ref().map(Wake::claim_shared);
        drop(committed);
        assert_eq!(log.take(), "");
        for claim in claims {
            claim.commit();
        }
        assert_eq!(log.take(), "crdr");
    }

    #[test]
    fn a_rejected_registration_keeps_its_user_data_with_the_caller() {
        let log = Log::new();
        let (queue, _) = queue_with_abandon(Some(Log::abandon));
        let registration =
            Registration::new("handler", Some(()), log.pointer('h'), Some(Log::release), queue).unwrap().1;
        drop(registration);
        crate::base::tests::dispose(queue);
        assert_eq!(log.take(), "");
    }

    #[test]
    fn registrations_check_their_callback_and_queue() {
        let missing = Registration::new::<()>("provider", None, core::ptr::null_mut(), None, handles::NULL);
        assert_eq!(missing.err().unwrap().message(), "provider requires a callback");
        let stale = queue();
        crate::base::tests::dispose(stale);
        assert!(Registration::new("provider", Some(()), core::ptr::null_mut(), None, stale).is_err());
    }

    #[test]
    fn a_queued_registration_runs_its_calls_then_its_release_in_dispatch() {
        let log = Log::new();
        let queue = queue();
        let registration =
            Registration::new("handler", Some(()), log.pointer('h'), Some(Log::release), queue).unwrap().1;
        registration.accept();
        assert!(registration.deliver(|user_data| Log::record(user_data, 'c')));
        drop(registration);
        assert_eq!(log.take(), "");
        dispatch(queue);
        assert_eq!(log.take(), "hchr");
        crate::base::tests::dispose(queue);
    }

    #[test]
    fn a_released_queue_reports_a_held_registration_once() {
        let log = Log::new();
        let (queue, _) = queue_with_abandon(Some(Log::abandon));
        let registration =
            Registration::new("handler", Some(()), log.pointer('h'), Some(Log::release), queue).unwrap().1;
        registration.accept();
        crate::base::tests::dispose(queue);
        assert_eq!(log.take(), "ha");
        assert!(!registration.deliver(|user_data| Log::record(user_data, 'c')));
        drop(registration);
        assert_eq!(log.take(), "");
    }

    #[test]
    fn wakes_check_their_members() {
        let off = mln_wake { callback: None, user_data: core::ptr::null_mut(), release_user_data: None, queue: 0 };
        assert!(Wake::new(&off).is_ok());
        let retaining = mln_wake { release_user_data: Some(Log::release), ..off };
        assert_eq!(Wake::new(&retaining).err().unwrap().message(), "a disabled wake must not retain user data");
        let queued = mln_wake { queue: queue(), ..off };
        assert_eq!(Wake::new(&queued).err().unwrap().message(), "a disabled wake must not name a queue");
    }

    #[test]
    fn a_wake_is_off_until_accepted_and_after_close() {
        let log = Log::new();
        let wake = Wake::new(&mln_wake {
            callback: Some(Log::wake),
            user_data: log.pointer('w'),
            release_user_data: Some(Log::release),
            queue: 0,
        })
        .unwrap();
        wake.notify();
        assert_eq!(log.take(), "");
        wake.accept();
        wake.notify();
        assert_eq!(log.take(), "ww");
        wake.close();
        wake.notify();
        drop(wake);
        assert_eq!(log.take(), "wr");

        // An unaccepted wake never releases.
        let wake = Wake::new(&mln_wake {
            callback: Some(Log::wake),
            user_data: log.pointer('u'),
            release_user_data: Some(Log::release),
            queue: 0,
        })
        .unwrap();
        drop(wake);
        assert_eq!(log.take(), "");
    }

    #[test]
    fn a_queued_wake_keeps_one_call_pending_and_releases_in_dispatch() {
        let log = Log::new();
        let queue = queue();
        let wake = Wake::new(&mln_wake {
            callback: Some(Log::wake),
            user_data: log.pointer('w'),
            release_user_data: Some(Log::release),
            queue,
        })
        .unwrap();
        wake.accept();
        wake.notify();
        wake.notify();
        dispatch(queue);
        assert_eq!(log.take(), "ww");
        wake.notify();
        drop(wake);
        assert_eq!(log.take(), "");
        dispatch(queue);
        assert_eq!(log.take(), "wwwr");
        crate::base::tests::dispose(queue);
    }

    #[test]
    fn a_withdrawn_queued_wake_runs_only_for_work_after_the_withdraw() {
        let log = Log::new();
        let queue = queue();
        let wake = Wake::new(&mln_wake {
            callback: Some(Log::wake),
            user_data: log.pointer('w'),
            release_user_data: Some(Log::release),
            queue,
        })
        .unwrap();
        wake.accept();
        assert!(!wake.withdraw());
        wake.notify();
        assert!(wake.withdraw());
        dispatch(queue);
        assert_eq!(log.take(), "");
        wake.notify();
        assert!(wake.withdraw());
        wake.notify();
        dispatch(queue);
        assert_eq!(log.take(), "ww");
        drop(wake);
        dispatch(queue);
        assert_eq!(log.take(), "wr");
        crate::base::tests::dispose(queue);
    }
}
