//! Synchronization primitives for the engine and runtime.
//!
//! Native builds re-export [`parking_lot`] locks and [`std::sync::mpsc`].
//! Single-threaded `wasm32` builds wrap `std`'s no-threads lock primitives and
//! a lightweight `VecDeque` channel so the browser module carries neither
//! `parking_lot`'s parking table nor `std::sync::mpmc`.

#[cfg(not(target_family = "wasm"))]
pub(crate) use std::collections::VecDeque as Fifo;
#[cfg(not(target_family = "wasm"))]
pub use std::sync::{LazyLock, OnceLock, mpsc};

#[cfg(not(target_family = "wasm"))]
pub use parking_lot::{Condvar, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
#[cfg(target_family = "wasm")]
pub(crate) use single_threaded::Fifo;
#[cfg(target_family = "wasm")]
pub use single_threaded::{
    Condvar, LazyLock, LocalCell, Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard, mpsc,
};

#[cfg(any(target_family = "wasm", test))]
#[cfg_attr(not(target_family = "wasm"), expect(unreachable_pub, reason = "re-exported publicly on wasm32"))]
mod single_threaded {
    use std::cell::{Cell, UnsafeCell};
    use std::fmt;
    use std::ops::{Deref, DerefMut};
    use std::time::Duration;

    #[cold]
    #[inline(never)]
    fn lock_reentered() -> ! {
        #[cfg(target_family = "wasm")]
        {
            core::arch::wasm32::unreachable()
        }
        #[cfg(not(target_family = "wasm"))]
        {
            #[expect(clippy::panic, reason = "test-only branch of wasm32 single-threaded lock")]
            {
                panic!("cannot recursively acquire single-threaded lock")
            }
        }
    }

    /// Single-threaded static cell for `wasm32`, avoiding `std::thread_local!`
    /// TLS storage and destructor registration for scratch buffers and `!Send`
    /// JS handles.
    #[cfg(target_family = "wasm")]
    pub struct LocalCell<T>(Cell<T>);

    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T> Sync for LocalCell<T> {}

    #[cfg(target_family = "wasm")]
    impl<T> LocalCell<T> {
        #[must_use]
        pub const fn new(value: T) -> Self {
            Self(Cell::new(value))
        }

        #[inline]
        pub fn replace(&self, value: T) -> T {
            self.0.replace(value)
        }

        #[inline]
        pub fn set(&self, value: T) {
            self.0.set(value);
        }

        #[inline]
        pub fn take(&self) -> T
        where
            T: Default,
        {
            self.0.take()
        }
    }

    /// Single-threaded write-once cell for `wasm32`, avoiding `std::sync::Once`
    /// poison/reentrancy state machines on every `get_or_init` closure type.
    pub struct OnceLock<T>(UnsafeCell<Option<T>>);

    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T: Send> Send for OnceLock<T> {}
    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T: Send + Sync> Sync for OnceLock<T> {}

    impl<T> OnceLock<T> {
        #[must_use]
        pub const fn new() -> Self {
            Self(UnsafeCell::new(None))
        }

        #[inline]
        pub fn get(&self) -> Option<&T> {
            #[expect(
                unsafe_code,
                reason = "single-threaded; once initialized, the value is immutable until &mut self or Drop"
            )]
            unsafe {
                (*self.0.get()).as_ref()
            }
        }

        pub fn get_or_init<F: FnOnce() -> T>(&self, f: F) -> &T {
            if let Some(value) = self.get() {
                return value;
            }
            let value = f();
            if let Some(existing) = self.get() {
                return existing;
            }
            #[expect(unsafe_code, reason = "single-threaded; slot is still None so no shared reference exists")]
            unsafe {
                (*self.0.get()).insert(value)
            }
        }

        pub fn set(&self, value: T) -> Result<(), T> {
            if self.get().is_some() {
                return Err(value);
            }
            #[expect(unsafe_code, reason = "single-threaded; slot is None so no shared reference exists")]
            unsafe {
                *self.0.get() = Some(value);
            }
            Ok(())
        }

        #[cfg_attr(not(target_family = "wasm"), expect(dead_code, reason = "API parity with std::sync::OnceLock"))]
        pub fn get_mut(&mut self) -> Option<&mut T> {
            self.0.get_mut().as_mut()
        }

        pub fn into_inner(self) -> Option<T> {
            self.0.into_inner()
        }
    }

    impl<T> Default for OnceLock<T> {
        fn default() -> Self {
            Self::new()
        }
    }

    impl<T> From<T> for OnceLock<T> {
        fn from(value: T) -> Self {
            Self(UnsafeCell::new(Some(value)))
        }
    }

    impl<T: Clone> Clone for OnceLock<T> {
        fn clone(&self) -> Self {
            match self.get() {
                Some(value) => Self::from(value.clone()),
                None => Self::new(),
            }
        }
    }

    impl<T: fmt::Debug> fmt::Debug for OnceLock<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self.get() {
                Some(value) => f.debug_tuple("OnceLock").field(value).finish(),
                None => f.write_str("OnceLock(<uninit>)"),
            }
        }
    }

    /// Single-threaded lazy static for `wasm32`.
    pub struct LazyLock<T, F = fn() -> T> {
        cell: OnceLock<T>,
        init: F,
    }

    impl<T> LazyLock<T, fn() -> T> {
        #[must_use]
        pub const fn new(init: fn() -> T) -> Self {
            Self { cell: OnceLock::new(), init }
        }
    }

    impl<T> Deref for LazyLock<T, fn() -> T> {
        type Target = T;

        #[inline]
        fn deref(&self) -> &T {
            self.cell.get_or_init(self.init)
        }
    }

    /// Single-threaded non-poisoning mutual exclusion lock for `wasm32`,
    /// avoiding `std::sync::Mutex` poison flags, `#[track_caller]` locations,
    /// and per-drop `thread::panicking()` checks.
    pub struct Mutex<T: ?Sized> {
        locked: Cell<bool>,
        value: UnsafeCell<T>,
    }

    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T: ?Sized + Send> Send for Mutex<T> {}
    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T: ?Sized + Send> Sync for Mutex<T> {}

    /// RAII guard for [`Mutex`].
    pub struct MutexGuard<'a, T: ?Sized> {
        lock: &'a Mutex<T>,
    }

    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T: ?Sized + Sync> Sync for MutexGuard<'_, T> {}

    impl<T> Mutex<T> {
        #[must_use]
        pub const fn new(value: T) -> Self {
            Self { locked: Cell::new(false), value: UnsafeCell::new(value) }
        }

        pub fn into_inner(self) -> T {
            self.value.into_inner()
        }
    }

    impl<T: ?Sized> Mutex<T> {
        #[inline]
        pub fn lock(&self) -> MutexGuard<'_, T> {
            if self.locked.replace(true) {
                lock_reentered();
            }
            MutexGuard { lock: self }
        }

        #[inline]
        pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
            if self.locked.replace(true) { None } else { Some(MutexGuard { lock: self }) }
        }

        #[inline]
        pub fn get_mut(&mut self) -> &mut T {
            self.value.get_mut()
        }
    }

    impl<T: ?Sized> Drop for MutexGuard<'_, T> {
        #[inline]
        fn drop(&mut self) {
            self.lock.locked.set(false);
        }
    }

    impl<T: Default> Default for Mutex<T> {
        fn default() -> Self {
            Self::new(T::default())
        }
    }

    impl<T> From<T> for Mutex<T> {
        fn from(value: T) -> Self {
            Self::new(value)
        }
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for Mutex<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self.try_lock() {
                Some(guard) => f.debug_struct("Mutex").field("data", &&*guard).finish(),
                None => f.debug_struct("Mutex").field("data", &"<locked>").finish(),
            }
        }
    }

    impl<T: ?Sized> Deref for MutexGuard<'_, T> {
        type Target = T;

        #[inline]
        fn deref(&self) -> &T {
            #[expect(unsafe_code, reason = "guard holds exclusive access on single-threaded wasm32")]
            unsafe {
                &*self.lock.value.get()
            }
        }
    }

    impl<T: ?Sized> DerefMut for MutexGuard<'_, T> {
        #[inline]
        fn deref_mut(&mut self) -> &mut T {
            #[expect(unsafe_code, reason = "guard holds exclusive access on single-threaded wasm32")]
            unsafe {
                &mut *self.lock.value.get()
            }
        }
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for MutexGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt::Debug::fmt(&**self, f)
        }
    }

    impl<T: ?Sized + fmt::Display> fmt::Display for MutexGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt::Display::fmt(&**self, f)
        }
    }

    /// Single-threaded non-poisoning reader-writer lock for `wasm32`,
    /// avoiding `std::sync::RwLock` poison flags, `#[track_caller]` locations,
    /// and per-drop `thread::panicking()` checks.
    ///
    /// `state`: `0` unlocked, `> 0` active readers, `-1` active writer.
    pub struct RwLock<T: ?Sized> {
        state: Cell<isize>,
        value: UnsafeCell<T>,
    }

    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T: ?Sized + Send> Send for RwLock<T> {}
    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T: ?Sized + Send + Sync> Sync for RwLock<T> {}

    /// Shared read guard for [`RwLock`].
    pub struct RwLockReadGuard<'a, T: ?Sized> {
        lock: &'a RwLock<T>,
    }

    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T: ?Sized + Sync> Sync for RwLockReadGuard<'_, T> {}

    /// Exclusive write guard for [`RwLock`].
    pub struct RwLockWriteGuard<'a, T: ?Sized> {
        lock: &'a RwLock<T>,
    }

    #[cfg(target_family = "wasm")]
    #[expect(unsafe_code, reason = "wasm32-unknown-unknown is single-threaded")]
    unsafe impl<T: ?Sized + Sync> Sync for RwLockWriteGuard<'_, T> {}

    impl<T> RwLock<T> {
        #[must_use]
        pub const fn new(value: T) -> Self {
            Self { state: Cell::new(0), value: UnsafeCell::new(value) }
        }

        pub fn into_inner(self) -> T {
            self.value.into_inner()
        }
    }

    impl<T: ?Sized> RwLock<T> {
        #[inline]
        pub fn read(&self) -> RwLockReadGuard<'_, T> {
            let s = self.state.get();
            if s < 0 || s == isize::MAX {
                lock_reentered();
            }
            self.state.set(s + 1);
            RwLockReadGuard { lock: self }
        }

        #[inline]
        pub fn write(&self) -> RwLockWriteGuard<'_, T> {
            if self.state.get() != 0 {
                lock_reentered();
            }
            self.state.set(-1);
            RwLockWriteGuard { lock: self }
        }

        #[inline]
        pub fn try_read(&self) -> Option<RwLockReadGuard<'_, T>> {
            let s = self.state.get();
            if s < 0 || s == isize::MAX {
                return None;
            }
            self.state.set(s + 1);
            Some(RwLockReadGuard { lock: self })
        }

        #[inline]
        pub fn try_write(&self) -> Option<RwLockWriteGuard<'_, T>> {
            if self.state.get() != 0 {
                return None;
            }
            self.state.set(-1);
            Some(RwLockWriteGuard { lock: self })
        }

        #[inline]
        pub fn get_mut(&mut self) -> &mut T {
            self.value.get_mut()
        }
    }

    impl<T: ?Sized> Drop for RwLockReadGuard<'_, T> {
        #[inline]
        fn drop(&mut self) {
            self.lock.state.set(self.lock.state.get() - 1);
        }
    }

    impl<T: ?Sized> Drop for RwLockWriteGuard<'_, T> {
        #[inline]
        fn drop(&mut self) {
            self.lock.state.set(0);
        }
    }

    impl<T: Default> Default for RwLock<T> {
        fn default() -> Self {
            Self::new(T::default())
        }
    }

    impl<T> From<T> for RwLock<T> {
        fn from(value: T) -> Self {
            Self::new(value)
        }
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for RwLock<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self.try_read() {
                Some(guard) => f.debug_struct("RwLock").field("data", &&*guard).finish(),
                None => f.debug_struct("RwLock").field("data", &"<locked>").finish(),
            }
        }
    }

    impl<T: ?Sized> Deref for RwLockReadGuard<'_, T> {
        type Target = T;

        #[inline]
        fn deref(&self) -> &T {
            #[expect(unsafe_code, reason = "read guard holds shared access on single-threaded wasm32")]
            unsafe {
                &*self.lock.value.get()
            }
        }
    }

    impl<T: ?Sized> Deref for RwLockWriteGuard<'_, T> {
        type Target = T;

        #[inline]
        fn deref(&self) -> &T {
            #[expect(unsafe_code, reason = "write guard holds exclusive access on single-threaded wasm32")]
            unsafe {
                &*self.lock.value.get()
            }
        }
    }

    impl<T: ?Sized> DerefMut for RwLockWriteGuard<'_, T> {
        #[inline]
        fn deref_mut(&mut self) -> &mut T {
            #[expect(unsafe_code, reason = "write guard holds exclusive access on single-threaded wasm32")]
            unsafe {
                &mut *self.lock.value.get()
            }
        }
    }

    /// No-op condition variable for single-threaded `wasm32`, where no other
    /// thread exists to park or wake.
    #[derive(Debug, Default)]
    pub struct Condvar;

    /// Result of [`Condvar::wait_for`].
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct WaitTimeoutResult(bool);

    impl WaitTimeoutResult {
        #[must_use]
        pub fn timed_out(self) -> bool {
            self.0
        }
    }

    impl Condvar {
        #[must_use]
        pub const fn new() -> Self {
            Self
        }

        #[expect(clippy::unused_self, reason = "API parity with parking_lot::Condvar")]
        #[cfg_attr(
            target_family = "wasm",
            expect(clippy::must_use_candidate, reason = "API parity with parking_lot::Condvar")
        )]
        pub fn notify_one(&self) -> bool {
            false
        }

        #[expect(clippy::unused_self, reason = "API parity with parking_lot::Condvar")]
        #[cfg_attr(
            target_family = "wasm",
            expect(clippy::must_use_candidate, reason = "API parity with parking_lot::Condvar")
        )]
        pub fn notify_all(&self) -> usize {
            0
        }

        #[expect(clippy::unused_self, reason = "API parity with parking_lot::Condvar")]
        pub fn wait<T: ?Sized>(&self, _guard: &mut MutexGuard<'_, T>) {}

        #[expect(clippy::unused_self, reason = "API parity with parking_lot::Condvar")]
        pub fn wait_for<T: ?Sized>(&self, _guard: &mut MutexGuard<'_, T>, _timeout: Duration) -> WaitTimeoutResult {
            WaitTimeoutResult(true)
        }
    }

    /// Compact FIFO queue for `wasm32` backed by a `Vec<T>`, avoiding per-type
    /// `VecDeque` ring-buffer wrap/grow codegen on tiny single-threaded queues.
    pub(crate) struct Fifo<T>(Vec<T>);

    impl<T> Default for Fifo<T> {
        fn default() -> Self {
            Self::new()
        }
    }

    impl<T> Fifo<T> {
        #[must_use]
        pub(crate) const fn new() -> Self {
            Self(Vec::new())
        }

        #[must_use]
        #[cfg_attr(not(target_family = "wasm"), expect(dead_code, reason = "used by callers on wasm32"))]
        pub(crate) fn is_empty(&self) -> bool {
            self.0.is_empty()
        }

        #[must_use]
        #[cfg_attr(not(target_family = "wasm"), expect(dead_code, reason = "used by callers on wasm32"))]
        pub(crate) fn len(&self) -> usize {
            self.0.len()
        }

        pub(crate) fn push_back(&mut self, value: T) {
            self.0.push(value);
        }

        #[cfg_attr(not(target_family = "wasm"), expect(dead_code, reason = "used by callers on wasm32"))]
        pub(crate) fn front(&self) -> Option<&T> {
            self.0.first()
        }

        pub(crate) fn pop_front(&mut self) -> Option<T> {
            if self.0.is_empty() { None } else { Some(self.0.remove(0)) }
        }

        pub(crate) fn clear(&mut self) {
            self.0.clear();
        }

        #[cfg_attr(not(target_family = "wasm"), expect(dead_code, reason = "used by callers on wasm32"))]
        pub(crate) fn iter(&self) -> std::slice::Iter<'_, T> {
            self.0.iter()
        }
    }

    /// Single-threaded multi-producer, single-consumer channel backed by a
    /// [`Fifo`], avoiding `std::sync::mpmc`'s lock-free multi-threaded queues.
    pub mod mpsc {
        use std::fmt;
        use std::sync::Arc;

        use super::{Fifo, Mutex};

        struct ChannelState<T> {
            queue: Fifo<T>,
            senders: usize,
            receiver_alive: bool,
        }

        /// Sending half of a single-threaded [`channel`].
        pub struct Sender<T> {
            state: Arc<Mutex<ChannelState<T>>>,
        }

        /// Receiving half of a single-threaded [`channel`].
        pub struct Receiver<T> {
            state: Arc<Mutex<ChannelState<T>>>,
        }

        /// Error returned by [`Sender::send`] when the receiver has been dropped.
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub struct SendError<T>(pub T);

        /// Error returned by [`Receiver::try_recv`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum TryRecvError {
            Empty,
            Disconnected,
        }

        /// Error returned by [`Receiver::recv`] when no message is available.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct RecvError;

        impl<T> fmt::Debug for SendError<T> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("SendError(..)")
            }
        }

        impl<T> fmt::Display for SendError<T> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("sending on a closed channel")
            }
        }

        impl<T> std::error::Error for SendError<T> {}

        impl fmt::Display for TryRecvError {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    Self::Empty => f.write_str("receiving on an empty channel"),
                    Self::Disconnected => f.write_str("receiving on a closed channel"),
                }
            }
        }

        impl std::error::Error for TryRecvError {}

        impl fmt::Display for RecvError {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("receiving on a closed channel")
            }
        }

        impl std::error::Error for RecvError {}

        /// Creates a new unbounded single-threaded channel.
        #[must_use]
        pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
            let state = Arc::new(Mutex::new(ChannelState { queue: Fifo::new(), senders: 1, receiver_alive: true }));
            (Sender { state: Arc::clone(&state) }, Receiver { state })
        }

        impl<T> Sender<T> {
            pub fn send(&self, value: T) -> Result<(), SendError<T>> {
                let mut state = self.state.lock();
                if !state.receiver_alive {
                    return Err(SendError(value));
                }
                state.queue.push_back(value);
                Ok(())
            }
        }

        impl<T> Clone for Sender<T> {
            fn clone(&self) -> Self {
                self.state.lock().senders += 1;
                Self { state: Arc::clone(&self.state) }
            }
        }

        impl<T> Drop for Sender<T> {
            fn drop(&mut self) {
                self.state.lock().senders -= 1;
            }
        }

        impl<T> Receiver<T> {
            pub fn try_recv(&self) -> Result<T, TryRecvError> {
                let mut state = self.state.lock();
                if let Some(value) = state.queue.pop_front() {
                    Ok(value)
                } else if state.senders == 0 {
                    Err(TryRecvError::Disconnected)
                } else {
                    Err(TryRecvError::Empty)
                }
            }

            pub fn recv(&self) -> Result<T, RecvError> {
                self.try_recv().map_err(|_| RecvError)
            }
        }

        impl<T> Drop for Receiver<T> {
            fn drop(&mut self) {
                let mut state = self.state.lock();
                state.receiver_alive = false;
                state.queue.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::single_threaded::{Condvar, LazyLock, Mutex, OnceLock, RwLock, mpsc};

    #[test]
    fn single_threaded_once_and_lazy_lock_initialize_once() {
        let cell = OnceLock::new();
        assert_eq!(cell.get(), None);
        assert_eq!(*cell.get_or_init(|| 7_u32), 7);
        assert_eq!(*cell.get_or_init(|| 99_u32), 7);
        assert_eq!(cell.set(10), Err(10));
        assert_eq!(cell.into_inner(), Some(7));

        let lazy = LazyLock::new(|| 42_u32);
        assert_eq!(*lazy, 42);
    }

    #[test]
    fn single_threaded_mutex_locks_and_mutates() {
        let mut lock = Mutex::new(1_u32);
        *lock.lock() = 2;
        assert_eq!(*lock.try_lock().unwrap(), 2);
        *lock.get_mut() = 3;
        assert_eq!(lock.into_inner(), 3);
    }

    #[test]
    fn single_threaded_rwlock_reads_and_writes() {
        let mut lock = RwLock::new(10_u32);
        assert_eq!(*lock.read(), 10);
        *lock.write() = 20;
        assert_eq!(*lock.try_read().unwrap(), 20);
        *lock.try_write().unwrap() = 30;
        *lock.get_mut() = 40;
        assert_eq!(lock.into_inner(), 40);
    }

    #[test]
    fn single_threaded_condvar_is_noop() {
        let condvar = Condvar::new();
        let lock = Mutex::new(());
        let mut guard = lock.lock();
        assert!(!condvar.notify_one());
        assert_eq!(condvar.notify_all(), 0);
        condvar.wait(&mut guard);
        assert!(condvar.wait_for(&mut guard, std::time::Duration::ZERO).timed_out());
    }

    #[test]
    fn single_threaded_mpsc_delivers_fifo_and_disconnects() {
        let (tx, rx) = mpsc::channel::<u32>();
        let tx2 = tx.clone();
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        tx.send(1).unwrap();
        tx2.send(2).unwrap();
        drop(tx);
        assert_eq!(rx.try_recv(), Ok(1));
        assert_eq!(rx.recv(), Ok(2));
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
        drop(tx2);
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        assert_eq!(rx.recv(), Err(mpsc::RecvError));

        let (tx, rx) = mpsc::channel::<u32>();
        drop(rx);
        assert_eq!(tx.send(99), Err(mpsc::SendError(99)));
    }
}
