//! Host implementation of the memory-isolated Plugin ABI
//! (`maplibre_plugin_abi.h` and `mln_plugin_abi`).
//!
//! Both native shared/static plugins (`LIBRARY_PATH`, `ENTRY_POINT`) and
//! separately compiled WebAssembly plugins (`WEB_MODULE`) cross a single
//! opcode-based RPC boundary with zero cross-memory raw pointers.

pub(crate) mod context;
pub(crate) mod dispatch;
pub(crate) mod expression;
pub(crate) mod extension;
pub(crate) mod layer;
pub(crate) mod loader;
pub(crate) mod program;
pub(crate) mod projection;
pub(crate) mod query;
pub(crate) mod resources;
pub(crate) mod web;

use core::cell::Cell;
#[cfg(not(target_family = "wasm"))]
use core::ffi::CStr;
use core::ffi::c_void;
use core::marker::PhantomData;
use core::mem::MaybeUninit;
use core::ops::Deref;
use std::any::Any;
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use mln_engine::MapMode;
use mln_engine::draw::{Pass, Passes, Texture};
use mln_engine::exec::sync::Mutex;
use mln_engine::layer::Router;
use mln_engine::tile::{OverscaledTileID, UnwrappedTileID};
use mln_gfx::projection_variant::ProjectionVariant;
use mln_plugin_abi::pod::{AlignmentPod, ProjectionVariantPod, RENDER_PASS_OPAQUE, RENDER_PASS_TRANSLUCENT};
use mln_plugin_abi::wire::{WireAlignment, WireColor, WireMapMode, WireProjectionVariant, WireTileId};
use mln_plugin_abi::{AbiError, GuestOp, raw};
use mln_style::color::Color;
use mln_style::crs::Crs;
use mln_style::error::ErrorKind;
use mln_style::expression::functions::DynamicOverload;
use mln_style::expression::{EvaluationContext, ValueConverter};
use mln_style::feature::GeometryCoordinate;
use mln_style::hash::HashMap;
use mln_style::layer::SourceKind;
use mln_style::member::{ErasedMember, Place};
use mln_style::property::value::PropertyValue;
use mln_style::tile_id::CanonicalTileID;
use mln_style::time::Instant;
use mln_style::types::TranslateAnchorType;

use crate::callback::UserData;
use crate::error::Error;
use crate::generated::types::{
    MLN_STATUS_ALREADY_EXISTS, MLN_STATUS_BUSY, MLN_STATUS_CANCELLED, MLN_STATUS_INVALID_ARGUMENT,
    MLN_STATUS_INVALID_STATE, MLN_STATUS_NOT_FOUND, MLN_STATUS_TARGET_LOST, MLN_STATUS_UNSUPPORTED,
    MLN_STATUS_WRONG_THREAD,
};
use crate::process_exit;

// ---------------------------------------------------------------------------
// Monotonic handle generator
// ---------------------------------------------------------------------------

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);
static NEXT_NATIVE_OWNER: AtomicUsize = AtomicUsize::new(1);

