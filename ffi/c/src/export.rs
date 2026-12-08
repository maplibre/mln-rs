//! What every status-returning C entry point shares: the [`export!`] body that
//! turns a `Result` into an `mln_status` and a diagnostic, and the scopes in
//! which a thread may not call back into the library.

use core::cell::Cell;
use core::marker::PhantomData;

use crate::diagnostic;
use crate::error::Error;
use crate::generated::types::{MLN_STATUS_OK, mln_diagnostic, mln_status};
#[cfg(not(panic = "abort"))]
use crate::log_target;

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
        // SAFETY: every entry point's contract: `out_diagnostic` is null, or
        // points to an `mln_diagnostic` whose `size` is initialized and
        // declares bytes the caller can write.
        #[cfg(target_family = "wasm")]
        {
            let result = (|| -> ::core::result::Result<(), $crate::error::Error> {
                $crate::export::enter_wasm_check(false $(|| $($pointer.is_null())|+)?)?;
                $body
            })();
            unsafe { $crate::export::finish($diagnostic, result) }
        }
        #[cfg(not(target_family = "wasm"))]
        'mln_export: {
            let status = unsafe { $crate::export::enter($diagnostic) };
            if status != $crate::generated::types::MLN_STATUS_OK {
                break 'mln_export status;
            }
            $(
                $(
                    if $pointer.is_null() {
                        break 'mln_export unsafe { $crate::export::fail_null($diagnostic, stringify!($pointer)) };
                    }
                )+
            )?
            // The closure gives the body a scope for `?` and `return`.
            let result = $crate::export::catch(|| -> ::core::result::Result<(), $crate::error::Error> { $body });
            unsafe { $crate::export::finish($diagnostic, result) }
        }
    }};
}

/// Installs the logger and checks [`ForbidReentry`] before an entry point runs.
/// Returns `MLN_STATUS_OK` to proceed, or the failure status when reentry is
/// forbidden (having written the diagnostic).
///
/// # Safety
///
/// As for [`diagnostic::write`].
#[cfg(not(target_family = "wasm"))]
#[inline(never)]
pub(crate) unsafe fn enter(out_diagnostic: *mut mln_diagnostic) -> mln_status {
    crate::logging::install_logger();
    match refusal() {
        // SAFETY: the caller's contract.
        Some(error) => unsafe { finish(out_diagnostic, Err(error)) },
        None => MLN_STATUS_OK,
    }
}

/// Installs the logger, checks [`ForbidReentry`], and fails with
/// `InvalidArgument` when `any_null` is set on `wasm32`, returning
/// `Result<(), Error>` (1 byte) so callers share one check and one tail call
/// to [`finish`].
#[cfg(target_family = "wasm")]
#[inline(never)]
pub(crate) fn enter_wasm_check(any_null: bool) -> Result<(), Error> {
    crate::logging::install_logger();
    if let Some(error) = refusal() {
        return Err(error);
    }
    if any_null {
        return Err(Error::kind(mln_style::error::ErrorKind::InvalidArgument));
    }
    Ok(())
}

/// Reports a null required pointer argument and returns `MLN_STATUS_INVALID_ARGUMENT`.
///
/// # Safety
///
/// As for [`diagnostic::write`].
#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
pub(crate) unsafe fn fail_null(out_diagnostic: *mut mln_diagnostic, name: &'static str) -> mln_status {
    let error = Error::invalid_argument(format!("{name} must not be null"));
    // SAFETY: the caller's contract.
    unsafe { finish(out_diagnostic, Err(error)) }
}

/// Reports `MLN_STATUS_UNSUPPORTED` for entry points unsupported on the browser
/// target, while preserving reentry checks and diagnostic writing.
///
/// # Safety
///
/// As for [`diagnostic::write`].
#[cfg(target_family = "wasm")]
#[cold]
#[inline(never)]
pub(crate) unsafe fn unsupported(out_diagnostic: *mut mln_diagnostic) -> mln_status {
    let result = enter_wasm_check(false).and_then(|()| Err(Error::kind(mln_style::error::ErrorKind::Unsupported)));
    // SAFETY: the caller's contract.
    unsafe { finish(out_diagnostic, result) }
}

