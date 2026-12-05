//! Host implementation of the memory-isolated Plugin ABI
//! (`maplibre_plugin_abi.h` and `mln_plugin_abi`).
//!
//! Both native shared/static plugins (`LIBRARY_PATH`, `HOST_SYMBOL`,
//! `ENTRY_POINT`) and separately compiled WebAssembly plugins (`WEB_MODULE`)
//! cross a single opcode-based RPC boundary with zero cross-memory raw
//! pointers.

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
use core::ffi::{CStr, c_void};
use core::marker::PhantomData;
use core::mem::MaybeUninit;
use core::ops::Deref;
use std::any::Any;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Weak};

use mln_engine::MapMode;
use mln_engine::camera::View;
use mln_engine::draw::ground::GroundHeights;
use mln_engine::draw::{AfterGpu, IndexBuffer, Mesh, RenderPass, Target, Texture, VertexBuffer};
use mln_engine::layer::Routes;
use mln_engine::layer::binders::PaintAttributes;
use mln_engine::layer::dynamic::{DynamicBucket, DynamicEvaluatedLayer};
use mln_engine::layer::layer_resource::{DecodedResource, ResourceDecodeBuilder};
use mln_engine::tile::{OverscaledTileID, UnwrappedTileID};
use mln_gfx::projection_variant::ProjectionVariant;
use mln_gfx::shaders::program::Program;
use mln_plugin_abi::pod::{AlignmentPod, ProjectionVariantPod, RENDER_PASS_OPAQUE, RENDER_PASS_TRANSLUCENT};
use mln_plugin_abi::wire::{WireAlignment, WireColor, WireMapMode, WireProjectionVariant, WireTileId};
use mln_plugin_abi::{AbiError, GuestOp, raw};
use mln_style::Style;
use mln_style::color::Color;
use mln_style::error::ErrorKind;
use mln_style::hash::HashMap;
use mln_style::layer::SourceKind;
use mln_style::tile_id::CanonicalTileID;
use mln_style::time::Instant;
use mln_style::types::TranslateAnchorType;
use parking_lot::Mutex;

use crate::callback::UserData;
use crate::error::Error;
use crate::generated::types::{
    MLN_STATUS_ALREADY_EXISTS, MLN_STATUS_BUSY, MLN_STATUS_CANCELLED, MLN_STATUS_INVALID_ARGUMENT,
    MLN_STATUS_INVALID_STATE, MLN_STATUS_NOT_FOUND, MLN_STATUS_TARGET_LOST, MLN_STATUS_UNSUPPORTED,
    MLN_STATUS_WRONG_THREAD,
};
use crate::plugin_host::context::{
    HostBuildCx, HostEvaluateCx, HostFrame, HostLoadedResource, HostPrepareCx, HostTile, HostTileCx, HostUpdateCx,
};
use crate::plugin_host::extension::{HostCompiledExpr, HostExprCompileCx};
use crate::plugin_host::query::{HostFrameQueryCx, HostHitCx};
use crate::plugin_host::resources::{HostDraws, HostResources};
use crate::process_exit;

