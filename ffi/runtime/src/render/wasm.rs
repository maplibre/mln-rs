//! Direct single-threaded render session for `wasm32`.
//!
//! Runs directly on the single browser thread without `SessionQueue`,
//! `WorkerTask`, `SessionOp`, `Behind`, `ResizeLanding`, or worker threads:
//! - [`Driver::CoreWorker`] drives [`SessionShared::drive_one`] from `web::pump`.
//! - [`Driver::CallerThread`] drives [`SessionShared::drive_one`] from [`DriverWork::service`].
//! - Tile layout and decoding run in-process on the runtime's time-sliced
//!   `Pool::local()` (no `RemoteWorkers` or `mln_wire` tile codec).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use mln_builtins::sources::GeoJSONData;
use mln_engine::camera::LogicalExtent;
use mln_engine::exec::event_queue::Waker;
use mln_engine::exec::pool::Pool;
use mln_engine::query::{RenderedQueryOptions, SourceQueryOptions};
use mln_engine::text::GlyphCache;
use mln_engine::text::font_face_engine::FontFaceEngine;
use mln_engine::text::local_fonts::LocalGlyphs;
use mln_engine::tile::feature::Feature;
use mln_engine::{Registry, RenderMode, Renderer, RendererEvent, RendererEvents, Update, UpdateReader};
use mln_gfx::{ConsumerSync, GpuSync, Handoff, SyncKind};
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::{Error, ErrorKind};
use mln_style::size::Size;
use mln_style::source::SourceData;
use mln_style::sources::GeoJsonSourceType;

use super::ServiceOutcome;
use super::frame::{DemandMode, DemandOrigin, FrameDemand, FrameDisposition, FrameResult};
use super::local::LocalTarget;
use super::query::RenderedQueryGeometry;
use super::target::{
    AttachOptions, BorrowedRing, Device, DeviceLease, Driver, ExportKind, ExportedRing, FrameTexture, RenderTarget,
    Surface, SurfaceOverlay, SyncKinds, Wake,
};
use crate::completion::{
    BoxedValue, Completion, CompletionInner, ErasedCallback, Resolver, ResolverInner, box_result, erase_callback,
};
use crate::frame_pacer::FramePacer;
use crate::log_target;
use crate::map::{Applied, Map, Published as MapPublished};
use crate::runtime::Outbox;
use crate::web::WasmRefCell;

/// The ID of a render session, unique in the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SessionId(u64);

/// Who abandons a session.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Abandoner {
    Host,
    Library,
}

/// Where a render session is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderSessionState {
    Attaching,
    Attached,
    Detaching,
    Detached,
    Failed,
    Abandoned,
}

/// The state of a render session at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderSessionSnapshot {
    pub state: RenderSessionState,
    pub extent: LogicalExtent,
    pub generation: u64,
    pub frame_generation: u64,
    pub failure: Option<Error>,
    pub has_target: bool,
    pub acquired_frames: u32,
}

/// What a render session can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RenderSessionCapabilities {
    pub driver: Driver,
    pub texture_ring_depth: u32,
    pub frame_acquisition: bool,
    pub readback: bool,
    pub presentation: bool,
    pub producer_sync_kind: Option<SyncKind>,
    pub consumer_sync_kinds: SyncKinds,
    pub export_kind: Option<ExportKind>,
}

#[cfg(has_webgl)]
#[derive(Clone, Debug)]
struct Published {
    result: FrameResult,
    sync: GpuSync,
    texture: Option<FrameTexture>,
}

#[cfg(has_webgl)]
#[derive(Default)]
struct RingSlot {
    frame: Option<Published>,
    acquired: bool,
    rendering: bool,
    quarantined: bool,
}

#[cfg(has_webgl)]
impl RingSlot {
    fn busy(&self) -> bool {
        self.acquired || self.rendering || self.quarantined
    }
}

struct StillDemand {
    request: u64,
    tried: Option<u64>,
}

enum TargetInit {
    Offscreen(Option<Device>),
    Surface {
        surface: Surface,
        device: Option<Device>,
    },
    #[cfg(has_webgl)]
    Borrowed {
        ring: BorrowedRing,
        device: Device,
        producer: SyncKind,
    },
}

impl TargetInit {
    fn needs_web_gpu_device(&self) -> bool {
        cfg!(feature = "webgpu")
            && matches!(self, TargetInit::Offscreen(None) | TargetInit::Surface { device: None, .. })
    }

    #[cfg(feature = "webgpu")]
    fn set_device(&mut self, made: Device) {
        match self {
            TargetInit::Offscreen(device @ None) | TargetInit::Surface { device: device @ None, .. } => {
                *device = Some(made);
            }
            _ => {}
        }
    }

    fn lease(self) -> (Self, DeviceLease) {
        let lease_opt = |device: Option<Device>| match device.map(Device::lease) {
            Some((device, lease)) => (Some(device), lease),
            None => (None, DeviceLease::default()),
        };
        match self {
            TargetInit::Offscreen(device) => {
                let (device, lease) = lease_opt(device);
                (TargetInit::Offscreen(device), lease)
            }
            TargetInit::Surface { surface, device } => {
                let (device, lease) = lease_opt(device);
                (TargetInit::Surface { surface, device }, lease)
            }
            #[cfg(has_webgl)]
            TargetInit::Borrowed { ring, device, producer } => {
                let (device, lease) = device.lease();
                (TargetInit::Borrowed { ring, device, producer }, lease)
            }
        }
    }
}

struct WasmInit {
    target: TargetInit,
    size: Size,
    scale_factor: f64,
    glyph_cache: Arc<GlyphCache>,
    font_face_engine: Arc<dyn FontFaceEngine>,
    registry: Arc<Registry>,
    tile_cache_enabled: bool,
    local_glyphs: LocalGlyphs,
    text_language: Option<Arc<str>>,
    failure: Option<Error>,
    pool: Pool,
}

struct WasmGfx {
    target: LocalTarget,
    glyph_cache: Arc<GlyphCache>,
    font_face_engine: Arc<dyn FontFaceEngine>,
    registry: Arc<Registry>,
    local_glyphs: LocalGlyphs,
    text_language: Option<Arc<str>>,
    pool: Pool,
}

impl WasmGfx {
    const OBJECTS: u32 = 2;

    fn new(init: WasmInit, overlay: Option<SurfaceOverlay>, events: &RendererEvents) -> Result<Self, Error> {
        let WasmInit {
            target,
            size,
            scale_factor,
            glyph_cache,
            font_face_engine,
            registry,
            tile_cache_enabled,
            local_glyphs,
            text_language,
            failure,
            pool,
        } = init;
        if let Some(failure) = failure {
            return Err(failure);
        }
        let pixel_ratio = scale_factor as f32;
        let size = physical_size(size, scale_factor)?;
        let target = match target {
            TargetInit::Offscreen(device) => LocalTarget::offscreen(device, size)?,
            TargetInit::Surface { surface, device } => LocalTarget::surface(surface, overlay, device, size)?,
            #[cfg(has_webgl)]
            TargetInit::Borrowed { ring, device, producer } => LocalTarget::borrowed(device, ring, producer)?,
        };
        let mut gfx = Self { target, glyph_cache, font_face_engine, registry, local_glyphs, text_language, pool };
        gfx.make_renderer(events, pixel_ratio, tile_cache_enabled);
        Ok(gfx)
    }

    #[inline(never)]
    fn make_renderer(&mut self, events: &RendererEvents, pixel_ratio: f32, tile_cache_enabled: bool) {
        let Self { target, glyph_cache, font_face_engine, registry, local_glyphs, text_language, pool } = self;
        target.renderer_or(|gpu| {
            let mut renderer = Renderer::with_fonts(
                gpu,
                pixel_ratio,
                local_glyphs.clone(),
                Arc::clone(glyph_cache),
                Arc::clone(font_face_engine),
                Arc::clone(registry),
                invalidate(events),
                pool,
            );
            renderer.set_tile_cache_enabled(tile_cache_enabled);
            renderer.set_text_language(text_language.as_deref());
            renderer.set_event_queue(Some(events.clone()));
            renderer
        });
    }
}

fn invalidate(events: &RendererEvents) -> Waker {
    let events = events.clone();
    Arc::new(move || events.push(RendererEvent::Invalidate))
}

#[derive(Clone, Copy)]
enum UnitCmd {
    Barrier,
    ReduceMemoryUse,
    ClearData,
    DumpDebugLogs,
}

#[derive(Clone, Copy)]
enum ClusterOp {
    Children,
    Leaves { limit: u32, offset: u32 },
    ExpansionZoom,
}

enum SessionCmd {
    Resize {
        size: Size,
        scale_factor: f64,
    },
    #[cfg(has_webgl)]
    SetRing {
        size: Size,
        scale_factor: f64,
        ring: BorrowedRing,
    },
    SetSurface {
        size: Size,
        scale_factor: f64,
        surface: Surface,
    },
    ReleaseTarget,
    Unit(UnitCmd),
    ReadTexture,
    QueryRenderedFeatures {
        geometry: RenderedQueryGeometry,
        options: RenderedQueryOptions,
    },
    QuerySourceFeatures {
        source_id: String,
        options: SourceQueryOptions,
    },
    Cluster {
        source_id: String,
        cluster_id: u32,
        op: ClusterOp,
    },
}

enum WasmWork {
    Demand(FrameDemand),
    Cmd {
        resolver: ResolverInner,
        #[cfg(has_webgl)]
        dec_retarget: bool,
        cmd: Box<SessionCmd>,
    },
    #[cfg(has_webgl)]
    ReleaseSlot {
        slot: usize,
        consumer: ConsumerSync,
    },
    #[cfg(has_webgl)]
    DiscardSlot(usize),
    #[cfg(has_webgl)]
    ReleaseViewed,
    Detach,
    Finish,
}

#[cfg(has_webgl)]
enum RingPick {
    None,
    Slot(usize),
    Full,
    Quarantined,
}

struct RenderedFrame {
    result: FrameResult,
    events: Vec<RendererEvent>,
    #[cfg(has_webgl)]
    slot: Option<(usize, Option<Published>)>,
}

struct FrameReport {
    mode: RenderMode,
    needs_repaint: bool,
}

#[derive(Clone, Copy)]
enum FrameOutcome {
    Handed,
    ForDemand,
    Dropped,
}

fn disown_still(events: &mut [RendererEvent], outcome: FrameOutcome) {
    if matches!(outcome, FrameOutcome::Handed) {
        return;
    }
    for event in events {
        if let RendererEvent::RenderFrameFinished { still_image_request_id, error, .. } = event
            && (matches!(outcome, FrameOutcome::ForDemand) || error.is_none())
        {
            *still_image_request_id = 0;
        }
    }
}

struct WasmSessionInner {
    lifecycle: RenderSessionState,
    released: bool,
    size: Size,
    scale_factor: f64,
    sent_scale_factor: f64,
    generation: u64,
    frame_generation: u64,
    failure: Option<Error>,
    has_target: bool,
    results: Vec<FrameResult>,
    frame_woken: bool,
    redraw_armed: bool,
    keep_graphics: bool,
    abandon_keeps_graphics: bool,
    graphics_objects: u32,
    #[cfg(has_webgl)]
    ring: Vec<RingSlot>,
    #[cfg(has_webgl)]
    acquired_frames: u32,
    #[cfg(has_webgl)]
    pending_retargets: u32,
    #[cfg(has_webgl)]
    views: u32,
    #[cfg(has_webgl)]
    viewed_teardown: bool,
    map: Option<Map>,
    init: Option<WasmInit>,
    preparing: bool,
    overlay: Option<SurfaceOverlay>,
    gfx: Option<WasmGfx>,
    #[cfg(has_webgl)]
    viewed: Option<LocalTarget>,
    #[cfg(has_webgl)]
    ring_textures: Option<BorrowedRing>,
    reader: Option<UpdateReader>,
    map_events: Option<RendererEvents>,
    map_published: Option<Arc<MapPublished>>,
    renderer_events: RendererEvents,
    rendered_update: u64,
    rendered_generation: u64,
    has_frame: bool,
    sources: Option<Arc<mln_style::SourceList>>,
    torn_down: bool,
    finished: bool,
    attach: Option<Resolver<()>>,
    detach_waiters: Vec<Resolver<()>>,
    release_waiters: Vec<Resolver<()>>,
    work: Vec<WasmWork>,
    waiting: Vec<(FrameDemand, u64)>,
    #[cfg(has_webgl)]
    parked: Vec<FrameDemand>,
    still: Option<StillDemand>,
    still_rendered: u64,
    still_failing: u64,
    dirty: bool,
    pump_step: Option<crate::web::pump::Step>,
}

