//! `runtime.h`: the handle table of runtimes.

use mln_ffi_runtime::api::runtime::Runtime;

use crate::error::Error;
use crate::generated::types::mln_runtime;
use crate::handles::{self, CObject, HandleKind, HandleTable};

static RUNTIMES: HandleTable<Runtime> = HandleTable::new(HandleKind::Runtime);

impl CObject for Runtime {
    type Entry = Runtime;

    fn table() -> &'static HandleTable<Runtime> {
        &RUNTIMES
    }

    fn object(entry: &Runtime) -> Self {
        entry.clone()
    }

    fn adopt(runtime: Self) -> Runtime {
        runtime
    }
}

/// Releases `runtime` without waiting, as `mln_runtime_dispose()` does. A
/// runtime that was released or disposed already leaves nothing to do.
pub(crate) fn dispose(runtime: mln_runtime) -> Result<(), Error> {
    if let Some(object) = handles::retire::<Runtime>(runtime)? {
        object.dispose()?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use core::ffi::c_void;

    use super::*;
    use crate::exports::runtime::{mln_runtime_create, mln_runtime_release};
    use crate::generated::types::{MLN_STATUS_OK, mln_completion, mln_completion_result, mln_diagnostic, mln_status};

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

    #[test]
    fn network_mode_defaults_to_automatic_and_switches_cleanly() {
        use crate::exports::runtime::{mln_network_get_mode, mln_network_get_status, mln_network_set_mode};
        use crate::generated::types::{
            MLN_NETWORK_MODE_AUTOMATIC, MLN_NETWORK_MODE_OFFLINE, MLN_NETWORK_MODE_ONLINE, MLN_NETWORK_STATUS_OFFLINE,
            MLN_NETWORK_STATUS_ONLINE,
        };

        assert_eq!(mln_network_get_mode(), MLN_NETWORK_MODE_AUTOMATIC);
        assert_eq!(mln_network_get_status(), MLN_NETWORK_STATUS_ONLINE);

        // Creating and releasing a runtime in automatic mode starts and stops
        // the operating system's reachability monitor.
        let runtime = create();
        assert!(matches!(mln_network_get_status(), MLN_NETWORK_STATUS_ONLINE | MLN_NETWORK_STATUS_OFFLINE));
        release(runtime);

        for (mode, status) in [
            (MLN_NETWORK_MODE_OFFLINE, MLN_NETWORK_STATUS_OFFLINE),
            (MLN_NETWORK_MODE_ONLINE, MLN_NETWORK_STATUS_ONLINE),
        ] {
            // SAFETY: a null diagnostic.
            assert_eq!(unsafe { mln_network_set_mode(mode, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
            assert_eq!((mln_network_get_mode(), mln_network_get_status()), (mode, status));
        }
        // SAFETY: a null diagnostic.
        assert_eq!(unsafe { mln_network_set_mode(MLN_NETWORK_MODE_AUTOMATIC, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
    }
}