// ---------------------------------------------------------------------------
// Monotonic handle generator
// ---------------------------------------------------------------------------

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_handle() -> u64 {
    NEXT_HANDLE.fetch_add(1, Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// Thread-local scratch buffer pool & zero-alloc RPC reply buffers
// ---------------------------------------------------------------------------

const MAX_RETAINED_SCRATCH: usize = 64 * 1024;

thread_local! {
    static SCRATCH_A: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
    static SCRATCH_B: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
}

/// Reusable thread-local byte buffer returned to TLS on drop.
///
/// Re-entrant safe: nested borrows take from the secondary slot or allocate a
/// fresh `Vec<u8>`, never panicking on aliasing.
pub(crate) struct ScratchBuf(Vec<u8>);

impl ScratchBuf {
    pub(crate) fn take() -> Self {
        let mut buf = SCRATCH_A.with(Cell::take);
        if buf.capacity() == 0 {
            let alt = SCRATCH_B.with(Cell::take);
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
    fn drop(&mut self) {
        let mut buf = core::mem::take(&mut self.0);
        if buf.capacity() == 0 || buf.capacity() > MAX_RETAINED_SCRATCH {
            return;
        }
        buf.clear();
        let displaced = SCRATCH_A.with(|slot| {
            let prev = slot.take();
            if buf.capacity() >= prev.capacity() {
                slot.set(buf);
                prev
            } else {
                slot.set(prev);
                buf
            }
        });
        if displaced.capacity() > 0 {
            SCRATCH_B.with(|slot| {
                let prev = slot.take();
                if displaced.capacity() >= prev.capacity() {
                    slot.set(displaced);
                } else {
                    slot.set(prev);
                }
            });
        }
    }
}

/// Reply byte buffer avoiding heap allocations on hot RPC paths.
#[derive(Default)]
pub(crate) enum ReplyBytes {
    #[default]
    Empty,
    Inline {
        buf: [u8; 96],
        len: u8,
    },
    Scratch(ScratchBuf),
    Owned(Vec<u8>),
}

impl ReplyBytes {
    pub(crate) fn from_slice_inline(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            Self::Empty
        } else if bytes.len() <= 96 {
            let mut buf = [0u8; 96];
            buf[..bytes.len()].copy_from_slice(bytes);
            Self::Inline { buf, len: bytes.len() as u8 }
        } else {
            let mut scratch = ScratchBuf::take();
            scratch.vec_mut().extend_from_slice(bytes);
            Self::Scratch(scratch)
        }
    }

    pub(crate) fn as_slice(&self) -> &[u8] {
        match self {
            Self::Empty => &[],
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

#[derive(Default)]
pub(crate) struct HostReply {
    pub(crate) reply: ReplyBytes,
    pub(crate) payload: ReplyBytes,
}

impl HostReply {
    pub(crate) const fn empty() -> Self {
        Self { reply: ReplyBytes::Empty, payload: ReplyBytes::Empty }
    }

    pub(crate) fn inline(bytes: &[u8]) -> Self {
        Self { reply: ReplyBytes::from_slice_inline(bytes), payload: ReplyBytes::Empty }
    }

    pub(crate) fn reply(bytes: Vec<u8>) -> Self {
        Self { reply: ReplyBytes::Owned(bytes), payload: ReplyBytes::Empty }
    }

    pub(crate) fn payload(bytes: Vec<u8>) -> Self {
        Self { reply: ReplyBytes::Empty, payload: ReplyBytes::Owned(bytes) }
    }

    pub(crate) fn wire<T: mln_wire::Wire>(value: &T) -> Result<Self, Error> {
        let mut buf = ScratchBuf::take();
        mln_plugin_abi::encode_wire_into(value, buf.vec_mut()).map_err(abi_error)?;
        Ok(Self { reply: ReplyBytes::Scratch(buf), payload: ReplyBytes::Empty })
    }

    pub(crate) fn wire_with_payload<T: mln_wire::Wire>(value: &T, payload: Vec<u8>) -> Result<Self, Error> {
        let mut buf = ScratchBuf::take();
        mln_plugin_abi::encode_wire_into(value, buf.vec_mut()).map_err(abi_error)?;
        Ok(Self { reply: ReplyBytes::Scratch(buf), payload: ReplyBytes::Owned(payload) })
    }

    pub(crate) fn wire_with_payload_scratch<T: mln_wire::Wire>(value: &T, payload: ScratchBuf) -> Result<Self, Error> {
        let mut buf = ScratchBuf::take();
        mln_plugin_abi::encode_wire_into(value, buf.vec_mut()).map_err(abi_error)?;
        Ok(Self { reply: ReplyBytes::Scratch(buf), payload: ReplyBytes::Scratch(payload) })
    }
}

#[derive(Default)]
pub(crate) struct GuestReply {
    pub(crate) reply: Vec<u8>,
    #[cfg_attr(
        not(target_family = "wasm"),
        expect(dead_code, reason = "read on wasm32; native hot paths decode directly via invoke_with")
    )]
    pub(crate) payload: Vec<u8>,
}

#[expect(clippy::needless_pass_by_value, reason = "used directly as Result::map_err callback")]
pub(crate) fn abi_error(err: AbiError) -> Error {
    Error::invalid_argument(err.to_string())
}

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

impl GuestTarget {
    pub(crate) fn accept(&self) {
        match self {
            Self::Native { accepted, .. } => accepted.store(true, Ordering::Release),
            #[cfg(target_family = "wasm")]
            Self::Wasm { accepted, .. } => accepted.store(true, Ordering::Release),
        }
    }

    pub(crate) fn mark_process_lifetime(&self) {
        #[cfg(target_family = "wasm")]
        if let Self::Wasm { guard, .. } = self {
            guard.mark_process_lifetime();
        }
        #[cfg(not(target_family = "wasm"))]
        let _ = self;
    }

    /// Invokes the guest and runs `decode(reply, payload)` directly on the
    /// borrowed buffers provided to the reply writer (avoiding reply `Vec<u8>`
    /// copies on native).
    pub(crate) fn invoke_with<R, F>(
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
        if process_exit::exiting() {
            return Err(Error::invalid_state("process is exiting"));
        }
        match self {
            Self::Native { invoke, user_data, .. } => {
                struct Slot<F, R> {
                    decode: Option<F>,
                    outcome: Option<Result<R, Error>>,
                }

                unsafe extern "C" fn capture<F, R>(
                    context: *mut c_void,
                    reply: raw::BufferView,
                    payload: raw::BufferView,
                ) -> raw::Status
                where
                    F: FnOnce(&[u8], &[u8]) -> Result<R, Error>,
                {
                    let outcome = mln_engine::exec::panic::catch(|| -> Result<(), Error> {
                        if context.is_null() {
                            return Err(Error::invalid_argument("reply writer context must not be null"));
                        }
                        // SAFETY: `context` points to the stack-allocated `Slot` in `invoke_with`.
                        let slot = unsafe { &mut *context.cast::<Slot<F, R>>() };
                        let reply_bytes = if reply.size > 0 {
                            if reply.data.is_null() {
                                return Err(Error::invalid_argument("reply data is null with nonzero size"));
                            }
                            // SAFETY: non-null with `reply.size` readable bytes.
                            unsafe { core::slice::from_raw_parts(reply.data.cast::<u8>(), reply.size) }
                        } else {
                            &[]
                        };
                        let payload_bytes = if payload.size > 0 {
                            if payload.data.is_null() {
                                return Err(Error::invalid_argument("payload data is null with nonzero size"));
                            }
                            // SAFETY: non-null with `payload.size` readable bytes.
                            unsafe { core::slice::from_raw_parts(payload.data.cast::<u8>(), payload.size) }
                        } else {
                            &[]
                        };
                        if let Some(decode) = slot.decode.take() {
                            slot.outcome = Some(decode(reply_bytes, payload_bytes));
                        }
                        Ok(())
                    });
                    match outcome {
                        Ok(Ok(())) => raw::STATUS_OK,
                        Ok(Err(err)) => err.status(),
                        Err(_) => raw::STATUS_NATIVE_ERROR,
                    }
                }

                let mut slot = Slot { decode: Some(decode), outcome: None };
                let writer =
                    raw::ReplyWriter { context: core::ptr::from_mut(&mut slot).cast(), write: Some(capture::<F, R>) };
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
                    if let Some(outcome) = slot.outcome {
                        outcome
                    } else if let Some(decode) = slot.decode.take() {
                        decode(&[], &[])
                    } else {
                        Err(Error::failed("plugin callback produced no reply"))
                    }
                } else {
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
            #[cfg(target_family = "wasm")]
            Self::Wasm { instance_id, guard, .. } => {
                let _guard = ActiveWasmGuard::push(Arc::clone(guard));
                let reply = web::invoke(*instance_id, op, handle, req, payload)?;
                decode(&reply.reply, &reply.payload)
            }
        }
    }

    pub(crate) fn invoke(&self, op: GuestOp, handle: u64, req: &[u8], payload: &[u8]) -> Result<GuestReply, Error> {
        self.invoke_with(op, handle, req, payload, |reply, payload| {
            Ok(GuestReply { reply: reply.to_vec(), payload: payload.to_vec() })
        })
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
                        // SAFETY: caller's contract: called once after all owners drop.
                        unsafe { release(user_data.get()) };
                    });
                }
            }
            #[cfg(target_family = "wasm")]
            Self::Wasm { instance_id, registration_id, accepted, send_release, .. } => {
                if *accepted.get_mut() && *send_release {
                    crate::export::catch_and_log(|| {
                        let _ = web::invoke(*instance_id, GuestOp::ReleaseRegistration, *registration_id, &[], &[]);
                    });
                }
            }
        }
    }
}