static WAKE_DEPTH: AtomicU32 = AtomicU32::new(0);
static DEFERRED_WAKES: WasmRefCell<Vec<Wake>> = WasmRefCell::new(Vec::new());

struct WakeScope;

impl WakeScope {
    fn enter() -> Self {
        WAKE_DEPTH.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for WakeScope {
    #[inline(never)]
    fn drop(&mut self) {
        if WAKE_DEPTH.fetch_sub(1, Ordering::Relaxed) == 1 {
            let wakes = std::mem::take(&mut *DEFERRED_WAKES.borrow_mut());
            for wake in wakes {
                wake();
            }
        }
    }
}

#[inline(never)]
fn wake_unlocked(wake: &Wake) {
    if WAKE_DEPTH.load(Ordering::Relaxed) != 0 {
        DEFERRED_WAKES.borrow_mut().push(Arc::clone(wake));
    } else {
        wake();
    }
}

/// The host's wakes of a session, until the session ends and retires them,
/// so that what they hold drops then, even while the host keeps a handle.
#[derive(Default)]
struct SessionWakes {
    frame: Option<Wake>,
    redraw: Option<Wake>,
    driver_work: Option<Wake>,
}

pub(crate) struct SessionShared {
    id: SessionId,
    inner: WasmRefCell<WasmSessionInner>,
    driver: Driver,
    capabilities: RenderSessionCapabilities,
    wakes: WasmRefCell<SessionWakes>,
    lease: DeviceLease,
    driver_work_taken: AtomicBool,
    driver_armed: AtomicBool,
    in_call: AtomicBool,
    sending_depth: AtomicU32,
}

struct InCall<'a> {
    shared: &'a SessionShared,
    previous: bool,
}

impl Drop for InCall<'_> {
    fn drop(&mut self) {
        self.shared.in_call.store(self.previous, Ordering::SeqCst);
    }
}

struct Sending<'a> {
    depth: &'a AtomicU32,
}

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        self.depth.fetch_sub(1, Ordering::Relaxed);
    }
}

#[inline(never)]
fn physical_size(size: Size, scale_factor: f64) -> Result<Size, Error> {
    LogicalExtent::new(size, scale_factor).physical_size().ok_or_else(|| crate::err::kind(ErrorKind::InvalidArgument))
}

#[cold]
#[inline(never)]
fn released() -> Error {
    crate::err::kind(ErrorKind::InvalidState)
}

#[cold]
#[inline(never)]
fn target_lost() -> Error {
    crate::err::kind(ErrorKind::TargetLost)
}

#[inline(never)]
fn check_usable(inner: &WasmSessionInner) -> Result<(), Error> {
    if inner.released {
        return Err(released());
    }
    match inner.lifecycle {
        RenderSessionState::Attaching | RenderSessionState::Attached => Ok(()),
        RenderSessionState::Failed => Err(inner.failure.unwrap_or_else(|| crate::err::kind(ErrorKind::Failed))),
        RenderSessionState::Detaching | RenderSessionState::Detached | RenderSessionState::Abandoned => {
            Err(crate::err::kind(ErrorKind::InvalidState))
        }
    }
}

#[inline(never)]
fn check_non_empty(source_id: String) -> Result<String, Error> {
    if source_id.is_empty() {
        return Err(crate::err::kind(ErrorKind::InvalidArgument));
    }
    Ok(source_id)
}

impl WasmSessionInner {
    fn latest(&self) -> Option<Update> {
        self.reader.as_ref()?.latest()
    }

    fn latest_generation(&self) -> u64 {
        self.reader.as_ref().map_or(0, UpdateReader::generation)
    }

    fn pending_still_image(&self) -> u64 {
        self.map_published.as_ref().map_or(0, |p| p.pending_still_image())
    }

    fn is_done(&self) -> bool {
        #[cfg(has_webgl)]
        {
            self.finished && self.viewed.is_none()
        }
        #[cfg(not(has_webgl))]
        {
            self.finished
        }
    }

    fn has_pending_demand(&self) -> bool {
        self.work.iter().any(|w| matches!(w, WasmWork::Demand(_)))
    }

    fn take_redraw_wake(&mut self, shared: &SessionShared) -> Option<Wake> {
        let wake = self.redraw_armed
            && !self.has_pending_demand()
            && self.has_target
            && self.lifecycle == RenderSessionState::Attached;
        self.redraw_armed &= !wake;
        if wake { shared.wakes.borrow().redraw.clone() } else { None }
    }

    #[inline(never)]
    fn wake_for_redraw(&mut self, shared: &SessionShared, outbox: &mut Outbox) {
        if let Some(wake) = self.take_redraw_wake(shared) {
            outbox.push(move || wake());
        }
    }

    #[inline(never)]
    fn publish_frame(
        &mut self,
        shared: &SessionShared,
        #[cfg(has_webgl)] slot: Option<(usize, Option<Published>)>,
        result: FrameResult,
        outbox: &mut Outbox,
    ) {
        #[cfg(has_webgl)]
        if let Some((slot, published)) = slot {
            self.end_slot(slot, published);
        }
        self.frame_generation = self.frame_generation.max(result.frame_generation);
        self.results.push(result);
        let wake = !self.frame_woken;
        self.frame_woken = true;
        if wake && let Some(wake) = shared.wakes.borrow().frame.clone() {
            outbox.push(move || wake());
        }
    }

    #[inline(never)]
    fn publish_unrendered(
        &mut self,
        shared: &SessionShared,
        origin: DemandOrigin,
        disposition: FrameDisposition,
        generation: u64,
        outbox: &mut Outbox,
    ) {
        let result = FrameResult::unrendered(origin, disposition, generation);
        self.publish_frame(
            shared,
            #[cfg(has_webgl)]
            None,
            result,
            outbox,
        );
    }

    #[inline(never)]
    fn forward(&mut self, events: Vec<RendererEvent>) {
        if events.iter().any(|event| matches!(event, RendererEvent::ResourceError(_))) {
            self.still_failing = self.pending_still_image();
        }
        if let Some(map_events) = &self.map_events {
            for event in events {
                map_events.push(event);
            }
        }
    }

    fn forward_events(&mut self) {
        if let Some(renderer) = self.gfx.as_mut().and_then(|gfx| gfx.target.renderer_mut()) {
            renderer.receive_tiles();
        }
        let events = self.renderer_events.take();
        self.forward(events);
    }

    #[inline(never)]
    fn drain_demands(
        &mut self,
        shared: &SessionShared,
        only_mode: Option<DemandMode>,
        disposition: FrameDisposition,
        outbox: &mut Outbox,
    ) -> bool {
        let latest = self.latest_generation();
        let mut ended = false;
        if only_mode.is_none() {
            #[cfg(has_webgl)]
            for demand in std::mem::take(&mut self.parked) {
                ended = true;
                self.publish_unrendered(shared, DemandOrigin::Host(demand.token), disposition, latest, outbox);
            }
        }
        let mut i = 0;
        while i < self.work.len() {
            if let WasmWork::Demand(demand) = self.work[i]
                && only_mode.is_none_or(|m| demand.mode == m)
            {
                self.work.remove(i);
                ended = true;
                self.publish_unrendered(shared, DemandOrigin::Host(demand.token), disposition, latest, outbox);
            } else {
                i += 1;
            }
        }
        let mut i = 0;
        while i < self.waiting.len() {
            if only_mode.is_none_or(|m| self.waiting[i].0.mode == m) {
                let (demand, _) = self.waiting.remove(i);
                ended = true;
                self.publish_unrendered(shared, DemandOrigin::Host(demand.token), disposition, latest, outbox);
            } else {
                i += 1;
            }
        }
        if only_mode.is_none() && self.still.take().is_some() {
            self.publish_unrendered(shared, DemandOrigin::StillImage, disposition, latest, outbox);
        }
        ended
    }

    fn end_demands(&mut self, shared: &SessionShared, disposition: FrameDisposition, outbox: &mut Outbox) -> bool {
        self.drain_demands(shared, None, disposition, outbox)
    }

    #[inline(never)]
    fn fail_work(&mut self, shared: &SessionShared, outbox: &mut Outbox) {
        let latest = self.latest_generation();
        for item in std::mem::take(&mut self.work) {
            match item {
                WasmWork::Demand(demand) => {
                    self.publish_unrendered(
                        shared,
                        DemandOrigin::Host(demand.token),
                        FrameDisposition::TargetNotReady,
                        latest,
                        outbox,
                    );
                }
                WasmWork::Cmd {
                    resolver,
                    #[cfg(has_webgl)]
                    dec_retarget,
                    ..
                } => {
                    #[cfg(has_webgl)]
                    if dec_retarget {
                        self.pending_retargets = self.pending_retargets.saturating_sub(1);
                    }
                    outbox.resolve_inner(resolver, Err(target_lost()));
                }
                #[cfg(has_webgl)]
                WasmWork::ReleaseSlot { .. } | WasmWork::DiscardSlot(_) | WasmWork::ReleaseViewed => {}
                WasmWork::Detach | WasmWork::Finish => {}
            }
        }
    }

    #[inline(never)]
    fn drop_gfx(&mut self) {
        let Some(mut gfx) = self.gfx.take() else { return };
        self.graphics_objects = 0;
        let abandoned = self.lifecycle == RenderSessionState::Abandoned;
        if (self.keep_graphics || abandoned)
            && let Some(renderer) = gfx.target.renderer_mut()
        {
            renderer.lose_context();
        }
        if self.keep_graphics {
            std::mem::forget(gfx);
        } else {
            #[cfg(has_webgl)]
            if self.views != 0 {
                self.viewed_teardown = true;
                gfx.target.tear_down_renderer();
                self.viewed = Some(gfx.target);
            }
        }
    }

    #[inline(never)]
    fn tear_down(&mut self, shared: &SessionShared, outbox: &mut Outbox) {
        self.end_demands(shared, FrameDisposition::TargetNotReady, outbox);
        self.torn_down = true;
        if let Some(reader) = self.reader.take() {
            reader.set_waker(None);
        }
        self.renderer_events.set_waker(None);
        self.forward_events();
        self.drop_gfx();
        self.map_events = None;
        self.map_published = None;
        self.sources = None;
        self.init = None;
        self.has_frame = false;
        if let Some(attach) = self.attach.take() {
            outbox.resolve(attach, Err(target_lost()));
        }
    }

    fn fail_if_device_lost(&mut self, shared: &SessionShared, outbox: &mut Outbox) -> bool {
        let Some(gfx) = self.gfx.as_ref() else { return false };
        let Some(error) = gfx.target.device().lost() else { return false };
        if let Some(message) = gfx.target.device().lost_message() {
            mln_style::log::emit_wasm(mln_style::log::LEVEL_ERROR, log_target::RENDER, message);
        } else {
            mln_engine::log_error!(target: log_target::RENDER, error = %error.message, "device lost");
        }
        self.fail(shared, error, outbox);
        true
    }

    #[inline(never)]
    fn fail(&mut self, shared: &SessionShared, error: Error, outbox: &mut Outbox) {
        if self.gfx.is_some() && self.lifecycle == RenderSessionState::Attached {
            self.lifecycle = RenderSessionState::Failed;
            self.failure = Some(error);
            self.end_demands(shared, FrameDisposition::Failed, outbox);
            self.drop_gfx();
            self.fail_work(shared, outbox);
        }
    }

