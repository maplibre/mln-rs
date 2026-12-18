//! Synchronization primitives that work on both multi-threaded native targets
//! and single-threaded `wasm32` targets without the `atomics` feature.
//!
//! On targets with threads (every non-`wasm32` target, and `wasm32` with
//! `target_feature = "atomics"`), this module re-exports `parking_lot`'s
//! non-poisoning locks and condition variables alongside `std::sync`'s
//! one-time initialization types.
//!
//! On single-threaded `wasm32` (without `atomics`), Web Workers run in separate
//! linear memories with no shared-memory threads, so the module provides minimal
//! single-threaded equivalents backed by `Cell` and `UnsafeCell`. Re-entrant
//! locking and blocking condition-variable waits fail loudly rather than
//! aliasing `&mut T` or spinning forever.

#[cfg(any(not(target_arch = "wasm32"), target_feature = "atomics"))]
pub use std::sync::{LazyLock, Once, OnceLock};

#[cfg(any(not(target_arch = "wasm32"), target_feature = "atomics"))]
pub use parking_lot::{Condvar, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, WaitTimeoutResult};
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
pub use single_threaded::{
    Condvar, LazyLock, Mutex, MutexGuard, Once, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard, WaitTimeoutResult,
};

#[cfg(any(all(target_arch = "wasm32", not(target_feature = "atomics")), test))]
#[expect(
    unsafe_code,
    reason = "single-threaded sync primitives use UnsafeCell and single-threaded wasm32 Send/Sync impls"
)]
#[cfg_attr(
    not(all(target_arch = "wasm32", not(target_feature = "atomics"))),
    expect(
        unreachable_pub,
        reason = "re-exported publicly on single-threaded wasm32; compiled on host for unit tests"
    )
)]
mod single_threaded {
    use std::cell::{Cell, UnsafeCell};
    use std::marker::PhantomData;
    use std::ops::{Deref, DerefMut};
    use std::time::Duration;
    use std::{fmt, mem};

    #[cold]
    #[inline(never)]
    #[expect(clippy::panic, reason = "re-entrant lock on single-threaded wasm would deadlock or alias &mut")]
    fn reentrant_mutex_lock() -> ! {
        panic!("attempted to lock a Mutex that is already locked")
    }

    #[cold]
    #[inline(never)]
    #[expect(clippy::panic, reason = "re-entrant read lock while write-locked on single-threaded wasm would deadlock")]
    fn reentrant_rwlock_read() -> ! {
        panic!("attempted to read-lock an RwLock that is write-locked or has too many readers")
    }

    #[cold]
    #[inline(never)]
    #[expect(clippy::panic, reason = "re-entrant write lock on single-threaded wasm would deadlock or alias &mut")]
    fn reentrant_rwlock_write() -> ! {
        panic!("attempted to write-lock an RwLock that is already locked")
    }

    #[cold]
    #[inline(never)]
    #[expect(clippy::panic, reason = "re-entrant OnceLock initialization would overwrite a live borrow")]
    fn reentrant_once_lock() -> ! {
        panic!("re-entrant initialization of OnceLock")
    }

