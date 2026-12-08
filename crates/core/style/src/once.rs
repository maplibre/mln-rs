//! Lightweight lazy once-initialized cell.
//!
//! Uses `std::sync::OnceLock` on multi-threaded targets and a plain
//! single-threaded `UnsafeCell<Option<T>>` on single-threaded `wasm32`,
//! avoiding `std::sys::sync::once::no_threads::Once::call` monomorphizations
//! per `(T, F)` pair.

#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
#[expect(unsafe_code, reason = "single-threaded wasm32 once cell avoids std::sync::OnceLock bloat")]
mod imp {
    use std::cell::UnsafeCell;
    use std::fmt;

    pub(crate) struct OnceCell<T> {
        cell: UnsafeCell<Option<T>>,
    }

    // SAFETY: wasm32 without atomics has a single thread of execution.
    unsafe impl<T: Send> Send for OnceCell<T> {}
    // SAFETY: wasm32 without atomics has a single thread of execution.
    unsafe impl<T: Send + Sync> Sync for OnceCell<T> {}

    impl<T> OnceCell<T> {
        #[must_use]
        pub(crate) const fn new() -> Self {
            OnceCell { cell: UnsafeCell::new(None) }
        }

        #[inline]
        pub(crate) fn get(&self) -> Option<&T> {
            // SAFETY: single-threaded wasm32; no mutable reference escapes.
            unsafe { (*self.cell.get()).as_ref() }
        }

        #[inline]
        pub(crate) fn set(&self, value: T) -> Result<(), T> {
            // SAFETY: single-threaded wasm32; reference is scoped to this call.
            let slot = unsafe { &mut *self.cell.get() };
            if slot.is_some() {
                Err(value)
            } else {
                *slot = Some(value);
                Ok(())
            }
        }

        #[inline]
        pub(crate) fn get_or_init<F: FnOnce() -> T>(&self, f: F) -> &T {
            if let Some(value) = self.get() {
                return value;
            }
            let value = f();
            // SAFETY: single-threaded wasm32; `f()` has returned so no alias exists.
            let slot = unsafe { &mut *self.cell.get() };
            slot.get_or_insert(value)
        }
    }

    impl<T> Default for OnceCell<T> {
        fn default() -> Self {
            Self::new()
        }
    }

    impl<T: Clone> Clone for OnceCell<T> {
        fn clone(&self) -> Self {
            OnceCell { cell: UnsafeCell::new(self.get().cloned()) }
        }
    }

    impl<T: fmt::Debug> fmt::Debug for OnceCell<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_tuple("OnceCell").field(&self.get()).finish()
        }
    }
}

#[cfg(not(all(target_family = "wasm", not(target_feature = "atomics"))))]
mod imp {
    pub(crate) type OnceCell<T> = std::sync::OnceLock<T>;
}

pub(crate) use imp::OnceCell;