    #[inline(never)]
    fn fail_attach(&mut self, shared: &SessionShared, error: Error, outbox: &mut Outbox) {
        if self.lifecycle == RenderSessionState::Attaching {
            self.lifecycle = RenderSessionState::Failed;
            self.failure = Some(error);
        }
        self.drop_gfx();
        if let Some(attach) = self.attach.take() {
            outbox.resolve(attach, Err(error));
        }
        self.end_demands(shared, FrameDisposition::Failed, outbox);
        self.fail_work(shared, outbox);
    }

    #[cfg(has_webgl)]
    #[inline(never)]
    fn pick_slot(&mut self) -> RingPick {
        if self.ring.is_empty() {
            return RingPick::None;
        }
        if self.ring.iter().all(|slot| slot.quarantined) {
            return RingPick::Quarantined;
        }
        let mut empty = None;
        let mut oldest: Option<(usize, u64)> = None;
        for (index, slot) in self.ring.iter().enumerate() {
            if slot.busy() {
                continue;
            }
            match &slot.frame {
                None => {
                    empty = Some(index);
                    break;
                }
                Some(frame) => {
                    let generation = frame.result.frame_generation;
                    if oldest.is_none_or(|(_, best)| generation < best) {
                        oldest = Some((index, generation));
                    }
                }
            }
        }
        let Some(index) = empty.or_else(|| oldest.map(|(index, _)| index)) else { return RingPick::Full };
        let slot = &mut self.ring[index];
        slot.rendering = true;
        slot.frame = None;
        RingPick::Slot(index)
    }

    #[cfg(has_webgl)]
    fn end_slot(&mut self, slot: usize, published: Option<Published>) {
        if let Some(entry) = self.ring.get_mut(slot) {
            entry.rendering = false;
            entry.frame = published;
        }
    }

    #[inline(never)]
    fn render(
        &mut self,
        origin: DemandOrigin,
        update: &Update,
        #[cfg(has_webgl)] slot: Option<usize>,
    ) -> RenderedFrame {
        let not_ready = |events: Vec<RendererEvent>, #[cfg(has_webgl)] slot_out: Option<(usize, Option<Published>)>| {
            RenderedFrame {
                result: FrameResult::unrendered(origin, FrameDisposition::TargetNotReady, update.generation),
                events,
                #[cfg(has_webgl)]
                slot: slot_out,
            }
        };
        let ready = self.gfx.as_mut().is_some_and(|gfx| gfx.target.ready_for_frame());
        let Some(gfx) = self.gfx.as_mut().filter(|_| ready) else {
            #[cfg(has_webgl)]
            if let Some(slot) = slot {
                self.end_slot(slot, None);
            }
            return not_ready(
                Vec::new(),
                #[cfg(has_webgl)]
                None,
            );
        };
        #[cfg(has_webgl)]
        if let Some(slot) = slot
            && gfx.target.select_slot(slot).is_err()
        {
            self.end_slot(slot, None);
            return not_ready(Vec::new(), None);
        }
        let handoff = gfx.target.render(&update.parameters);
        self.graphics_objects = self.graphics_objects.max(WasmGfx::OBJECTS);
        let mut events = self.renderer_events.take();
        let dropped = matches!(handoff, Some(Err(_)))
            || (gfx.target.is_presenting() && matches!(handoff, Some(Ok(Handoff::Dropped))));
        let outcome = if origin != DemandOrigin::StillImage {
            FrameOutcome::ForDemand
        } else if dropped {
            FrameOutcome::Dropped
        } else {
            FrameOutcome::Handed
        };
        disown_still(&mut events, outcome);
        if dropped {
            return not_ready(
                events,
                #[cfg(has_webgl)]
                slot.map(|slot| (slot, None)),
            );
        }
        let projection = gfx.target.renderer().and_then(Renderer::frame_projection);
        // The previous render's sources may hold the last references to
        // replaced data, which the renderer's workers free instead for
        // interactive frames. Still images drop them before completing.
        let sources = update.parameters.style.sources();
        if let Some(previous) = self.sources.replace(Arc::clone(sources))
            && !Arc::ptr_eq(&previous, sources)
            && let Some(renderer) = gfx.target.renderer()
        {
            if origin == DemandOrigin::StillImage {
                drop(previous);
            } else {
                renderer.drop_on_workers(previous);
            }
        }
        self.rendered_update = update.generation;
        self.rendered_generation = self.generation;
        let mut report = None;
        for event in events.iter().rev() {
            if let RendererEvent::RenderFrameFinished { mode, needs_repaint, repaint_at, .. } = event {
                report = Some(FrameReport { mode: *mode, needs_repaint: *needs_repaint || repaint_at.is_some() });
                break;
            }
        }
        let result = match report {
            Some(report) => {
                self.has_frame = true;
                let frame_generation = self.frame_generation + 1;
                FrameResult {
                    disposition: FrameDisposition::Rendered,
                    origin,
                    map_update_generation: update.generation,
                    generation: self.generation,
                    frame_generation,
                    needs_repaint: report.needs_repaint,
                    view: Some(update.parameters.view.map_view(self.scale_factor)),
                    mode: report.mode,
                    projection,
                }
            }
            None => FrameResult::unrendered(origin, FrameDisposition::NoUpdate, update.generation),
        };
        #[cfg(has_webgl)]
        let slot = slot.map(|slot| {
            let published = match handoff {
                Some(Ok(Handoff::GivenBack { slot: given, sync })) if given == slot && result.view.is_some() => {
                    let device = self.gfx.as_ref().map(|gfx| gfx.target.device().clone());
                    let texture =
                        self.ring_textures.as_ref().zip(device).and_then(|(ring, device)| ring.texture(slot, &device));
                    Some(Published { result: result.clone(), sync, texture })
                }
                _ => None,
            };
            (slot, published)
        });
        RenderedFrame {
            result,
            events,
            #[cfg(has_webgl)]
            slot,
        }
    }

    #[inline(never)]
    fn evaluate_demand(
        &mut self,
        shared: &SessionShared,
        demand: FrameDemand,
        outbox: &mut Outbox,
    ) -> Option<FrameDemand> {
        let origin = DemandOrigin::Host(demand.token);
        let latest = self.latest();
        let latest_generation = latest.as_ref().map_or(0, |update| update.generation);
        self.fail_if_device_lost(shared, outbox);
        if self.gfx.is_none() {
            let disposition = if self.lifecycle == RenderSessionState::Failed {
                FrameDisposition::Failed
            } else {
                FrameDisposition::TargetNotReady
            };
            self.publish_unrendered(shared, origin, disposition, latest_generation, outbox);
            return None;
        }
        let changed = latest_generation != self.rendered_update || self.generation != self.rendered_generation;
        let rendered = match latest {
            Some(update) if demand.mode == DemandMode::Force || changed => {
                #[cfg(has_webgl)]
                let slot = match self.pick_slot() {
                    RingPick::Full => return Some(demand),
                    RingPick::Quarantined => {
                        self.publish_unrendered(
                            shared,
                            origin,
                            FrameDisposition::TargetNotReady,
                            latest_generation,
                            outbox,
                        );
                        return None;
                    }
                    RingPick::None => None,
                    RingPick::Slot(slot) => Some(slot),
                };
                let frame = self.render(
                    origin,
                    &update,
                    #[cfg(has_webgl)]
                    slot,
                );
                let rendered = frame.result.disposition == FrameDisposition::Rendered;
                self.publish_frame(
                    shared,
                    #[cfg(has_webgl)]
                    frame.slot,
                    frame.result,
                    outbox,
                );
                self.forward(frame.events);
                rendered
            }
            _ if demand.mode == DemandMode::WaitForUpdate => {
                self.waiting.push((demand, latest_generation));
                return None;
            }
            _ => {
                self.publish_unrendered(shared, origin, FrameDisposition::NoUpdate, latest_generation, outbox);
                false
            }
        };
        if self.latest_generation() != latest_generation
            || (rendered && self.map_published.as_ref().is_some_and(|p| p.animating()))
        {
            self.wake_for_redraw(shared, outbox);
        }
        None
    }

    #[inline(never)]
    fn serve_still(&mut self, shared: &SessionShared, outbox: &mut Outbox) {
        let pending = self.pending_still_image();
        if self.still.as_ref().is_some_and(|still| still.request != pending) {
            self.still = None;
            let latest = self.latest_generation();
            self.publish_unrendered(shared, DemandOrigin::StillImage, FrameDisposition::NoUpdate, latest, outbox);
        }
        if pending == 0 {
            return;
        }
        if self.still.is_none() {
            #[cfg(has_webgl)]
            let ring_ok = self.ring.is_empty() || !self.ring.iter().all(|slot| slot.quarantined);
            #[cfg(not(has_webgl))]
            let ring_ok = true;
            let can_render = !self.torn_down
                && self.reader.is_some()
                && self.gfx.is_some()
                && self.lifecycle == RenderSessionState::Attached
                && self.has_target
                && ring_ok;
            if pending <= self.still_rendered || !can_render {
                return;
            }
            self.still = Some(StillDemand { request: pending, tried: None });
        }
        if pending == self.still_failing {
            return;
        }
        let Some(update) = self.latest() else { return };
        let asks = update.parameters.still_image_request && update.parameters.still_image_request_id == pending;
        let tried = self.still.as_ref().and_then(|still| still.tried);
        #[cfg(has_webgl)]
        let retargeting = self.pending_retargets != 0;
        #[cfg(not(has_webgl))]
        let retargeting = false;
        if !asks || tried == Some(update.generation) || retargeting {
            return;
        }
        if !self.gfx.as_mut().is_some_and(|gfx| gfx.target.ready_for_frame()) {
            if self.gfx.as_ref().is_some_and(|gfx| gfx.target.is_offscreen()) {
                self.still = None;
                self.still_rendered = pending;
                self.publish_unrendered(
                    shared,
                    DemandOrigin::StillImage,
                    FrameDisposition::NoUpdate,
                    update.generation,
                    outbox,
                );
                self.forward(vec![RendererEvent::ResourceError(crate::err::kind(ErrorKind::InvalidState))]);
            }
            return;
        }
        if self.fail_if_device_lost(shared, outbox) {
            return;
        }
        #[cfg(has_webgl)]
        let slot = match self.pick_slot() {
            RingPick::Full => return,
            RingPick::Quarantined => {
                self.still = None;
                return self.publish_unrendered(
                    shared,
                    DemandOrigin::StillImage,
                    FrameDisposition::TargetNotReady,
                    update.generation,
                    outbox,
                );
            }
            RingPick::None => None,
            RingPick::Slot(slot) => Some(slot),
        };
        let frame = self.render(
            DemandOrigin::StillImage,
            &update,
            #[cfg(has_webgl)]
            slot,
        );
        let fails = frame.events.iter().any(|event| match event {
            RendererEvent::ResourceError(_) => true,
            RendererEvent::RenderFrameFinished { error, still_image_request_id, .. } => {
                error.is_some() && *still_image_request_id == pending
            }
            _ => false,
        });
        if fails {
            self.still = None;
            self.still_rendered = pending;
            let result =
                FrameResult::unrendered(DemandOrigin::StillImage, FrameDisposition::NoUpdate, update.generation);
            self.publish_frame(
                shared,
                #[cfg(has_webgl)]
                frame.slot.map(|(slot, _)| (slot, None)),
                result,
                outbox,
            );
            return self.forward(frame.events);
        }
        match frame.result.disposition {
            FrameDisposition::Rendered => {
                self.still = None;
                self.still_rendered = pending;
                self.publish_frame(
                    shared,
                    #[cfg(has_webgl)]
                    frame.slot,
                    frame.result,
                    outbox,
                );
                self.forward(frame.events);
            }
            disposition => {
                if disposition == FrameDisposition::NoUpdate
                    && let Some(still) = self.still.as_mut()
                {
                    still.tried = Some(update.generation);
                }
                #[cfg(has_webgl)]
                if let Some((slot, published)) = frame.slot {
                    self.end_slot(slot, published);
                }
                self.forward(frame.events);
            }
        }
    }

    fn renderer(&mut self) -> Result<&mut Renderer, Error> {
        self.gfx.as_mut().and_then(|gfx| gfx.target.renderer_mut()).ok_or_else(target_lost)
    }

    fn set_scale_factor(&mut self, scale_factor: f64) -> Result<(), Error> {
        if scale_factor != self.scale_factor {
            self.renderer()?.set_pixel_ratio(scale_factor as f32);
            self.scale_factor = scale_factor;
        }
        Ok(())
    }

    fn target_changed(&mut self, size: Size, has_target: Option<bool>) {
        self.has_frame = false;
        self.size = size;
        self.generation += 1;
        if let Some(has_target) = has_target {
            self.has_target = has_target;
        }
    }

    fn cluster_data(&mut self, source_id: &str, cluster_id: u32) -> Result<ClusterData, Error> {
        const ZOOM_BITS: u32 = 0x1F;
        self.renderer()?;
        let source = self
            .sources
            .as_ref()
            .and_then(|sources| sources.get(source_id))
            .ok_or_else(|| crate::err::kind(ErrorKind::NotFound))?;
        let geojson = SourceData::<GeoJsonSourceType>::recover(source)
            .ok_or_else(|| crate::err::kind(ErrorKind::InvalidArgument))?;
        if !geojson.options.options.cluster {
            return Err(crate::err::kind(ErrorKind::InvalidArgument));
        }
        let data = geojson.description::<Arc<dyn GeoJSONData>>().cloned();
        let children = data
            .as_deref()
            .and_then(|data| data.clusters())
            .filter(|_| cluster_id & ZOOM_BITS != 0)
            .and_then(|clusters| clusters.children(cluster_id).ok())
            .filter(|children| !children.is_empty());
        match (data, children) {
            (Some(data), Some(children)) => Ok((data, children)),
            _ => Err(crate::err::kind(ErrorKind::NotFound)),
        }
    }

    fn take_waiters(&mut self) -> SessionWaiters {
        (self.attach.take(), std::mem::take(&mut self.detach_waiters), std::mem::take(&mut self.release_waiters))
    }
}

