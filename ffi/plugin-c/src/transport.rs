//! Dual-target memory-isolated Plugin ABI transport (native function-pointer
//! table and `wasm32-unknown-unknown` linear-memory RPC).
//!
//! This module contains ZERO link-time `extern "C"` imports from
//! `libmaplibre_native_c`.

#[cfg(not(target_family = "wasm"))]
use core::ffi::c_void;
#[cfg(not(target_family = "wasm"))]
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(not(target_family = "wasm"))]
use mln_plugin::Error;
use mln_plugin::{GpuEnd, Result};
#[cfg(not(target_family = "wasm"))]
use mln_plugin_abi::raw::{self, Status};
use mln_plugin_abi::{GuestOp, HostOp, pod};
use mln_wire::Wire;

#[cfg(not(target_family = "wasm"))]
use crate::PluginRegistrar;
use crate::convert::abi_err;

pub(crate) type AfterGpuCallback = Box<dyn FnOnce(GpuEnd) + Send + 'static>;

static NEXT_GUEST_HANDLE: AtomicU64 = AtomicU64::new(1);

/// Allocates a process-wide unique non-zero guest object handle (`u64`).
#[must_use]
pub(crate) fn next_guest_handle() -> u64 {
    NEXT_GUEST_HANDLE.fetch_add(1, Ordering::Relaxed)
}

/// Reply `(reply, payload)` returned by a host RPC call.
#[derive(Clone, Debug, Default)]
pub(crate) struct HostReply {
    pub(crate) reply: Vec<u8>,
    pub(crate) payload: Vec<u8>,
}

/// Reply `(reply, payload)` returned by a guest callback handler.
#[derive(Clone, Debug, Default)]
pub(crate) struct GuestReply {
    pub(crate) reply: Vec<u8>,
    pub(crate) payload: Vec<u8>,
}

impl GuestReply {
    #[must_use]
    pub(crate) const fn empty() -> Self {
        Self { reply: Vec::new(), payload: Vec::new() }
    }

    #[must_use]
    pub(crate) const fn reply(reply: Vec<u8>) -> Self {
        Self { reply, payload: Vec::new() }
    }

    #[must_use]
    pub(crate) const fn payload(payload: Vec<u8>) -> Self {
        Self { reply: Vec::new(), payload }
    }
}

/// Trait implemented by guest registration handlers (layer, expression,
/// projection, style member, target router).
pub(crate) trait GuestRegistration: Send + Sync + 'static {
    fn invoke(&self, host: HostClient, op: GuestOp, handle: u64, request: &[u8], payload: &[u8]) -> Result<GuestReply>;
}

// ===========================================================================
// Native transport (`not(target_family = "wasm")`)
// ===========================================================================

#[cfg(not(target_family = "wasm"))]
mod imp {
    use core::cell::Cell;
    use core::ffi::c_void;
    use core::slice;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-c intentionally avoids parking_lot dependency")]
    use std::sync::{Arc, Mutex};

    use mln_plugin::{Error, Result};
    use mln_plugin_abi::pod::{self, GpuEndPod};
    use mln_plugin_abi::raw::{
        BufferView, Diagnostic, PluginHost, RegistrationCallbacks, ReplyWriter, STATUS_INVALID_ARGUMENT,
        STATUS_NATIVE_ERROR, STATUS_OK, STATUS_UNSUPPORTED, Status,
    };
    use mln_plugin_abi::{ABI_VERSION, GuestOp, HostOp};

    use super::{AfterGpuCallback, GuestRegistration, HostReply, next_guest_handle};
    use crate::PluginRegistrar;
    use crate::convert::{abi_err, gpu_end_from_pod, status_from_raw, status_to_raw};

    type NativeHostCallFn = unsafe extern "C" fn(
        host_context: *mut c_void,
        opcode: u32,
        handle: u64,
        request: BufferView,
        payload: BufferView,
        out_reply: *const ReplyWriter,
        out_diagnostic: *mut Diagnostic,
    ) -> Status;

