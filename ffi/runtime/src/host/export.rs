//! What every status-returning C entry point shares: the [`export!`] body that
//! turns a `Result` into an `mln_status` and a diagnostic, and the scopes in
//! which a thread may not call back into the library.

use core::cell::Cell;
use core::marker::PhantomData;

use crate::host::diagnostic;
use crate::host::error::Error;
use crate::host::types::{MLN_STATUS_OK, mln_diagnostic, mln_status};

/// The body of a C entry point that returns `mln_status`:
///
/// ```ignore
/// export!(out_diagnostic, non_null(out_queue), {
///     // ... returns Result<(), Error>, so `?` works
/// })
/// ```
///
/// It installs the library's `log` logger first, if it isn't yet. It fails
/// with `MLN_STATUS_INVALID_ARGUMENT` when a pointer that `non_null(...)`
/// lists is null, with `MLN_STATUS_INVALID_STATE`, without running the body,
/// inside a [`ForbidReentry`] scope, and as [`catch`] does when the body
/// panics. Then it writes the error's message to `out_diagnostic`, or clears
/// it on success, and returns the status.
macro_rules! export {
    ($diagnostic:ident, $(non_null($($pointer:ident),+ $(,)?),)? $body:block) => {{
        let body = || {
            $($(
                if $pointer.is_null() {
                    return Err($crate::host::Error::invalid_argument(
                        concat!(stringify!($pointer), " must not be null"),
                    ));
                }
            )+)?
            $body
        };
        // SAFETY: the caller lends the diagnostic, if supplied, for this call.
        unsafe { $crate::host::invoke($diagnostic, body) }
    }};
}

/// Runs a host call with the shared logging, reentrancy and panic guards.
pub fn enter<T>(body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    crate::host::logging::install_logger();
    refusal().map_or_else(|| catch(body), Err)
}

/// Runs a transport operation with the host's reentrancy and panic guards.
///
/// # Safety
/// The diagnostic is null or a writable, size-prefixed diagnostic for the call.
pub unsafe fn invoke(diagnostic: *mut mln_diagnostic, body: impl FnOnce() -> Result<(), Error>) -> mln_status {
    let result = enter(body);
    // SAFETY: the caller lends the diagnostic for the duration of the call.
    unsafe { finish(diagnostic, result) }
}

/// Runs an entry point's `body`, and fails with `MLN_STATUS_NATIVE_ERROR`
/// when it panics, a bug in the library, instead of unwinding into the
/// caller, which would end the process.
///
/// Under `panic = "abort"`, panics end the process instead of unwinding, so
/// this calls `body` directly without compiling panic-message formatting.
#[cfg_attr(panic = "abort", inline)]
pub(crate) fn catch<T>(body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    #[cfg(panic = "abort")]
    {
        body()
    }
    #[cfg(not(panic = "abort"))]
    {
        mln_engine::exec::panic::catch(body).unwrap_or_else(|message| Err(panicked(&message)))
    }
}

/// The failure of a call that a panic with `message` stopped.
#[cfg(not(panic = "abort"))]
fn panicked(message: &str) -> Error {
    Error::failed(format!("a panic in the library stopped the call: {message}"))
}

/// Runs the `body` of an entry point that returns nothing, such as a
/// release, and survives a panic in it, which the panic hook reports, instead
/// of unwinding into the caller.
pub fn catch_and_log(body: impl FnOnce()) {
    crate::host::logging::install_logger();
    #[cfg(panic = "abort")]
    {
        body();
    }
    #[cfg(not(panic = "abort"))]
    {
        let _ = mln_engine::exec::panic::catch(body);
    }
}

/// Writes `result`'s diagnostic, an empty one on success, and returns its
/// status.
///
/// # Safety
///
/// As for [`diagnostic::write`].
#[cfg_attr(not(target_family = "wasm"), inline)]
pub(crate) unsafe fn finish(out_diagnostic: *mut mln_diagnostic, result: Result<(), Error>) -> mln_status {
    match result {
        Ok(()) => {
            // SAFETY: the caller's contract.
            unsafe { diagnostic::write(out_diagnostic, "") };
            MLN_STATUS_OK
        }
        Err(error) => {
            // SAFETY: the caller's contract.
            unsafe { diagnostic::write(out_diagnostic, error.message()) };
            error.status()
        }
    }
}

#[derive(Clone, Copy)]
struct Restriction {
    message: &'static str,
    allow_drain: bool,
}