pub(crate) fn next_handle() -> u64 {
    NEXT_HANDLE.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn next_native_owner() -> usize {
    NEXT_NATIVE_OWNER.fetch_add(1, Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// Thread-local scratch buffer pool & zero-alloc RPC reply buffers
// ---------------------------------------------------------------------------

const MAX_RETAINED_SCRATCH: usize = 64 * 1024;

#[cfg(not(target_family = "wasm"))]
thread_local! {
    static SCRATCH_A: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
    static SCRATCH_B: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
}

#[cfg(target_family = "wasm")]
static SCRATCH_A: crate::export::WasmSync<Cell<Vec<u8>>> = crate::export::WasmSync(Cell::new(Vec::new()));
#[cfg(target_family = "wasm")]
static SCRATCH_B: crate::export::WasmSync<Cell<Vec<u8>>> = crate::export::WasmSync(Cell::new(Vec::new()));

/// Reusable thread-local byte buffer returned to TLS on drop.
///
/// Re-entrant safe: nested borrows take from the secondary slot or allocate a
/// fresh `Vec<u8>`, never panicking on aliasing.
pub(crate) struct ScratchBuf(Vec<u8>);

impl ScratchBuf {
    #[inline(never)]
    pub(crate) fn take() -> Self {
        #[cfg(not(target_family = "wasm"))]
        let mut buf = SCRATCH_A.with(Cell::take);
        #[cfg(target_family = "wasm")]
        let mut buf = SCRATCH_A.0.take();
        if buf.capacity() == 0 {
            #[cfg(not(target_family = "wasm"))]
            let alt = SCRATCH_B.with(Cell::take);
            #[cfg(target_family = "wasm")]
            let alt = SCRATCH_B.0.take();
            if alt.capacity() > 0 {
                buf = alt;
            }
        }
        buf.clear();
        Self(buf)
    }

    pub(crate) fn vec_mut(&mut self) -> &mut Vec<u8> {
        &mut self.0
    }
}

impl Deref for ScratchBuf {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for ScratchBuf {
    #[inline(never)]
    fn drop(&mut self) {
        let mut buf = core::mem::take(&mut self.0);
        if buf.capacity() == 0 || buf.capacity() > MAX_RETAINED_SCRATCH {
            return;
        }
        buf.clear();
        let swap_larger = |slot: &Cell<Vec<u8>>, incoming: Vec<u8>| {
            let prev = slot.take();
            if incoming.capacity() >= prev.capacity() {
                slot.set(incoming);
                prev
            } else {
                slot.set(prev);
                incoming
            }
        };
        #[cfg(not(target_family = "wasm"))]
        let displaced = SCRATCH_A.with(|slot| swap_larger(slot, buf));
        #[cfg(target_family = "wasm")]
        let displaced = swap_larger(&SCRATCH_A.0, buf);
        if displaced.capacity() > 0 {
            #[cfg(not(target_family = "wasm"))]
            let _ = SCRATCH_B.with(|slot| swap_larger(slot, displaced));
            #[cfg(target_family = "wasm")]
            let _ = swap_larger(&SCRATCH_B.0, displaced);
        }
    }
}

/// Reply byte buffer avoiding heap allocations on hot RPC paths.
#[derive(Default)]
pub(crate) enum ReplyBytes {
    #[default]
    Empty,
    #[cfg(not(target_family = "wasm"))]
    Inline {
        buf: [u8; 96],
        len: u8,
    },
    Scratch(ScratchBuf),
    Owned(Vec<u8>),
}

impl ReplyBytes {
    #[inline(never)]
    pub(crate) fn from_slice_inline(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            return Self::Empty;
        }
        #[cfg(not(target_family = "wasm"))]
        if bytes.len() <= 96 {
            let mut buf = [0u8; 96];
            buf[..bytes.len()].copy_from_slice(bytes);
            return Self::Inline { buf, len: bytes.len() as u8 };
        }
        let mut scratch = ScratchBuf::take();
        scratch.vec_mut().extend_from_slice(bytes);
        Self::Scratch(scratch)
    }

    pub(crate) fn as_slice(&self) -> &[u8] {
        match self {
            Self::Empty => &[],
            #[cfg(not(target_family = "wasm"))]
            Self::Inline { buf, len } => &buf[..usize::from(*len)],
            Self::Scratch(buf) => buf,
            Self::Owned(vec) => vec,
        }
    }
}

impl Deref for ReplyBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

/// Incoming transport and plugin instance identity for a guest-to-host RPC
/// call.
///
/// Unifies transport selection (so standalone WebAssembly guests can never
/// supply bytes decoded as host function pointers) with per-instance ownership
/// of persistent host handles (so one plugin instance cannot read, mutate,
/// clone, or release handles belonging to another plugin instance).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HandleOwner {
    Native(usize),
    #[cfg(target_family = "wasm")]
    Wasm(u32),
}

pub(crate) type CommitAction = Box<dyn FnOnce() -> Result<(), Error>>;

#[derive(Default)]
pub(crate) struct HostReply {
    pub(crate) reply: ReplyBytes,
    pub(crate) payload: ReplyBytes,
    /// Deferred ownership acceptance and registration commit executed only
    /// after the native reply writer succeeds. Always `None` on hot paths.
    pub(crate) on_commit: Option<CommitAction>,
}

impl HostReply {
    pub(crate) const fn empty() -> Self {
        Self { reply: ReplyBytes::Empty, payload: ReplyBytes::Empty, on_commit: None }
    }

    #[inline(never)]
    pub(crate) fn set_inline(&mut self, bytes: &[u8]) {
        self.reply = ReplyBytes::from_slice_inline(bytes);
    }

    #[inline(never)]
    pub(crate) fn set_u64_pod(&mut self, value: u64) {
        self.set_inline(&mln_plugin_abi::pod::encode_u64(value));
    }

    #[inline(never)]
    pub(crate) fn set_bool_wire(&mut self, value: bool) {
        self.set_inline(&[u8::from(value)]);
    }

    #[inline(never)]
    pub(crate) fn set_none_wire(&mut self) {
        self.set_inline(&[0]);
    }

    #[inline(never)]
    pub(crate) fn set_u32_wire(&mut self, value: u32) -> Result<(), Error> {
        self.set_wire(&mln_plugin_abi::wire::U32Reply { value })
    }

    #[expect(clippy::unnecessary_wraps, reason = "matches Result<(), Error> RPC handler returns")]
    #[inline(never)]
    pub(crate) fn set_f32_wire(&mut self, value: f32) -> Result<(), Error> {
        self.set_inline(&value.to_le_bytes());
        Ok(())
    }

    #[expect(clippy::unnecessary_wraps, reason = "matches Result<(), Error> RPC handler returns")]
    #[inline(never)]
    pub(crate) fn set_f64_wire(&mut self, value: f64) -> Result<(), Error> {
        self.set_inline(&value.to_le_bytes());
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn set_some_u64_wire(&mut self, value: u64) -> Result<(), Error> {
        self.set_wire(&Some(value))
    }

    #[inline(never)]
    pub(crate) fn set_payload(&mut self, bytes: Vec<u8>) {
        self.payload = ReplyBytes::Owned(bytes);
    }

    pub(crate) fn set_on_commit(&mut self, commit: impl FnOnce() -> Result<(), Error> + 'static) {
        self.on_commit = Some(Box::new(commit));
    }

    fn write_erased<T: mln_wire::Wire>(ptr: *const (), writer: &mut mln_wire::Writer<'_>) {
        // SAFETY: `ptr` points to a valid `T` borrowed across `wire_raw`.
        unsafe { &*ptr.cast::<T>() }.write(writer);
    }

    #[inline(never)]
    fn set_wire_raw(
        &mut self,
        ptr: *const (),
        write: fn(*const (), &mut mln_wire::Writer<'_>),
        payload: ReplyBytes,
    ) -> Result<(), Error> {
        let mut buf = ScratchBuf::take();
        let mut writer = mln_wire::Writer::from_vec(core::mem::take(buf.vec_mut()));
        write(ptr, &mut writer);
        match writer.finish() {
            Ok(bytes) => {
                *buf.vec_mut() = bytes;
                self.reply = ReplyBytes::Scratch(buf);
                self.payload = payload;
                Ok(())
            }
            Err(err) => Err(abi_error(AbiError::wire_encode(err))),
        }
    }

    pub(crate) fn set_wire<T: mln_wire::Wire>(&mut self, value: &T) -> Result<(), Error> {
        self.set_wire_raw(core::ptr::from_ref(value).cast(), Self::write_erased::<T>, ReplyBytes::Empty)
    }

    pub(crate) fn set_wire_with_payload<T: mln_wire::Wire>(
        &mut self,
        value: &T,
        payload: Vec<u8>,
    ) -> Result<(), Error> {
        self.set_wire_raw(core::ptr::from_ref(value).cast(), Self::write_erased::<T>, ReplyBytes::Owned(payload))
    }

    pub(crate) fn set_true_with_payload(&mut self, payload: ReplyBytes) {
        self.set_bool_wire(true);
        self.payload = payload;
    }
}

#[cfg(target_family = "wasm")]
#[derive(Default)]
pub(crate) struct GuestReply {
    pub(crate) reply: Vec<u8>,
    pub(crate) payload: Vec<u8>,
}

#[cfg_attr(
    not(target_family = "wasm"),
    expect(clippy::needless_pass_by_value, reason = "used directly as Result::map_err callback"),
    inline(never)
)]
#[cfg_attr(target_family = "wasm", inline)]
pub(crate) fn abi_error(err: AbiError) -> Error {
    #[cfg(target_family = "wasm")]
    let _ = err;
    crate::error::c_fmt!(InvalidArgument, "{err}")
}

#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
pub(crate) fn invalid_handle_native(kind: &str, handle: u64) -> Error {
    Error::invalid_argument(format!("invalid {kind} handle {handle}"))
}

macro_rules! invalid_handle {
    ($kind:expr, $handle:expr) => {{
        #[cfg(target_family = "wasm")]
        {
            let _ = ($kind, $handle);
            $crate::error::Error::kind(mln_style::error::ErrorKind::InvalidArgument)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            $crate::plugin_host::invalid_handle_native($kind, $handle)
        }
    }};
}
pub(crate) use invalid_handle;

#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
pub(crate) fn unknown_handle_native(kind: &str, handle: u64) -> Error {
    Error::invalid_argument(format!("unknown {kind} handle {handle}"))
}

macro_rules! unknown_handle {
    ($kind:expr, $handle:expr) => {{
        #[cfg(target_family = "wasm")]
        {
            let _ = ($kind, $handle);
            $crate::error::Error::kind(mln_style::error::ErrorKind::InvalidArgument)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            $crate::plugin_host::unknown_handle_native($kind, $handle)
        }
    }};
}
pub(crate) use unknown_handle;

#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
pub(crate) fn invalid_slot_type_native(scope: &str, slot: u32, kind: &str) -> Error {
    Error::invalid_argument(format!("{scope} slot {slot} is not a {kind} property"))
}

macro_rules! invalid_slot_type {
    ($scope:expr, $slot:expr, $kind:expr) => {{
        #[cfg(target_family = "wasm")]
        {
            let _ = ($scope, $slot, $kind);
            $crate::error::Error::kind(mln_style::error::ErrorKind::InvalidArgument)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            $crate::plugin_host::invalid_slot_type_native($scope, $slot, $kind)
        }
    }};
}
pub(crate) use invalid_slot_type;

#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
pub(crate) fn slot_out_of_range_native(scope: &str, slot: u32) -> Error {
    Error::invalid_argument(format!("{scope} slot {slot} out of range"))
}

macro_rules! slot_out_of_range {
    ($scope:expr, $slot:expr) => {{
        #[cfg(target_family = "wasm")]
        {
            let _ = ($scope, $slot);
            $crate::error::Error::kind(mln_style::error::ErrorKind::InvalidArgument)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            $crate::plugin_host::slot_out_of_range_native($scope, $slot)
        }
    }};
}
pub(crate) use slot_out_of_range;

#[cfg(not(target_family = "wasm"))]
pub(crate) fn status_to_error(status: raw::Status, message: String) -> Error {
    let kind = match status {
        MLN_STATUS_INVALID_ARGUMENT => ErrorKind::InvalidArgument,
        MLN_STATUS_INVALID_STATE => ErrorKind::InvalidState,
        MLN_STATUS_UNSUPPORTED => ErrorKind::Unsupported,
        MLN_STATUS_CANCELLED => ErrorKind::Cancelled,
        MLN_STATUS_BUSY => ErrorKind::Busy,
        MLN_STATUS_TARGET_LOST => ErrorKind::TargetLost,
        MLN_STATUS_NOT_FOUND => ErrorKind::NotFound,
        MLN_STATUS_ALREADY_EXISTS => ErrorKind::AlreadyExists,
        MLN_STATUS_WRONG_THREAD => return Error::wrong_thread(message),
        _ => ErrorKind::Failed,
    };
    Error::new(kind, message)
}

#[cfg(target_family = "wasm")]
#[inline(never)]
pub(crate) fn status_to_error(status: raw::Status) -> Error {
    let kind = match status {
        MLN_STATUS_INVALID_ARGUMENT => ErrorKind::InvalidArgument,
        MLN_STATUS_INVALID_STATE => ErrorKind::InvalidState,
        MLN_STATUS_UNSUPPORTED => ErrorKind::Unsupported,
        MLN_STATUS_CANCELLED => ErrorKind::Cancelled,
        MLN_STATUS_BUSY => ErrorKind::Busy,
        MLN_STATUS_TARGET_LOST => ErrorKind::TargetLost,
        MLN_STATUS_NOT_FOUND => ErrorKind::NotFound,
        MLN_STATUS_ALREADY_EXISTS => ErrorKind::AlreadyExists,
        MLN_STATUS_WRONG_THREAD => return Error::wrong_thread(""),
        _ => ErrorKind::Failed,
    };
    Error::kind(kind)
}

// ---------------------------------------------------------------------------
// Guest invocation target (Native function pointer vs Wasm bridge instance)
// ---------------------------------------------------------------------------

type NativeInvokeFn = unsafe extern "C" fn(
    *mut c_void,
    u32,
    u64,
    raw::BufferView,
    raw::BufferView,
    *const raw::ReplyWriter,
    *mut raw::Diagnostic,
) -> raw::Status;

pub(crate) enum GuestTarget {
    Native {
        invoke: NativeInvokeFn,
        user_data: UserData,
        release_user_data: raw::UserDataReleaseFn,
        accepted: AtomicBool,
    },
    #[cfg(target_family = "wasm")]
    Wasm {
        instance_id: u32,
        registration_id: u64,
        guard: Arc<web::WasmInstanceGuard>,
        accepted: AtomicBool,
        send_release: bool,
    },
}

type ReplyDecoder<'a> = &'a mut dyn FnMut(&[u8], &[u8]) -> Result<(), Error>;

impl GuestTarget {
    pub(crate) fn accept(&self) {
        match self {
            Self::Native { accepted, .. } => accepted.store(true, Ordering::Release),
            #[cfg(target_family = "wasm")]
            Self::Wasm { accepted, .. } => accepted.store(true, Ordering::Release),
        }
    }

    #[inline(never)]
    pub(crate) fn invoke_scoped_void(
        &self,
        scope: &CallScope,
        op: GuestOp,
        handle: u64,
        req: &[u8],
        payload: &[u8],
    ) -> Result<(), Error> {
        self.invoke_scoped_dyn(scope, op, handle, req, payload, &mut |_, _| Ok(()))
    }

    #[inline(never)]
    pub(crate) fn invoke_scoped_u64(
        &self,
        scope: &CallScope,
        op: GuestOp,
        handle: u64,
        req: &[u8],
        payload: &[u8],
    ) -> Result<u64, Error> {
        let mut val = 0u64;
        self.invoke_scoped_dyn(scope, op, handle, req, payload, &mut |reply, _| {
            if !reply.is_empty() {
                val = mln_plugin_abi::pod::decode_u64(reply).map_err(abi_error)?;
            }
            Ok(())
        })?;
        Ok(val)
    }

    /// Invokes the guest within an active [`CallScope`] entered specifically
    /// for this invocation, running `decode(reply, payload)` directly on the
    /// borrowed reply writer buffers (avoiding reply `Vec<u8>` copies on native).
    pub(crate) fn invoke_scoped_with<R, F>(
        &self,
        scope: &CallScope,
        op: GuestOp,
        handle: u64,
        req: &[u8],
        payload: &[u8],
        decode: F,
    ) -> Result<R, Error>
    where
        F: FnOnce(&[u8], &[u8]) -> Result<R, Error>,
    {
        let mut decode = Some(decode);
        let mut out: Option<Result<R, Error>> = None;
        self.invoke_scoped_dyn(scope, op, handle, req, payload, &mut |reply, payload| {
            if let Some(decode) = decode.take() {
                out = Some(decode(reply, payload));
            }
            Ok(())
        })?;
        out.unwrap_or_else(|| Err(crate::error::c_err!(Failed, "plugin callback produced no reply")))
    }

    #[inline(never)]
    fn invoke_scoped_dyn(
        &self,
        _scope: &CallScope,
        op: GuestOp,
        handle: u64,
        req: &[u8],
        payload: &[u8],
        decode: ReplyDecoder<'_>,
    ) -> Result<(), Error> {
        if process_exit::exiting() {
            return Err(crate::error::c_err!(InvalidState, "process is exiting"));
        }
        match self {
            Self::Native { invoke, user_data, .. } => {
                struct Slot<'a> {
                    decode: ReplyDecoder<'a>,
                    called: bool,
                    outcome: Result<(), Error>,
                }

                unsafe extern "C" fn capture(
                    context: *mut c_void,
                    reply: raw::BufferView,
                    payload: raw::BufferView,
                ) -> raw::Status {
                    let outcome = mln_engine::exec::panic::catch(|| -> Result<(), Error> {
                        if context.is_null() {
                            return Err(crate::error::c_err!(InvalidArgument, "reply writer context must not be null"));
                        }
                        // SAFETY: `context` points to the stack-allocated `Slot` in `invoke_scoped_dyn`.
                        let slot = unsafe { &mut *context.cast::<Slot<'_>>() };
                        let reply_bytes = if reply.size > 0 {
                            if reply.data.is_null() {
                                return Err(crate::error::c_err!(
                                    InvalidArgument,
                                    "reply data is null with nonzero size"
                                ));
                            }
                            // SAFETY: non-null with `reply.size` readable bytes.
                            unsafe { core::slice::from_raw_parts(reply.data.cast::<u8>(), reply.size) }
                        } else {
                            &[]
                        };
                        let payload_bytes = if payload.size > 0 {
                            if payload.data.is_null() {
                                return Err(crate::error::c_err!(
                                    InvalidArgument,
                                    "payload data is null with nonzero size"
                                ));
                            }
                            // SAFETY: non-null with `payload.size` readable bytes.
                            unsafe { core::slice::from_raw_parts(payload.data.cast::<u8>(), payload.size) }
                        } else {
                            &[]
                        };
                        if !slot.called {
                            slot.called = true;
                            slot.outcome = (slot.decode)(reply_bytes, payload_bytes);
                        }
                        Ok(())
                    });
                    match outcome {
                        Ok(Ok(())) => raw::STATUS_OK,
                        Ok(Err(err)) => err.status(),
                        Err(_) => raw::STATUS_NATIVE_ERROR,
                    }
                }

                let mut slot = Slot { decode, called: false, outcome: Ok(()) };
                let writer = raw::ReplyWriter { context: core::ptr::from_mut(&mut slot).cast(), write: Some(capture) };
                // Avoid zeroing the 4 KiB diagnostic buffer on every call: set
                // `size` and NUL-terminate `message[0]` so `CStr::from_ptr` is
                // valid even if a failing callee leaves `message` untouched.
                let mut diag = MaybeUninit::<raw::Diagnostic>::uninit();
                let diag_ptr = diag.as_mut_ptr();
                // SAFETY: `diag_ptr` points to writable `MaybeUninit<raw::Diagnostic>`.
                unsafe {
                    (&raw mut (*diag_ptr).size).write(size_of::<raw::Diagnostic>() as u32);
                    (&raw mut (*diag_ptr).message).cast::<core::ffi::c_char>().write(0);
                }
                // SAFETY: `req`, `payload`, `writer`, and `diag_ptr` stay alive across the synchronous call.
                let status = unsafe {
                    invoke(
                        user_data.get(),
                        op.as_u32(),
                        handle,
                        raw::BufferView::from_slice(req),
                        raw::BufferView::from_slice(payload),
                        &raw const writer,
                        diag_ptr,
                    )
                };
                if status == raw::STATUS_OK {
                    if slot.called { slot.outcome } else { (slot.decode)(&[], &[]) }
                } else {
                    #[cfg(target_family = "wasm")]
                    {
                        Err(status_to_error(status))
                    }
                    #[cfg(not(target_family = "wasm"))]
                    {
                        // SAFETY: `message[0]` was initialized to 0 and any callee diagnostic write is NUL-terminated.
                        let msg = unsafe { CStr::from_ptr((&raw const (*diag_ptr).message).cast()) }.to_string_lossy();
                        let msg = if msg.is_empty() {
                            format!("plugin callback {op:?} failed with status {status}")
                        } else {
                            msg.into_owned()
                        };
                        Err(status_to_error(status, msg))
                    }
                }
            }
            #[cfg(target_family = "wasm")]
            Self::Wasm { instance_id, guard, .. } => {
                let _guard = ActiveWasmGuard::push(Arc::clone(guard));
                let reply = web::invoke(*instance_id, op, handle, req, payload)?;
                decode(&reply.reply, &reply.payload)
            }
        }
    }

    /// Invokes a zero-handle guest callback inside a fresh empty [`CallScope`]
    /// frame so nested calls cannot resolve borrowed handles or registration
    /// state from an enclosing callback on the same thread.
    pub(crate) fn invoke_isolated_with<R, F>(
        &self,
        op: GuestOp,
        handle: u64,
        req: &[u8],
        payload: &[u8],
        decode: F,
    ) -> Result<R, Error>
    where
        F: FnOnce(&[u8], &[u8]) -> Result<R, Error>,
    {
        let scope = CallScope::enter();
        self.invoke_scoped_with(&scope, op, handle, req, payload, decode)
    }

    #[inline(never)]
    pub(crate) fn invoke_isolated_void(
        &self,
        op: GuestOp,
        handle: u64,
        req: &[u8],
        payload: &[u8],
    ) -> Result<(), Error> {
        let scope = CallScope::enter();
        self.invoke_scoped_void(&scope, op, handle, req, payload)
    }
}

impl Drop for GuestTarget {
    fn drop(&mut self) {
        if process_exit::exiting() {
            return;
        }
        match self {
            Self::Native { user_data, release_user_data, accepted, .. } => {
                if *accepted.get_mut()
                    && let Some(release) = *release_user_data
                {
                    crate::export::catch_and_log(|| {
                        let _scope = CallScope::enter();
                        // SAFETY: caller's contract: called once after all owners drop.
                        unsafe { release(user_data.get()) };
                    });
                }
            }
            #[cfg(target_family = "wasm")]
            Self::Wasm { instance_id, registration_id, guard, accepted, send_release } => {
                if *accepted.get_mut() && *send_release {
                    crate::export::catch_and_log(|| {
                        let _scope = CallScope::enter();
                        let _guard = ActiveWasmGuard::push(Arc::clone(guard));
                        let _ = web::invoke(*instance_id, GuestOp::ReleaseRegistration, *registration_id, &[], &[]);
                    });
                }
            }
        }
    }
}

/// Decodes a registration callback target according to the incoming
/// [`HandleOwner`]: `HandleOwner::Wasm` requires an empty payload and binds the
/// active Wasm instance, while `HandleOwner::Native` parses
/// `mln_plugin_registration_callbacks`.
pub(crate) fn parse_registration_target(
    owner: HandleOwner,
    payload: &[u8],
    registration_id: u64,
    send_release_on_wasm: bool,
) -> Result<Arc<GuestTarget>, Error> {
    match owner {
        #[cfg(target_family = "wasm")]
        HandleOwner::Wasm(owner_instance_id) => {
            if !payload.is_empty() {
                return Err(crate::error::c_err!(
                    InvalidArgument,
                    "WebAssembly plugin registration callbacks payload must be empty"
                ));
            }
            let guard = active_wasm_instance().ok_or_else(|| {
                crate::error::c_err!(
                    InvalidState,
                    "WebAssembly plugin registration outside an active WebAssembly plugin call"
                )
            })?;
            let instance_id = guard.instance_id();
            if instance_id != owner_instance_id {
                return Err(crate::error::c_err!(
                    InvalidState,
                    "WebAssembly plugin instance mismatch during registration"
                ));
            }
            Ok(Arc::new(GuestTarget::Wasm {
                instance_id,
                registration_id,
                guard,
                accepted: AtomicBool::new(false),
                send_release: send_release_on_wasm,
            }))
        }
        HandleOwner::Native(_) => {
            let _ = (registration_id, send_release_on_wasm);
            if payload.is_empty() {
                return Err(crate::error::c_err!(
                    InvalidArgument,
                    "native registration requires mln_plugin_registration_callbacks in payload"
                ));
            }
            let expected_size = size_of::<raw::RegistrationCallbacks>();
            if payload.len() < expected_size {
                return Err(crate::error::c_fmt!(
                    InvalidArgument,
                    "registration callbacks payload too small: got {}, expected at least {expected_size}",
                    payload.len()
                ));
            }
            let mut cb = MaybeUninit::<raw::RegistrationCallbacks>::uninit();
            // SAFETY: `payload.len() >= size_of::<RegistrationCallbacks>()`; unaligned byte copy.
            let cb = unsafe {
                core::ptr::copy_nonoverlapping(payload.as_ptr(), cb.as_mut_ptr().cast::<u8>(), expected_size);
                cb.assume_init()
            };
            if (cb.size as usize) < expected_size {
                return Err(crate::error::c_fmt!(
                    InvalidArgument,
                    "registration callbacks size {} is smaller than {expected_size}",
                    cb.size
                ));
            }
            if cb.flags != 0 {
                return Err(crate::error::c_fmt!(
                    InvalidArgument,
                    "registration callbacks flags must be 0, got {}",
                    cb.flags
                ));
            }
            let Some(invoke) = cb.invoke else {
                return Err(crate::error::c_err!(InvalidArgument, "registration callbacks invoke must not be null"));
            };
            Ok(Arc::new(GuestTarget::Native {
                invoke,
                user_data: UserData::new(cb.user_data),
                release_user_data: cb.release_user_data,
                accepted: AtomicBool::new(false),
            }))
        }
    }
}

// ---------------------------------------------------------------------------
// Per-load transactional staging (committed only after mln_plugin_entry returns OK)
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(crate) struct StagedLoad {
    layers: Vec<layer::StagedLayer>,
    expressions: Vec<(String, Vec<DynamicOverload>)>,
    projections: Vec<Crs>,
    members: Vec<Arc<dyn ErasedMember>>,
    routers: Vec<Arc<dyn Router>>,
    targets: Vec<Arc<GuestTarget>>,
}

impl StagedLoad {
    pub(crate) fn has_layer_type(&self, name: &str) -> bool {
        self.layers.iter().any(|l| l.name() == name)
    }

    pub(crate) fn has_function(&self, name: &str) -> bool {
        self.expressions.iter().any(|(n, _)| n == name)
    }

    pub(crate) fn has_projection(&self, name: &str) -> bool {
        self.projections.iter().any(|c| c.name == name)
    }

    pub(crate) fn has_member(&self, place: Place, name: &str) -> bool {
        self.members.iter().any(|m| m.place() == place && m.name() == name)
    }

    pub(crate) fn stage_layer(&mut self, staged_layer: layer::StagedLayer, target: Arc<GuestTarget>) {
        self.layers.push(staged_layer);
        self.targets.push(target);
    }

    pub(crate) fn stage_expression(&mut self, name: String, overloads: Vec<DynamicOverload>, target: Arc<GuestTarget>) {
        self.expressions.push((name, overloads));
        self.targets.push(target);
    }

    pub(crate) fn stage_projection(&mut self, crs: Crs, target: Arc<GuestTarget>) {
        self.projections.push(crs);
        self.targets.push(target);
    }

    pub(crate) fn stage_member(&mut self, member: Arc<dyn ErasedMember>, target: Arc<GuestTarget>) {
        self.members.push(member);
        self.targets.push(target);
    }

    pub(crate) fn stage_router(&mut self, router: Arc<dyn Router>, target: Arc<GuestTarget>) {
        self.routers.push(router);
        self.targets.push(target);
    }

    /// Commits all validated staged registrations into `builder` and appends
    /// their [`GuestTarget`]s to `keep_alive`.
    #[inline(never)]
    pub(crate) fn commit(
        self,
        builder: &mut mln_engine::RegistryBuilder,
        keep_alive: &mut Vec<Arc<dyn Any + Send + Sync>>,
    ) -> Result<(), Error> {
        let mut leaked_layers = Vec::with_capacity(self.layers.len());
        for staged_layer in self.layers {
            leaked_layers.push(staged_layer.leak()?);
        }
        for layer_type in leaked_layers {
            builder.add_dynamic_layer_type(layer_type).map_err(|e| crate::error::c_fmt!(InvalidArgument, "{e}"))?;
        }
        for (name, overloads) in self.expressions {
            builder.functions_mut().add_dynamic(&name, overloads).map_err(crate::registry::map_register_error)?;
        }
        for crs in self.projections {
            builder.add_projection(crs).map_err(crate::registry::map_register_error)?;
        }
        for member in self.members {
            builder.add_erased_member(member).map_err(|err| crate::error::c_fmt!(AlreadyExists, "{err}"))?;
        }
        for router in self.routers {
            builder.add_arc_router(router);
        }
        for target in self.targets {
            keep_alive.push(target);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Scoped thread-local call context (registration + borrowed handles)
// ---------------------------------------------------------------------------

pub(crate) struct RegistrationScope {
    pub(crate) builder: *const mln_engine::RegistryBuilder,
    pub(crate) staged: *mut StagedLoad,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BorrowedKind {
    EvaluatedLayer,
    EvaluateCx,
    UpdateCx,
    TileCx,
    PrepareCx,
    Frame,
    View,
    Tile,
    TileGeometry,
    Resources,
    Draws,
    TileBuildCx,
    TileGeometryBuilder,
    ResourceBuilder,
    HitCx,
    FrameQueryCx,
    ExprCompileCx,
    StyleView,
    Routes,
    AfterGpu,
}

#[cfg(not(target_family = "wasm"))]
impl BorrowedKind {
    const fn label(self) -> &'static str {
        match self {
            Self::EvaluatedLayer => "evaluated_layer",
            Self::EvaluateCx => "evaluate_cx",
            Self::UpdateCx => "update_cx",
            Self::TileCx => "tile_cx",
            Self::PrepareCx => "prepare_cx",
            Self::Frame => "frame",
            Self::View => "view",
            Self::Tile => "tile",
            Self::TileGeometry => "tile_geometry",
            Self::Resources => "resources",
            Self::Draws => "draws",
            Self::TileBuildCx => "tile_build_cx",
            Self::TileGeometryBuilder => "tile_geometry_builder",
            Self::ResourceBuilder => "resource_builder",
            Self::HitCx => "hit_cx",
            Self::FrameQueryCx => "frame_query_cx",
            Self::ExprCompileCx => "expr_compile_cx",
            Self::StyleView => "style_view",
            Self::Routes => "routes",
            Self::AfterGpu => "after_gpu",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BorrowedEntry {
    pub(crate) kind: BorrowedKind,
    pub(crate) ptr: *mut (),
}

impl BorrowedEntry {
    pub(crate) const fn const_ptr<T>(kind: BorrowedKind, ptr: *const T) -> Self {
        Self { kind, ptr: ptr.cast_mut().cast() }
    }

    pub(crate) const fn mut_ptr<T>(kind: BorrowedKind, ptr: *mut T) -> Self {
        Self { kind, ptr: ptr.cast() }
    }
}

struct CallStack {
    entries: Vec<(u64, BorrowedEntry)>,
    frame_bases: Vec<usize>,
    registrations: Vec<(usize, RegistrationScope)>,
}

impl CallStack {
    const fn new() -> Self {
        Self { entries: Vec::new(), frame_bases: Vec::new(), registrations: Vec::new() }
    }
}

#[cfg(not(target_family = "wasm"))]
thread_local! {
    static CALL_STACK: Mutex<CallStack> = const { Mutex::new(CallStack::new()) };
}

#[cfg(target_family = "wasm")]
static CALL_STACK: crate::export::WasmSync<Mutex<CallStack>> = crate::export::WasmSync(Mutex::new(CallStack::new()));

#[cfg(target_family = "wasm")]
static ACTIVE_WASM: Mutex<Vec<Arc<web::WasmInstanceGuard>>> = Mutex::new(Vec::new());

fn with_call_stack<R>(f: impl FnOnce(&mut CallStack) -> R) -> R {
    #[cfg(not(target_family = "wasm"))]
    {
        CALL_STACK.with(|stack| f(&mut stack.lock()))
    }
    #[cfg(target_family = "wasm")]
    {
        f(&mut CALL_STACK.0.lock())
    }
}

#[cfg(target_family = "wasm")]
pub(crate) struct ActiveWasmGuard {
    _not_send: PhantomData<*const ()>,
}

#[cfg(target_family = "wasm")]
impl ActiveWasmGuard {
    pub(crate) fn push(guard: Arc<web::WasmInstanceGuard>) -> Self {
        ACTIVE_WASM.lock().push(guard);
        Self { _not_send: PhantomData }
    }
}

#[cfg(target_family = "wasm")]
impl Drop for ActiveWasmGuard {
    fn drop(&mut self) {
        let _ = ACTIVE_WASM.lock().pop();
    }
}

#[cfg(target_family = "wasm")]
pub(crate) fn active_wasm_instance() -> Option<Arc<web::WasmInstanceGuard>> {
    ACTIVE_WASM.lock().last().cloned()
}

/// RAII scope pushing a call frame onto the current thread's flat stack and
/// truncating it unconditionally on drop so borrowed handles can never outlive
/// their synchronous callback.
pub(crate) struct CallScope {
    has_registration: bool,
    _not_send: PhantomData<*const ()>,
}

impl CallScope {
    #[inline(never)]
    pub(crate) fn enter() -> Self {
        with_call_stack(|stack| {
            let base = stack.entries.len();
            stack.frame_bases.push(base);
        });
        Self { has_registration: false, _not_send: PhantomData }
    }

    pub(crate) fn enter_registration(builder: &mln_engine::RegistryBuilder, staged: &mut StagedLoad) -> Self {
        with_call_stack(|stack| {
            let base = stack.entries.len();
            let depth = stack.frame_bases.len();
            stack.frame_bases.push(base);
            stack.registrations.push((
                depth,
                RegistrationScope { builder: core::ptr::from_ref(builder), staged: core::ptr::from_mut(staged) },
            ));
        });
        Self { has_registration: true, _not_send: PhantomData }
    }

    #[expect(clippy::unused_self, reason = "witnesses an active CallScope on the stack")]
    #[inline(never)]
    pub(crate) fn register(&self, entry: BorrowedEntry) -> u64 {
        let id = next_handle();
        with_call_stack(|stack| {
            stack.entries.push((id, entry));
        });
        id
    }
}

impl Drop for CallScope {
    #[inline(never)]
    fn drop(&mut self) {
        with_call_stack(|stack| {
            if let Some(base) = stack.frame_bases.pop() {
                stack.entries.truncate(base);
            }
            if self.has_registration {
                let _ = stack.registrations.pop();
            }
        });
    }
}

/// Inserts an additional borrowed handle into the currently active call frame
/// (for example when `HOST_OP_FRAME_INFO` returns a `view_handle`, or
/// `HOST_OP_PREPARE_CX_INFO` returns `tile_handles` / `resources_handle`).
#[inline(never)]
pub(crate) fn push_borrowed(entry: BorrowedEntry) -> Result<u64, Error> {
    let id = next_handle();
    let pushed = with_call_stack(|stack| {
        if stack.frame_bases.is_empty() {
            return false;
        }
        stack.entries.push((id, entry));
        true
    });
    if pushed { Ok(id) } else { Err(crate::error::c_err!(InvalidState, "no active plugin call scope")) }
}

#[inline(never)]
pub(crate) fn lookup_borrowed(handle: u64) -> Option<BorrowedEntry> {
    if handle == 0 {
        return None;
    }
    with_call_stack(|stack| {
        let &base = stack.frame_bases.last()?;
        stack.entries[base..].iter().rev().find(|&&(id, _)| id == handle).map(|&(_, entry)| entry)
    })
}

#[inline(never)]
pub(crate) fn borrow_ptr(handle: u64, expected: BorrowedKind) -> Result<*mut (), Error> {
    match lookup_borrowed(handle) {
        Some(entry) if entry.kind == expected => Ok(entry.ptr),
        _ => {
            #[cfg(target_family = "wasm")]
            {
                Err(Error::kind(ErrorKind::InvalidArgument))
            }
            #[cfg(not(target_family = "wasm"))]
            {
                Err(invalid_handle_native(expected.label(), handle))
            }
        }
    }
}

#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
fn wire_decode_failed(reader: &mln_wire::Reader<'_>, trailing: bool) -> Error {
    let msg = if trailing { "bytes after the end" } else { reader.error().as_str() };
    abi_error(AbiError::WireDecode(msg))
}

#[cfg(not(target_family = "wasm"))]
unsafe fn read_erased<T: mln_wire::Wire>(r: &mut mln_wire::Reader<'_>, out: *mut ()) -> bool {
    match T::read(r) {
        Some(v) => {
            // SAFETY: `out` points to an uninitialized `MaybeUninit<T>`.
            unsafe { out.cast::<T>().write(v) };
            true
        }
        None => false,
    }
}

#[cfg(not(target_family = "wasm"))]
unsafe fn drop_erased<T>(out: *mut ()) {
    // SAFETY: `out` holds an initialized `T` written by `read_erased::<T>`.
    unsafe { core::ptr::drop_in_place(out.cast::<T>()) };
}

#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn decode_req_raw(
    bytes: &[u8],
    out: *mut (),
    read: unsafe fn(&mut mln_wire::Reader<'_>, *mut ()) -> bool,
    drop_val: unsafe fn(*mut ()),
) -> Result<(), Error> {
    let mut reader = mln_wire::Reader::new(bytes);
    // SAFETY: `out` points to uninitialized `MaybeUninit<T>` matching `read` and `drop_val`.
    let ok = unsafe { read(&mut reader, out) };
    if ok && reader.rest().is_empty() {
        return Ok(());
    }
    if ok {
        // SAFETY: `read` returned `true`, so `out` holds an initialized `T`.
        unsafe { drop_val(out) };
    }
    Err(wire_decode_failed(&reader, ok))
}

#[inline]
pub(crate) fn decode_req<T: mln_wire::Wire>(bytes: &[u8]) -> Result<T, Error> {
    #[cfg(target_family = "wasm")]
    {
        let mut reader = mln_wire::Reader::new(bytes);
        match T::read(&mut reader) {
            Some(v) if reader.rest().is_empty() => Ok(v),
            _ => Err(Error::kind(ErrorKind::InvalidArgument)),
        }
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let mut slot = MaybeUninit::<T>::uninit();
        decode_req_raw(bytes, slot.as_mut_ptr().cast(), read_erased::<T>, drop_erased::<T>)?;
        // SAFETY: `decode_req_raw` returns `Ok(())` only after `read_erased::<T>` initialized `slot`.
        Ok(unsafe { slot.assume_init() })
    }
}

#[cfg(not(target_family = "wasm"))]
#[cold]
#[inline(never)]
pub(crate) fn join_invalid_arg_native(parts: &[&str]) -> Error {
    let mut msg = String::with_capacity(parts.iter().map(|p| p.len()).sum());
    for part in parts {
        msg.push_str(part);
    }
    Error::invalid_argument(msg)
}

macro_rules! join_invalid_arg {
    ($parts:expr) => {{
        #[cfg(target_family = "wasm")]
        {
            if false {
                let _ = $parts;
            }
            $crate::error::Error::kind(mln_style::error::ErrorKind::InvalidArgument)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            $crate::plugin_host::join_invalid_arg_native($parts)
        }
    }};
}
pub(crate) use join_invalid_arg;

#[inline(never)]
pub(crate) fn decode_u32_req(req: &[u8]) -> Result<u32, Error> {
    let mln_plugin_abi::wire::U32Req { value } = decode_req(req)?;
    Ok(value)
}

#[inline(never)]
pub(crate) fn decode_name_req(req: &[u8]) -> Result<String, Error> {
    let mln_plugin_abi::wire::NameReq { name } = decode_req(req)?;
    Ok(name)
}

#[inline(never)]
pub(crate) fn decode_handle_req(req: &[u8]) -> Result<u64, Error> {
    let mln_plugin_abi::wire::HandleReq { handle } = decode_req(req)?;
    Ok(handle)
}

#[inline(never)]
pub(crate) fn decode_tile_id_req(req: &[u8]) -> Result<WireTileId, Error> {
    decode_req(req)
}

#[inline(never)]
fn current_registration() -> Result<(*const mln_engine::RegistryBuilder, *mut StagedLoad), Error> {
    let scope = with_call_stack(|stack| {
        let current_len = stack.frame_bases.len();
        let (depth, r) = stack.registrations.last()?;
        (*depth + 1 == current_len).then_some((r.builder, r.staged))
    });
    scope.ok_or_else(|| {
        crate::error::c_err!(InvalidState, "registration opcodes are only valid inside mln_plugin_entry")
    })
}

pub(crate) fn with_registration<R>(
    f: impl FnOnce(&mln_engine::RegistryBuilder, &mut StagedLoad) -> Result<R, Error>,
) -> Result<R, Error> {
    let (builder_ptr, staged_ptr) = current_registration()?;
    // SAFETY: `CallScope::enter_registration` keeps both references alive on the
    // stack across the synchronous `mln_plugin_entry` call on this thread.
    let (builder, staged) = unsafe { (&*builder_ptr, &mut *staged_ptr) };
    f(builder, staged)
}

// ---------------------------------------------------------------------------
// Global (Send + Sync) and render-thread (!Send) owned handle tables
// ---------------------------------------------------------------------------

/// Type-erased owned heap allocation without `dyn Any` vtables or downcast
/// checks: each typed wrapper only ever stores pointers of its single `T`.
pub(crate) struct RawBox {
    ptr: *mut (),
    drop_fn: unsafe fn(*mut ()),
}

unsafe fn drop_boxed<T>(ptr: *mut ()) {
    // SAFETY: `ptr` was produced by `Box::<T>::into_raw`.
    unsafe { drop(Box::from_raw(ptr.cast::<T>())) };
}

impl RawBox {
    fn new<T: 'static>(value: T) -> Self {
        Self { ptr: Box::into_raw(Box::new(value)).cast(), drop_fn: drop_boxed::<T> }
    }
}

impl Drop for RawBox {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` was created by `Box::<T>::into_raw` matching `self.drop_fn`.
        unsafe { (self.drop_fn)(self.ptr) };
    }
}

struct RawOwnedMap {
    entries: HashMap<u64, (HandleOwner, u8, RawBox)>,
}

impl RawOwnedMap {
    fn new() -> Self {
        Self { entries: HashMap::default() }
    }

    #[inline(never)]
    fn insert(&mut self, owner: HandleOwner, id: u64, kind: u8, value: RawBox) {
        self.entries.insert(id, (owner, kind, value));
    }

    #[inline(never)]
    fn get(&self, owner: HandleOwner, id: u64, kind: u8) -> Option<*const ()> {
        let (entry_owner, entry_kind, value) = self.entries.get(&id)?;
        (*entry_owner == owner && *entry_kind == kind).then_some(value.ptr.cast_const())
    }

    #[inline(never)]
    fn get_mut(&mut self, owner: HandleOwner, id: u64, kind: u8) -> Option<*mut ()> {
        let (entry_owner, entry_kind, value) = self.entries.get_mut(&id)?;
        (*entry_owner == owner && *entry_kind == kind).then_some(value.ptr)
    }

    #[inline(never)]
    fn remove(&mut self, owner: HandleOwner, id: u64, kind: u8) -> Option<RawBox> {
        if self
            .entries
            .get(&id)
            .is_some_and(|(entry_owner, entry_kind, _)| *entry_owner == owner && *entry_kind == kind)
        {
            self.entries.remove(&id).map(|(_, _, value)| value)
        } else {
            None
        }
    }

    #[cfg(any(target_family = "wasm", test))]
    #[inline(never)]
    fn drain_owner(&mut self, owner: HandleOwner) -> Vec<RawBox> {
        let mut keys = Vec::new();
        for (&k, (o, _, _)) in &self.entries {
            if *o == owner {
                keys.push(k);
            }
        }
        let mut drained = Vec::with_capacity(keys.len());
        for k in keys {
            if let Some((_, _, value)) = self.entries.remove(&k) {
                drained.push(value);
            }
        }
        drained
    }

    #[cfg(test)]
    fn contains_key(&self, id: u64, kind: u8) -> bool {
        self.entries.get(&id).is_some_and(|(_, entry_kind, _)| *entry_kind == kind)
    }
}

/// Discriminator for entries in [`GlobalHandleTables`].
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlobalHandleKind {
    Program = 0,
    LoadedResource = 1,
    WeakResource = 2,
    CompiledExpr = 3,
    AfterGpu = 4,
}

/// Discriminator for entries in [`RenderHandleTables`].
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RenderHandleKind {
    VertexBuffer = 0,
    IndexBuffer = 1,
    Texture = 2,
    Target = 3,
    PaintAttributes = 4,
    Mesh = 5,
    GroundHeights = 6,
}

/// Removes and drops all persistent host handles owned by `owner` across both
/// global and render-thread handle tables, always dropping values outside the
/// table locks to avoid reentrancy deadlocks.
#[cfg(any(target_family = "wasm", test))]
pub(crate) fn drain_owner_handles(owner: HandleOwner) {
    let drained = GLOBAL_HANDLES.lock().inner.drain_owner(owner);
    drop(drained);

    let render_drained = with_render_handles(|tables| tables.inner.drain_owner(owner));
    drop(render_drained);
}

pub(crate) struct GlobalHandleTables {
    inner: RawOwnedMap,
}

// SAFETY: Every `RawBox` inserted into `GlobalHandleTables` via `insert` holds
// a `T: Send + 'static`.
unsafe impl Send for GlobalHandleTables {}

impl GlobalHandleTables {
    fn new() -> Self {
        Self { inner: RawOwnedMap::new() }
    }

    pub(crate) fn insert<T: Send + 'static>(&mut self, owner: HandleOwner, id: u64, kind: GlobalHandleKind, value: T) {
        self.inner.insert(owner, id, kind as u8, RawBox::new(value));
    }

    pub(crate) fn get<T: Send + 'static>(&self, owner: HandleOwner, id: u64, kind: GlobalHandleKind) -> Option<&T> {
        // SAFETY: entries tagged with `kind` are always inserted as `T`.
        self.inner.get(owner, id, kind as u8).map(|ptr| unsafe { &*ptr.cast::<T>() })
    }

    pub(crate) fn remove(&mut self, owner: HandleOwner, id: u64, kind: GlobalHandleKind) -> Option<RawBox> {
        self.inner.remove(owner, id, kind as u8)
    }

    #[cfg(test)]
    pub(crate) fn contains_key(&self, id: u64, kind: GlobalHandleKind) -> bool {
        self.inner.contains_key(id, kind as u8)
    }
}

#[cfg(target_family = "wasm")]
pub(crate) struct WasmLazyLock<T> {
    cell: core::cell::UnsafeCell<Option<T>>,
    init: fn() -> T,
}

#[cfg(target_family = "wasm")]
// SAFETY: `wasm32-unknown-unknown` is single-threaded.
unsafe impl<T> Sync for WasmLazyLock<T> {}

#[cfg(target_family = "wasm")]
impl<T> WasmLazyLock<T> {
    pub(crate) const fn new(init: fn() -> T) -> Self {
        Self { cell: core::cell::UnsafeCell::new(None), init }
    }
}

#[cfg(target_family = "wasm")]
impl<T> Deref for WasmLazyLock<T> {
    type Target = T;

    #[inline(never)]
    fn deref(&self) -> &T {
        // SAFETY: `wasm32-unknown-unknown` is single-threaded and initializers
        // do not re-enter their own static.
        let slot = unsafe { &mut *self.cell.get() };
        slot.get_or_insert_with(self.init)
    }
}

#[cfg(not(target_family = "wasm"))]
pub(crate) static GLOBAL_HANDLES: LazyLock<Mutex<GlobalHandleTables>> =
    LazyLock::new(|| Mutex::new(GlobalHandleTables::new()));

#[cfg(target_family = "wasm")]
pub(crate) static GLOBAL_HANDLES: WasmLazyLock<Mutex<GlobalHandleTables>> =
    WasmLazyLock::new(|| Mutex::new(GlobalHandleTables::new()));

pub(crate) struct RenderHandleTables {
    inner: RawOwnedMap,
}

impl RenderHandleTables {
    fn new() -> Self {
        Self { inner: RawOwnedMap::new() }
    }

    pub(crate) fn get<T: 'static>(&self, owner: HandleOwner, id: u64, kind: RenderHandleKind) -> Option<&T> {
        // SAFETY: entries tagged with `kind` are always inserted as `T`.
        self.inner.get(owner, id, kind as u8).map(|ptr| unsafe { &*ptr.cast::<T>() })
    }

    pub(crate) fn get_mut<T: 'static>(
        &mut self,
        owner: HandleOwner,
        id: u64,
        kind: RenderHandleKind,
    ) -> Option<&mut T> {
        // SAFETY: entries tagged with `kind` are always inserted as `T`.
        self.inner.get_mut(owner, id, kind as u8).map(|ptr| unsafe { &mut *ptr.cast::<T>() })
    }

    pub(crate) fn remove(&mut self, owner: HandleOwner, id: u64, kind: RenderHandleKind) -> Option<RawBox> {
        self.inner.remove(owner, id, kind as u8)
    }

    #[cfg(test)]
    pub(crate) fn contains_key(&self, id: u64, kind: RenderHandleKind) -> bool {
        self.inner.contains_key(id, kind as u8)
    }
}

#[cfg(not(all(target_family = "wasm", not(target_feature = "atomics"))))]
thread_local! {
    static RENDER_HANDLES: Mutex<Option<RenderHandleTables>> = const { Mutex::new(None) };
}

#[cfg(not(all(target_family = "wasm", not(target_feature = "atomics"))))]
#[inline(never)]
fn with_render_handles_dyn(f: &mut dyn FnMut(&mut RenderHandleTables)) {
    RENDER_HANDLES.with(|cell| {
        let mut guard = cell.lock();
        let tables = guard.get_or_insert_with(RenderHandleTables::new);
        f(tables);
    });
}

#[cfg(not(all(target_family = "wasm", not(target_feature = "atomics"))))]
pub(crate) fn with_render_handles<R>(f: impl FnOnce(&mut RenderHandleTables) -> R) -> R {
    let mut f = Some(f);
    let mut out = MaybeUninit::<R>::uninit();
    let mut written = false;
    with_render_handles_dyn(&mut |tables| {
        if let Some(call) = f.take() {
            out.write(call(tables));
            written = true;
        }
    });
    debug_assert!(written);
    // SAFETY: `with_render_handles_dyn` invokes the closure unconditionally once.
    unsafe { out.assume_init() }
}

/// On single-threaded `wasm32`, render handles live on the sole thread, so a
/// lazy-initialized mutex avoids monomorphizing closure adapters at every site.
#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
static RENDER_HANDLES: WasmLazyLock<Mutex<RenderHandleTables>> =
    WasmLazyLock::new(|| Mutex::new(RenderHandleTables::new()));

#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
#[inline]
pub(crate) fn with_render_handles<R>(f: impl FnOnce(&mut RenderHandleTables) -> R) -> R {
    f(&mut RENDER_HANDLES.lock())
}

#[inline(never)]
pub(crate) fn release_global_handle(owner: HandleOwner, handle: u64, kind: GlobalHandleKind) {
    if handle != 0 {
        let removed = GLOBAL_HANDLES.lock().remove(owner, handle, kind);
        drop(removed);
    }
}

#[inline(never)]
pub(crate) fn release_render_handle(owner: HandleOwner, handle: u64, kind: RenderHandleKind) {
    if handle != 0 {
        let removed = with_render_handles(|tables| tables.remove(owner, handle, kind));
        drop(removed);
    }
}

#[inline(never)]
fn insert_global_raw(owner: HandleOwner, kind: GlobalHandleKind, value: RawBox, out: &mut HostReply) {
    let id = next_handle();
    GLOBAL_HANDLES.lock().inner.insert(owner, id, kind as u8, value);
    out.set_u64_pod(id);
}

pub(crate) fn insert_global_reply<T: Send + 'static>(
    owner: HandleOwner,
    kind: GlobalHandleKind,
    value: T,
    out: &mut HostReply,
) {
    insert_global_raw(owner, kind, RawBox::new(value), out);
}

#[inline(never)]
fn insert_render_raw(owner: HandleOwner, kind: RenderHandleKind, value: RawBox) -> u64 {
    let id = next_handle();
    with_render_handles(|tables| tables.inner.insert(owner, id, kind as u8, value));
    id
}

pub(crate) fn insert_render<T: 'static>(owner: HandleOwner, kind: RenderHandleKind, value: T) -> u64 {
    insert_render_raw(owner, kind, RawBox::new(value))
}

pub(crate) fn insert_render_reply<T: 'static>(
    owner: HandleOwner,
    kind: RenderHandleKind,
    value: T,
    out: &mut HostReply,
) {
    let id = insert_render_raw(owner, kind, RawBox::new(value));
    out.set_u64_pod(id);
}

pub(crate) fn insert_render_some_reply<T: 'static>(
    owner: HandleOwner,
    kind: RenderHandleKind,
    value: T,
    out: &mut HostReply,
) -> Result<(), Error> {
    let id = insert_render_raw(owner, kind, RawBox::new(value));
    out.set_some_u64_wire(id)
}