    #[cold]
    #[inline(never)]
    #[expect(
        clippy::panic,
        reason = "re-entrant or previously panicked LazyLock initialization cannot produce a value"
    )]
    fn poisoned_lazy_lock() -> ! {
        panic!("LazyLock instance has previously been poisoned or re-entered")
    }

    #[cold]
    #[inline(never)]
    #[expect(clippy::panic, reason = "re-entrant Once::call_once would deadlock")]
    fn reentrant_once() -> ! {
        panic!("re-entrant call to Once::call_once")
    }

    #[cold]
    #[inline(never)]
    #[expect(clippy::panic, reason = "poisoned Once cannot be re-entered")]
    fn poisoned_once() -> ! {
        panic!("Once instance has previously been poisoned")
    }

    #[cold]
    #[inline(never)]
    #[expect(clippy::panic, reason = "blocking a condvar on single-threaded wasm cannot make progress")]
    fn condvar_wait() -> ! {
        panic!("cannot wait on a Condvar on single-threaded wasm")
    }

    /// Single-threaded mutual exclusion primitive matching `parking_lot::Mutex`.
    pub struct Mutex<T: ?Sized> {
        locked: Cell<bool>,
        value: UnsafeCell<T>,
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Without the `atomics` target feature, wasm32 linear memory is
    // single-threaded; no two threads can concurrently access this `Mutex`.
    unsafe impl<T: ?Sized + Send> Send for Mutex<T> {}

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Without the `atomics` target feature, wasm32 linear memory is
    // single-threaded, and the `locked` flag prevents aliasing `&mut T`.
    unsafe impl<T: ?Sized + Send> Sync for Mutex<T> {}

    impl<T> Mutex<T> {
        /// Creates a new unlocked mutex containing `value`.
        #[must_use]
        pub const fn new(value: T) -> Self {
            Self { locked: Cell::new(false), value: UnsafeCell::new(value) }
        }

        /// Consumes the mutex and returns the inner value.
        #[must_use]
        #[inline]
        pub fn into_inner(self) -> T {
            self.value.into_inner()
        }
    }

    impl<T: ?Sized> Mutex<T> {
        /// Acquires the mutex, returning a guard that unlocks it on drop.
        ///
        /// Panics if the mutex is already locked on this thread.
        #[inline]
        pub fn lock(&self) -> MutexGuard<'_, T> {
            if self.locked.replace(true) {
                reentrant_mutex_lock();
            }
            MutexGuard { lock: self, _not_send: PhantomData }
        }

        /// Attempts to acquire the mutex without panicking if already locked.
        #[inline]
        pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
            if self.locked.replace(true) {
                return None;
            }
            Some(MutexGuard { lock: self, _not_send: PhantomData })
        }

        /// Returns a mutable reference to the inner value.
        #[must_use]
        #[inline]
        pub fn get_mut(&mut self) -> &mut T {
            self.value.get_mut()
        }

        /// Returns whether the mutex is currently locked.
        #[must_use]
        #[inline]
        pub fn is_locked(&self) -> bool {
            self.locked.get()
        }
    }

    impl<T: Default> Default for Mutex<T> {
        #[inline]
        fn default() -> Self {
            Self::new(T::default())
        }
    }

    impl<T> From<T> for Mutex<T> {
        #[inline]
        fn from(value: T) -> Self {
            Self::new(value)
        }
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for Mutex<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let mut d = f.debug_struct("Mutex");
            if let Some(guard) = self.try_lock() {
                d.field("data", &&*guard).finish()
            } else {
                d.field("data", &format_args!("<locked>")).finish()
            }
        }
    }

    /// RAII guard for [`Mutex`].
    #[must_use = "if unused the Mutex will immediately unlock"]
    pub struct MutexGuard<'a, T: ?Sized> {
        lock: &'a Mutex<T>,
        _not_send: PhantomData<*mut ()>,
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads; matches
    // `parking_lot::MutexGuard`'s `Sync` bound while remaining `!Send`.
    unsafe impl<T: ?Sized + Sync> Sync for MutexGuard<'_, T> {}

    impl<T: ?Sized> Deref for MutexGuard<'_, T> {
        type Target = T;

        #[inline]
        fn deref(&self) -> &T {
            // SAFETY: This guard holds the exclusive lock on `self.lock`.
            unsafe { &*self.lock.value.get() }
        }
    }

    impl<T: ?Sized> DerefMut for MutexGuard<'_, T> {
        #[inline]
        fn deref_mut(&mut self) -> &mut T {
            // SAFETY: This guard holds the exclusive lock on `self.lock`, and
            // `&mut self` guarantees no shared references from this guard live.
            unsafe { &mut *self.lock.value.get() }
        }
    }

    impl<T: ?Sized> Drop for MutexGuard<'_, T> {
        #[inline]
        fn drop(&mut self) {
            self.lock.locked.set(false);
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

    const RWLOCK_WRITER: isize = -1;

    /// Single-threaded reader-writer lock matching `parking_lot::RwLock`.
    pub struct RwLock<T: ?Sized> {
        /// `0` = unlocked, `> 0` = active readers, `-1` = active writer.
        state: Cell<isize>,
        value: UnsafeCell<T>,
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Without the `atomics` target feature, wasm32 linear memory is
    // single-threaded; no two threads can concurrently access this `RwLock`.
    unsafe impl<T: ?Sized + Send> Send for RwLock<T> {}

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads, and `state`
    // enforces Rust's aliasing rules across re-entrant borrows.
    unsafe impl<T: ?Sized + Send + Sync> Sync for RwLock<T> {}

    impl<T> RwLock<T> {
        /// Creates a new unlocked reader-writer lock containing `value`.
        #[must_use]
        pub const fn new(value: T) -> Self {
            Self { state: Cell::new(0), value: UnsafeCell::new(value) }
        }

        /// Consumes the lock and returns the inner value.
        #[must_use]
        #[inline]
        pub fn into_inner(self) -> T {
            self.value.into_inner()
        }
    }

    impl<T: ?Sized> RwLock<T> {
        /// Acquires a shared read lock. Panics if write-locked.
        #[inline]
        pub fn read(&self) -> RwLockReadGuard<'_, T> {
            let state = self.state.get();
            if state < 0 || state == isize::MAX {
                reentrant_rwlock_read();
            }
            self.state.set(state + 1);
            RwLockReadGuard { lock: self, _not_send: PhantomData }
        }

        /// Attempts to acquire a shared read lock without panicking.
        #[inline]
        pub fn try_read(&self) -> Option<RwLockReadGuard<'_, T>> {
            let state = self.state.get();
            if state < 0 || state == isize::MAX {
                return None;
            }
            self.state.set(state + 1);
            Some(RwLockReadGuard { lock: self, _not_send: PhantomData })
        }

        /// Acquires an exclusive write lock. Panics if already locked.
        #[inline]
        pub fn write(&self) -> RwLockWriteGuard<'_, T> {
            if self.state.get() != 0 {
                reentrant_rwlock_write();
            }
            self.state.set(RWLOCK_WRITER);
            RwLockWriteGuard { lock: self, _not_send: PhantomData }
        }

        /// Attempts to acquire an exclusive write lock without panicking.
        #[inline]
        pub fn try_write(&self) -> Option<RwLockWriteGuard<'_, T>> {
            if self.state.get() != 0 {
                return None;
            }
            self.state.set(RWLOCK_WRITER);
            Some(RwLockWriteGuard { lock: self, _not_send: PhantomData })
        }

        /// Returns a mutable reference to the inner value.
        #[must_use]
        #[inline]
        pub fn get_mut(&mut self) -> &mut T {
            self.value.get_mut()
        }
    }

    impl<T: Default> Default for RwLock<T> {
        #[inline]
        fn default() -> Self {
            Self::new(T::default())
        }
    }

    impl<T> From<T> for RwLock<T> {
        #[inline]
        fn from(value: T) -> Self {
            Self::new(value)
        }
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for RwLock<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let mut d = f.debug_struct("RwLock");
            if let Some(guard) = self.try_read() {
                d.field("data", &&*guard).finish()
            } else {
                d.field("data", &format_args!("<locked>")).finish()
            }
        }
    }

    /// RAII shared read guard for [`RwLock`].
    #[must_use = "if unused the RwLock will immediately unlock"]
    pub struct RwLockReadGuard<'a, T: ?Sized> {
        lock: &'a RwLock<T>,
        _not_send: PhantomData<*mut ()>,
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads.
    unsafe impl<T: ?Sized + Sync> Sync for RwLockReadGuard<'_, T> {}

    impl<T: ?Sized> Deref for RwLockReadGuard<'_, T> {
        type Target = T;

        #[inline]
        fn deref(&self) -> &T {
            // SAFETY: At least one reader lock is held, so no writer exists.
            unsafe { &*self.lock.value.get() }
        }
    }

    impl<T: ?Sized> Drop for RwLockReadGuard<'_, T> {
        #[inline]
        fn drop(&mut self) {
            self.lock.state.set(self.lock.state.get() - 1);
        }
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for RwLockReadGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt::Debug::fmt(&**self, f)
        }
    }

    impl<T: ?Sized + fmt::Display> fmt::Display for RwLockReadGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt::Display::fmt(&**self, f)
        }
    }

    /// RAII exclusive write guard for [`RwLock`].
    #[must_use = "if unused the RwLock will immediately unlock"]
    pub struct RwLockWriteGuard<'a, T: ?Sized> {
        lock: &'a RwLock<T>,
        _not_send: PhantomData<*mut ()>,
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads.
    unsafe impl<T: ?Sized + Sync> Sync for RwLockWriteGuard<'_, T> {}

    impl<T: ?Sized> Deref for RwLockWriteGuard<'_, T> {
        type Target = T;

        #[inline]
        fn deref(&self) -> &T {
            // SAFETY: This guard holds the exclusive writer lock.
            unsafe { &*self.lock.value.get() }
        }
    }

    impl<T: ?Sized> DerefMut for RwLockWriteGuard<'_, T> {
        #[inline]
        fn deref_mut(&mut self) -> &mut T {
            // SAFETY: This guard holds the exclusive writer lock, and `&mut self`
            // prevents simultaneous shared borrows from this guard.
            unsafe { &mut *self.lock.value.get() }
        }
    }

    impl<T: ?Sized> Drop for RwLockWriteGuard<'_, T> {
        #[inline]
        fn drop(&mut self) {
            self.lock.state.set(0);
        }
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for RwLockWriteGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt::Debug::fmt(&**self, f)
        }
    }

    impl<T: ?Sized + fmt::Display> fmt::Display for RwLockWriteGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt::Display::fmt(&**self, f)
        }
    }

    /// Single-threaded write-once cell matching `std::sync::OnceLock`.
    pub struct OnceLock<T> {
        value: UnsafeCell<Option<T>>,
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads.
    unsafe impl<T: Send> Send for OnceLock<T> {}

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads, and once set
    // the value is never overwritten through `&self`.
    unsafe impl<T: Sync + Send> Sync for OnceLock<T> {}

    impl<T> OnceLock<T> {
        /// Creates a new uninitialized cell.
        #[must_use]
        pub const fn new() -> Self {
            Self { value: UnsafeCell::new(None) }
        }

        /// Returns a reference to the value if initialized.
        #[must_use]
        #[inline]
        pub fn get(&self) -> Option<&T> {
            // SAFETY: Single-threaded; mutable access only happens in `set` /
            // `init` when the slot is `None` and no `&T` can be alive.
            unsafe { (*self.value.get()).as_ref() }
        }

        /// Returns a mutable reference to the value if initialized.
        #[must_use]
        #[inline]
        pub fn get_mut(&mut self) -> Option<&mut T> {
            self.value.get_mut().as_mut()
        }

        /// Sets the value if uninitialized, returning `Err(value)` if already set.
        #[inline]
        pub fn set(&self, value: T) -> Result<(), T> {
            if self.get().is_some() {
                return Err(value);
            }
            // SAFETY: The slot is `None`, so no `&T` into `self.value` exists,
            // and single-threaded execution ensures exclusive access.
            unsafe {
                *self.value.get() = Some(value);
            }
            Ok(())
        }

        /// Returns a reference to the value, initializing it with `f` if empty.
        #[inline]
        pub fn get_or_init<F: FnOnce() -> T>(&self, f: F) -> &T {
            if let Some(value) = self.get() {
                return value;
            }
            self.init(f)
        }

        #[cold]
        fn init<F: FnOnce() -> T>(&self, f: F) -> &T {
            let value = f();
            if self.get().is_some() {
                reentrant_once_lock();
            }
            // SAFETY: Checked `None` after `f()` completed, so no `&T` into
            // `self.value` can exist; returning `&*` downgrades the transient
            // `&mut` immediately.
            unsafe { &*(*self.value.get()).insert(value) }
        }

        /// Consumes the cell and returns the inner value, if any.
        #[must_use]
        #[inline]
        pub fn into_inner(self) -> Option<T> {
            self.value.into_inner()
        }

        /// Takes the inner value out, leaving the cell uninitialized.
        #[inline]
        pub fn take(&mut self) -> Option<T> {
            self.value.get_mut().take()
        }
    }

    impl<T> Default for OnceLock<T> {
        #[inline]
        fn default() -> Self {
            Self::new()
        }
    }

    impl<T> From<T> for OnceLock<T> {
        #[inline]
        fn from(value: T) -> Self {
            Self { value: UnsafeCell::new(Some(value)) }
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

    impl<T: PartialEq> PartialEq for OnceLock<T> {
        fn eq(&self, other: &Self) -> bool {
            self.get() == other.get()
        }
    }

    impl<T: Eq> Eq for OnceLock<T> {}

    impl<T: fmt::Debug> fmt::Debug for OnceLock<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let mut d = f.debug_tuple("OnceLock");
            match self.get() {
                Some(value) => d.field(value),
                None => d.field(&format_args!("<uninit>")),
            };
            d.finish()
        }
    }

    enum LazyState<T, F> {
        Uninit(F),
        Init(T),
        Poisoned,
    }

    /// Single-threaded lazily initialized value matching `std::sync::LazyLock`.
    pub struct LazyLock<T, F = fn() -> T> {
        state: UnsafeCell<LazyState<T, F>>,
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads.
    unsafe impl<T: Send, F: Send> Send for LazyLock<T, F> {}

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads, and `state`
    // transitions through `Poisoned` so re-entrancy cannot alias `&T`.
    unsafe impl<T: Sync + Send, F: Send> Sync for LazyLock<T, F> {}

    impl<T, F> LazyLock<T, F> {
        /// Creates a new lazy value with the initializing function `f`.
        #[must_use]
        pub const fn new(f: F) -> Self {
            Self { state: UnsafeCell::new(LazyState::Uninit(f)) }
        }
    }

    impl<T, F: FnOnce() -> T> LazyLock<T, F> {
        /// Forces evaluation of this lazy value and returns a reference to it.
        #[inline]
        pub fn force(this: &Self) -> &T {
            // SAFETY: Single-threaded; `&mut` is only taken inside `init` when
            // `state` is not `Init` and no `&T` has ever been handed out.
            if let LazyState::Init(value) = unsafe { &*this.state.get() } {
                return value;
            }
            Self::init(this)
        }

        #[cold]
        fn init(this: &Self) -> &T {
            // SAFETY: Checked not `Init` above, so no `&T` into `this.state`
            // exists. Replacing with `Poisoned` before calling `f` ensures
            // re-entrant `force()` or calls after a panic hit `Poisoned`.
            let prev = unsafe { mem::replace(&mut *this.state.get(), LazyState::Poisoned) };
            let LazyState::Uninit(f) = prev else {
                poisoned_lazy_lock();
            };
            let value = f();
            // SAFETY: `this.state` is still `Poisoned`, so no `&T` exists.
            let slot = unsafe { &mut *this.state.get() };
            *slot = LazyState::Init(value);
            let LazyState::Init(value) = &*slot else {
                poisoned_lazy_lock();
            };
            value
        }
    }

    impl<T, F: FnOnce() -> T> Deref for LazyLock<T, F> {
        type Target = T;

        #[inline]
        fn deref(&self) -> &T {
            Self::force(self)
        }
    }

    impl<T: Default> Default for LazyLock<T> {
        #[inline]
        fn default() -> Self {
            Self::new(T::default)
        }
    }

    impl<T: fmt::Debug, F> fmt::Debug for LazyLock<T, F> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let mut d = f.debug_tuple("LazyLock");
            // SAFETY: Single-threaded; only reading `state` when not mutating.
            match unsafe { &*self.state.get() } {
                LazyState::Init(value) => d.field(value),
                LazyState::Uninit(_) | LazyState::Poisoned => d.field(&format_args!("<uninit>")),
            };
            d.finish()
        }
    }

    const ONCE_INCOMPLETE: u8 = 0;
    const ONCE_RUNNING: u8 = 1;
    const ONCE_COMPLETE: u8 = 2;
    const ONCE_POISONED: u8 = 3;

    /// Single-threaded one-time initialization primitive matching `std::sync::Once`.
    pub struct Once {
        state: Cell<u8>,
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads.
    unsafe impl Send for Once {}

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    // SAFETY: Single-threaded wasm32 has no concurrent threads.
    unsafe impl Sync for Once {}

    impl Once {
        /// Creates a new `Once` in the incomplete state.
        #[must_use]
        pub const fn new() -> Self {
            Self { state: Cell::new(ONCE_INCOMPLETE) }
        }

        /// Runs `f` if this `Once` has not completed yet.
        #[inline]
        pub fn call_once<F: FnOnce()>(&self, f: F) {
            if self.state.get() == ONCE_COMPLETE {
                return;
            }
            self.call_once_slow(f);
        }

        #[cold]
        fn call_once_slow<F: FnOnce()>(&self, f: F) {
            struct PoisonGuard<'a>(&'a Cell<u8>);
            impl Drop for PoisonGuard<'_> {
                fn drop(&mut self) {
                    self.0.set(ONCE_POISONED);
                }
            }

            match self.state.get() {
                ONCE_INCOMPLETE => {
                    self.state.set(ONCE_RUNNING);
                    let guard = PoisonGuard(&self.state);
                    f();
                    mem::forget(guard);
                    self.state.set(ONCE_COMPLETE);
                }
                ONCE_RUNNING => reentrant_once(),
                ONCE_COMPLETE => {}
                _ => poisoned_once(),
            }
        }

        /// Returns whether `call_once` has completed successfully.
        #[must_use]
        #[inline]
        pub fn is_completed(&self) -> bool {
            self.state.get() == ONCE_COMPLETE
        }
    }

    impl Default for Once {
        #[inline]
        fn default() -> Self {
            Self::new()
        }
    }

    impl fmt::Debug for Once {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Once").field("completed", &self.is_completed()).finish()
        }
    }

    /// Result of a timed condition variable wait, matching `parking_lot::WaitTimeoutResult`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct WaitTimeoutResult(bool);

    impl WaitTimeoutResult {
        /// Returns whether the wait ended due to a timeout.
        #[must_use]
        pub const fn timed_out(self) -> bool {
            self.0
        }
    }

    /// Single-threaded condition variable stub matching `parking_lot::Condvar`.
    ///
    /// Notifications are no-ops because no other thread can be waiting. Waiting
    /// panics because blocking on single-threaded `wasm32` cannot make progress.
    #[derive(Default, Debug)]
    pub struct Condvar;

    impl Condvar {
        /// Creates a new condition variable.
        #[must_use]
        pub const fn new() -> Self {
            Self
        }

        /// No-op on single-threaded `wasm32`; always returns `false`.
        #[inline]
        #[expect(clippy::unused_self, reason = "matches parking_lot::Condvar::notify_one signature")]
        #[cfg_attr(
            all(target_arch = "wasm32", not(target_feature = "atomics")),
            expect(clippy::must_use_candidate, reason = "matches parking_lot::Condvar::notify_one signature")
        )]
        pub fn notify_one(&self) -> bool {
            false
        }

        /// No-op on single-threaded `wasm32`; always returns `0`.
        #[inline]
        #[expect(clippy::unused_self, reason = "matches parking_lot::Condvar::notify_all signature")]
        #[cfg_attr(
            all(target_arch = "wasm32", not(target_feature = "atomics")),
            expect(clippy::must_use_candidate, reason = "matches parking_lot::Condvar::notify_all signature")
        )]
        pub fn notify_all(&self) -> usize {
            0
        }

        /// Panics because a single-threaded target cannot block waiting for
        /// another thread to notify this condition variable.
        #[cold]
        #[expect(clippy::unused_self, reason = "matches parking_lot::Condvar::wait signature")]
        pub fn wait<T: ?Sized>(&self, _guard: &mut MutexGuard<'_, T>) {
            condvar_wait();
        }

        /// Panics because a single-threaded target cannot block waiting for
        /// another thread to notify this condition variable.
        #[cold]
        #[expect(clippy::unused_self, reason = "matches parking_lot::Condvar::wait_for signature")]
        pub fn wait_for<T: ?Sized>(&self, _guard: &mut MutexGuard<'_, T>, _timeout: Duration) -> WaitTimeoutResult {
            condvar_wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::time::Duration;

    use super::single_threaded::{Condvar, LazyLock, Mutex, Once, OnceLock, RwLock};

    #[test]
    fn mutex_locks_mutates_and_unlocks() {
        let mut lock = Mutex::new(10);
        assert!(!lock.is_locked());
        {
            let mut guard = lock.lock();
            assert!(lock.is_locked());
            assert!(lock.try_lock().is_none());
            *guard += 5;
        }
        assert!(!lock.is_locked());
        *lock.get_mut() += 2;
        assert_eq!(lock.into_inner(), 17);
    }

    #[test]
    fn mutex_reentrant_lock_panics_without_aliasing() {
        let lock = Mutex::new(42);
        let guard = lock.lock();
        let err = catch_unwind(AssertUnwindSafe(|| {
            let _second = lock.lock();
        }));
        assert!(err.is_err());
        assert_eq!(*guard, 42);
        drop(guard);
        assert_eq!(*lock.lock(), 42);
    }

    #[test]
    fn mutex_debug_reflects_lock_state() {
        let lock = Mutex::new(7);
        assert_eq!(format!("{lock:?}"), "Mutex { data: 7 }");
        let _guard = lock.lock();
        assert_eq!(format!("{lock:?}"), "Mutex { data: <locked> }");
    }

    #[test]
    fn rwlock_allows_multiple_readers_and_exclusive_writer() {
        let mut lock = RwLock::new(1);
        {
            let r1 = lock.read();
            let r2 = lock.try_read().expect("second reader succeeds");
            assert_eq!(*r1, 1);
            assert_eq!(*r2, 1);
            assert!(lock.try_write().is_none());
        }
        {
            let mut w = lock.write();
            assert!(lock.try_read().is_none());
            assert!(lock.try_write().is_none());
            *w = 2;
        }
        *lock.get_mut() = 3;
        assert_eq!(lock.into_inner(), 3);
    }

    #[test]
    fn rwlock_reentrant_conflicts_panic() {
        let lock = RwLock::new(1);
        let r = lock.read();
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _w = lock.write();
            }))
            .is_err()
        );
        drop(r);

        let w = lock.write();
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _r = lock.read();
            }))
            .is_err()
        );
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _w2 = lock.write();
            }))
            .is_err()
        );
        drop(w);
        assert_eq!(*lock.read(), 1);
    }

    #[test]
    fn once_lock_initializes_once_and_rejects_reentrancy() {
        let mut cell = OnceLock::new();
        assert_eq!(cell.get(), None);
        assert_eq!(cell.set(10), Ok(()));
        assert_eq!(cell.set(20), Err(20));
        assert_eq!(cell.get(), Some(&10));
        assert_eq!(cell.get_or_init(|| 99), &10);
        *cell.get_mut().expect("initialized") = 11;
        assert_eq!(cell.take(), Some(11));
        assert_eq!(cell.get(), None);
        assert_eq!(cell.get_or_init(|| 12), &12);
        assert_eq!(cell.clone(), OnceLock::from(12));
        assert_eq!(cell.into_inner(), Some(12));

        let reentrant = OnceLock::new();
        let err = catch_unwind(AssertUnwindSafe(|| {
            reentrant.get_or_init(|| {
                assert_eq!(reentrant.set(1), Ok(()));
                2
            });
        }));
        assert!(err.is_err());
        assert_eq!(reentrant.get(), Some(&1));
    }

    #[test]
    fn lazy_lock_evaluates_once_and_poisons_on_panic_or_reentrancy() {
        type ReentrantLazy = LazyLock<i32, Box<dyn FnOnce() -> i32>>;

        let calls = Cell::new(0);
        let lazy = LazyLock::new(|| {
            calls.set(calls.get() + 1);
            42
        });
        assert_eq!(format!("{lazy:?}"), "LazyLock(<uninit>)");
        assert_eq!(*lazy, 42);
        assert_eq!(*lazy, 42);
        assert_eq!(calls.get(), 1);
        assert_eq!(format!("{lazy:?}"), "LazyLock(42)");

        let panicking: LazyLock<i32> = LazyLock::new(|| panic!("boom"));
        assert!(catch_unwind(AssertUnwindSafe(|| *panicking)).is_err());
        assert!(catch_unwind(AssertUnwindSafe(|| *panicking)).is_err());

        let reentrant = std::rc::Rc::new(OnceLock::<ReentrantLazy>::new());
        let cell = std::rc::Rc::clone(&reentrant);
        let lazy =
            reentrant.get_or_init(|| LazyLock::new(Box::new(move || *LazyLock::force(cell.get().expect("set")))));
        assert!(catch_unwind(AssertUnwindSafe(|| **lazy)).is_err());
    }

    #[test]
    fn once_runs_once_and_detects_reentrancy_and_poisoning() {
        let once = Once::new();
        assert!(!once.is_completed());
        let calls = Cell::new(0);
        once.call_once(|| calls.set(calls.get() + 1));
        once.call_once(|| calls.set(calls.get() + 1));
        assert!(once.is_completed());
        assert_eq!(calls.get(), 1);

        let reentrant = Once::new();
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                reentrant.call_once(|| {
                    reentrant.call_once(|| {});
                });
            }))
            .is_err()
        );
        assert!(!reentrant.is_completed());
        assert!(catch_unwind(AssertUnwindSafe(|| reentrant.call_once(|| {}))).is_err());
    }

    #[test]
    fn condvar_notifications_are_noops_and_wait_panics() {
        let cv = Condvar::new();
        assert!(!cv.notify_one());
        assert_eq!(cv.notify_all(), 0);

        let lock = Mutex::new(());
        let mut guard = lock.lock();
        assert!(catch_unwind(AssertUnwindSafe(|| cv.wait(&mut guard))).is_err());
        assert!(
            catch_unwind(AssertUnwindSafe(|| cv.wait_for(&mut guard, Duration::from_millis(1)).timed_out())).is_err()
        );
    }
}