thread_local! {
    static REFUSAL: Cell<Option<Restriction>> = const { Cell::new(None) };
}

/// A scope around a host callback that must not call back into the library,
/// because the thread holds something that the call could need again, such as
/// a lock that isn't reentrant. Restricted calls fail with `MLN_STATUS_INVALID_STATE`.
/// A log wake may still drain already published records.
pub(crate) struct ForbidReentry {
    previous: Option<Restriction>,
    // The scope belongs to the thread that entered it.
    _thread: PhantomData<*const ()>,
}

impl ForbidReentry {
    pub(crate) fn allow_log_drain() -> Option<Self> {
        if REFUSAL.get().is_some_and(|rule| rule.allow_drain) {
            Some(Self { previous: REFUSAL.take(), _thread: PhantomData })
        } else {
            None
        }
    }

    pub(crate) fn enter(message: &'static str, allow_drain: bool) -> Self {
        let restriction = Restriction { message, allow_drain };
        Self { previous: REFUSAL.replace(Some(restriction)), _thread: PhantomData }
    }
}

impl Drop for ForbidReentry {
    fn drop(&mut self) {
        REFUSAL.set(self.previous);
    }
}

/// The failure of a call inside a [`ForbidReentry`] scope, if any.
#[cfg_attr(not(target_family = "wasm"), inline)]
pub(crate) fn refusal() -> Option<Error> {
    REFUSAL.get().map(|rule| Error::invalid_state(rule.message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::diagnostic::tests::{diagnostic, message};
    #[cfg(not(panic = "abort"))]
    use crate::host::types::MLN_STATUS_NATIVE_ERROR;
    use crate::host::types::{MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_INVALID_STATE, MLN_STATUS_NOT_FOUND};

    fn entry(pointer: *const u8, fail: bool, out_diagnostic: *mut mln_diagnostic) -> mln_status {
        export!(out_diagnostic, non_null(pointer), {
            if fail {
                return Err(Error::new(mln_style::error::ErrorKind::NotFound, "nothing is there"));
            }
            Ok(())
        })
    }

    #[test]
    fn success_clears_the_diagnostic() {
        let mut out = diagnostic();
        assert_eq!(entry(&0, false, &raw mut *out), MLN_STATUS_OK);
        assert_eq!(message(&out), "");
    }

    #[test]
    fn a_failure_writes_its_status_and_message() {
        let mut out = diagnostic();
        assert_eq!(entry(&0, true, &raw mut *out), MLN_STATUS_NOT_FOUND);
        assert_eq!(message(&out), "nothing is there");
        assert_eq!(entry(&0, true, core::ptr::null_mut()), MLN_STATUS_NOT_FOUND);
    }

    #[cfg(not(panic = "abort"))]
    #[test]
    fn a_panic_fails_the_call_with_its_message() {
        fn panics(out_diagnostic: *mut mln_diagnostic) -> mln_status {
            export!(out_diagnostic, { panic!("a bug in the library") })
        }
        let mut out = diagnostic();
        assert_eq!(panics(&raw mut *out), MLN_STATUS_NATIVE_ERROR);
        assert_eq!(message(&out), "a panic in the library stopped the call: a bug in the library");
        catch_and_log(|| panic!("a bug in the library"));
    }

    #[test]
    fn a_listed_null_pointer_is_an_invalid_argument() {
        let mut out = diagnostic();
        assert_eq!(entry(core::ptr::null(), false, &raw mut *out), MLN_STATUS_INVALID_ARGUMENT);
        assert_eq!(message(&out), "pointer must not be null");
    }

    #[test]
    fn a_forbidden_scope_refuses_calls_until_it_ends() {
        let mut out = diagnostic();
        {
            let _outer = ForbidReentry::enter("outer callback", false);
            {
                let _inner = ForbidReentry::enter("inner callback", false);
                assert_eq!(entry(&0, false, &raw mut *out), MLN_STATUS_INVALID_STATE);
                assert_eq!(message(&out), "inner callback");
            }
            assert_eq!(entry(&0, false, &raw mut *out), MLN_STATUS_INVALID_STATE);
            assert_eq!(message(&out), "outer callback");
            // Another thread isn't in the scope.
            std::thread::spawn(|| assert_eq!(entry(&0, false, core::ptr::null_mut()), MLN_STATUS_OK)).join().unwrap();
        }
        assert_eq!(entry(&0, false, &raw mut *out), MLN_STATUS_OK);
    }
}