type ClusterData = (Arc<dyn GeoJSONData>, Vec<mln_style::feature::Feature<f64>>);
type SessionWaiters = (Option<Resolver<()>>, Vec<Resolver<()>>, Vec<Resolver<()>>);

#[inline(never)]
fn settle_waiters(waiters: SessionWaiters, detached: Result<(), Error>) {
    let (attach, detaches, releases) = waiters;
    if let Some(attach) = attach {
        attach.resolve(Err(target_lost()));
    }
    for waiter in detaches {
        waiter.resolve(detached);
    }
    for waiter in releases {
        waiter.resolve(Ok(()));
    }
}

#[inline(never)]
fn resize_map(shared: &SessionShared, size: Size, scale_factor: f64) -> Result<Applied, Error> {
    let map = shared.inner.borrow().map.clone();
    match map {
        Some(map) => map.resize_for_session_now(size, scale_factor),
        None => Err(target_lost()),
    }
}

impl SessionShared {
    /// Takes the host's frame and redraw wakes, and its driver-work wake when
    /// `driver_work` says so, for the caller to drop once nothing is borrowed.
    fn retire_wakes(&self, driver_work: bool) -> SessionWakes {
        let mut wakes = self.wakes.borrow_mut();
        SessionWakes {
            frame: wakes.frame.take(),
            redraw: wakes.redraw.take(),
            driver_work: if driver_work { wakes.driver_work.take() } else { None },
        }
    }

