//! `runtime.h`: runtimes, their event handlers, and what applies to every
//! runtime in the process, such as the network status.

use std::sync::Arc;

use ::mln_runtime::{MapId, RuntimeEvent};
use mln_engine::storage::network_status::Status;
use mln_ffi_runtime::api::runtime::Runtime;
use mln_style::hash::HashMap;
use parking_lot::Mutex;

use crate::abi;
use crate::callback::Registration;
use crate::completion::{self, Generations, PendingCompletion};
use crate::error::Error;
use crate::events::EventBatch;
use crate::generated::types::{
    MLN_NETWORK_STATUS_OFFLINE, MLN_NETWORK_STATUS_ONLINE, mln_completion, mln_diagnostic, mln_network_status,
    mln_runtime, mln_runtime_event_handler, mln_status,
};
use crate::handles::{self, CObject, HandleKind, HandleTable};

/// The handles of a runtime's maps, by the runtime layer's IDs, which its
/// events name. A map's entry goes once its release has delivered the map's
/// last events.
pub(crate) type MapHandles = Mutex<HashMap<MapId, u64>>;

/// A runtime's entry in the handle table: the runtime, and the handles of its
/// maps.
pub(crate) struct RuntimeObject {
    pub(crate) runtime: Runtime,
    pub(crate) maps: Arc<MapHandles>,
}

static RUNTIMES: HandleTable<RuntimeObject> = HandleTable::new(HandleKind::Runtime);

impl CObject for Runtime {
    type Entry = RuntimeObject;

    fn table() -> &'static HandleTable<RuntimeObject> {
        &RUNTIMES
    }

    fn object(entry: &RuntimeObject) -> Self {
        entry.runtime.clone()
    }

    fn adopt(runtime: Self) -> Result<RuntimeObject, Error> {
        Ok(RuntimeObject { runtime, maps: Arc::new(Mutex::new(HashMap::default())) })
    }
}

/// The runtime that `runtime` names.
pub(crate) fn resolve(runtime: mln_runtime) -> Result<Arc<RuntimeObject>, Error> {
    RUNTIMES.get(runtime)
}

/// Releases `runtime` without waiting, as `mln_runtime_dispose()` does.
pub(crate) fn dispose(runtime: mln_runtime) -> Result<(), Error> {
    handles::take::<Runtime>(runtime)?.dispose()?;
    Ok(())
}

/// Sends a runtime command's result to its optional completion.
pub(crate) fn complete_command(
    command: Result<::mln_runtime::Completion<()>, mln_style::error::Error>,
    pending: Option<PendingCompletion>,
) -> Result<(), Error> {
    let command = command?;
    completion::forward(command, pending.map(PendingCompletion::accept), |result| {
        (result.map_err(Error::from), Generations::default())
    });
    Ok(())
}

/// `mln_runtime_set_event_handler()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_runtime_set_event_handler(
    runtime: mln_runtime,
    handler: *const mln_runtime_event_handler,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let object = resolve(runtime)?;
        // SAFETY: the caller's contract.
        let handler = unsafe { abi::read_sized(handler) }?;
        let Some(callback) = handler.callback else {
            return Err(Error::invalid_argument("event handler requires a callback"));
        };
        let registration = Arc::new(Registration::new(
            "event handler",
            true,
            handler.user_data,
            handler.release_user_data,
            handler.queue,
        )?);
        // SAFETY: the caller's contract.
        let pending = unsafe { PendingCompletion::optional(completion) }?;
        let maps = Arc::clone(&object.maps);
        let delivery = Arc::clone(&registration);
        // The registration owns the user data from before the command goes
        // out, since the runtime may replace the handler, and drop it, before
        // this call returns.
        registration.accept();
        let command = object.runtime.inner().set_event_handler(move |events: &[RuntimeEvent]| {
            let batch = {
                let maps = maps.lock();
                EventBatch::new(events, runtime, |id| maps.get(&id).copied().unwrap_or(handles::NULL))
            };
            delivery.deliver(move |user_data| {
                batch.lend(|view| {
                    // SAFETY: the host's event callback, with its user data
                    // and a batch that stays valid until it returns.
                    unsafe { callback(user_data.get(), view) }
                });
            });
        });
        if command.is_err() {
            registration.revoke();
        }
        complete_command(command, pending)
    })
}

/// `mln_runtime_clear_event_handler()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_runtime_clear_event_handler(
    runtime: mln_runtime,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let object = resolve(runtime)?;
        // SAFETY: the caller's contract.
        let pending = unsafe { PendingCompletion::optional(completion) }?;
        complete_command(object.runtime.inner().clear_event_handler(), pending)
    })
}