/// Runs an entry point's `body`, and fails with `MLN_STATUS_NATIVE_ERROR`
/// when it panics, a bug in the library, instead of unwinding into the
/// caller, which would end the process.
#[cfg(not(target_family = "wasm"))]
#[inline]
pub(crate) fn catch(body: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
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
pub(crate) fn panicked(message: &str) -> Error {
    #[cfg(target_family = "wasm")]
    let _ = message;
    crate::error::c_fmt!(Failed, "a panic in the library stopped the call: {message}")
}

/// Runs the `body` of an entry point that returns nothing, such as a
/// release, and logs a panic in it instead of unwinding into the caller.
#[inline]
pub(crate) fn catch_and_log(body: impl FnOnce()) {
    crate::logging::install_logger();
    #[cfg(panic = "abort")]
    {
        body();
    }
    #[cfg(not(panic = "abort"))]
    if let Err(message) = mln_engine::exec::panic::catch(body) {
        mln_engine::log_error!(target: log_target::CRASH, error = panicked(&message).message(), "A panic in the library was caught");
    }
}

/// Writes `result`'s diagnostic, an empty one on success, and returns its
/// status.
///
/// # Safety
///
/// As for [`diagnostic::write`].
#[inline(never)]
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

/// Single-threaded `Sync` wrapper for `wasm32` statics, avoiding `thread_local!`
/// TLS machinery.
#[cfg(target_family = "wasm")]
pub(crate) struct WasmSync<T>(pub(crate) T);

#[cfg(target_family = "wasm")]
// SAFETY: `wasm32-unknown-unknown` without atomics is single-threaded.
unsafe impl<T> Sync for WasmSync<T> {}

#[cfg(not(target_family = "wasm"))]
thread_local! {
    static REFUSAL: Cell<Option<&'static str>> = const { Cell::new(None) };
}

#[cfg(target_family = "wasm")]
static REFUSAL: WasmSync<Cell<bool>> = WasmSync(Cell::new(false));

/// A scope around a host callback that must not call back into the library,
/// because the thread holds something that the call could need again, such as
/// a lock that isn't reentrant. Until it ends, every [`export!`] entry point on
/// this thread fails with `MLN_STATUS_INVALID_STATE` and its diagnostic.
pub(crate) struct ForbidReentry {
    #[cfg(not(target_family = "wasm"))]
    previous: Option<&'static str>,
    #[cfg(target_family = "wasm")]
    previous: bool,
    // The scope belongs to the thread that entered it.
    _thread: PhantomData<*const ()>,
}

impl ForbidReentry {
    #[cfg_attr(target_family = "wasm", inline)]
    pub(crate) fn enter(diagnostic: &'static str) -> Self {
        #[cfg(not(target_family = "wasm"))]
        let previous = REFUSAL.replace(Some(diagnostic));
        #[cfg(target_family = "wasm")]
        let previous = {
            let _ = diagnostic;
            REFUSAL.0.replace(true)
        };
        Self { previous, _thread: PhantomData }
    }
}

impl Drop for ForbidReentry {
    #[cfg_attr(target_family = "wasm", inline)]
    fn drop(&mut self) {
        #[cfg(not(target_family = "wasm"))]
        REFUSAL.set(self.previous);
        #[cfg(target_family = "wasm")]
        REFUSAL.0.set(self.previous);
    }
}

/// The failure of a call inside a [`ForbidReentry`] scope, if any.
pub(crate) fn refusal() -> Option<Error> {
    #[cfg(not(target_family = "wasm"))]
    {
        REFUSAL.get().map(Error::invalid_state)
    }
    #[cfg(target_family = "wasm")]
    {
        REFUSAL.0.get().then(|| Error::kind(mln_style::error::ErrorKind::InvalidState))
    }
}

#[cfg(test)]
mod tests {
    use core::ffi::CStr;

    use super::*;
    use crate::generated::types::{
        MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_INVALID_STATE, MLN_STATUS_NATIVE_ERROR, MLN_STATUS_NOT_FOUND,
    };

    fn diagnostic() -> Box<mln_diagnostic> {
        let mut diagnostic = Box::new(mln_diagnostic { size: size_of::<mln_diagnostic>() as u32, message: [0; 4096] });
        diagnostic.message[0] = core::ffi::c_char::from_ne_bytes(*b"x");
        diagnostic.message[1] = 0;
        diagnostic
    }

    fn message(diagnostic: &mln_diagnostic) -> &str {
        // SAFETY: `message` holds a NUL within its capacity.
        unsafe { CStr::from_ptr(diagnostic.message.as_ptr()) }.to_str().unwrap()
    }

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
            let _outer = ForbidReentry::enter("outer callback");
            {
                let _inner = ForbidReentry::enter("inner callback");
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