    /// Copyable handle to the native host RPC dispatch table.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct HostClient {
        context: *mut c_void,
        call: NativeHostCallFn,
    }

    // SAFETY: `maplibre_plugin_abi.h` guarantees `host->context` and
    // `host->call` remain valid for the lifetime of every registration and are
    // safe to invoke from any thread permitted by the opcode.
    unsafe impl Send for HostClient {}
    unsafe impl Sync for HostClient {}

    thread_local! {
        static ACTIVE_HOST: Cell<Option<HostClient>> = const { Cell::new(None) };
    }

    struct HostScopeGuard {
        previous: Option<HostClient>,
    }

    impl HostScopeGuard {
        fn enter(host: HostClient) -> Self {
            let previous = ACTIVE_HOST.with(|slot| slot.replace(Some(host)));
            Self { previous }
        }
    }

    impl Drop for HostScopeGuard {
        fn drop(&mut self) {
            let prev = self.previous;
            ACTIVE_HOST.with(|slot| slot.set(prev));
        }
    }

    impl HostClient {
        /// Extracts a validated [`HostClient`] from a raw `mln_plugin_host` pointer.
        ///
        /// # Safety
        ///
        /// If non-null, `host` must point to a readable `mln_plugin_host` struct.
        pub(crate) unsafe fn from_raw(host: *const PluginHost) -> Result<Self> {
            if host.is_null() {
                return Err(Error::invalid_argument("mln_plugin_host pointer is null"));
            }
            // SAFETY: Caller guarantees `host` is readable.
            let raw_host = unsafe { *host };
            if (raw_host.size as usize) < size_of::<PluginHost>() {
                return Err(Error::invalid_argument("mln_plugin_host.size is too small"));
            }
            if raw_host.abi_version != ABI_VERSION {
                return Err(Error::unsupported(format!(
                    "unsupported Plugin ABI version {} (expected {ABI_VERSION})",
                    raw_host.abi_version
                )));
            }
            let Some(call) = raw_host.call else {
                return Err(Error::invalid_argument("mln_plugin_host.call is null"));
            };
            Ok(Self { context: raw_host.context, call })
        }

        #[must_use]
        pub(crate) fn current() -> Option<Self> {
            ACTIVE_HOST.with(Cell::get)
        }

        pub(crate) fn call_raw(self, op: HostOp, handle: u64, request: &[u8], payload: &[u8]) -> Result<HostReply> {
            let mut collected = HostReply::default();
            let writer =
                ReplyWriter { context: (&raw mut collected).cast::<c_void>(), write: Some(collect_reply_trampoline) };
            let mut diag = Diagnostic::new();
            // SAFETY: `self.context` and `self.call` are valid per `mln_plugin_host`
            // contract; `request`, `payload`, `writer`, and `diag` live through the call.
            let status = unsafe {
                (self.call)(
                    self.context,
                    op.as_u32(),
                    handle,
                    BufferView::from_slice(request),
                    BufferView::from_slice(payload),
                    &raw const writer,
                    &raw mut diag,
                )
            };
            check_diagnostic(status, &diag)?;
            Ok(collected)
        }

        pub(crate) fn register(self, op: HostOp, desc_json: &[u8], handler: Arc<dyn GuestRegistration>) -> Result<u64> {
            let boxed = Box::new(NativeReg { host: self, handler });
            let user_data = Box::into_raw(boxed).cast::<c_void>();
            let callbacks = RegistrationCallbacks {
                size: size_of::<RegistrationCallbacks>() as u32,
                flags: 0,
                invoke: Some(native_invoke_trampoline),
                user_data,
                release_user_data: Some(native_release_trampoline),
            };
            // SAFETY: `callbacks` is `#[repr(C)]` and read only for the duration of `call_raw`.
            let payload = unsafe {
                slice::from_raw_parts((&raw const callbacks).cast::<u8>(), size_of::<RegistrationCallbacks>())
            };
            let outcome = self.call_raw(op, 0, desc_json, payload);
            match outcome {
                Ok(res) => pod::decode_u64(&res.reply).map_err(abi_err),
                Err(err) => {
                    // SAFETY: Registration failed, so the host did not take ownership of `user_data`.
                    drop(unsafe { Box::from_raw(user_data.cast::<NativeReg>()) });
                    Err(err)
                }
            }
        }

        pub(crate) fn push_after_gpu(self, after_gpu_handle: u64, callback: AfterGpuCallback) -> Result<()> {
            let callback_id = next_guest_handle();
            let boxed = Box::new(NativeAfterGpu { host: self, callback: Mutex::new(Some(callback)) });
            let user_data = Box::into_raw(boxed).cast::<c_void>();
            let callbacks = RegistrationCallbacks {
                size: size_of::<RegistrationCallbacks>() as u32,
                flags: 0,
                invoke: Some(native_gpu_end_trampoline),
                user_data,
                release_user_data: Some(native_gpu_end_release),
            };
            let req = pod::encode_u64(callback_id);
            // SAFETY: `callbacks` is `#[repr(C)]` and read only for the duration of `call_raw`.
            let payload = unsafe {
                slice::from_raw_parts((&raw const callbacks).cast::<u8>(), size_of::<RegistrationCallbacks>())
            };
            let outcome = self.call_raw(HostOp::AfterGpuPush, after_gpu_handle, &req, payload);
            if let Err(err) = outcome {
                // SAFETY: Push failed, so the host did not take ownership of `user_data`.
                drop(unsafe { Box::from_raw(user_data.cast::<NativeAfterGpu>()) });
                return Err(err);
            }
            Ok(())
        }
    }

    struct NativeReg {
        host: HostClient,
        handler: Arc<dyn GuestRegistration>,
    }

    struct NativeAfterGpu {
        host: HostClient,
        #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-c intentionally avoids parking_lot dependency")]
        callback: Mutex<Option<AfterGpuCallback>>,
    }

    unsafe extern "C" fn collect_reply_trampoline(
        context: *mut c_void,
        reply: BufferView,
        payload: BufferView,
    ) -> Status {
        if context.is_null() {
            return STATUS_INVALID_ARGUMENT;
        }
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: `context` points to the stack `HostReply` in `call_raw`.
            let dst = unsafe { &mut *context.cast::<HostReply>() };
            dst.reply = buffer_view_to_slice(reply).to_vec();
            dst.payload = buffer_view_to_slice(payload).to_vec();
        }));
        if outcome.is_ok() { STATUS_OK } else { STATUS_NATIVE_ERROR }
    }

    unsafe extern "C" fn native_invoke_trampoline(
        plugin_data: *mut c_void,
        opcode: u32,
        handle: u64,
        request: BufferView,
        payload: BufferView,
        out_reply: *const ReplyWriter,
        out_diagnostic: *mut Diagnostic,
    ) -> Status {
        if plugin_data.is_null() {
            write_diagnostic(out_diagnostic, "plugin_data is null");
            return STATUS_INVALID_ARGUMENT;
        }
        let Some(op) = GuestOp::from_u32(opcode) else {
            return STATUS_UNSUPPORTED;
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: `plugin_data` points to a live `NativeReg` until `native_release_trampoline`.
            let reg = unsafe { &*plugin_data.cast::<NativeReg>() };
            let _guard = HostScopeGuard::enter(reg.host);
            let req_bytes = buffer_view_to_slice(request);
            let payload_bytes = buffer_view_to_slice(payload);
            reg.handler.invoke(reg.host, op, handle, req_bytes, payload_bytes)
        }));
        match outcome {
            Ok(Ok(reply)) => write_reply(out_reply, &reply.reply, &reply.payload),
            Ok(Err(err)) => {
                write_diagnostic(out_diagnostic, &err.message);
                status_to_raw(err.status)
            }
            Err(_) => {
                write_diagnostic(out_diagnostic, "panic inside plugin callback");
                STATUS_NATIVE_ERROR
            }
        }
    }

    unsafe extern "C" fn native_release_trampoline(user_data: *mut c_void) {
        if user_data.is_null() {
            return;
        }
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: `user_data` was allocated by `Box::into_raw(Box::new(NativeReg))`.
            drop(unsafe { Box::from_raw(user_data.cast::<NativeReg>()) });
        }));
    }

    unsafe extern "C" fn native_gpu_end_trampoline(
        plugin_data: *mut c_void,
        opcode: u32,
        _handle: u64,
        request: BufferView,
        _payload: BufferView,
        _out_reply: *const ReplyWriter,
        out_diagnostic: *mut Diagnostic,
    ) -> Status {
        if plugin_data.is_null() {
            return STATUS_INVALID_ARGUMENT;
        }
        if GuestOp::from_u32(opcode) != Some(GuestOp::GpuEnd) {
            return STATUS_UNSUPPORTED;
        }
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let end = GpuEndPod::from_bytes(buffer_view_to_slice(request)).map(gpu_end_from_pod).map_err(abi_err)?;
            // SAFETY: `plugin_data` points to `NativeAfterGpu` alive until `native_gpu_end_release`.
            let holder = unsafe { &*plugin_data.cast::<NativeAfterGpu>() };
            let _guard = HostScopeGuard::enter(holder.host);
            let cb = holder.callback.lock().ok().and_then(|mut g| g.take());
            if let Some(cb) = cb {
                cb(end);
            }
            Ok::<(), Error>(())
        }));
        match outcome {
            Ok(Ok(())) => STATUS_OK,
            Ok(Err(err)) => {
                write_diagnostic(out_diagnostic, &err.message);
                status_to_raw(err.status)
            }
            Err(_) => {
                write_diagnostic(out_diagnostic, "panic inside after-GPU callback");
                STATUS_NATIVE_ERROR
            }
        }
    }

    unsafe extern "C" fn native_gpu_end_release(user_data: *mut c_void) {
        if user_data.is_null() {
            return;
        }
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: `user_data` was allocated by `Box::into_raw(Box::new(NativeAfterGpu))`.
            drop(unsafe { Box::from_raw(user_data.cast::<NativeAfterGpu>()) });
        }));
    }

    /// Runs a native plugin entry function safely across FFI.
    ///
    /// # Safety
    ///
    /// `host`, `config`, and `out_diagnostic` must satisfy the
    /// `mln_plugin_entry_fn` contract from `maplibre_plugin_abi.h`.
    pub unsafe fn run_native_entry<F>(
        host: *const PluginHost,
        _user_data: *mut c_void,
        config: BufferView,
        out_diagnostic: *mut Diagnostic,
        register: F,
    ) -> Status
    where
        F: FnOnce(&mut PluginRegistrar<'_>) -> Result<()>,
    {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: Caller upholds `mln_plugin_entry_fn` contract.
            let client = unsafe { HostClient::from_raw(host) }?;
            let _guard = HostScopeGuard::enter(client);
            let config_bytes = buffer_view_to_slice(config);
            let mut registrar = PluginRegistrar::new(client, config_bytes);
            register(&mut registrar)
        }));
        match outcome {
            Ok(Ok(())) => STATUS_OK,
            Ok(Err(err)) => {
                write_diagnostic(out_diagnostic, &err.message);
                status_to_raw(err.status)
            }
            Err(_) => {
                write_diagnostic(out_diagnostic, "panic inside plugin entry point");
                STATUS_NATIVE_ERROR
            }
        }
    }

    fn write_reply(out_reply: *const ReplyWriter, reply: &[u8], payload: &[u8]) -> Status {
        if out_reply.is_null() {
            return STATUS_OK;
        }
        // SAFETY: Host provides a valid `ReplyWriter` for the duration of the invoke call.
        let writer = unsafe { *out_reply };
        let Some(write_fn) = writer.write else {
            return STATUS_OK;
        };
        // SAFETY: `reply` and `payload` stay valid until `write_fn` returns.
        unsafe { write_fn(writer.context, BufferView::from_slice(reply), BufferView::from_slice(payload)) }
    }

    fn buffer_view_to_slice<'a>(view: BufferView) -> &'a [u8] {
        if view.data.is_null() || view.size == 0 {
            &[]
        } else {
            // SAFETY: Host guarantees `view` points to `view.size` valid bytes for `'a`.
            unsafe { slice::from_raw_parts(view.data.cast::<u8>(), view.size) }
        }
    }

    fn check_diagnostic(status: Status, diag: &Diagnostic) -> Result<()> {
        if status == STATUS_OK {
            return Ok(());
        }
        // SAFETY: `diag.message` is NUL-terminated by `Diagnostic::new()` and host writes.
        let msg = unsafe { core::ffi::CStr::from_ptr(diag.message.as_ptr()) }.to_string_lossy().into_owned();
        Err(Error::new(status_from_raw(status), msg))
    }

    fn write_diagnostic(out: *mut Diagnostic, message: &str) {
        if out.is_null() {
            return;
        }
        // SAFETY: Host provides a writable `Diagnostic` when non-null.
        let diag = unsafe { &mut *out };
        let cap = diag.message.len().saturating_sub(1);
        let bytes = message.as_bytes();
        let len = bytes.len().min(cap);
        // SAFETY: `len < diag.message.len()`.
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), diag.message.as_mut_ptr().cast::<u8>(), len);
        }
        diag.message[len] = 0;
    }
}

