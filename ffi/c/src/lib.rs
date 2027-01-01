//! Native C transport. The headers supply the signatures of the platform hooks.

#![expect(unsafe_code, reason = "C callers lend buffers and platform descriptors")]

mod binding_support;

use mln_rpc::Call;
use mln_runtime::host;
use mln_runtime::host::types::{
    MLN_C_VERSION, mln_buffer_view, mln_diagnostic, mln_render_input, mln_reply, mln_status,
};
#[doc(hidden)]
pub use mln_runtime::host::{ExtractedRegistry, extract_registry};

#[rustfmt::skip]
mod generated {
    #![allow(clippy::unreadable_literal, clippy::wildcard_imports, clippy::semicolon_if_nothing_returned, reason = "generated from the platform headers")]
    mod exports;
    pub(crate) mod signatures;
}

#[unsafe(no_mangle)]
extern "C" fn mln_c_version() -> u32 {
    MLN_C_VERSION
}

#[unsafe(no_mangle)]
extern "C" fn mln_rpc_compatibility_id() -> u64 {
    generated::signatures::COMPATIBILITY_ID
}

/// # Safety
/// The caller lends disjoint views, a zeroed or previously returned reply and
/// an optional writable diagnostic as defined in rpc.h.
#[unsafe(no_mangle)]
unsafe extern "C" fn mln_call_sync(
    opcode: u32,
    handle: u64,
    request: mln_buffer_view,
    payload: mln_buffer_view,
    reply: *mut mln_reply,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: the views and reply are live only for this call.
    unsafe {
        host::invoke(out_diagnostic, || {
            let request = host::bytes(request, "request")?;
            let payload = host::bytes(payload, "payload")?;
            host::dispatch(Call { opcode, handle, request, payload }, reply)
        })
    }
}

/// # Safety
/// The host lends the views, descriptors and output pointers for this call
/// and keeps accepted registrations alive as specified in rpc.h.
#[unsafe(no_mangle)]
unsafe extern "C" fn mln_call_async(
    opcode: u32,
    handle: u64,
    request: mln_buffer_view,
    payload: mln_buffer_view,
    graphics: *const mln_render_input,
    mailbox: u64,
    correlation: u64,
    out_handle: *mut u64,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // SAFETY: the caller supplies valid descriptors, views and outputs.
    unsafe {
        host::invoke(out_diagnostic, || {
            let request = host::bytes(request, "request")?;
            let payload = host::bytes(payload, "payload")?;
            host::submit(Call { opcode, handle, request, payload }, graphics, mailbox, correlation, out_handle)
        })
    }
}
