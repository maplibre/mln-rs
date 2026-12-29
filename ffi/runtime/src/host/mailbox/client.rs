//! A caller-driven test host. Replies may share a batch with earlier or later notices.

use std::ffi::c_void;
use std::sync::mpsc::{self, Receiver, Sender};

use super::*;
use crate::host::types::MLN_STATUS_OK;

pub(crate) struct Client {
    mailbox: u64,
    wake: Receiver<()>,
    notices: Vec<Notice>,
}

impl Client {
    pub(crate) fn new() -> Self {
        unsafe extern "C" fn wake(data: *mut c_void) {
            crate::host::export::catch_and_log(|| {
                // SAFETY: the registration owns this sender until release.
                let _ = unsafe { &*data.cast::<Sender<()>>() }.send(());
            });
        }

        unsafe extern "C" fn release(data: *mut c_void) {
            crate::host::export::catch_and_log(|| {
                // SAFETY: the last wake gives the boxed sender back once.
                drop(unsafe { Box::from_raw(data.cast::<Sender<()>>()) });
            });
        }

        let (tx, rx) = mpsc::channel();
        let registration = mln_wake {
            callback: Some(wake),
            user_data: Box::into_raw(Box::new(tx)).cast(),
            release_user_data: Some(release),
            queue: 0,
        };
        Self { mailbox: create(Some(&registration)).unwrap(), wake: rx, notices: Vec::new() }
    }

    fn drain(&mut self) -> Option<Envelope> {
        let (messages, bulk) = MAILBOXES.get(self.mailbox).unwrap().drain().unwrap();
        assert_eq!(bulk, b"");
        let mut reply = None;
        for message in messages {
            if message.correlation == 0 {
                self.notices.push(mln_rpc::decode_wire(&message.message).unwrap());
            } else {
                assert_eq!(message.correlation, 1);
                assert!(reply.replace(message).is_none());
            }
        }
        reply
    }

    pub(crate) fn command(&mut self, method: &str, handle: u64, input: &impl Wire) -> mln_status {
        // SAFETY: no native arguments.
        let status = unsafe { self.submit(method, handle, input, core::ptr::null()) };
        if status == MLN_STATUS_OK { self.wait() } else { status }
    }

    /// # Safety
    /// The host supplies live descriptors and holds the objects through detach.
    pub(crate) unsafe fn attach(
        &self,
        map: u64,
        target: *const crate::host::types::mln_render_target,
        device: u64,
        options: *const crate::host::types::mln_render_attach_options,
    ) -> mln_status {
        let graphics = crate::host::types::mln_render_input { target, options };
        // SAFETY: the caller lends both descriptors.
        unsafe { self.submit("attach_target", map, &device, &raw const graphics) }
    }

    #[cfg(any(target_os = "android", target_os = "linux"))]
    pub(crate) unsafe fn replace(&self, map: u64, target: *const crate::host::types::mln_render_target) -> mln_status {
        let graphics = crate::host::types::mln_render_input { target, options: core::ptr::null() };
        // SAFETY: the caller lends the target for submission.
        unsafe { self.submit("set_target", map, &(), &raw const graphics) }
    }

    unsafe fn submit(
        &self,
        method: &str,
        handle: u64,
        input: &impl Wire,
        graphics: *const crate::host::types::mln_render_input,
    ) -> mln_status {
        let opcode = api::ASYNC_METHODS.iter().find(|m| m.name == method).unwrap().opcode;
        let bytes = encode_wire(input).unwrap();
        let call = Call { opcode, handle, request: &bytes, payload: &[] };
        // SAFETY: the test lends the graphics descriptors for this call.
        unsafe { submit(call, graphics, self.mailbox, 1, core::ptr::null_mut()) }
            .map_or_else(|error| error.status(), |()| MLN_STATUS_OK)
    }

    pub(crate) fn status(mut self) -> mln_status {
        self.wait()
    }

    pub(crate) fn unused(mut self) {
        assert!(self.drain().is_none());
        assert!(self.wake.try_recv().is_err());
    }

    fn wait(&mut self) -> mln_status {
        loop {
            if let Some(reply) = self.drain() {
                return reply.status;
            }
            self.wake.recv().unwrap();
        }
    }

    pub(crate) fn notices(&mut self) -> Vec<Notice> {
        assert!(self.drain().is_none());
        core::mem::take(&mut self.notices)
    }

    pub(crate) fn wait_for(&mut self, notice: &Notice) {
        loop {
            assert!(self.drain().is_none());
            if self.notices.contains(notice) {
                return;
            }
            self.wake.recv().unwrap();
        }
    }

    #[cfg(any(has_metal, has_d3d12, has_vulkan, has_native_gl))]
    pub(crate) fn expect_notices(&mut self, expected: &[Notice]) {
        loop {
            assert!(self.drain().is_none());
            let notices = &mut self.notices;
            if notices.len() >= expected.len() {
                assert_eq!(notices.len(), expected.len(), "{notices:?}");
                for event in expected {
                    let index = notices
                        .iter()
                        .position(|n| n == event)
                        .unwrap_or_else(|| panic!("missing {event:?} in {notices:?}"));
                    notices.swap_remove(index);
                }
                return;
            }
            self.wake.recv().unwrap();
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        dispose(self.mailbox).unwrap();
    }
}
