//! Each environment's dispatcher: one thread-safe function, through which a
//! library thread hands a job to the environment's thread, such as a
//! completion's settlement or a stream's delivery.
//!
//! The thread-safe function keeps the environment's loop alive only while a
//! promise is pending ([`Poster::hold`]): a completion's, or a stream's or
//! signal's `next()`, as a socket's pending read does. A stream that nobody
//! waits on doesn't. The environment's cleanup hook stops the dispatcher,
//! after which jobs are dropped.

#![expect(unsafe_code, reason = "the dispatcher calls Node's C API")]

use core::ffi::c_void;
use core::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use napi_sys::{
    Status, ThreadsafeFunctionCallMode, ThreadsafeFunctionReleaseMode, napi_env, napi_threadsafe_function, napi_value,
};
use parking_lot::Mutex;

use super::{Cx, JsResult};

/// A job for the environment's thread.
type Job = Box<dyn FnOnce(&mut Cx) + Send>;

/// The environment's thread-safe function, which only the dispatcher's lock
/// reaches.
struct Function(napi_threadsafe_function);

// SAFETY: Node-API's thread-safe functions are made to be called from any
// thread; ref, unref and release happen on the environment's thread.
unsafe impl Send for Function {}

/// An environment's dispatcher.
pub(crate) struct Dispatcher {
    function: Mutex<Option<Function>>,
    /// How many promises of completions are pending, which keep the loop
    /// alive.
    pending: AtomicUsize,
}

/// What posts jobs to an environment's thread, from any thread.
#[derive(Clone)]
pub(crate) struct Poster(Arc<Dispatcher>);

impl Dispatcher {
    /// A dispatcher for `cx`'s environment, which doesn't keep its loop
    /// alive until a promise is pending.
    pub(crate) fn new(cx: &mut Cx) -> JsResult<Arc<Self>> {
        let name = cx.string("mln-js-dispatch")?;
        let mut function = ptr::null_mut();
        // SAFETY: `cx.env` is the current callback's environment; the
        // function has no JavaScript function, as `call_js` runs the jobs.
        let status = unsafe {
            napi_sys::napi_create_threadsafe_function(
                cx.env,
                ptr::null_mut(),
                ptr::null_mut(),
                name.0,
                0,
                1,
                ptr::null_mut(),
                None,
                ptr::null_mut(),
                Some(call_js),
                &raw mut function,
            )
        };
        cx.check(status)?;
        // SAFETY: as above, with the function just made.
        let status = unsafe { napi_sys::napi_unref_threadsafe_function(cx.env, function) };
        cx.check(status)?;
        Ok(Arc::new(Self { function: Mutex::new(Some(Function(function))), pending: AtomicUsize::new(0) }))
    }

    /// Stops the dispatcher, as its environment ends: later jobs are
    /// dropped.
    pub(crate) fn stop(&self) {
        let function = self.function.lock().take();
        if let Some(function) = function {
            // SAFETY: the function is live until this release, which only
            // happens once.
            unsafe { napi_sys::napi_release_threadsafe_function(function.0, ThreadsafeFunctionReleaseMode::abort) };
        }
    }
}

impl Poster {
    pub(crate) fn new(dispatcher: Arc<Dispatcher>) -> Self {
        Self(dispatcher)
    }

    /// Runs `job` on the environment's thread, unless the environment ended
    /// first.
    pub(crate) fn post(&self, job: impl FnOnce(&mut Cx) + Send + 'static) {
        let function = self.0.function.lock();
        let Some(function) = &*function else { return };
        let job: Job = Box::new(job);
        let data = Box::into_raw(Box::new(job));
        // SAFETY: the function is live while the lock holds it; Node takes
        // `data` unless the call fails.
        let status = unsafe {
            napi_sys::napi_call_threadsafe_function(
                function.0,
                data.cast::<c_void>(),
                ThreadsafeFunctionCallMode::nonblocking,
            )
        };
        if status != Status::napi_ok {
            // SAFETY: Node didn't take `data`, which is still ours.
            drop(unsafe { Box::from_raw(data) });
        }
    }

    /// Keeps the environment's loop alive until [`Poster::release`], for a
    /// pending promise.
    pub(crate) fn hold(&self, cx: &mut Cx) {
        if self.0.pending.fetch_add(1, Ordering::AcqRel) == 0 {
            self.reference(cx, true);
        }
    }

    /// Ends a [`Poster::hold`], once its promise settles.
    pub(crate) fn release(&self, cx: &mut Cx) {
        if self.0.pending.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.reference(cx, false);
        }
    }

    fn reference(&self, cx: &mut Cx, alive: bool) {
        let function = self.0.function.lock();
        let Some(function) = &*function else { return };
        // SAFETY: `cx.env` is the function's environment, on its thread.
        unsafe {
            if alive {
                napi_sys::napi_ref_threadsafe_function(cx.env, function.0);
            } else {
                napi_sys::napi_unref_threadsafe_function(cx.env, function.0);
            }
        }
    }
}

/// Runs a posted job on the environment's thread, or drops it when the
/// function is torn down, which Node says with a null environment.
unsafe extern "C" fn call_js(env: napi_env, _function: napi_value, _context: *mut c_void, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` is a job that `post` handed Node, which it hands back
    // once.
    let job = unsafe { Box::from_raw(data.cast::<Job>()) };
    // A job is the module's own code; one that panics loses its result.
    let _ = mln_engine::exec::panic::catch(move || {
        if env.is_null() {
            drop(job);
            return;
        }
        let mut scope = ptr::null_mut();
        // SAFETY: Node calls `call_js` on `env`'s thread, within its loop.
        unsafe { napi_sys::napi_open_handle_scope(env, &raw mut scope) };
        // SAFETY: as above.
        let mut cx = unsafe { Cx::new(env) };
        job(&mut cx);
        // SAFETY: the scope opened above.
        unsafe { napi_sys::napi_close_handle_scope(env, scope) };
    });
}