#[inline(never)]
pub(crate) fn insert_texture_reply(
    owner: HandleOwner,
    tex: Texture,
    optional: bool,
    out: &mut HostReply,
) -> Result<(), Error> {
    let tex_id = tex.id();
    let handle = insert_render_raw(owner, RenderHandleKind::Texture, RawBox::new(tex));
    let info = mln_plugin_abi::wire::TextureInfoReply { handle, id: tex_id };
    if optional { out.set_wire(&Some(info)) } else { out.set_wire(&info) }
}

/// Evaluates a style property value against an already-constructed context.
pub(crate) fn eval_pv<T: Clone + ValueConverter>(
    pv: &PropertyValue<T>,
    context: &EvaluationContext<'_>,
    default: T,
) -> T {
    match pv {
        PropertyValue::Undefined => default,
        PropertyValue::Constant(value) => value.clone(),
        PropertyValue::Expression(expr) => expr.evaluate(context, default),
    }
}

#[cold]
#[inline(never)]
pub(crate) fn mismatched_layout_slot(slot: u32) -> Error {
    crate::error::c_fmt!(InvalidArgument, "layout slot {slot} has mismatched property type")
}

#[inline(never)]
pub(crate) fn eval_layout_property(
    prop: &mln_style::layer::dynamic::DynamicPropertyValue,
    default: &mln_style::layer::dynamic::DynamicDefault,
    slot: u32,
    kind: mln_plugin_abi::wire::LayoutValueKind,
    eval_cx: &EvaluationContext<'_>,
) -> Result<mln_plugin_abi::wire::PropertyValueReply, Error> {
    use mln_plugin_abi::wire::{LayoutValueKind, PropertyValueReply, WireLatLng, WireVec2};
    use mln_style::layer::dynamic::{DynamicDefault, DynamicPropertyValue};

    Ok(match (kind, prop, default) {
        (LayoutValueKind::F32, DynamicPropertyValue::Float(pv), DynamicDefault::Float(d)) => {
            PropertyValueReply::F32(eval_pv(pv, eval_cx, *d))
        }
        (LayoutValueKind::Bool, DynamicPropertyValue::Bool(pv), DynamicDefault::Bool(d)) => {
            PropertyValueReply::Bool(eval_pv(pv, eval_cx, *d))
        }
        (LayoutValueKind::Color, DynamicPropertyValue::Color(pv), DynamicDefault::Color(d)) => {
            PropertyValueReply::Color(from_color(eval_pv(pv, eval_cx, *d)))
        }
        (LayoutValueKind::Vec2, DynamicPropertyValue::Vec2(pv), DynamicDefault::Vec2(d)) => {
            let [x, y] = eval_pv(pv, eval_cx, *d);
            PropertyValueReply::Vec2(WireVec2 { x, y })
        }
        (LayoutValueKind::LatLng, DynamicPropertyValue::LatLng(pv), DynamicDefault::LatLng(d)) => {
            let ll = eval_pv(pv, eval_cx, *d);
            PropertyValueReply::LatLng(WireLatLng { latitude: ll.latitude(), longitude: ll.longitude() })
        }
        (LayoutValueKind::RotationDegrees, DynamicPropertyValue::Rotation(pv), DynamicDefault::Rotation(d)) => {
            PropertyValueReply::F32(eval_pv(pv, eval_cx, *d).angle() as f32)
        }
        (LayoutValueKind::String, DynamicPropertyValue::String(pv), DynamicDefault::String(d)) => {
            PropertyValueReply::String(eval_pv(pv, eval_cx, (*d).to_owned()))
        }
        (LayoutValueKind::Enum, DynamicPropertyValue::Enum(pv), DynamicDefault::Enum { variants, default }) => {
            let fallback = variants.get(*default as usize).copied().unwrap_or_default();
            let val = eval_pv(pv, eval_cx, fallback.to_owned());
            let idx = variants.iter().position(|v| *v == val.as_str()).map_or(*default, |i| i as u32);
            PropertyValueReply::Enum(idx)
        }
        (LayoutValueKind::Enum, _, _) => return Err(invalid_slot_type!("layout", slot, "enum")),
        _ => return Err(mismatched_layout_slot(slot)),
    })
}