/// Parses native `mln_plugin_registration_callbacks` from `payload`, or on Wasm
/// binds the active Wasm instance when `payload` is empty.
pub(crate) fn parse_registration_target(
    payload: &[u8],
    registration_id: u64,
    send_release_on_wasm: bool,
) -> Result<Arc<GuestTarget>, Error> {
    if payload.is_empty() {
        #[cfg(target_family = "wasm")]
        {
            let guard = active_wasm_instance().ok_or_else(|| {
                Error::invalid_state("empty registration callbacks outside an active WebAssembly plugin call")
            })?;
            let instance_id = guard.instance_id();
            return Ok(Arc::new(GuestTarget::Wasm {
                instance_id,
                registration_id,
                guard,
                accepted: AtomicBool::new(false),
                send_release: send_release_on_wasm,
            }));
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let _ = (registration_id, send_release_on_wasm);
            return Err(Error::invalid_argument(
                "native registration requires mln_plugin_registration_callbacks in payload",
            ));
        }
    }

    let expected_size = size_of::<raw::RegistrationCallbacks>();
    if payload.len() < expected_size {
        return Err(Error::invalid_argument(format!(
            "registration callbacks payload too small: got {}, expected at least {expected_size}",
            payload.len()
        )));
    }
    let mut cb = MaybeUninit::<raw::RegistrationCallbacks>::uninit();
    // SAFETY: `payload.len() >= size_of::<RegistrationCallbacks>()`; unaligned byte copy.
    let cb = unsafe {
        core::ptr::copy_nonoverlapping(payload.as_ptr(), cb.as_mut_ptr().cast::<u8>(), expected_size);
        cb.assume_init()
    };
    if (cb.size as usize) < expected_size {
        return Err(Error::invalid_argument(format!(
            "registration callbacks size {} is smaller than {expected_size}",
            cb.size
        )));
    }
    if cb.flags != 0 {
        return Err(Error::invalid_argument(format!("registration callbacks flags must be 0, got {}", cb.flags)));
    }
    let Some(invoke) = cb.invoke else {
        return Err(Error::invalid_argument("registration callbacks invoke must not be null"));
    };
    Ok(Arc::new(GuestTarget::Native {
        invoke,
        user_data: UserData::new(cb.user_data),
        release_user_data: cb.release_user_data,
        accepted: AtomicBool::new(false),
    }))
}