    fn enter_call(&self) -> InCall<'_> {
        InCall { shared: self, previous: self.in_call.swap(true, Ordering::SeqCst) }
    }

    fn hold_sending(&self) -> Sending<'_> {
        self.sending_depth.fetch_add(1, Ordering::Relaxed);
        Sending { depth: &self.sending_depth }
    }

    pub(crate) fn is_released(&self) -> bool {
        self.inner.borrow().released
    }

    #[inline(never)]
    fn schedule(&self) {
        let preparing = self.inner.try_borrow_mut().is_ok_and(|mut inner| {
            inner.dirty = true;
            inner.preparing
        });
        match self.driver {
            Driver::CoreWorker => crate::web::pump::wake(),
            Driver::CallerThread => {
                if !preparing && self.driver_armed.swap(false, Ordering::SeqCst) {
                    let wake = self.wakes.borrow().driver_work.clone();
                    if let Some(wake) = wake {
                        wake_unlocked(&wake);
                    }
                }
            }
        }
    }

    fn pump_step(weak: &Weak<Self>) -> bool {
        let Some(shared) = weak.upgrade() else { return false };
        let _ = shared.drive_one();
        !shared.inner.borrow().is_done()
    }

    #[inline(never)]
    fn drive_init(
        self: &Arc<Self>,
        init: WasmInit,
        overlay: Option<SurfaceOverlay>,
        map: Option<Map>,
        outbox: &mut Outbox,
    ) {
        let (attaching, events) = {
            let inner = self.inner.borrow();
            (inner.lifecycle == RenderSessionState::Attaching, inner.renderer_events.clone())
        };
        if !attaching {
            return;
        }
        let size = init.size;
        let gfx = match WasmGfx::new(init, overlay, &events) {
            Ok(gfx) => gfx,
            Err(error) => {
                self.inner.borrow_mut().fail_attach(self, error, outbox);
                return;
            }
        };
        let abandon_keeps = gfx.target.device().abandon_keeps_graphics();
        {
            let mut inner = self.inner.borrow_mut();
            inner.graphics_objects = WasmGfx::OBJECTS - 1;
            inner.abandon_keeps_graphics = abandon_keeps;
            inner.gfx = Some(gfx);
        }
        let weak_schedule = Arc::downgrade(self);
        let schedule_wake: Wake = Arc::new(move || {
            if let Some(shared) = weak_schedule.upgrade() {
                shared.schedule();
            }
        });
        let bound = match map {
            Some(map) => map.bind_session_now(self.id, size, Arc::clone(&schedule_wake)),
            None => Err(target_lost()),
        };
        let mut inner = self.inner.borrow_mut();
        match bound {
            Ok((reader, map_events, published)) => {
                if !inner.torn_down {
                    let weak_reader = Arc::downgrade(self);
                    let is_caller = self.driver == Driver::CallerThread;
                    reader.set_waker(Some(Arc::new(move || {
                        if let Some(shared) = weak_reader.upgrade() {
                            if is_caller {
                                let wake = shared
                                    .inner
                                    .try_borrow_mut()
                                    .ok()
                                    .and_then(|mut inner| inner.take_redraw_wake(&shared));
                                if let Some(wake) = wake {
                                    wake();
                                }
                            }
                            shared.schedule();
                        }
                    })));
                    inner.renderer_events.set_waker(Some(schedule_wake));
                    inner.reader = Some(reader);
                    inner.map_events = Some(map_events);
                    inner.map_published = Some(published);
                    if inner.lifecycle == RenderSessionState::Attaching {
                        inner.lifecycle = RenderSessionState::Attached;
                    }
                    if let Some(attach) = inner.attach.take() {
                        outbox.resolve(attach, Ok(()));
                    }
                    if inner.gfx.is_some() && inner.latest().is_some() {
                        inner.wake_for_redraw(self, outbox);
                    }
                }
            }
            Err(error) => inner.fail_attach(self, error, outbox),
        }
    }

    /// Runs one step of session work. Returns `true` if more immediate work remains.
    #[inline(never)]
    fn drive_one(self: &Arc<Self>) -> bool {
        let _call = self.enter_call();
        let mut outbox = Outbox::default();

        // Phase 1: check preparing / abandoned / init, or pop next work item.
        let item = {
            let mut inner = self.inner.borrow_mut();
            if inner.preparing {
                return false;
            }
            if !inner.torn_down && inner.lifecycle == RenderSessionState::Abandoned {
                inner.tear_down(self, &mut outbox);
            }
            if let Some(init) = inner.init.take() {
                let overlay = inner.overlay.take();
                let map = inner.map.clone();
                drop(inner);
                self.drive_init(init, overlay, map, &mut outbox);
                outbox.deliver();
                return !self.inner.borrow().work.is_empty();
            }
            inner.forward_events();
            #[cfg(has_webgl)]
            {
                while let Some(&demand) = inner.parked.first() {
                    if inner.evaluate_demand(self, demand, &mut outbox).is_some() {
                        break;
                    }
                    inner.parked.remove(0);
                }
                if (inner.parked.is_empty() || !matches!(inner.work.first(), Some(WasmWork::Demand(_))))
                    && !inner.work.is_empty()
                {
                    Some(inner.work.remove(0))
                } else {
                    None
                }
            }
            #[cfg(not(has_webgl))]
            {
                (!inner.work.is_empty()).then(|| inner.work.remove(0))
            }
        };

        if let Some(item) = item {
            self.execute_work(item, &mut outbox);
        }

        // Phase 3: still image, waiting demands, and redraw wake.
        let more = {
            let mut inner = self.inner.borrow_mut();
            if !inner.torn_down && inner.reader.is_some() {
                inner.serve_still(self, &mut outbox);
                let latest = inner.latest_generation();
                #[cfg(has_webgl)]
                let retargeting = inner.pending_retargets != 0;
                #[cfg(not(has_webgl))]
                let retargeting = false;
                if !retargeting {
                    let mut i = 0;
                    while i < inner.waiting.len() {
                        if latest > inner.waiting[i].1 {
                            let (demand, _) = inner.waiting.remove(i);
                            if let Some(parked) = inner.evaluate_demand(self, demand, &mut outbox) {
                                #[cfg(has_webgl)]
                                inner.parked.push(parked);
                                #[cfg(not(has_webgl))]
                                let _ = parked;
                            }
                        } else {
                            i += 1;
                        }
                    }
                }
                #[cfg(has_webgl)]
                let no_parked = inner.parked.is_empty();
                #[cfg(not(has_webgl))]
                let no_parked = true;
                if inner.gfx.is_some()
                    && inner.work.is_empty()
                    && no_parked
                    && inner.latest().is_some_and(|u| u.generation != inner.rendered_update)
                {
                    inner.wake_for_redraw(self, &mut outbox);
                }
            }
            #[cfg(has_webgl)]
            let can_pop = inner.parked.is_empty() || !matches!(inner.work.first(), Some(WasmWork::Demand(_)));
            #[cfg(not(has_webgl))]
            let can_pop = true;
            let has_more = !inner.finished && !inner.work.is_empty() && can_pop;
            inner.dirty = has_more;
            has_more
        };

        outbox.deliver();
        more
    }

    #[inline(never)]
    fn execute_work(self: &Arc<Self>, item: WasmWork, outbox: &mut Outbox) {
        match item {
            WasmWork::Demand(demand) => {
                let map = self.inner.borrow().map.clone();
                if let Some(map) = map {
                    map.sample_frame_now();
                }
                let mut inner = self.inner.borrow_mut();
                if inner.torn_down
                    || !matches!(inner.lifecycle, RenderSessionState::Attaching | RenderSessionState::Attached)
                {
                    inner.publish_unrendered(
                        self,
                        DemandOrigin::Host(demand.token),
                        FrameDisposition::TargetNotReady,
                        0,
                        outbox,
                    );
                } else if let Some(parked) = inner.evaluate_demand(self, demand, outbox) {
                    #[cfg(has_webgl)]
                    inner.parked.push(parked);
                    #[cfg(not(has_webgl))]
                    let _ = parked;
                }
            }
            WasmWork::Cmd {
                resolver,
                #[cfg(has_webgl)]
                dec_retarget,
                cmd,
            } => {
                let result = self.execute_cmd(*cmd, outbox);
                #[cfg(has_webgl)]
                if dec_retarget {
                    let mut inner = self.inner.borrow_mut();
                    inner.pending_retargets = inner.pending_retargets.saturating_sub(1);
                }
                outbox.resolve_inner(resolver, result);
            }
            #[cfg(has_webgl)]
            WasmWork::ReleaseSlot { slot, consumer } => {
                let mut inner = self.inner.borrow_mut();
                let kind = consumer.sync.kind;
                let (quarantine, fail_err) = match inner.gfx.as_mut() {
                    Some(gfx) if gfx.target.ring_released() => (kind != SyncKind::CpuComplete, None),
                    Some(gfx) => match gfx.target.release_slot(slot, consumer) {
                        Ok(()) => (false, None),
                        Err(error) => (kind != SyncKind::CpuComplete, Some(error)),
                    },
                    None => (kind != SyncKind::CpuComplete, Some(target_lost())),
                };
                if let Some(entry) = inner.ring.get_mut(slot) {
                    entry.acquired = false;
                    entry.quarantined |= quarantine;
                }
                if let Some(error) = fail_err {
                    inner.fail(self, error, outbox);
                }
            }
            #[cfg(has_webgl)]
            WasmWork::DiscardSlot(slot) => {
                if let Some(gfx) = self.inner.borrow_mut().gfx.as_mut() {
                    let _ = gfx.target.discard_slot(slot);
                }
            }
            #[cfg(has_webgl)]
            WasmWork::ReleaseViewed => {
                let mut inner = self.inner.borrow_mut();
                if inner.viewed.take().is_some() && inner.finished {
                    inner.pump_step = None;
                }
            }
            WasmWork::Detach => {
                let map = {
                    let mut inner = self.inner.borrow_mut();
                    inner.tear_down(self, outbox);
                    inner.map.clone()
                };
                if let Some(map) = map {
                    map.unbind_session_now(self.id);
                }
                self.finish_inner(outbox);
            }
            WasmWork::Finish => {
                self.finish_inner(outbox);
            }
        }
    }

    #[inline(never)]
    fn execute_cmd(&self, cmd: SessionCmd, outbox: &mut Outbox) -> Result<BoxedValue, Error> {
        let resized = match &cmd {
            SessionCmd::Resize { size, scale_factor } | SessionCmd::SetSurface { size, scale_factor, .. } => {
                Some(resize_map(self, *size, *scale_factor)?)
            }
            #[cfg(has_webgl)]
            SessionCmd::SetRing { size, scale_factor, .. } => Some(resize_map(self, *size, *scale_factor)?),
            _ => None,
        };
        let mut inner = self.inner.borrow_mut();
        match cmd {
            SessionCmd::Resize { size, scale_factor } => {
                let applied = resized.ok_or_else(target_lost)?;
                let physical = physical_size(size, scale_factor)?;
                // A resize to the size and scale factor that the target has
                // already changes nothing, and keeps the frame it holds.
                if inner.size == size && inner.scale_factor == scale_factor {
                    inner.gfx.as_ref().ok_or_else(target_lost)?;
                    return Ok(Box::new(applied));
                }
                inner.set_scale_factor(scale_factor)?;
                let gfx = inner.gfx.as_mut().ok_or_else(target_lost)?;
                gfx.target.resize(physical);
                inner.target_changed(size, None);
                inner.wake_for_redraw(self, outbox);
                Ok(Box::new(applied))
            }
            #[cfg(has_webgl)]
            SessionCmd::SetRing { size, scale_factor, ring } => {
                let applied = resized.ok_or_else(target_lost)?;
                inner.set_scale_factor(scale_factor)?;
                let same_size = inner.size == size;
                let same_ring = inner.ring_textures.as_ref() == Some(&ring);
                let gfx = inner.gfx.as_mut().ok_or_else(target_lost)?;
                if same_ring && !gfx.target.ring_released() && same_size {
                    let latest = inner.latest_generation();
                    for (_, seen) in &mut inner.waiting {
                        *seen = latest;
                    }
                    return Ok(Box::new((applied, GpuSync::of(SyncKind::CpuComplete))));
                }
                let sync = gfx.target.set_ring(ring.clone())?;
                let old = inner.ring_textures.replace(ring);
                let mut qmask = 0u64;
                if let (Some(ring), Some(old)) = (inner.ring_textures.as_ref(), old.as_ref()) {
                    for slot in 0..inner.ring.len().min(64) {
                        if inner
                            .ring
                            .iter()
                            .enumerate()
                            .any(|(old_slot, entry)| entry.quarantined && ring.same_texture(slot, old, old_slot))
                        {
                            qmask |= 1u64 << slot;
                        }
                    }
                }
                for (slot, entry) in inner.ring.iter_mut().enumerate() {
                    entry.frame = None;
                    entry.quarantined = slot < 64 && (qmask & (1u64 << slot)) != 0;
                }
                inner.target_changed(size, Some(true));
                inner.wake_for_redraw(self, outbox);
                let waiting = std::mem::take(&mut inner.waiting);
                for (demand, _) in waiting {
                    inner.parked.push(demand);
                }
                Ok(Box::new((applied, sync)))
            }
            SessionCmd::SetSurface { size, scale_factor, surface } => {
                let applied = resized.ok_or_else(target_lost)?;
                {
                    let target = &inner.gfx.as_ref().ok_or_else(target_lost)?.target;
                    if target.is_offscreen() || target.is_borrowed() {
                        return Err(crate::err::kind(ErrorKind::Unsupported));
                    }
                }
                let physical = physical_size(size, scale_factor)?;
                inner.set_scale_factor(scale_factor)?;
                let overlay = inner.overlay.take();
                let events = inner.renderer_events.clone();
                let gfx = inner.gfx.as_mut().ok_or_else(target_lost)?;
                let tile_cache_enabled = gfx.target.renderer().is_some_and(Renderer::tile_cache_enabled);
                let replaced = gfx.target.set_surface(surface, overlay, physical);
                match replaced {
                    Ok(true) => gfx.make_renderer(&events, scale_factor as f32, tile_cache_enabled),
                    Ok(false) => {}
                    Err(_) => gfx.target.resize(physical),
                }
                let replaced = replaced.map(drop);
                inner.target_changed(size, replaced.is_ok().then_some(true));
                if replaced.is_ok() {
                    inner.wake_for_redraw(self, outbox);
                }
                replaced?;
                Ok(Box::new(applied))
            }
            SessionCmd::ReleaseTarget => {
                let gfx = inner.gfx.as_mut().ok_or_else(target_lost)?;
                let sync = gfx.target.release_surface()?;
                inner.has_frame = false;
                inner.has_target = false;
                // The next target's first update wakes the host again.
                inner.redraw_armed = true;
                #[cfg(has_webgl)]
                {
                    inner.ring_textures = None;
                    for slot in &mut inner.ring {
                        slot.frame = None;
                        slot.quarantined = false;
                    }
                }
                inner.end_demands(self, FrameDisposition::TargetNotReady, outbox);
                Ok(Box::new(sync))
            }
            SessionCmd::Unit(unit) => {
                match unit {
                    UnitCmd::Barrier => {
                        let ended = inner.end_demands(self, FrameDisposition::NoUpdate, outbox);
                        if ended
                            && inner.gfx.is_some()
                            && inner.latest().is_some_and(|u| u.generation != inner.rendered_update)
                        {
                            inner.wake_for_redraw(self, outbox);
                        }
                    }
                    UnitCmd::ReduceMemoryUse => {
                        let gfx = inner.gfx.as_mut().ok_or_else(target_lost)?;
                        gfx.target.with_renderer(|r, gpu| r.reduce_memory_use(gpu)).ok_or_else(target_lost)?;
                    }
                    UnitCmd::ClearData => {
                        let gfx = inner.gfx.as_mut().ok_or_else(target_lost)?;
                        gfx.target.with_renderer(|r, gpu| r.clear_data(gpu)).ok_or_else(target_lost)?;
                        inner.rendered_update = 0;
                        if let Some(still) = inner.still.as_mut() {
                            still.tried = None;
                        }
                        inner.wake_for_redraw(self, outbox);
                    }
                    UnitCmd::DumpDebugLogs => {
                        inner.renderer()?.dump_debug_logs();
                    }
                }
                Ok(Box::new(()))
            }
            SessionCmd::ReadTexture => {
                let has_frame = inner.has_frame;
                let gfx = inner.gfx.as_mut().ok_or_else(target_lost)?;
                if !gfx.target.is_offscreen() {
                    return Err(crate::err::kind(ErrorKind::Unsupported));
                }
                if !has_frame {
                    return Err(crate::err::kind(ErrorKind::InvalidState));
                }
                box_result(gfx.target.read_image())
            }
            SessionCmd::QueryRenderedFeatures { geometry, options } => {
                let size = inner.size;
                let features = match geometry.within(size).map(|g| g.points()) {
                    Some(points) => inner.renderer()?.query_rendered_features(&points?, &options)?,
                    None => Vec::new(),
                };
                Ok(Box::new(features))
            }
            SessionCmd::QuerySourceFeatures { source_id, options } => {
                box_result(inner.renderer()?.query_source_features(&source_id, &options))
            }
            SessionCmd::Cluster { source_id, cluster_id, op } => {
                let (data, children) = inner.cluster_data(&source_id, cluster_id)?;
                let clusters = data.clusters().ok_or_else(|| crate::err::kind(ErrorKind::NotFound))?;
                match op {
                    ClusterOp::Children => Ok(Box::new(children)),
                    ClusterOp::Leaves { limit, offset } => box_result(clusters.leaves(cluster_id, limit, offset)),
                    ClusterOp::ExpansionZoom => box_result(clusters.expansion_zoom(cluster_id)),
                }
            }
        }
    }

    #[inline(never)]
    fn finish_inner(self: &Arc<Self>, outbox: &mut Outbox) {
        let (waiters, map, done) = {
            let mut inner = self.inner.borrow_mut();
            inner.fail_work(self, outbox);
            inner.finished = true;
            let done = inner.is_done();
            if done {
                inner.pump_step = None;
            }
            (inner.take_waiters(), inner.map.take(), done)
        };
        if let Some(map) = &map {
            map.release_session_claim(self.id);
        }
        // A caller-driven session keeps its driver-work wake while views keep
        // its target, whose release the host services.
        let wakes = self.retire_wakes(self.driver == Driver::CoreWorker || done);
        let shared = Arc::clone(self);
        // The session stays `Detaching` until its wakes have retired, so a
        // release in between waits for them instead of completing first.
        outbox.push(move || {
            drop(wakes);
            drop(map);
            let extra = {
                let mut inner = shared.inner.borrow_mut();
                if inner.lifecycle == RenderSessionState::Detaching {
                    inner.lifecycle = RenderSessionState::Detached;
                }
                inner.take_waiters()
            };
            settle_waiters(waiters, Ok(()));
            settle_waiters(extra, Ok(()));
        });
    }

    fn start_detach(inner: &mut WasmSessionInner) {
        inner.lifecycle = RenderSessionState::Detaching;
        inner.work.push(WasmWork::Detach);
    }

    #[inline(never)]
    fn dispose_inner(self: &Arc<Self>, mut done: Option<Resolver<()>>, keep_graphics: bool) -> Result<(), Error> {
        enum Action {
            ResolveNow,
            Abandon,
            Schedule,
            Wait,
        }

        let _scope = WakeScope::enter();
        let action = {
            let mut inner = self.inner.borrow_mut();
            if inner.released {
                return Err(released());
            }
            inner.released = true;
            if keep_graphics {
                inner.keep_graphics = true;
            }
            let map_released = inner.map.as_ref().is_some_and(Map::is_released);
            match inner.lifecycle {
                RenderSessionState::Detached | RenderSessionState::Abandoned => Action::ResolveNow,
                _ if keep_graphics => Action::Abandon,
                RenderSessionState::Detaching => {
                    inner.release_waiters.extend(done.take());
                    Action::Wait
                }
                RenderSessionState::Attaching | RenderSessionState::Failed if self.driver == Driver::CallerThread => {
                    inner.release_waiters.extend(done.take());
                    Action::Abandon
                }
                RenderSessionState::Attached if self.driver == Driver::CallerThread && map_released => {
                    inner.release_waiters.extend(done.take());
                    Action::Abandon
                }
                RenderSessionState::Attaching | RenderSessionState::Attached | RenderSessionState::Failed => {
                    Self::start_detach(&mut inner);
                    inner.release_waiters.extend(done.take());
                    Action::Schedule
                }
            }
        };
        match action {
            Action::ResolveNow => {
                drop(self.retire_wakes(true));
                if let Some(done) = done {
                    done.resolve(Ok(()));
                }
            }
            Action::Abandon => {
                if self.abandon_locked(Abandoner::Library, keep_graphics).is_err() {
                    let mut inner = self.inner.borrow_mut();
                    let skip_detach = if keep_graphics {
                        matches!(
                            inner.lifecycle,
                            RenderSessionState::Detaching
                                | RenderSessionState::Detached
                                | RenderSessionState::Abandoned
                        )
                    } else {
                        inner.lifecycle == RenderSessionState::Abandoned
                    };
                    if !skip_detach {
                        Self::start_detach(&mut inner);
                        drop(inner);
                        self.schedule();
                    }
                }
            }
            Action::Schedule => self.schedule(),
            Action::Wait => {}
        }
        Ok(())
    }

    fn dispose(self: &Arc<Self>, done: Option<Resolver<()>>) -> Result<(), Error> {
        self.dispose_inner(done, false)
    }

    fn dispose_keeping_graphics(self: &Arc<Self>) -> Result<(), Error> {
        self.dispose_inner(None, true)
    }

    pub(crate) fn abandon(&self, by: Abandoner) -> Result<u32, Error> {
        let _scope = WakeScope::enter();
        self.abandon_locked(by, false)
    }

    #[inline(never)]
    fn abandon_locked(&self, by: Abandoner, keep_graphics: bool) -> Result<u32, Error> {
        let on_driver = self.driver == Driver::CoreWorker || self.driver_work_taken.load(Ordering::Relaxed);
        if self.in_call.load(Ordering::SeqCst)
            && (on_driver || (self.driver == Driver::CallerThread && by == Abandoner::Host))
        {
            return Err(crate::err::kind(ErrorKind::Busy));
        }
        let off_thread = self.driver == Driver::CallerThread && !on_driver;
        let mut outbox = Outbox::default();
        let (waiters, map, kept, run_teardown) = {
            let mut inner = self.inner.borrow_mut();
            if by == Abandoner::Host && inner.released {
                return Err(released());
            }
            if matches!(inner.lifecycle, RenderSessionState::Detached | RenderSessionState::Abandoned) {
                return Err(crate::err::kind(ErrorKind::InvalidState));
            }
            #[cfg(has_webgl)]
            if by == Abandoner::Host && inner.views != 0 {
                return Err(crate::err::kind(ErrorKind::Busy));
            }
            inner.lifecycle = RenderSessionState::Abandoned;
            inner.keep_graphics |= keep_graphics || off_thread || inner.abandon_keeps_graphics;
            let kept = if inner.keep_graphics { inner.graphics_objects } else { 0 };
            let waiters = inner.take_waiters();
            let map = inner.map.take();
            let run_teardown = !self.in_call.load(Ordering::SeqCst) && self.sending_depth.load(Ordering::Relaxed) == 0;
            if run_teardown {
                inner.tear_down(self, &mut outbox);
                inner.fail_work(self, &mut outbox);
                inner.finished = true;
                if inner.is_done() {
                    inner.pump_step = None;
                }
            } else {
                inner.fail_work(self, &mut outbox);
                inner.work.push(WasmWork::Finish);
            }
            (waiters, map, kept, run_teardown)
        };
        if let Some(map) = &map {
            map.unbind_session_now(self.id);
            map.release_session_claim(self.id);
        }
        // A host's abandon of a caller-driven session keeps its driver-work
        // wake, so the host services the session to let go of its graphics.
        let wakes = self.retire_wakes(self.driver == Driver::CoreWorker || by == Abandoner::Library);
        if !run_teardown && self.driver == Driver::CoreWorker {
            self.schedule();
        }
        if !on_driver {
            self.lease.revoke();
        }
        if kept != 0 {
            mln_engine::log_warn!(target: log_target::RENDER, count = kept, "abandoned graphics kept");
        }
        outbox.deliver();
        drop(wakes);
        drop(map);
        settle_waiters(waiters, Err(target_lost()));
        Ok(kept)
    }
}