// ===========================================================================
// WebAssembly transport (`target_family = "wasm"`)
// ===========================================================================

#[cfg(target_family = "wasm")]
mod imp {
    use core::alloc::Layout;
    use core::slice;
    #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-c intentionally avoids mln-rs-style dependency")]
    use std::collections::HashMap;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-c intentionally avoids parking_lot dependency")]
    use std::sync::{Arc, LazyLock, Mutex};

    use mln_plugin::{Error, Result};
    use mln_plugin_abi::pod::{self, GpuEndPod};
    use mln_plugin_abi::raw::{STATUS_NATIVE_ERROR, STATUS_OK, STATUS_UNSUPPORTED, Status, WasmOutput};
    use mln_plugin_abi::{ABI_VERSION, GuestOp, HostOp, WASM_BUFFER_ALIGN};

    use super::{AfterGpuCallback, GuestRegistration, HostReply, next_guest_handle};
    use crate::PluginRegistrar;
    use crate::convert::{abi_err, gpu_end_from_pod, status_from_raw, status_to_raw};

    #[link(wasm_import_module = "mln_plugin_host")]
    unsafe extern "C" {
        fn host_call(
            opcode: u32,
            handle: u64,
            req_ptr: u32,
            req_len: u32,
            payload_ptr: u32,
            payload_len: u32,
            out_meta_ptr: u32,
        ) -> i32;
    }