/// `mln_runtime_set_maximum_ambient_cache_size()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_runtime_set_maximum_ambient_cache_size(
    runtime: mln_runtime,
    size: u64,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let object = resolve(runtime)?;
        // SAFETY: the caller's contract.
        let pending = unsafe { PendingCompletion::new(completion) }?;
        complete_command(object.runtime.inner().set_maximum_ambient_cache_size(size), Some(pending))
    })
}

/// `mln_network_get_status()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_network_get_status(
    out_status: *mut mln_network_status,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, non_null(out_status), {
        let status = match mln_ffi_runtime::network::status().get() {
            Status::Online => MLN_NETWORK_STATUS_ONLINE,
            Status::Offline => MLN_NETWORK_STATUS_OFFLINE,
        };
        // SAFETY: non-null, and the caller's contract.
        unsafe { out_status.write(status) };
        Ok(())
    })
}

/// `mln_network_set_status()`.
///
/// # Safety
///
/// `out_diagnostic` is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_network_set_status(
    status: mln_network_status,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        mln_ffi_runtime::network::status().set(match status {
            MLN_NETWORK_STATUS_ONLINE => Status::Online,
            MLN_NETWORK_STATUS_OFFLINE => Status::Offline,
            _ => return Err(Error::invalid_argument(format!("network status {status} names no status"))),
        });
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use core::ffi::c_void;

    use super::*;
    use crate::exports::runtime::{mln_runtime_create, mln_runtime_release};
    use crate::generated::types::{MLN_STATUS_OK, mln_completion_result};

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    /// A completion whose status a channel receives.
    pub(crate) struct Waiter {
        receiver: std::sync::mpsc::Receiver<mln_status>,
        pub(crate) descriptor: mln_completion,
    }

    unsafe extern "C" fn send_status(user_data: *mut c_void, result: *const mln_completion_result) {
        // SAFETY: the sender that `channel_completion` boxed, and the
        // library's result.
        let sender = unsafe { &*user_data.cast::<std::sync::mpsc::Sender<mln_status>>() };
        // SAFETY: as above.
        let _ = sender.send(unsafe { (*result).status });
    }

    unsafe extern "C" fn drop_sender<T>(user_data: *mut c_void) {
        // SAFETY: the sender that `channel_completion` boxed, released once.
        drop(unsafe { Box::from_raw(user_data.cast::<std::sync::mpsc::Sender<T>>()) });
    }

    /// A completion whose `callback` sends to the returned channel through a
    /// boxed `Sender<T>`, its user data. The library owns the sender until it
    /// releases the user data after its last call, so the callback's `send`
    /// can't outlive it. A sender on the test's stack could: once the
    /// message is in, the test may return and free the channel while `send`
    /// still wakes its receiver on the library's thread.
    pub(crate) fn channel_completion<T>(
        callback: unsafe extern "C" fn(*mut c_void, *const mln_completion_result),
    ) -> (mln_completion, std::sync::mpsc::Receiver<T>) {
        let (sender, receiver) = std::sync::mpsc::channel::<T>();
        let completion = mln_completion {
            size: size_of::<mln_completion>() as u32,
            callback: Some(callback),
            user_data: Box::into_raw(Box::new(sender)).cast(),
            release_user_data: Some(drop_sender::<T>),
            queue: 0,
        };
        (completion, receiver)
    }

    impl Waiter {
        pub(crate) fn new() -> Self {
            let (descriptor, receiver) = channel_completion(send_status);
            Waiter { receiver, descriptor }
        }

        pub(crate) fn status(self) -> mln_status {
            self.receiver.recv().expect("the completion ran")
        }

        /// Checks that the library neither ran the completion nor released
        /// its user data, which a failed call leaves with the caller, and
        /// frees the user data.
        pub(crate) fn unused(self) {
            assert_eq!(self.receiver.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
            // SAFETY: the sender that `new` boxed, which the library didn't
            // release.
            unsafe { drop_sender::<mln_status>(self.descriptor.user_data) };
        }
    }

    pub(crate) fn create() -> mln_runtime {
        let mut runtime = 0;
        // SAFETY: null options, a local out-handle and a null diagnostic.
        assert_eq!(unsafe { mln_runtime_create(core::ptr::null(), &raw mut runtime, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        runtime
    }

    pub(crate) fn release(runtime: mln_runtime) {
        let waiter = Waiter::new();
        // SAFETY: a local completion and a null diagnostic.
        assert_eq!(unsafe { mln_runtime_release(runtime, &raw const waiter.descriptor, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(waiter.status(), MLN_STATUS_OK);
    }
}