#[inline(never)]
pub(crate) fn append_coords_i16(coords: &[GeometryCoordinate], buf: &mut Vec<u8>) {
    buf.reserve(coords.len() * 4);
    for p in coords {
        buf.extend_from_slice(&p.x.to_le_bytes());
        buf.extend_from_slice(&p.y.to_le_bytes());
    }
}

// ---------------------------------------------------------------------------
// Shared conversion helpers
// ---------------------------------------------------------------------------

pub(crate) fn instant_to_ns(instant: Instant) -> i64 {
    mln_style::time::instant_to_ns(instant)
}

#[inline(never)]
fn canonical_tile_id(z: u32, x: u32, y: u32) -> Result<CanonicalTileID, Error> {
    if z > 32 {
        return Err(crate::error::c_fmt!(InvalidArgument, "tile_id.canonical_z {z} exceeds maximum 32"));
    }
    let extent = 1u64 << z;
    if u64::from(x) >= extent || u64::from(y) >= extent {
        return Err(crate::error::c_fmt!(
            InvalidArgument,
            "tile_id coordinates ({x}, {y}) out of range for canonical_z {z}"
        ));
    }
    Ok(CanonicalTileID::new(z as u8, x, y))
}

#[inline(never)]
pub(crate) fn overscaled_tile_id(id: WireTileId) -> Result<OverscaledTileID, Error> {
    let canonical = canonical_tile_id(id.canonical_z, id.canonical_x, id.canonical_y)?;
    let overscaled_z = u8::try_from(id.overscaled_z)
        .map_err(|_| crate::error::c_err!(InvalidArgument, "tile_id.overscaled_z out of range"))?;
    if overscaled_z < canonical.z {
        return Err(crate::error::c_fmt!(
            InvalidArgument,
            "tile_id.overscaled_z {overscaled_z} must be >= canonical_z {}",
            canonical.z
        ));
    }
    let wrap =
        i16::try_from(id.wrap).map_err(|_| crate::error::c_err!(InvalidArgument, "tile_id.wrap out of range"))?;
    Ok(OverscaledTileID::new(overscaled_z, wrap, canonical))
}