    #[derive(Default)]
    struct WasmState {
        #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-c intentionally avoids mln-rs-style dependency")]
        registrations: HashMap<u64, Arc<dyn GuestRegistration>>,
        #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-c intentionally avoids mln-rs-style dependency")]
        object_owners: HashMap<u64, Arc<dyn GuestRegistration>>,
        #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-c intentionally avoids mln-rs-style dependency")]
        after_gpu: HashMap<u64, AfterGpuCallback>,
    }

    #[expect(clippy::disallowed_types, reason = "mln-rs-plugin-c intentionally avoids parking_lot dependency")]
    static WASM_STATE: LazyLock<Mutex<WasmState>> = LazyLock::new(|| Mutex::new(WasmState::default()));

    /// Zero-sized handle to the WebAssembly `"mln_plugin_host".host_call` import.
    #[derive(Clone, Copy, Debug, Default)]
    pub(crate) struct HostClient;

    impl HostClient {
        #[must_use]
        #[expect(clippy::unnecessary_wraps, reason = "matches native HostClient::current signature")]
        pub(crate) const fn current() -> Option<Self> {
            Some(Self)
        }

        #[expect(clippy::unused_self, reason = "matches native HostClient::call_raw signature")]
        pub(crate) fn call_raw(self, op: HostOp, handle: u64, request: &[u8], payload: &[u8]) -> Result<HostReply> {
            let req_ptr = if request.is_empty() { 0 } else { request.as_ptr() as usize as u32 };
            let req_len =
                u32::try_from(request.len()).map_err(|_| Error::invalid_argument("request buffer exceeds u32::MAX"))?;
            let payload_ptr = if payload.is_empty() { 0 } else { payload.as_ptr() as usize as u32 };
            let payload_len =
                u32::try_from(payload.len()).map_err(|_| Error::invalid_argument("payload buffer exceeds u32::MAX"))?;

            let mut out = WasmOutput::default();
            // SAFETY: `host_call` reads `(req_ptr, req_len)` and `(payload_ptr, payload_len)`
            // and writes 24-byte `WasmOutput` into `&raw mut out`.
            let status = unsafe {
                host_call(
                    op.as_u32(),
                    handle,
                    req_ptr,
                    req_len,
                    payload_ptr,
                    payload_len,
                    (&raw mut out) as usize as u32,
                )
            };

            let reply = unsafe { take_wasm_bytes(out.reply_ptr, out.reply_len) };
            let payload = unsafe { take_wasm_bytes(out.payload_ptr, out.payload_len) };
            let diag_bytes = unsafe { take_wasm_bytes(out.diag_ptr, out.diag_len) };

            if status != STATUS_OK {
                let message = String::from_utf8_lossy(&diag_bytes).into_owned();
                return Err(Error::new(status_from_raw(status), message));
            }
            Ok(HostReply { reply, payload })
        }

