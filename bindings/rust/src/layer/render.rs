//! A prepare call records mesh changes and draws in execution order. Resource
//! destructors can run anywhere in plugin code, so they share this thread's
//! pending work and commit it before a referenced handle becomes invalid.

use core::cell::Cell;

use mln_plugin::{Error, Result};
use mln_rpc::plugin::HostOp;
use mln_rpc::plugin::render::{RenderBatch, RenderOp};
use mln_wire::Wire;

use crate::convert::abi_err;
use crate::transport::{GuestReply, HostClient, ReplyBytes, ScratchBuf};

struct Pending {
    host: HostClient,
    batch: RenderBatch,
    failure: Option<Error>,
}

thread_local! {
    static PENDING: Cell<Option<Pending>> = const { Cell::new(None) };
}

struct Restore(Option<Pending>);

impl Drop for Restore {
    fn drop(&mut self) {
        PENDING.set(self.0.take());
    }
}

/// A host call can enter a different plugin callback on this thread. Its
/// draws and releases belong to its own host and handle scope.
#[must_use]
pub(crate) fn enter_callback() -> impl Drop {
    Restore(PENDING.take())
}

pub(super) fn prepare(host: HostClient, draw: impl FnOnce()) -> Result<GuestReply<RenderBatch>> {
    let _restore = Restore(PENDING.replace(Some(Pending::new(host))));
    draw();
    let pending = PENDING.take().ok_or_else(|| Error::invalid_state("missing prepare scope"))?;
    if let Some(error) = pending.failure {
        return Err(error);
    }
    let (reply, payload) = pending.batch.into_buffers();
    Ok(GuestReply {
        marker: core::marker::PhantomData,
        reply: ReplyBytes::Scratch(reply),
        payload: ReplyBytes::Scratch(payload),
    })
}

impl Pending {
    fn new(host: HostClient) -> Self {
        Self { host, batch: RenderBatch::default(), failure: None }
    }

    fn flush(&mut self) -> Result<()> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        if self.batch.is_empty() {
            return Ok(());
        }
        let (message, payload) = self.batch.buffers();
        let result = self.host.call_with(HostOp::RenderBatch, 0, message, payload, |_, _| Ok(()));
        self.batch.clear();
        if let Err(error) = &result {
            self.failure = Some(error.clone());
        }
        result
    }
}

pub(crate) fn flush() -> Result<()> {
    let Some(mut pending) = PENDING.take() else { return Ok(()) };
    let result = pending.flush();
    PENDING.set(Some(pending));
    result
}

pub(super) fn submit(host: HostClient, op: RenderOp, handle: u64, request: &[u8], blocks: &[&[u8]]) -> Result<()> {
    // Never hold a TLS borrow through a host call. Outside prepare (for
    // example, tile creation), resource changes complete synchronously.
    let active = PENDING.take();
    let immediate = active.is_none();
    let mut pending = active.unwrap_or_else(|| Pending::new(host));
    let result = pending
        .batch
        .push(op, handle, request, blocks)
        .map_err(abi_err)
        .and_then(|full| if immediate || full { pending.flush() } else { Ok(()) });
    if !immediate {
        PENDING.set(Some(pending));
    }
    result
}

pub(super) fn send(host: HostClient, op: RenderOp, handle: u64, req: &impl Wire, payload: &[u8]) -> Result<()> {
    let mut message = ScratchBuf::take();
    mln_rpc::encode_wire_into(req, message.vec_mut()).map_err(abi_err)?;
    submit(host, op, handle, &message, &[payload])
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use core::ffi::c_void;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use mln_rpc::plugin::ABI_VERSION;
    use mln_rpc::plugin::raw::{
        BufferView, Diagnostic, PluginHost, ReplyWriter, STATUS_NATIVE_ERROR, STATUS_OK, Status,
    };
    use mln_rpc::plugin::render::visit;

    use super::*;

    unsafe extern "C" fn record(
        context: *mut c_void,
        opcode: u32,
        _: u64,
        _: BufferView,
        _: BufferView,
        _: *const ReplyWriter,
        _: *mut Diagnostic,
    ) -> Status {
        catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: the test lends this log exclusively to synchronous callbacks.
            let calls = unsafe { &mut *context.cast::<Vec<u32>>() };
            calls.push(opcode);
            STATUS_OK
        }))
        .unwrap_or(STATUS_NATIVE_ERROR)
    }

    #[test]
    fn reentrant_callbacks_cannot_append_to_the_callers_draws() {
        let mut calls = Vec::<u32>::new();
        let raw = PluginHost {
            size: size_of::<PluginHost>() as u32,
            abi_version: ABI_VERSION,
            context: (&raw mut calls).cast(),
            call: Some(record),
        };
        // SAFETY: raw and calls outlive both synchronous callbacks.
        let host = unsafe { HostClient::from_raw(&raw const raw) }.unwrap();
        let reply = prepare(host, || {
            submit(host, RenderOp::Push, 1, b"first", &[]).unwrap();
            {
                let _callback = enter_callback();
                submit(host, RenderOp::Push, 2, b"inner", &[]).unwrap();
            }
            submit(host, RenderOp::Push, 1, b"last", &[]).unwrap();
        })
        .unwrap();
        assert_eq!(calls, [HostOp::RenderBatch.as_u32()]);
        let mut requests = Vec::new();
        visit::<mln_rpc::AbiError>(&reply.reply, &reply.payload, |command| {
            requests.push(command.request);
            Ok(())
        })
        .unwrap();
        assert_eq!(requests, [b"first".as_slice(), b"last"]);
    }

    #[test]
    fn releasing_a_mesh_commits_draws_before_the_release_and_keeps_later_draws_in_the_reply() {
        let mut calls = Vec::<u32>::new();
        let raw = PluginHost {
            size: size_of::<PluginHost>() as u32,
            abi_version: ABI_VERSION,
            context: (&raw mut calls).cast(),
            call: Some(record),
        };
        // SAFETY: raw and calls outlive the synchronous prepare callback.
        let host = unsafe { HostClient::from_raw(&raw const raw) }.unwrap();
        let reply = prepare(host, || {
            submit(host, RenderOp::Push, 1, b"first", &[]).unwrap();
            host.release_handle(mln_rpc::plugin::host::MeshRelease, 2);
            submit(host, RenderOp::Push, 1, b"last", &[]).unwrap();
        })
        .unwrap();
        assert_eq!(calls, [HostOp::RenderBatch.as_u32(), HostOp::MeshRelease.as_u32()]);
        let mut requests = Vec::new();
        visit::<mln_rpc::AbiError>(&reply.reply, &reply.payload, |command| {
            requests.push(command.request);
            Ok(())
        })
        .unwrap();
        assert_eq!(requests, [b"last"]);
    }
}