#[inline(never)]
pub(crate) fn unwrapped_tile_id(id: WireTileId) -> Result<UnwrappedTileID, Error> {
    let canonical = canonical_tile_id(id.canonical_z, id.canonical_x, id.canonical_y)?;
    let wrap =
        i16::try_from(id.wrap).map_err(|_| crate::error::c_err!(InvalidArgument, "tile_id.wrap out of range"))?;
    Ok(UnwrappedTileID::with_wrap(wrap, canonical))
}

pub(crate) fn from_overscaled_tile_id(id: OverscaledTileID) -> WireTileId {
    WireTileId {
        overscaled_z: u32::from(id.overscaled_z),
        wrap: i32::from(id.wrap),
        canonical_z: u32::from(id.canonical.z),
        canonical_x: id.canonical.x,
        canonical_y: id.canonical.y,
    }
}

pub(crate) fn from_unwrapped_tile_id(id: UnwrappedTileID) -> WireTileId {
    WireTileId {
        overscaled_z: u32::from(id.canonical.z),
        wrap: i32::from(id.wrap),
        canonical_z: u32::from(id.canonical.z),
        canonical_x: id.canonical.x,
        canonical_y: id.canonical.y,
    }
}

pub(crate) fn from_color(color: Color) -> WireColor {
    let [r, g, b, a] = color.straight_rgba();
    WireColor { r, g, b, a }
}

