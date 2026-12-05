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

use core::ffi::{CStr, c_void};
use core::marker::PhantomData;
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
// Host/Guest RPC reply buffers & status mapping
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(crate) struct HostReply {
    pub(crate) reply: Vec<u8>,
    pub(crate) payload: Vec<u8>,
}

impl HostReply {
    pub(crate) const fn empty() -> Self {
        Self { reply: Vec::new(), payload: Vec::new() }
    }

    pub(crate) fn reply(bytes: Vec<u8>) -> Self {
        Self { reply: bytes, payload: Vec::new() }
    }

    pub(crate) fn payload(bytes: Vec<u8>) -> Self {
        Self { reply: Vec::new(), payload: bytes }
    }

    pub(crate) fn both(reply: Vec<u8>, payload: Vec<u8>) -> Self {
        Self { reply, payload }
    }

    pub(crate) fn wire<T: mln_wire::Wire>(value: &T) -> Result<Self, Error> {
        Ok(Self::reply(mln_plugin_abi::encode_wire(value).map_err(abi_error)?))
    }

    pub(crate) fn wire_with_payload<T: mln_wire::Wire>(value: &T, payload: Vec<u8>) -> Result<Self, Error> {
        Ok(Self::both(mln_plugin_abi::encode_wire(value).map_err(abi_error)?, payload))
    }
}

#[derive(Default)]
pub(crate) struct GuestReply {
    pub(crate) reply: Vec<u8>,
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

    pub(crate) fn invoke(&self, op: GuestOp, handle: u64, req: &[u8], payload: &[u8]) -> Result<GuestReply, Error> {
        if process_exit::exiting() {
            return Err(Error::invalid_state("process is exiting"));
        }
        match self {
            Self::Native { invoke, user_data, .. } => {
                let mut capture = GuestReply::default();
                let writer = raw::ReplyWriter {
                    context: core::ptr::from_mut(&mut capture).cast(),
                    write: Some(capture_guest_reply),
                };
                let mut diag = raw::Diagnostic::new();
                // SAFETY: `req`, `payload`, `writer`, and `diag` stay alive across the synchronous call.
                let status = unsafe {
                    invoke(
                        user_data.get(),
                        op.as_u32(),
                        handle,
                        raw::BufferView::from_slice(req),
                        raw::BufferView::from_slice(payload),
                        &raw const writer,
                        &raw mut diag,
                    )
                };
                if status == raw::STATUS_OK {
                    Ok(capture)
                } else {
                    // SAFETY: `diag.message` is zero-initialized and NUL-terminated.
                    let msg = unsafe { CStr::from_ptr(diag.message.as_ptr()) }.to_string_lossy();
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
                web::invoke(*instance_id, op, handle, req, payload)
            }
        }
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

unsafe extern "C" fn capture_guest_reply(
    context: *mut c_void,
    reply: raw::BufferView,
    payload: raw::BufferView,
) -> raw::Status {
    let outcome = mln_engine::exec::panic::catch(|| -> Result<(), Error> {
        if context.is_null() {
            return Err(Error::invalid_argument("reply writer context must not be null"));
        }
        // SAFETY: `context` points to the stack-allocated `GuestReply` in `GuestTarget::invoke`.
        let capture = unsafe { &mut *context.cast::<GuestReply>() };
        if reply.size > 0 {
            if reply.data.is_null() {
                return Err(Error::invalid_argument("reply data is null with nonzero size"));
            }
            // SAFETY: non-null with `reply.size` readable bytes.
            let bytes = unsafe { core::slice::from_raw_parts(reply.data.cast::<u8>(), reply.size) };
            capture.reply = bytes.to_vec();
        } else {
            capture.reply.clear();
        }
        if payload.size > 0 {
            if payload.data.is_null() {
                return Err(Error::invalid_argument("payload data is null with nonzero size"));
            }
            // SAFETY: non-null with `payload.size` readable bytes.
            let bytes = unsafe { core::slice::from_raw_parts(payload.data.cast::<u8>(), payload.size) };
            capture.payload = bytes.to_vec();
        } else {
            capture.payload.clear();
        }
        Ok(())
    });
    match outcome {
        Ok(Ok(())) => raw::STATUS_OK,
        Ok(Err(err)) => err.status(),
        Err(_) => raw::STATUS_NATIVE_ERROR,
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
    let mut cb = core::mem::MaybeUninit::<raw::RegistrationCallbacks>::uninit();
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

struct CallFrame {
    registration: Option<RegistrationScope>,
    borrowed: Vec<(u64, BorrowedEntry)>,
}

thread_local! {
    static CALL_STACK: Mutex<Vec<CallFrame>> = const { Mutex::new(Vec::new()) };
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

/// RAII scope pushing a [`CallFrame`] onto the current thread's stack and
/// popping it unconditionally on drop so borrowed handles can never outlive
/// their synchronous callback.
pub(crate) struct CallScope {
    _not_send: PhantomData<*const ()>,
}

impl CallScope {
    pub(crate) fn enter() -> Self {
        CALL_STACK.with(|stack| {
            stack.lock().push(CallFrame { registration: None, borrowed: Vec::new() });
        });
        Self { _not_send: PhantomData }
    }

    pub(crate) fn enter_registration(
        builder: &mut mln_engine::RegistryBuilder,
        keep_alive: &mut Vec<Arc<dyn Any + Send + Sync>>,
    ) -> Self {
        CALL_STACK.with(|stack| {
            stack.lock().push(CallFrame {
                registration: Some(RegistrationScope {
                    builder: core::ptr::from_mut(builder),
                    keep_alive: core::ptr::from_mut(keep_alive),
                }),
                borrowed: Vec::new(),
            });
        });
        Self { _not_send: PhantomData }
    }

    #[expect(clippy::unused_self, reason = "witnesses an active CallScope on the stack")]
    pub(crate) fn register(&self, entry: BorrowedEntry) -> u64 {
        let id = next_handle();
        CALL_STACK.with(|stack| {
            if let Some(frame) = stack.lock().last_mut() {
                frame.borrowed.push((id, entry));
            }
        });
        id
    }
}

impl Drop for CallScope {
    fn drop(&mut self) {
        CALL_STACK.with(|stack| {
            let _ = stack.lock().pop();
        });
    }
}

/// Inserts an additional borrowed handle into the currently active [`CallFrame`]
/// (for example when `HOST_OP_FRAME_INFO` returns a `view_handle`, or
/// `HOST_OP_PREPARE_CX_INFO` returns `tile_handles` / `resources_handle`).
pub(crate) fn push_borrowed(entry: BorrowedEntry) -> Result<u64, Error> {
    let id = next_handle();
    let pushed = CALL_STACK.with(|stack| {
        let mut stack = stack.lock();
        let Some(frame) = stack.last_mut() else {
            return false;
        };
        frame.borrowed.push((id, entry));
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
        for frame in stack.iter().rev() {
            if let Some((_, entry)) = frame.borrowed.iter().find(|&&(id, _)| id == handle) {
                return Some(*entry);
            }
        }
        None
    })
}

pub(crate) fn with_registration<R>(
    f: impl FnOnce(&mut mln_engine::RegistryBuilder, &mut Vec<Arc<dyn Any + Send + Sync>>) -> Result<R, Error>,
) -> Result<R, Error> {
    let scope = CALL_STACK.with(|stack| {
        let stack = stack.lock();
        stack.iter().rev().find_map(|frame| frame.registration.as_ref().map(|r| (r.builder, r.keep_alive)))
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