        pub(crate) fn register(self, op: HostOp, desc_json: &[u8], handler: Arc<dyn GuestRegistration>) -> Result<u64> {
            let res = self.call_raw(op, 0, desc_json, &[])?;
            let registration_id = pod::decode_u64(&res.reply).map_err(abi_err)?;
            let mut state =
                WASM_STATE.lock().map_err(|_| Error::invalid_state("wasm plugin registration table poisoned"))?;
            state.registrations.insert(registration_id, handler);
            Ok(registration_id)
        }

        pub(crate) fn push_after_gpu(self, after_gpu_handle: u64, callback: AfterGpuCallback) -> Result<()> {
            let callback_id = next_guest_handle();
            {
                let mut state = WASM_STATE.lock().map_err(|_| Error::invalid_state("wasm plugin state poisoned"))?;
                state.after_gpu.insert(callback_id, callback);
            }
            let req = pod::encode_u64(callback_id);
            if let Err(err) = self.call_raw(HostOp::AfterGpuPush, after_gpu_handle, &req, &[]) {
                if let Ok(mut state) = WASM_STATE.lock() {
                    state.after_gpu.remove(&callback_id);
                }
                return Err(err);
            }
            Ok(())
        }
    }

    /// Allocates `size` bytes aligned to `align` in Wasm linear memory.
    #[must_use]
    pub fn wasm_alloc(size: u32, align: u32) -> u32 {
        if size == 0 {
            return 0;
        }
        let align = (align as usize).max(1);
        let Ok(layout) = Layout::from_size_align(size as usize, align) else {
            return 0;
        };
        // SAFETY: `size > 0` and `layout` is valid.
        let ptr = unsafe { std::alloc::alloc(layout) };
        ptr as usize as u32
    }

    /// Frees a buffer previously allocated by [`wasm_alloc`].
    ///
    /// # Safety
    ///
    /// `ptr`, `size`, and `align` must match a live allocation returned by [`wasm_alloc`].
    pub unsafe fn wasm_free(ptr: u32, size: u32, align: u32) {
        if ptr == 0 || size == 0 {
            return;
        }
        let align = (align as usize).max(1);
        let Ok(layout) = Layout::from_size_align(size as usize, align) else {
            return;
        };
        // SAFETY: Caller upholds matching `wasm_alloc` parameters.
        unsafe { std::alloc::dealloc(ptr as usize as *mut u8, layout) };
    }