// ---------------------------------------------------------------------------
// Scoped thread-local call context (registration + borrowed handles)
// ---------------------------------------------------------------------------

pub(crate) struct RegistrationScope {
    pub(crate) builder: *mut mln_engine::RegistryBuilder,
    pub(crate) keep_alive: *mut Vec<Arc<dyn Any + Send + Sync>>,
}

#[derive(Clone, Copy)]
pub(crate) enum BorrowedEntry {
    EvaluatedLayer(*const DynamicEvaluatedLayer),
    EvaluateCx(*const HostEvaluateCx<'static>),
    UpdateCx(*mut HostUpdateCx<'static, 'static, 'static>),
    TileCx(*mut HostTileCx<'static, 'static, 'static>),
    PrepareCx(*mut HostPrepareCx<'static, 'static, 'static>),
    Frame(*const HostFrame<'static, 'static>),
    View(*const View),
    Tile(*const HostTile<'static>),
    TileGeometry(*const DynamicBucket),
    Resources(*const HostResources),
    Draws(*mut HostDraws<'static>),
    TileBuildCx(*mut HostBuildCx<'static>),
    TileGeometryBuilder(*mut DynamicBucket),
    ResourceBuilder(*mut ResourceDecodeBuilder),
    HitCx(*const HostHitCx<'static>),
    FrameQueryCx(*mut HostFrameQueryCx<'static>),
    ExprCompileCx(*mut HostExprCompileCx<'static>),
    StyleView(*const Style),
    Routes(*mut Routes),
    AfterGpu(*const AfterGpu),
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

thread_local! {
    static CALL_STACK: Mutex<CallStack> = const { Mutex::new(CallStack::new()) };
    #[cfg(target_family = "wasm")]
    static ACTIVE_WASM: Mutex<Vec<Arc<web::WasmInstanceGuard>>> = const { Mutex::new(Vec::new()) };
}

#[cfg(target_family = "wasm")]
pub(crate) struct ActiveWasmGuard {
    _not_send: PhantomData<*const ()>,
}

#[cfg(target_family = "wasm")]
impl ActiveWasmGuard {
    pub(crate) fn push(guard: Arc<web::WasmInstanceGuard>) -> Self {
        ACTIVE_WASM.with(|stack| stack.lock().push(guard));
        Self { _not_send: PhantomData }
    }
}

#[cfg(target_family = "wasm")]
impl Drop for ActiveWasmGuard {
    fn drop(&mut self) {
        ACTIVE_WASM.with(|stack| {
            let _ = stack.lock().pop();
        });
    }
}

#[cfg(target_family = "wasm")]
pub(crate) fn active_wasm_instance() -> Option<Arc<web::WasmInstanceGuard>> {
    ACTIVE_WASM.with(|stack| stack.lock().last().cloned())
}

/// RAII scope pushing a call frame onto the current thread's flat stack and
/// truncating it unconditionally on drop so borrowed handles can never outlive
/// their synchronous callback.
pub(crate) struct CallScope {
    has_registration: bool,
    _not_send: PhantomData<*const ()>,
}

impl CallScope {
    pub(crate) fn enter() -> Self {
        CALL_STACK.with(|stack| {
            let mut stack = stack.lock();
            let base = stack.entries.len();
            stack.frame_bases.push(base);
        });
        Self { has_registration: false, _not_send: PhantomData }
    }

    pub(crate) fn enter_registration(
        builder: &mut mln_engine::RegistryBuilder,
        keep_alive: &mut Vec<Arc<dyn Any + Send + Sync>>,
    ) -> Self {
        CALL_STACK.with(|stack| {
            let mut stack = stack.lock();
            let base = stack.entries.len();
            let depth = stack.frame_bases.len();
            stack.frame_bases.push(base);
            stack.registrations.push((
                depth,
                RegistrationScope {
                    builder: core::ptr::from_mut(builder),
                    keep_alive: core::ptr::from_mut(keep_alive),
                },
            ));
        });
        Self { has_registration: true, _not_send: PhantomData }
    }

    #[expect(clippy::unused_self, reason = "witnesses an active CallScope on the stack")]
    pub(crate) fn register(&self, entry: BorrowedEntry) -> u64 {
        let id = next_handle();
        CALL_STACK.with(|stack| {
            stack.lock().entries.push((id, entry));
        });
        id
    }
}

impl Drop for CallScope {
    fn drop(&mut self) {
        CALL_STACK.with(|stack| {
            let mut stack = stack.lock();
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
pub(crate) fn push_borrowed(entry: BorrowedEntry) -> Result<u64, Error> {
    let id = next_handle();
    let pushed = CALL_STACK.with(|stack| {
        let mut stack = stack.lock();
        if stack.frame_bases.is_empty() {
            return false;
        }
        stack.entries.push((id, entry));
        true
    });
    if pushed { Ok(id) } else { Err(Error::invalid_state("no active plugin call scope")) }
}

pub(crate) fn lookup_borrowed(handle: u64) -> Option<BorrowedEntry> {
    if handle == 0 {
        return None;
    }
    CALL_STACK.with(|stack| {
        let stack = stack.lock();
        stack.entries.iter().rev().find(|&&(id, _)| id == handle).map(|&(_, entry)| entry)
    })
}

pub(crate) fn with_registration<R>(
    f: impl FnOnce(&mut mln_engine::RegistryBuilder, &mut Vec<Arc<dyn Any + Send + Sync>>) -> Result<R, Error>,
) -> Result<R, Error> {
    let scope = CALL_STACK.with(|stack| {
        let stack = stack.lock();
        stack.registrations.last().map(|(_, r)| (r.builder, r.keep_alive))
    });
    let Some((builder_ptr, keep_alive_ptr)) = scope else {
        return Err(Error::invalid_state("registration opcodes are only valid inside mln_plugin_entry"));
    };
    // SAFETY: `CallScope::enter_registration` keeps both references alive on the
    // stack across the synchronous `mln_plugin_entry` call on this thread.
    let (builder, keep_alive) = unsafe { (&mut *builder_ptr, &mut *keep_alive_ptr) };
    f(builder, keep_alive)
}

// ---------------------------------------------------------------------------
// Global (Send + Sync) and render-thread (!Send) owned handle tables
// ---------------------------------------------------------------------------

pub(crate) struct GlobalHandleTables {
    pub(crate) programs: HashMap<u64, &'static Program>,
    pub(crate) loaded_resources: HashMap<u64, Arc<HostLoadedResource>>,
    pub(crate) weak_resources: HashMap<u64, Weak<DecodedResource>>,
    pub(crate) compiled_exprs: HashMap<u64, Arc<HostCompiledExpr>>,
}

impl GlobalHandleTables {
    fn new() -> Self {
        Self {
            programs: HashMap::default(),
            loaded_resources: HashMap::default(),
            weak_resources: HashMap::default(),
            compiled_exprs: HashMap::default(),
        }
    }
}

pub(crate) static GLOBAL_HANDLES: LazyLock<Mutex<GlobalHandleTables>> =
    LazyLock::new(|| Mutex::new(GlobalHandleTables::new()));

pub(crate) struct RenderHandleTables {
    pub(crate) vertex_buffers: HashMap<u64, VertexBuffer>,
    pub(crate) index_buffers: HashMap<u64, IndexBuffer>,
    pub(crate) textures: HashMap<u64, Texture>,
    pub(crate) targets: HashMap<u64, Target>,
    pub(crate) paint_attributes: HashMap<u64, PaintAttributes>,
    pub(crate) meshes: HashMap<u64, Mesh>,
    pub(crate) ground_heights: HashMap<u64, GroundHeights>,
    pub(crate) after_gpus: HashMap<u64, AfterGpu>,
}

impl RenderHandleTables {
    fn new() -> Self {
        Self {
            vertex_buffers: HashMap::default(),
            index_buffers: HashMap::default(),
            textures: HashMap::default(),
            targets: HashMap::default(),
            paint_attributes: HashMap::default(),
            meshes: HashMap::default(),
            ground_heights: HashMap::default(),
            after_gpus: HashMap::default(),
        }
    }
}

thread_local! {
    static RENDER_HANDLES: Mutex<RenderHandleTables> = Mutex::new(RenderHandleTables::new());
}

pub(crate) fn with_render_handles<R>(f: impl FnOnce(&mut RenderHandleTables) -> R) -> R {
    RENDER_HANDLES.with(|cell| f(&mut cell.lock()))
}

// ---------------------------------------------------------------------------
// Shared conversion helpers
// ---------------------------------------------------------------------------

pub(crate) fn instant_to_ns(instant: Instant) -> i64 {
    mln_style::time::instant_to_ns(instant)
}

pub(crate) fn overscaled_tile_id(id: WireTileId) -> Result<OverscaledTileID, Error> {
    let overscaled_z =
        u8::try_from(id.overscaled_z).map_err(|_| Error::invalid_argument("tile_id.overscaled_z out of range"))?;
    let wrap = i16::try_from(id.wrap).map_err(|_| Error::invalid_argument("tile_id.wrap out of range"))?;
    let canonical_z =
        u8::try_from(id.canonical_z).map_err(|_| Error::invalid_argument("tile_id.canonical_z out of range"))?;
    Ok(OverscaledTileID::new(overscaled_z, wrap, CanonicalTileID::new(canonical_z, id.canonical_x, id.canonical_y)))
}

pub(crate) fn unwrapped_tile_id(id: WireTileId) -> Result<UnwrappedTileID, Error> {
    let wrap = i16::try_from(id.wrap).map_err(|_| Error::invalid_argument("tile_id.wrap out of range"))?;
    let canonical_z =
        u8::try_from(id.canonical_z).map_err(|_| Error::invalid_argument("tile_id.canonical_z out of range"))?;
    Ok(UnwrappedTileID::with_wrap(wrap, CanonicalTileID::new(canonical_z, id.canonical_x, id.canonical_y)))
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

pub(crate) fn to_color(color: WireColor) -> Color {
    Color::rgba(color.r, color.g, color.b, color.a)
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

pub(crate) fn render_pass_to_flags(pass: RenderPass) -> u32 {
    let mut flags = 0u32;
    if pass & RenderPass::OPAQUE != RenderPass::NONE {
        flags |= RENDER_PASS_OPAQUE;
    }
    if pass & RenderPass::TRANSLUCENT != RenderPass::NONE {
        flags |= RENDER_PASS_TRANSLUCENT;
    }
    flags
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