#[cfg(feature = "webgpu")]
fn finish_web_gpu_device(weak: &Weak<SessionShared>, made: Result<Device, Error>) {
    if let Some(shared) = weak.upgrade() {
        {
            let mut inner = shared.inner.borrow_mut();
            inner.preparing = false;
            if let Some(init) = inner.init.as_mut() {
                match made {
                    Ok(device) => init.target.set_device(device),
                    Err(error) => init.failure = Some(error),
                }
            }
        }
        shared.schedule();
    }
}

/// Guard held while a session command is enqueued and its completion callback
/// installed, keeping driver wakes deferred until the send completes.
#[doc(hidden)]
pub struct SendScope<'a> {
    sending: Option<Sending<'a>>,
    _wake: WakeScope,
}

/// Attaches a render session to `map` on single-threaded `wasm32`.
pub(crate) fn attach<R>(
    map: &Map,
    target: RenderTarget,
    options: AttachOptions,
    then: impl FnOnce(&RenderSession, Completion<()>) -> R,
) -> Result<R, Error> {
    let _wake = WakeScope::enter();
    let (session, completion) = attach_unlocked(map, target, options)?;
    let out = {
        let _sending = Sending { depth: &session.handle.shared.sending_depth };
        then(&session, completion)
    };
    drop(session);
    Ok(out)
}

#[inline(never)]
fn attach_unlocked(
    map: &Map,
    target: RenderTarget,
    options: AttachOptions,
) -> Result<(RenderSession, Completion<()>), Error> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = SessionId(NEXT_ID.fetch_add(1, Ordering::Relaxed));
    #[cfg(has_webgl)]
    let mut ring_meta = None;
    #[cfg(not(has_webgl))]
    let ring_meta: Option<(usize, SyncKind, SyncKinds)> = None;
    #[cfg(has_webgl)]
    let mut ring_textures = None;
    let (size, target) = match target {
        RenderTarget::Offscreen { size, device } => (size, TargetInit::Offscreen(device)),
        RenderTarget::Surface { size, surface, device } => {
            if device.is_none() && !surface.needs_no_device() {
                return Err(crate::err::kind(ErrorKind::InvalidArgument));
            }
            surface.check_area()?;
            surface.check_pixel_format(device.as_ref())?;
            (size, TargetInit::Surface { surface, device })
        }
        #[cfg(has_webgl)]
        RenderTarget::Borrowed { size, ring: borrowed, device } => {
            let sync = device.borrowed_sync_kinds(&borrowed)?;
            let picked = options
                .producer_sync_kinds
                .pick(sync.producer)
                .ok_or_else(|| crate::err::kind(ErrorKind::Unsupported))?;
            if borrowed.depth() == 0 || borrowed.physical_size().is_empty() {
                return Err(crate::err::kind(ErrorKind::InvalidArgument));
            }
            ring_meta = Some((borrowed.depth(), picked, sync.consumer));
            ring_textures = Some(borrowed.clone());
            (size, TargetInit::Borrowed { ring: borrowed, device, producer: picked })
        }
        #[cfg(not(has_webgl))]
        RenderTarget::Borrowed { .. } => {
            return Err(crate::err::kind(ErrorKind::Unsupported));
        }
        RenderTarget::Exported { .. } => {
            return Err(crate::err::kind(ErrorKind::Unsupported));
        }
    };
    if size.is_empty() {
        return Err(crate::err::kind(ErrorKind::InvalidArgument));
    }
    let needs_web_gpu = target.needs_web_gpu_device();
    let (target, lease) = target.lease();
    let presentation = matches!(target, TargetInit::Surface { .. });
    let scale_factor = map.scale_factor();
    let (completion, attach_resolver) = Completion::pending();
    #[cfg(has_webgl)]
    let ring = {
        let depth = ring_meta.map_or(0, |(depth, _, _)| depth);
        let mut ring = Vec::with_capacity(depth);
        for _ in 0..depth {
            ring.push(RingSlot::default());
        }
        ring
    };
    let inner = WasmSessionInner {
        lifecycle: RenderSessionState::Attaching,
        released: false,
        size,
        scale_factor,
        sent_scale_factor: scale_factor,
        generation: 1,
        frame_generation: 0,
        failure: None,
        has_target: true,
        results: Vec::new(),
        frame_woken: false,
        redraw_armed: true,
        keep_graphics: false,
        abandon_keeps_graphics: false,
        graphics_objects: 0,
        #[cfg(has_webgl)]
        ring,
        #[cfg(has_webgl)]
        acquired_frames: 0,
        #[cfg(has_webgl)]
        pending_retargets: 0,
        #[cfg(has_webgl)]
        views: 0,
        #[cfg(has_webgl)]
        viewed_teardown: false,
        map: Some(map.clone()),
        init: Some(WasmInit {
            target,
            size,
            scale_factor,
            glyph_cache: map.glyph_cache(),
            font_face_engine: map.font_face_engine(),
            registry: Arc::clone(map.registry()),
            tile_cache_enabled: map.tile_cache_enabled(),
            local_glyphs: map.local_glyphs(),
            text_language: map.text_language(),
            failure: None,
            pool: map.pool(),
        }),
        preparing: needs_web_gpu,
        overlay: None,
        gfx: None,
        #[cfg(has_webgl)]
        viewed: None,
        #[cfg(has_webgl)]
        ring_textures,
        reader: None,
        map_events: None,
        map_published: None,
        renderer_events: RendererEvents::new(),
        rendered_update: 0,
        rendered_generation: 0,
        has_frame: false,
        sources: None,
        torn_down: false,
        finished: false,
        attach: Some(attach_resolver),
        detach_waiters: Vec::new(),
        release_waiters: Vec::new(),
        work: Vec::new(),
        waiting: Vec::new(),
        #[cfg(has_webgl)]
        parked: Vec::new(),
        still: None,
        still_rendered: 0,
        still_failing: 0,
        dirty: !needs_web_gpu,
        pump_step: None,
    };
    let shared = Arc::new(SessionShared {
        id,
        inner: WasmRefCell::new(inner),
        driver: options.driver,
        capabilities: RenderSessionCapabilities {
            driver: options.driver,
            texture_ring_depth: ring_meta.map_or(1, |(depth, _, _)| depth as u32),
            frame_acquisition: ring_meta.is_some(),
            readback: !presentation && ring_meta.is_none(),
            presentation,
            producer_sync_kind: ring_meta.map(|(_, producer, _)| producer),
            consumer_sync_kinds: ring_meta.map_or(SyncKinds::NONE, |(_, _, consumer)| consumer),
            export_kind: None,
        },
        wakes: WasmRefCell::new(SessionWakes {
            frame: options.frame_wake,
            redraw: options.redraw_wake,
            driver_work: options.driver_work_wake,
        }),
        lease,
        driver_work_taken: AtomicBool::new(false),
        driver_armed: AtomicBool::new(true),
        in_call: AtomicBool::new(false),
        sending_depth: AtomicU32::new(0),
    });
    let sending = Arc::clone(&shared);
    let held = sending.hold_sending();
    map.claim_session(id, Arc::downgrade(&shared))?;
    if options.driver == Driver::CoreWorker {
        let weak = Arc::downgrade(&shared);
        let step = crate::web::pump::add(move || SessionShared::pump_step(&weak));
        shared.inner.borrow_mut().pump_step = Some(step);
    }
    #[cfg(feature = "webgpu")]
    if needs_web_gpu {
        let weak = Arc::downgrade(&shared);
        wasm_bindgen_futures::spawn_local(async move {
            let made = Device::request_web_gpu().await;
            finish_web_gpu_device(&weak, made);
        });
    } else if options.driver == Driver::CallerThread {
        shared.schedule();
    }
    #[cfg(not(feature = "webgpu"))]
    if options.driver == Driver::CallerThread {
        shared.schedule();
    }
    core::mem::forget(held);
    let session = RenderSession { handle: Arc::new(SessionHandle { shared }) };
    Ok((session, completion))
}

/// Handle to a browser render session.
#[derive(Clone)]
pub struct RenderSession {
    handle: Arc<SessionHandle>,
}

struct SessionHandle {
    shared: Arc<SessionShared>,
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        let _ = self.shared.dispose(None);
    }
}

impl std::fmt::Debug for RenderSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderSession").field("id", &self.handle.shared.id).finish()
    }
}

impl PartialEq for RenderSession {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.handle, &other.handle)
    }
}

impl Eq for RenderSession {}

impl RenderSession {
    fn shared(&self) -> &Arc<SessionShared> {
        &self.handle.shared
    }