    unsafe fn take_wasm_bytes(ptr: u32, len: u32) -> Vec<u8> {
        if ptr == 0 || len == 0 {
            return Vec::new();
        }
        // SAFETY: Host allocated `(ptr, len)` via `mln_plugin_alloc(len, 8)`.
        let bytes = unsafe { slice::from_raw_parts(ptr as usize as *const u8, len as usize) }.to_vec();
        // SAFETY: Matches host allocation alignment (`WASM_BUFFER_ALIGN = 8`).
        unsafe { wasm_free(ptr, len, WASM_BUFFER_ALIGN as u32) };
        bytes
    }

    fn alloc_wasm_output_bytes(bytes: &[u8]) -> (u32, u32) {
        if bytes.is_empty() {
            return (0, 0);
        }
        let Ok(len) = u32::try_from(bytes.len()) else {
            return (0, 0);
        };
        let ptr = wasm_alloc(len, WASM_BUFFER_ALIGN as u32);
        if ptr == 0 {
            return (0, 0);
        }
        // SAFETY: `ptr` is freshly allocated for `bytes.len()` bytes.
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as usize as *mut u8, bytes.len());
        }
        (ptr, len)
    }

    unsafe fn write_wasm_output(out_meta_ptr: u32, reply: &[u8], payload: &[u8], diag: &str) {
        if out_meta_ptr == 0 {
            return;
        }
        let (reply_ptr, reply_len) = alloc_wasm_output_bytes(reply);
        let (payload_ptr, payload_len) = alloc_wasm_output_bytes(payload);
        let (diag_ptr, diag_len) = alloc_wasm_output_bytes(diag.as_bytes());
        let out = WasmOutput { reply_ptr, reply_len, payload_ptr, payload_len, diag_ptr, diag_len };
        // SAFETY: Host provides a 24-byte writable `mln_plugin_wasm_output` at `out_meta_ptr`.
        unsafe { core::ptr::write_unaligned(out_meta_ptr as usize as *mut WasmOutput, out) };
    }

    /// Runs a WebAssembly plugin entry point (`mln_plugin_entry`).
    ///
    /// # Safety
    ///
    /// `config_ptr..config_ptr + config_len` and `out_meta_ptr` must satisfy
    /// the WebAssembly plugin ABI contract in `maplibre_plugin_abi.h`.
    pub unsafe fn run_wasm_entry<F>(
        abi_version: u32,
        config_ptr: u32,
        config_len: u32,
        out_meta_ptr: u32,
        register: F,
    ) -> Status
    where
        F: FnOnce(&mut PluginRegistrar<'_>) -> Result<()>,
    {
        if abi_version != ABI_VERSION {
            let msg = format!("unsupported Plugin ABI version {abi_version} (expected {ABI_VERSION})");
            // SAFETY: Host provides `out_meta_ptr` per Wasm ABI contract.
            unsafe { write_wasm_output(out_meta_ptr, &[], &[], &msg) };
            return STATUS_UNSUPPORTED;
        }
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let config = if config_ptr == 0 || config_len == 0 {
                &[]
            } else {
                // SAFETY: Host allocated `config_ptr` for `config_len` bytes.
                unsafe { slice::from_raw_parts(config_ptr as usize as *const u8, config_len as usize) }
            };
            let mut registrar = PluginRegistrar::new(HostClient, config);
            register(&mut registrar)
        }));
        match outcome {
            Ok(Ok(())) => STATUS_OK,
            Ok(Err(err)) => {
                // SAFETY: Host provides `out_meta_ptr`.
                unsafe { write_wasm_output(out_meta_ptr, &[], &[], &err.message) };
                status_to_raw(err.status)
            }
            Err(_) => {
                // SAFETY: Host provides `out_meta_ptr`.
                unsafe { write_wasm_output(out_meta_ptr, &[], &[], "panic inside plugin entry point") };
                STATUS_NATIVE_ERROR
            }
        }
    }

    /// Dispatches a WebAssembly host-to-guest invocation (`mln_plugin_invoke`).
    ///
    /// # Safety
    ///
    /// Pointer and length arguments must satisfy the WebAssembly plugin ABI
    /// contract in `maplibre_plugin_abi.h`.
    #[must_use]
    pub unsafe fn run_wasm_invoke(
        opcode: u32,
        handle: u64,
        req_ptr: u32,
        req_len: u32,
        payload_ptr: u32,
        payload_len: u32,
        out_meta_ptr: u32,
    ) -> Status {
        let Some(op) = GuestOp::from_u32(opcode) else {
            return STATUS_UNSUPPORTED;
        };
        let req = if req_ptr == 0 || req_len == 0 {
            &[]
        } else {
            // SAFETY: Host allocated `req_ptr` for `req_len` bytes.
            unsafe { slice::from_raw_parts(req_ptr as usize as *const u8, req_len as usize) }
        };
        let payload = if payload_ptr == 0 || payload_len == 0 {
            &[]
        } else {
            // SAFETY: Host allocated `payload_ptr` for `payload_len` bytes.
            unsafe { slice::from_raw_parts(payload_ptr as usize as *const u8, payload_len as usize) }
        };

        let outcome = catch_unwind(AssertUnwindSafe(|| dispatch_wasm_op(op, handle, req, payload)));
        match outcome {
            Ok(Ok(reply)) => {
                // SAFETY: Host provides `out_meta_ptr`.
                unsafe { write_wasm_output(out_meta_ptr, &reply.reply, &reply.payload, "") };
                STATUS_OK
            }
            Ok(Err(err)) => {
                // SAFETY: Host provides `out_meta_ptr`.
                unsafe { write_wasm_output(out_meta_ptr, &[], &[], &err.message) };
                status_to_raw(err.status)
            }
            Err(_) => {
                // SAFETY: Host provides `out_meta_ptr`.
                unsafe { write_wasm_output(out_meta_ptr, &[], &[], "panic inside plugin callback") };
                STATUS_NATIVE_ERROR
            }
        }
    }

    fn dispatch_wasm_op(op: GuestOp, handle: u64, req: &[u8], payload: &[u8]) -> Result<super::GuestReply> {
        match op {
            GuestOp::ReleaseRegistration => {
                let removed = WASM_STATE
                    .lock()
                    .map_err(|_| Error::invalid_state("wasm plugin state poisoned"))?
                    .registrations
                    .remove(&handle);
                drop(removed);
                Ok(super::GuestReply::empty())
            }
            GuestOp::GpuEnd => {
                let end = GpuEndPod::from_bytes(req).map(gpu_end_from_pod).map_err(abi_err)?;
                let cb = WASM_STATE
                    .lock()
                    .map_err(|_| Error::invalid_state("wasm plugin state poisoned"))?
                    .after_gpu
                    .remove(&handle);
                if let Some(cb) = cb {
                    cb(end);
                }
                Ok(super::GuestReply::empty())
            }
            GuestOp::LayerCreateInstance
            | GuestOp::LayerTileFadeNs
            | GuestOp::LayerBuildTileGeometry
            | GuestOp::LayerDecodeResource
            | GuestOp::LayerQueryRadius
            | GuestOp::ExprEval
            | GuestOp::ProjectionForward
            | GuestOp::ProjectionInverse
            | GuestOp::MemberParse
            | GuestOp::RouterRoute => {
                let reg = WASM_STATE
                    .lock()
                    .map_err(|_| Error::invalid_state("wasm plugin state poisoned"))?
                    .registrations
                    .get(&handle)
                    .cloned()
                    .ok_or_else(|| Error::invalid_argument(format!("unknown registration handle {handle}")))?;
                let reply = reg.invoke(HostClient, op, handle, req, payload)?;
                if matches!(op, GuestOp::LayerCreateInstance | GuestOp::MemberParse) {
                    let obj_handle = pod::decode_u64(&reply.reply).map_err(abi_err)?;
                    if obj_handle != 0 {
                        WASM_STATE
                            .lock()
                            .map_err(|_| Error::invalid_state("wasm plugin state poisoned"))?
                            .object_owners
                            .insert(obj_handle, reg);
                    }
                }
                Ok(reply)
            }
            GuestOp::LayerEvaluate
            | GuestOp::LayerUpdate
            | GuestOp::LayerCreateTileResources
            | GuestOp::LayerPrepare
            | GuestOp::LayerHit
            | GuestOp::LayerHitFrame
            | GuestOp::LayerLend => {
                let reg = WASM_STATE
                    .lock()
                    .map_err(|_| Error::invalid_state("wasm plugin state poisoned"))?
                    .object_owners
                    .get(&handle)
                    .cloned()
                    .ok_or_else(|| Error::invalid_argument(format!("unknown guest object handle {handle}")))?;
                let reply = reg.invoke(HostClient, op, handle, req, payload)?;
                if op == GuestOp::LayerCreateTileResources {
                    let res_handle = pod::decode_u64(&reply.reply).map_err(abi_err)?;
                    if res_handle != 0 {
                        WASM_STATE
                            .lock()
                            .map_err(|_| Error::invalid_state("wasm plugin state poisoned"))?
                            .object_owners
                            .insert(res_handle, reg);
                    }
                }
                Ok(reply)
            }
            GuestOp::LayerDestroyInstance | GuestOp::LayerDestroyTileResources | GuestOp::MemberDestroyValue => {
                let reg = WASM_STATE
                    .lock()
                    .map_err(|_| Error::invalid_state("wasm plugin state poisoned"))?
                    .object_owners
                    .remove(&handle);
                if let Some(reg) = reg {
                    reg.invoke(HostClient, op, handle, req, payload)?;
                }
                Ok(super::GuestReply::empty())
            }
        }
    }
}