#[inline(never)]
pub(crate) fn validate_color(r: f32, g: f32, b: f32, a: f32, label: &str) -> Result<Color, Error> {
    if !r.is_finite() || !g.is_finite() || !b.is_finite() || !a.is_finite() {
        return Err(crate::error::c_fmt!(InvalidArgument, "{label} components must be finite"));
    }
    if !(0.0..=1.0).contains(&a) {
        return Err(crate::error::c_fmt!(InvalidArgument, "{label} alpha {a} must be in 0.0..=1.0"));
    }
    Ok(Color::rgba(r, g, b, a))
}

pub(crate) fn to_color(color: WireColor) -> Result<Color, Error> {
    validate_color(color.r, color.g, color.b, color.a, "color")
}

pub(crate) fn from_projection_variant_pod(variant: ProjectionVariant) -> ProjectionVariantPod {
    match variant {
        ProjectionVariant::Mercator => ProjectionVariantPod::Mercator,
        ProjectionVariant::Globe => ProjectionVariantPod::Globe,
        ProjectionVariant::Terrain => ProjectionVariantPod::MercatorStanding,
        ProjectionVariant::GlobeTerrain => ProjectionVariantPod::GlobeStanding,
    }
}

pub(crate) fn to_projection_variant_wire(variant: WireProjectionVariant) -> ProjectionVariant {
    match variant {
        WireProjectionVariant::Mercator => ProjectionVariant::Mercator,
        WireProjectionVariant::Globe => ProjectionVariant::Globe,
        WireProjectionVariant::MercatorStanding => ProjectionVariant::Terrain,
        WireProjectionVariant::GlobeStanding => ProjectionVariant::GlobeTerrain,
    }
}