    #[inline(never)]
    fn push_cmd_with_retarget(
        &self,
        cmd: SessionCmd,
        #[cfg(has_webgl)] dec_retarget: bool,
    ) -> Result<CompletionInner, Error> {
        let shared = self.shared();
        let _scope = WakeScope::enter();
        let (completion, resolver) = CompletionInner::pending();
        {
            let mut inner = shared.inner.borrow_mut();
            check_usable(&inner)?;
            inner.work.push(WasmWork::Cmd {
                resolver,
                #[cfg(has_webgl)]
                dec_retarget,
                cmd: Box::new(cmd),
            });
        }
        shared.schedule();
        Ok(completion)
    }

    #[inline(never)]
    fn push_cmd_inner(&self, cmd: SessionCmd) -> Result<CompletionInner, Error> {
        self.push_cmd_with_retarget(
            cmd,
            #[cfg(has_webgl)]
            false,
        )
    }

    #[inline(never)]
    fn push_unit(&self, cmd: UnitCmd) -> Result<Completion<()>, Error> {
        self.push_cmd_inner(SessionCmd::Unit(cmd)).map(Completion::from_inner)
    }

    #[inline(never)]
    fn push_cluster(&self, source_id: String, cluster_id: u32, op: ClusterOp) -> Result<CompletionInner, Error> {
        let source_id = check_non_empty(source_id)?;
        self.push_cmd_inner(SessionCmd::Cluster { source_id, cluster_id, op })
    }

    #[doc(hidden)]
    #[must_use]
    #[inline(never)]
    pub fn begin_send(&self) -> SendScope<'_> {
        let wake = WakeScope::enter();
        let sending = Some(self.shared().hold_sending());
        SendScope { sending, _wake: wake }
    }

    #[doc(hidden)]
    #[inline(never)]
    pub fn finish_send(mut scope: SendScope<'_>, sent: crate::completion::ErasedCompletion, callback: ErasedCallback) {
        drop(scope.sending.take());
        sent.0.on_complete_erased(callback);
        drop(scope);
    }

    pub fn send_then<T: Send + 'static>(
        &self,
        send: impl FnOnce(&RenderSession) -> Result<Completion<T>, Error>,
        callback: impl FnOnce(Result<T, Error>) + Send + 'static,
    ) -> Result<(), Error> {
        let scope = self.begin_send();
        let sent = send(self)?;
        Self::finish_send(scope, sent.into_erased(), erase_callback(callback));
        Ok(())
    }

    pub fn take_driver_work(&self) -> Result<DriverWork, Error> {
        let shared = self.shared();
        if shared.driver != Driver::CallerThread {
            return Err(crate::err::kind(ErrorKind::Unsupported));
        }
        if shared.driver_work_taken.swap(true, Ordering::SeqCst) {
            return Err(crate::err::kind(ErrorKind::InvalidState));
        }
        Ok(DriverWork { shared: Arc::clone(shared), servicing: Cell::new(false), finished: Cell::new(false) })
    }

    pub fn capabilities(&self) -> Result<RenderSessionCapabilities, Error> {
        if self.shared().inner.borrow().released {
            return Err(released());
        }
        Ok(self.shared().capabilities)
    }

    pub fn snapshot(&self) -> Result<RenderSessionSnapshot, Error> {
        let inner = self.shared().inner.borrow();
        if inner.released {
            return Err(released());
        }
        #[cfg(has_webgl)]
        let acquired_frames = inner.acquired_frames;
        #[cfg(not(has_webgl))]
        let acquired_frames = 0;
        Ok(RenderSessionSnapshot {
            state: inner.lifecycle,
            extent: LogicalExtent { size: inner.size, scale_factor: inner.scale_factor },
            generation: inner.generation,
            frame_generation: inner.frame_generation,
            failure: inner.failure,
            has_target: inner.lifecycle == RenderSessionState::Attached && inner.has_target,
            acquired_frames,
        })
    }

    pub fn acquire_frame(&self) -> Result<Option<AcquiredFrame>, Error> {
        let shared = self.shared();
        let mut inner = shared.inner.borrow_mut();
        check_usable(&inner)?;
        #[cfg(not(has_webgl))]
        {
            let _ = &mut *inner;
            Err(crate::err::kind(ErrorKind::Unsupported))
        }
        #[cfg(has_webgl)]
        {
            if !shared.capabilities.frame_acquisition {
                return Err(crate::err::kind(ErrorKind::Unsupported));
            }
            if inner.pending_retargets != 0 {
                return Ok(None);
            }
            let mut newest: Option<(usize, u64)> = None;
            for (index, slot) in inner.ring.iter().enumerate() {
                if !slot.acquired
                    && let Some(frame) = &slot.frame
                    && newest.is_none_or(|(_, best)| frame.result.frame_generation >= best)
                {
                    newest = Some((index, frame.result.frame_generation));
                }
            }
            let Some((index, _)) = newest else { return Ok(None) };
            for (other, slot) in inner.ring.iter_mut().enumerate() {
                if other != index && !slot.acquired {
                    slot.frame = None;
                }
            }
            let slot = &mut inner.ring[index];
            let Some(frame) = slot.frame.take() else { return Ok(None) };
            slot.acquired = true;
            inner.acquired_frames += 1;
            Ok(Some(AcquiredFrame { shared: Arc::clone(shared), slot: index, frame, done: false }))
        }
    }

    #[cfg_attr(not(has_webgl), expect(clippy::unused_self, reason = "public API supported on WebGL"))]
    pub fn set_ring(&self, size: Size, ring: BorrowedRing) -> Result<Completion<(Applied, GpuSync)>, Error> {
        #[cfg(not(has_webgl))]
        {
            let _ = (size, ring);
            Err(crate::err::kind(ErrorKind::Unsupported))
        }
        #[cfg(has_webgl)]
        {
            if size.is_empty() {
                return Err(crate::err::kind(ErrorKind::InvalidArgument));
            }
            let shared = self.shared();
            let scale_factor = {
                let mut inner = shared.inner.borrow_mut();
                check_usable(&inner)?;
                if shared.capabilities.readback || !shared.capabilities.frame_acquisition {
                    return Err(crate::err::kind(ErrorKind::Unsupported));
                }
                if inner.acquired_frames != 0 {
                    return Err(crate::err::kind(ErrorKind::InvalidState));
                }
                if ring.depth() != inner.ring.len() {
                    return Err(crate::err::kind(ErrorKind::InvalidArgument));
                }
                inner.pending_retargets += 1;
                inner.sent_scale_factor
            };
            self.push_cmd_with_retarget(SessionCmd::SetRing { size, scale_factor, ring }, true)
                .map(Completion::from_inner)
        }
    }

    pub fn demand_frame(&self, demand: FrameDemand) -> Result<(), Error> {
        let shared = self.shared();
        let _scope = WakeScope::enter();
        let mut outbox = Outbox::default();
        {
            let mut inner = shared.inner.borrow_mut();
            check_usable(&inner)?;
            #[cfg(has_webgl)]
            if !inner.ring.is_empty() && inner.ring.iter().all(|slot| slot.quarantined) {
                return Err(crate::err::kind(ErrorKind::InvalidState));
            }
            inner.redraw_armed = true;
            if demand.mode != DemandMode::Force {
                inner.drain_demands(shared, Some(demand.mode), FrameDisposition::Superseded, &mut outbox);
            }
            inner.work.push(WasmWork::Demand(demand));
        }
        outbox.deliver();
        shared.schedule();
        Ok(())
    }

    #[expect(clippy::needless_pass_by_value, reason = "public API matches native signature")]
    pub fn set_frame_pacer(&self, pacer: Option<Arc<FramePacer>>) -> Result<(), Error> {
        let shared = self.shared();
        check_usable(&shared.inner.borrow())?;
        if shared.wakes.borrow().redraw.is_some() {
            return Err(crate::err::kind(ErrorKind::InvalidState));
        }
        if pacer.is_some() {
            return Err(crate::err::kind(ErrorKind::Unsupported));
        }
        Ok(())
    }

    pub fn drain_frame_results(&self) -> Result<Vec<FrameResult>, Error> {
        let mut inner = self.shared().inner.borrow_mut();
        if inner.released {
            return Err(released());
        }
        inner.frame_woken = false;
        Ok(std::mem::take(&mut inner.results))
    }

    pub fn resize(&self, extent: LogicalExtent) -> Result<Completion<Applied>, Error> {
        let LogicalExtent { size, scale_factor } = extent;
        if size.is_empty() || !scale_factor.is_finite() || scale_factor <= 0.0 {
            return Err(crate::err::kind(ErrorKind::InvalidArgument));
        }
        let shared = self.shared();
        {
            let mut inner = shared.inner.borrow_mut();
            check_usable(&inner)?;
            if shared.capabilities.frame_acquisition {
                return Err(crate::err::kind(ErrorKind::Unsupported));
            }
            inner.sent_scale_factor = scale_factor;
        }
        self.push_cmd_inner(SessionCmd::Resize { size, scale_factor }).map(Completion::from_inner)
    }

    pub fn release_target(&self) -> Result<Completion<Option<GpuSync>>, Error> {
        let shared = self.shared();
        let caps = shared.capabilities;
        {
            #[cfg(has_webgl)]
            let mut inner = shared.inner.borrow_mut();
            #[cfg(not(has_webgl))]
            let inner = shared.inner.borrow();
            check_usable(&inner)?;
            if !caps.presentation && !caps.frame_acquisition {
                return Err(crate::err::kind(ErrorKind::Unsupported));
            }
            #[cfg(has_webgl)]
            {
                if inner.acquired_frames != 0 {
                    return Err(crate::err::kind(ErrorKind::InvalidState));
                }
                if caps.frame_acquisition {
                    inner.pending_retargets += 1;
                }
            }
        }
        self.push_cmd_with_retarget(
            SessionCmd::ReleaseTarget,
            #[cfg(has_webgl)]
            caps.frame_acquisition,
        )
        .map(Completion::from_inner)
    }

    /// Fails with [`ErrorKind::Unsupported`]: the browser has no exported
    /// rings, so no session exports its ring.
    pub fn set_exported(&self, size: Size, ring: &ExportedRing) -> Result<Completion<Applied>, Error> {
        let _ = (size, ring);
        check_usable(&self.shared().inner.borrow())?;
        Err(crate::err::kind(ErrorKind::Unsupported))
    }

    pub fn set_surface(&self, size: Size, surface: Surface) -> Result<Completion<Applied>, Error> {
        if size.is_empty() {
            return Err(crate::err::kind(ErrorKind::InvalidArgument));
        }
        surface.check_area()?;
        let shared = self.shared();
        let scale_factor = {
            let inner = shared.inner.borrow();
            check_usable(&inner)?;
            if shared.capabilities.frame_acquisition || !shared.capabilities.presentation {
                return Err(crate::err::kind(ErrorKind::Unsupported));
            }
            inner.sent_scale_factor
        };
        self.push_cmd_inner(SessionCmd::SetSurface { size, scale_factor, surface }).map(Completion::from_inner)
    }

    pub fn barrier(&self) -> Result<Completion<()>, Error> {
        self.push_unit(UnitCmd::Barrier)
    }

    pub fn reduce_memory_use(&self) -> Result<Completion<()>, Error> {
        self.push_unit(UnitCmd::ReduceMemoryUse)
    }

    pub fn clear_data(&self) -> Result<Completion<()>, Error> {
        self.push_unit(UnitCmd::ClearData)
    }

    pub fn dump_debug_logs(&self) -> Result<Completion<()>, Error> {
        self.push_unit(UnitCmd::DumpDebugLogs)
    }

    pub fn read_texture(&self) -> Result<Completion<PremultipliedImage>, Error> {
        let shared = self.shared();
        check_usable(&shared.inner.borrow())?;
        if !shared.capabilities.readback {
            return Err(crate::err::kind(ErrorKind::Unsupported));
        }
        self.push_cmd_inner(SessionCmd::ReadTexture).map(Completion::from_inner)
    }

    pub fn query_rendered_features(
        &self,
        geometry: RenderedQueryGeometry,
        options: RenderedQueryOptions,
    ) -> Result<Completion<Vec<Feature>>, Error> {
        geometry.points()?;
        self.push_cmd_inner(SessionCmd::QueryRenderedFeatures { geometry, options }).map(Completion::from_inner)
    }

    fn query_source_features_inner(
        &self,
        source_id: String,
        options: SourceQueryOptions,
    ) -> Result<Completion<Vec<Feature>>, Error> {
        let source_id = check_non_empty(source_id)?;
        self.push_cmd_inner(SessionCmd::QuerySourceFeatures { source_id, options }).map(Completion::from_inner)
    }

    pub fn query_source_features(
        &self,
        source_id: impl Into<String>,
        options: SourceQueryOptions,
    ) -> Result<Completion<Vec<Feature>>, Error> {
        self.query_source_features_inner(source_id.into(), options)
    }

    pub fn cluster_children(
        &self,
        source_id: impl Into<String>,
        cluster_id: u32,
    ) -> Result<Completion<Vec<mln_style::feature::Feature<f64>>>, Error> {
        self.push_cluster(source_id.into(), cluster_id, ClusterOp::Children).map(Completion::from_inner)
    }

    pub fn cluster_leaves(
        &self,
        source_id: impl Into<String>,
        cluster_id: u32,
        limit: u32,
        offset: u32,
    ) -> Result<Completion<Vec<mln_style::feature::Feature<f64>>>, Error> {
        self.push_cluster(source_id.into(), cluster_id, ClusterOp::Leaves { limit, offset }).map(Completion::from_inner)
    }

    pub fn cluster_expansion_zoom(
        &self,
        source_id: impl Into<String>,
        cluster_id: u32,
    ) -> Result<Completion<u8>, Error> {
        self.push_cluster(source_id.into(), cluster_id, ClusterOp::ExpansionZoom).map(Completion::from_inner)
    }

    pub fn detach(&self) -> Result<Completion<()>, Error> {
        let shared = self.shared();
        let _scope = WakeScope::enter();
        let (completion, resolver) = Completion::pending();
        {
            let mut inner = shared.inner.borrow_mut();
            if inner.lifecycle != RenderSessionState::Failed {
                check_usable(&inner)?;
            } else if inner.released {
                return Err(released());
            }
            #[cfg(has_webgl)]
            if inner.acquired_frames != 0 {
                return Err(crate::err::kind(ErrorKind::InvalidState));
            }
            inner.detach_waiters.push(resolver);
            SessionShared::start_detach(&mut inner);
        }
        shared.schedule();
        Ok(completion)
    }

    pub fn abandon(&self) -> Result<u32, Error> {
        self.shared().abandon(Abandoner::Host)
    }

    pub fn abandon_keeping_graphics(&self) -> Result<u32, Error> {
        let _scope = WakeScope::enter();
        self.shared().abandon_locked(Abandoner::Host, true)
    }

    pub fn release(&self) -> Result<Completion<()>, Error> {
        let shared = self.shared();
        #[cfg(has_webgl)]
        {
            let inner = shared.inner.borrow();
            let live = matches!(inner.lifecycle, RenderSessionState::Attaching | RenderSessionState::Attached);
            if live && !inner.released && inner.acquired_frames != 0 {
                return Err(crate::err::kind(ErrorKind::InvalidState));
            }
        }
        let (completion, resolver) = Completion::pending();
        shared.dispose(Some(resolver))?;
        Ok(completion)
    }

    pub fn dispose(&self) -> Result<(), Error> {
        self.shared().dispose(None)
    }

    pub fn dispose_keeping_graphics(&self) -> Result<(), Error> {
        self.shared().dispose_keeping_graphics()
    }
}