pub(crate) use imp::HostClient;
#[cfg(not(target_family = "wasm"))]
pub use imp::run_native_entry;
#[cfg(target_family = "wasm")]
pub use imp::{run_wasm_entry, run_wasm_invoke, wasm_alloc, wasm_free};

// ---------------------------------------------------------------------------
// Shared typed HostClient RPC helpers
// ---------------------------------------------------------------------------

impl HostClient {
    pub(crate) fn call_wire<Req: Wire, Rep: Wire>(
        self,
        op: HostOp,
        handle: u64,
        req: &Req,
        payload: &[u8],
    ) -> Result<(Rep, Vec<u8>)> {
        let req_bytes = mln_plugin_abi::encode_wire(req).map_err(abi_err)?;
        let res = self.call_raw(op, handle, &req_bytes, payload)?;
        let decoded = mln_plugin_abi::decode_wire(&res.reply).map_err(abi_err)?;
        Ok((decoded, res.payload))
    }

    pub(crate) fn call_wire_no_req<Rep: Wire>(self, op: HostOp, handle: u64) -> Result<(Rep, Vec<u8>)> {
        let res = self.call_raw(op, handle, &[], &[])?;
        let decoded = mln_plugin_abi::decode_wire(&res.reply).map_err(abi_err)?;
        Ok((decoded, res.payload))
    }

