//! A completion as the `GTask` of an `_async` and `_finish` pair, as `GIO`'s
//! asynchronous calls have it.
//!
//! [`start`] makes the call, which sends a command before it returns, and a
//! task on the caller's thread-default main context, with the caller's
//! `GCancellable`, `GAsyncReadyCallback` and user data. The library thread
//! that resolves the completion posts its result to that context
//! ([`dispatch`](super::dispatch)), whose thread returns it to the task,
//! which runs the callback there; the callback calls the `_finish`, which
//! takes the value from the task ([`finish`]). A library thread never holds
//! the last reference to the task, so the task, its source object and the
//! callback's data are released on the host's threads.
//!
//! A cancelled `GCancellable` returns `G_IO_ERROR_CANCELLED` at once: the
//! library's work goes on, and its value is dropped when it arrives.

use core::ptr::NonNull;
use std::sync::Arc;

use gio::prelude::*;
use glib::translate::{FromGlibPtrNone as _, IntoGlibPtr as _};
use mln_runtime::Completion;
use mln_style::error::Error;
use parking_lot::Mutex;

use super::dispatch::Context;

/// What tells an `_async`'s tasks from other tasks: its own address, as
/// `GIO`'s source tags have it.
pub(crate) type Tag = *const ();

/// A reference to a task, which only a host's thread drops.
struct Task(NonNull<gio::ffi::GTask>);

// SAFETY: a `GTask` is thread-safe to return from and to release; the module
// moves it to library threads only inside what it posts back to a host's
// thread, which drops it there.
unsafe impl Send for Task {}

impl Task {
    fn as_ptr(&self) -> *mut gio::ffi::GTask {
        self.0.as_ptr()
    }

    /// Returns `result` to the task: its value, which the task drops with
    /// its own release unless a `_finish` takes it, or its error.
    fn complete<T: Send + 'static>(self, result: Result<T, glib::Error>) {
        match result {
            // SAFETY: the task is live; the pointer and its destroy notify
            // are `T`'s box, which `finish` takes back as such.
            Ok(value) => unsafe {
                gio::ffi::g_task_return_pointer(
                    self.as_ptr(),
                    Box::into_raw(Box::new(value)).cast(),
                    Some(drop_boxed::<T>),
                );
            },
            // SAFETY: the task is live and takes the error.
            Err(error) => unsafe { gio::ffi::g_task_return_error(self.as_ptr(), error.into_glib_ptr()) },
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        // SAFETY: the reference is this one's own.
        unsafe { glib::gobject_ffi::g_object_unref(self.as_ptr().cast()) };
    }
}

/// Drops a task's value that no `_finish` took.
unsafe extern "C" fn drop_boxed<T>(value: glib::ffi::gpointer) {
    // SAFETY: `value` is the box that `Task::complete` gave the task.
    drop(unsafe { Box::from_raw(value.cast::<T>()) });
}

/// A task that waits for its completion, or its cancellation.
struct Pending {
    task: Option<Task>,
    /// The handler of the caller's `GCancellable`'s cancellation.
    cancelled: Option<(gio::Cancellable, gio::CancelledHandlerId)>,
}

/// Starts an `_async` call: makes `call`, and a task of `source`, which is
/// null for a free function, whose callback receives `call`'s completion,
/// or its error, on the caller's thread-default main context.
///
/// # Safety
///
/// `source` is null or a live `GObject`, `cancellable` null or a live
/// `GCancellable`, and `callback` and `user_data` a `GAsyncReadyCallback`
/// and its data, as `GIO`'s conventions have them.
pub(crate) unsafe fn start<T: Send + 'static>(
    source: *mut glib::gobject_ffi::GObject,
    cancellable: *mut gio::ffi::GCancellable,
    callback: gio::ffi::GAsyncReadyCallback,
    user_data: glib::ffi::gpointer,
    tag: Tag,
    call: impl FnOnce() -> Result<Completion<T>, Error>,
) {
    mln_ffi_runtime::logging::install();
    // SAFETY: as the caller vouches; the task is ours, and starts on the
    // thread-default context.
    let task = unsafe {
        let task = gio::ffi::g_task_new(source, cancellable, callback, user_data);
        gio::ffi::g_task_set_source_tag(task, tag.cast_mut().cast());
        NonNull::new(task).map(Task)
    };
    let Some(task) = task else { return };
    let started =
        mln_engine::exec::panic::catch(call).unwrap_or_else(|message| Err(mln_ffi_runtime::panicked(&message)));
    let completion = match started {
        Ok(completion) => completion,
        Err(error) => return task.complete::<T>(Err(super::to_glib(&error))),
    };
    let pending = Arc::new(Mutex::new(Pending { task: Some(task), cancelled: None }));
    if !cancellable.is_null() {
        // SAFETY: the caller vouches for the cancellable, of which this takes
        // a reference.
        let cancellable = unsafe { gio::Cancellable::from_glib_none(cancellable) };
        let cancelled = Arc::clone(&pending);
        // Runs at once when the cancellable is cancelled already.
        let handler = cancellable.connect_cancelled(move |_| {
            let task = cancelled.lock().task.take();
            if let Some(task) = task {
                // SAFETY: the task is live, and its cancellable cancelled.
                unsafe { gio::ffi::g_task_return_error_if_cancelled(task.as_ptr()) };
            }
        });
        if let Some(handler) = handler {
            pending.lock().cancelled = Some((cancellable, handler));
        }
    }
    let context = Context::current();
    completion.on_complete(move |result| {
        context.post(move || {
            let (task, cancelled) = {
                let mut pending = pending.lock();
                (pending.task.take(), pending.cancelled.take())
            };
            if let Some((cancellable, handler)) = cancelled {
                cancellable.disconnect_cancelled(handler);
            }
            if let Some(task) = task {
                task.complete(result.map_err(|error| super::to_glib(&error)));
            }
        });
    });
}

/// The value of `result`, the task of an `_async` of `source` whose tag is
/// `tag`, as its `_finish` takes it: the completion's value, its error, or
/// `G_IO_ERROR_CANCELLED` after a cancellation.
///
/// # Safety
///
/// `source` is null or a live `GObject`, and `result` null or a live
/// `GAsyncResult`.
pub(crate) unsafe fn finish<T: 'static>(
    source: *mut glib::gobject_ffi::GObject,
    result: *mut gio::ffi::GAsyncResult,
    tag: Tag,
) -> Result<T, glib::Error> {
    // SAFETY: as the caller vouches; a valid result is a task of `source`.
    let task = unsafe {
        let valid = !result.is_null() && gio::ffi::g_task_is_valid(result, source) != glib::ffi::GFALSE;
        let task = result.cast::<gio::ffi::GTask>();
        valid.then_some(task).filter(|&task| gio::ffi::g_task_get_source_tag(task).cast_const().cast() == tag)
    };
    let Some(task) = task else {
        return Err(super::to_glib(&Error::invalid_argument("result isn't the result of this call")));
    };
    let mut error = core::ptr::null_mut();
    // SAFETY: the task is live, and its pointer is the box of a `T` that
    // `Task::complete` gave it, which this takes.
    unsafe {
        let value = gio::ffi::g_task_propagate_pointer(task, &raw mut error);
        if !error.is_null() {
            return Err(glib::translate::from_glib_full(error));
        }
        if value.is_null() {
            return Err(super::to_glib(&Error::invalid_state("the call's result was taken already")));
        }
        Ok(*Box::from_raw(value.cast::<T>()))
    }
}