/// Caller-driven render work on `wasm32`.
pub struct DriverWork {
    shared: Arc<SessionShared>,
    servicing: Cell<bool>,
    finished: Cell<bool>,
}

impl std::fmt::Debug for DriverWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriverWork").field("finished", &self.finished.get()).finish_non_exhaustive()
    }
}

impl DriverWork {
    pub fn set_overlay(&self, overlay: SurfaceOverlay) {
        self.shared.inner.borrow_mut().overlay = Some(overlay);
    }

    pub fn service(&self) -> Result<ServiceOutcome, Error> {
        if self.finished.get() {
            return Ok(ServiceOutcome::Ended);
        }
        if self.servicing.replace(true) {
            return Err(crate::err::kind(ErrorKind::Busy));
        }
        let (abandoned, preparing) = {
            let inner = self.shared.inner.borrow();
            (inner.lifecycle == RenderSessionState::Abandoned, inner.preparing)
        };
        if !abandoned && preparing {
            self.shared.driver_armed.store(true, Ordering::SeqCst);
            self.servicing.set(false);
            return Ok(ServiceOutcome::Ran);
        }
        {
            let _call = self.shared.enter_call();
            self.shared.driver_armed.store(false, Ordering::SeqCst);
            loop {
                while self.shared.drive_one() {}
                self.shared.driver_armed.store(true, Ordering::SeqCst);
                let has_more = {
                    let inner = self.shared.inner.borrow();
                    !inner.finished && (inner.dirty || !inner.work.is_empty())
                };
                if !has_more {
                    break;
                }
                self.shared.driver_armed.store(false, Ordering::SeqCst);
            }
            if abandoned || self.shared.inner.borrow().is_done() {
                self.end();
            }
        }
        self.servicing.set(false);
        Ok(if abandoned { ServiceOutcome::Ended } else { ServiceOutcome::Ran })
    }

    pub fn is_finished(&self) -> bool {
        self.finished.get()
    }

    fn end(&self) {
        self.finished.set(true);
        let mut outbox = Outbox::default();
        {
            let mut inner = self.shared.inner.borrow_mut();
            if !inner.torn_down {
                inner.tear_down(&self.shared, &mut outbox);
            }
        }
        outbox.deliver();
    }
}

impl Drop for DriverWork {
    fn drop(&mut self) {
        if self.finished.get() {
            return;
        }
        let _ = self.shared.abandon(Abandoner::Library);
        self.end();
    }
}

/// An acquired frame of a borrowed WebGL ring.
#[cfg(has_webgl)]
pub struct AcquiredFrame {
    shared: Arc<SessionShared>,
    slot: usize,
    frame: Published,
    done: bool,
}

/// An acquired frame (uninhabited when frame acquisition is not built).
#[cfg(not(has_webgl))]
#[derive(Debug)]
pub struct AcquiredFrame(std::convert::Infallible);

#[cfg(has_webgl)]
impl std::fmt::Debug for AcquiredFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcquiredFrame").field("slot", &self.slot).field("frame", &self.frame).finish_non_exhaustive()
    }
}

#[cfg(has_webgl)]
impl AcquiredFrame {
    #[must_use]
    pub fn slot(&self) -> usize {
        self.slot
    }

    #[must_use]
    pub fn result(&self) -> &FrameResult {
        &self.frame.result
    }

    #[must_use]
    pub fn producer_sync(&self) -> GpuSync {
        self.frame.sync
    }

    #[must_use]
    pub fn texture(&self) -> Option<&FrameTexture> {
        self.frame.texture.as_ref()
    }

    #[must_use]
    pub fn accepts(&self, kind: SyncKind) -> bool {
        self.shared.capabilities.consumer_sync_kinds.contains(kind)
    }

    pub fn view(&self) -> Result<FrameView, Error> {
        let mut inner = self.shared.inner.borrow_mut();
        if !matches!(
            inner.lifecycle,
            RenderSessionState::Attaching | RenderSessionState::Attached | RenderSessionState::Detaching
        ) {
            return Err(target_lost());
        }
        inner.views += 1;
        Ok(FrameView { shared: Arc::clone(&self.shared) })
    }

    #[must_use]
    pub fn session_live(&self) -> bool {
        matches!(
            self.shared.inner.borrow().lifecycle,
            RenderSessionState::Attaching | RenderSessionState::Attached | RenderSessionState::Detaching
        )
    }

    #[expect(
        clippy::result_large_err,
        reason = "the error hands back the frame and the consumer's sync, so that the caller can release it another way"
    )]
    pub fn release(mut self, consumer: ConsumerSync) -> Result<(), (AcquiredFrame, ConsumerSync, Error)> {
        if !self.shared.capabilities.consumer_sync_kinds.contains(consumer.sync.kind) {
            return Err((self, consumer, crate::err::kind(ErrorKind::Unsupported)));
        }
        self.done = true;
        give_back(&self.shared, self.slot, Some(consumer));
        Ok(())
    }

    pub fn discard(mut self) {
        self.done = true;
        give_back(&self.shared, self.slot, None);
    }
}

#[cfg(not(has_webgl))]
impl AcquiredFrame {
    #[must_use]
    pub fn slot(&self) -> usize {
        match self.0 {}
    }

    #[must_use]
    pub fn result(&self) -> &FrameResult {
        match self.0 {}
    }

    #[must_use]
    pub fn producer_sync(&self) -> GpuSync {
        match self.0 {}
    }

    #[must_use]
    pub fn texture(&self) -> Option<&FrameTexture> {
        match self.0 {}
    }

    #[must_use]
    pub fn accepts(&self, _kind: SyncKind) -> bool {
        match self.0 {}
    }

    pub fn view(&self) -> Result<FrameView, Error> {
        match self.0 {}
    }

    #[must_use]
    pub fn session_live(&self) -> bool {
        match self.0 {}
    }

    #[must_use]
    pub fn release(self, _consumer: ConsumerSync) -> Result<(), (AcquiredFrame, ConsumerSync, Error)> {
        match self.0 {}
    }

    pub fn discard(self) {
        match self.0 {}
    }
}

#[cfg(has_webgl)]
impl Drop for AcquiredFrame {
    fn drop(&mut self) {
        if !self.done {
            give_back(&self.shared, self.slot, Some(ConsumerSync::of(GpuSync::of(SyncKind::CpuComplete))));
        }
    }
}

/// A view of an acquired frame until it drops.
#[cfg(has_webgl)]
pub struct FrameView {
    shared: Arc<SessionShared>,
}

/// A view of an acquired frame (uninhabited when frame acquisition is not built).
#[cfg(not(has_webgl))]
#[derive(Debug)]
pub struct FrameView(std::convert::Infallible);

#[cfg(not(has_webgl))]
impl Drop for FrameView {
    fn drop(&mut self) {
        match self.0 {}
    }
}

#[cfg(has_webgl)]
impl std::fmt::Debug for FrameView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameView").finish_non_exhaustive()
    }
}

#[cfg(has_webgl)]
impl Drop for FrameView {
    fn drop(&mut self) {
        let release = {
            let mut inner = self.shared.inner.borrow_mut();
            inner.views = inner.views.saturating_sub(1);
            let release = inner.views == 0 && std::mem::take(&mut inner.viewed_teardown);
            if release {
                inner.work.push(WasmWork::ReleaseViewed);
            }
            release
        };
        if release {
            self.shared.schedule();
        }
    }
}

#[cfg(has_webgl)]
#[inline(never)]
fn give_back(shared: &Arc<SessionShared>, slot: usize, consumer: Option<ConsumerSync>) {
    let _scope = WakeScope::enter();
    let schedule = {
        let mut inner = shared.inner.borrow_mut();
        inner.acquired_frames = inner.acquired_frames.saturating_sub(1);
        let live = matches!(
            inner.lifecycle,
            RenderSessionState::Attaching | RenderSessionState::Attached | RenderSessionState::Detaching
        );
        if !live {
            if let Some(entry) = inner.ring.get_mut(slot) {
                entry.acquired = false;
                entry.quarantined |=
                    consumer.as_ref().is_none_or(|consumer| consumer.sync.kind != SyncKind::CpuComplete);
            }
            return;
        }
        if let Some(sync) = consumer {
            inner.work.push(WasmWork::ReleaseSlot { slot, consumer: sync });
        } else {
            if let Some(entry) = inner.ring.get_mut(slot) {
                entry.acquired = false;
                entry.quarantined = true;
            }
            inner.work.push(WasmWork::DiscardSlot(slot));
        }
        true
    };
    if schedule {
        shared.schedule();
    }
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<RenderSession>();
};