    pub(crate) fn call_wire_no_reply<Req: Wire>(
        self,
        op: HostOp,
        handle: u64,
        req: &Req,
        payload: &[u8],
    ) -> Result<Vec<u8>> {
        let req_bytes = mln_plugin_abi::encode_wire(req).map_err(abi_err)?;
        let res = self.call_raw(op, handle, &req_bytes, payload)?;
        Ok(res.payload)
    }

    pub(crate) fn call_u64(self, op: HostOp, handle: u64, request: &[u8], payload: &[u8]) -> Result<u64> {
        let res = self.call_raw(op, handle, request, payload)?;
        pod::decode_u64(&res.reply).map_err(abi_err)
    }

    pub(crate) fn call_wire_u64<Req: Wire>(self, op: HostOp, handle: u64, req: &Req, payload: &[u8]) -> Result<u64> {
        let req_bytes = mln_plugin_abi::encode_wire(req).map_err(abi_err)?;
        self.call_u64(op, handle, &req_bytes, payload)
    }

    pub(crate) fn release_handle(self, op: HostOp, handle: u64) {
        if handle != 0 {
            let _ = self.call_raw(op, handle, &[], &[]);
        }
    }

    pub(crate) fn clock_now_ns(self) -> Result<i64> {
        let res = self.call_raw(HostOp::ClockNowNs, 0, &[], &[])?;
        pod::decode_i64(&res.reply).map_err(abi_err)
    }
}

/// Native `mln_plugin_entry_fn` trampoline invoking a Rust `FnOnce` passed in
/// `user_data` (as `*mut Option<F>`).
///
/// Useful for in-process `MLN_PLUGIN_MODULE_KIND_ENTRY_POINT` loading in native
/// hosts and integration tests without needing any global state.
///
/// # Safety
///
/// `user_data` must point to a valid `Option<F>` alive for the duration of this
/// synchronous call, and `host`, `config`, `out_diagnostic` must satisfy the
/// `mln_plugin_entry_fn` contract.
#[cfg(not(target_family = "wasm"))]
pub unsafe extern "C" fn entry_point_closure_trampoline<F>(
    host: *const raw::PluginHost,
    user_data: *mut c_void,
    config: raw::BufferView,
    out_diagnostic: *mut raw::Diagnostic,
) -> Status
where
    F: FnOnce(&mut PluginRegistrar<'_>) -> Result<()>,
{
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return Err(Error::invalid_argument("entry_point user_data is null"));
        }
        // SAFETY: Caller passes `&mut Option<F>` as `user_data`.
        let slot = unsafe { &mut *user_data.cast::<Option<F>>() };
        let Some(register) = slot.take() else {
            return Err(Error::invalid_state("entry_point closure already invoked"));
        };
        Ok(register)
    }));
    match outcome {
        Ok(Ok(register)) => {
            // SAFETY: Caller upholds `mln_plugin_entry_fn` contract.
            unsafe { run_native_entry(host, core::ptr::null_mut(), config, out_diagnostic, register) }
        }
        Ok(Err(err)) => {
            // SAFETY: `out_diagnostic` is optional writable diagnostic pointer.
            unsafe { run_native_entry(host, core::ptr::null_mut(), config, out_diagnostic, |_| Err(err)) }
        }
        Err(_) => {
            // SAFETY: `out_diagnostic` is optional writable diagnostic pointer.
            unsafe {
                run_native_entry(host, core::ptr::null_mut(), config, out_diagnostic, |_| {
                    Err(Error::native("panic unpacking entry_point closure"))
                })
            }
        }
    }
}