pub(crate) fn to_translate_anchor_wire(alignment: WireAlignment) -> TranslateAnchorType {
    match alignment {
        WireAlignment::Map => TranslateAnchorType::Map,
        WireAlignment::Viewport => TranslateAnchorType::Viewport,
    }
}

pub(crate) fn to_translate_anchor_pod(alignment: AlignmentPod) -> TranslateAnchorType {
    match alignment {
        AlignmentPod::Map => TranslateAnchorType::Map,
        AlignmentPod::Viewport => TranslateAnchorType::Viewport,
    }
}

pub(crate) fn from_map_mode(mode: MapMode) -> WireMapMode {
    match mode {
        MapMode::Continuous => WireMapMode::Continuous,
        MapMode::Static => WireMapMode::Static,
        MapMode::Tile => WireMapMode::Tile,
    }
}

pub(crate) fn passes_to_flags(passes: Passes) -> u32 {
    let mut flags = 0u32;
    if passes.contains(Pass::Opaque) {
        flags |= RENDER_PASS_OPAQUE;
    }
    if passes.contains(Pass::Translucent) {
        flags |= RENDER_PASS_TRANSLUCENT;
    }
    flags
}

/// The passes of the ABI's render pass `flags`, or `None` if any flag is
/// unknown.
pub(crate) fn passes_from_flags(flags: u32) -> Option<Passes> {
    if flags & !(RENDER_PASS_OPAQUE | RENDER_PASS_TRANSLUCENT) != 0 {
        return None;
    }
    let mut passes = Passes::EMPTY;
    if flags & RENDER_PASS_OPAQUE != 0 {
        passes |= Passes::only(Pass::Opaque);
    }
    if flags & RENDER_PASS_TRANSLUCENT != 0 {
        passes |= Passes::only(Pass::Translucent);
    }
    Some(passes)
}

pub(crate) fn to_layer_input(input: mln_plugin_abi::json::LayerInputJson) -> (SourceKind, bool) {
    use mln_plugin_abi::json::LayerInputJson;
    match input {
        LayerInputJson::Frame => (SourceKind::None, false),
        LayerInputJson::ViewportTiles => (SourceKind::None, true),
        LayerInputJson::GeometryTiles => (SourceKind::Geometry, false),
        LayerInputJson::RasterTiles => (SourceKind::Raster, false),
        LayerInputJson::RasterDemTiles => (SourceKind::RasterDem, false),
        LayerInputJson::SourceTiles => (SourceKind::Any, false),
    }
}

#[cfg(test)]
mod tests;
