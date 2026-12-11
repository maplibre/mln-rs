//! Shared render-target planning, renderer installation, frame driving, and
//! target operations used by [`crate::Map`] and FFI runtime adapters.

use std::sync::Arc;

use mln_gfx::Handoff;
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
use mln_style::feature::PropertyMap;
use mln_style::size::Size;

use super::device::{
    BorrowedRing, Device, DeviceLease, ExportKind, ExportPlan, ExportedRing, Surface, SurfaceOverlay, SyncKind,
    SyncKinds, SyncPlan,
};
use super::frame::{DemandOrigin, FrameDisposition, FrameResult};
use super::local::LocalTarget;
use crate::camera::LogicalExtent;
use crate::exec::event_queue::Waker;
use crate::exec::pool::Pool;
use crate::query::{FeatureExtensionValue, RenderedQueryGeometry, RenderedQueryOptions, SourceQueryOptions};
use crate::text::GlyphCache;
use crate::text::font_face_engine::FontFaceEngine;
use crate::text::local_fonts::LocalGlyphs;
use crate::tile::feature::Feature;
use crate::{Registry, Renderer, RendererEvent, RendererEvents, Repaint, Update};

/// Converts logical `size` at `scale_factor` to physical pixels.
pub fn physical_size(size: Size, scale_factor: f64) -> Result<Size, Error> {
    LogicalExtent::new(size, scale_factor)
        .physical_size()
        .ok_or_else(|| Error::invalid_argument(format!("{size:?} at scale factor {scale_factor} has no physical size")))
}

/// What a [`crate::Map`] renders into when attached via [`crate::Map::set_target`].
#[derive(Debug)]
pub enum MapTarget {
    /// An offscreen target of `size` logical pixels, rendered at the map's
    /// scale factor, whose pixels [`crate::Map::read_pixels`] reads back.
    Offscreen { size: Size, device: Option<Device> },
    /// A surface of `size` logical pixels, rendered at the map's scale factor,
    /// presenting each rendered frame.
    Surface { size: Size, surface: Surface, device: Option<Device> },
    /// A ring of the host's textures of `size` logical pixels, on `device`,
    /// whose backend is the ring's. Each rendered frame goes to the host via
    /// [`crate::Map::acquire_frame`], which returns it with
    /// [`crate::Map::release_frame`] or [`crate::Map::discard_frame`].
    ///
    /// The ring's textures determine the physical pixel size. Call
    /// [`crate::Map::set_ring`] to supply new textures (for example on resize)
    /// while keeping the renderer, tiles, and map state.
    ///
    /// `producer_sync_kinds` lists the sync kinds the host can wait for before
    /// reading a frame ([`SyncKinds::NONE`] selects [`SyncKind::CpuComplete`]
    /// where supported, or [`SyncKind::QueueOrder`] otherwise: see
    /// [`SyncKinds::pick`]).
    Borrowed { size: Size, ring: BorrowedRing, device: Device, producer_sync_kinds: SyncKinds },
    /// A ring of images of `size` logical pixels, rendered at the map's scale
    /// factor, that the map allocates on `device` (or the first backend whose
    /// device exports one of `ring.kinds` when `device` is `None`) and shares
    /// with the host in a kind of `ring.kinds`.
    ///
    /// Each rendered frame goes to the host via [`crate::Map::acquire_frame`].
    /// [`crate::Map::resize`] reallocates the ring at the new size while any
    /// frames the host still holds keep their previous images until released.
    ///
    /// `producer_sync_kinds` lists the sync kinds the host can wait for before
    /// reading a frame ([`SyncKinds::NONE`] selects [`SyncKind::CpuComplete`]
    /// where supported, or [`SyncKind::QueueOrder`] otherwise: see
    /// [`SyncKinds::pick`]).
    Exported { size: Size, ring: ExportedRing, device: Option<Device>, producer_sync_kinds: SyncKinds },
}

/// Negotiated configuration of an attached borrowed or exported texture ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RingPlan {
    /// Number of texture slots in the ring.
    pub depth: usize,
    /// Producer sync kind attached to each frame returned by
    /// [`crate::Map::acquire_frame`].
    pub producer: SyncKind,
    /// Consumer sync kinds accepted by [`crate::Map::release_frame`].
    pub consumer: SyncKinds,
    /// Export mechanism chosen for an exported ring, or `None` for a borrowed
    /// ring.
    pub export_kind: Option<ExportKind>,
}

enum PlannedKind<S> {
    Offscreen(Option<Device>),
    Surface { surface: S, device: Option<Device> },
    Borrowed { ring: BorrowedRing, device: Device, producer: SyncKind },
    Exported { ring: ExportedRing, device: Device, kind: ExportKind, producer: SyncKind },
}

/// Validated render target ready to build into a [`LocalTarget`].
///
/// Parameterized by the surface transport `S` so callers can wrap `!Send`
/// browser canvases across queue boundaries before building.
#[doc(hidden)]
pub struct TargetPlan<S = Surface> {
    size: Size,
    ring: Option<RingPlan>,
    kind: PlannedKind<S>,
}

impl MapTarget {
    /// Validates the target's size, surface, ring, sync kinds, and device.
    #[doc(hidden)]
    pub fn plan(self) -> Result<TargetPlan<Surface>, Error> {
        match self {
            MapTarget::Offscreen { size, device } => {
                if size.is_empty() {
                    return Err(Error::invalid_argument("the target's size must not be empty"));
                }
                Ok(TargetPlan { size, ring: None, kind: PlannedKind::Offscreen(device) })
            }
            MapTarget::Surface { size, surface, device } => {
                if device.is_none() && !surface.needs_no_device() {
                    return Err(Error::invalid_argument("a surface that the host made needs the host's device"));
                }
                surface.check_area()?;
                surface.check_pixel_format(device.as_ref())?;
                if size.is_empty() {
                    return Err(Error::invalid_argument("the target's size must not be empty"));
                }
                Ok(TargetPlan { size, ring: None, kind: PlannedKind::Surface { surface, device } })
            }
            MapTarget::Borrowed { size, ring, device, producer_sync_kinds } => {
                TargetPlan::borrowed(size, ring, device, producer_sync_kinds)
            }
            MapTarget::Exported { size, ring, device, producer_sync_kinds } => {
                TargetPlan::exported(size, ring, device, producer_sync_kinds)
            }
        }
    }
}

impl TargetPlan<Surface> {
    /// Validates and plans a borrowed texture ring target.
    pub fn borrowed(
        size: Size,
        ring: BorrowedRing,
        device: Device,
        producer_sync_kinds: SyncKinds,
    ) -> Result<Self, Error> {
        let SyncPlan { producer, consumer } = device.borrowed_sync_kinds(&ring)?;
        let picked = producer_sync_kinds
            .pick(producer)
            .ok_or_else(|| Error::unsupported("render target supports none of the requested producer sync kinds"))?;
        if ring.depth() == 0 || ring.physical_size().is_empty() {
            return Err(Error::invalid_argument("a borrowed ring needs textures of a size"));
        }
        if size.is_empty() {
            return Err(Error::invalid_argument("the target's size must not be empty"));
        }
        let ring_plan = RingPlan { depth: ring.depth(), producer: picked, consumer, export_kind: None };
        Ok(TargetPlan { size, ring: Some(ring_plan), kind: PlannedKind::Borrowed { ring, device, producer: picked } })
    }

    /// Validates and plans an exported texture ring target.
    pub fn exported(
        size: Size,
        ring: ExportedRing,
        device: Option<Device>,
        producer_sync_kinds: SyncKinds,
    ) -> Result<Self, Error> {
        if ring.depth == 0 {
            return Err(Error::invalid_argument("an exported ring needs at least one image"));
        }
        if ring.kinds.is_empty() {
            return Err(Error::invalid_argument("an exported ring needs a kind of image to share"));
        }
        if size.is_empty() {
            return Err(Error::invalid_argument("the target's size must not be empty"));
        }
        let device = match device {
            Some(device) => device,
            None => Device::for_exported_ring(&ring)?,
        };
        let ExportPlan { kind: export_kind, sync: SyncPlan { producer, consumer } } = device.export_plan(&ring)?;
        let picked = producer_sync_kinds
            .pick(producer)
            .ok_or_else(|| Error::unsupported("render target supports none of the requested producer sync kinds"))?;
        let ring_plan = RingPlan { depth: ring.depth, producer: picked, consumer, export_kind: Some(export_kind) };
        Ok(TargetPlan {
            size,
            ring: Some(ring_plan),
            kind: PlannedKind::Exported { ring, device, kind: export_kind, producer: picked },
        })
    }
}

impl<S> TargetPlan<S> {
    /// Logical size of the planned target.
    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    /// Whether the planned target presents to a surface.
    #[must_use]
    pub fn is_presenting(&self) -> bool {
        matches!(self.kind, PlannedKind::Surface { .. })
    }

    /// Negotiated ring plan for borrowed and exported rings.
    #[must_use]
    pub fn ring(&self) -> Option<&RingPlan> {
        self.ring.as_ref()
    }

    /// Borrowed ring handle, if this is a borrowed-ring target.
    #[must_use]
    pub fn borrowed_ring(&self) -> Option<&BorrowedRing> {
        match &self.kind {
            PlannedKind::Borrowed { ring, .. } => Some(ring),
            _ => None,
        }
    }

    /// Converts the planned surface using `f`.
    pub fn map_surface<U>(self, f: impl FnOnce(S) -> U) -> TargetPlan<U> {
        let kind = match self.kind {
            PlannedKind::Offscreen(device) => PlannedKind::Offscreen(device),
            PlannedKind::Surface { surface, device } => PlannedKind::Surface { surface: f(surface), device },
            PlannedKind::Borrowed { ring, device, producer } => PlannedKind::Borrowed { ring, device, producer },
            PlannedKind::Exported { ring, device, kind, producer } => {
                PlannedKind::Exported { ring, device, kind, producer }
            }
        };
        TargetPlan { size: self.size, ring: self.ring, kind }
    }

    /// Fallibly converts the planned surface using `f`.
    pub fn try_map_surface<U>(self, f: impl FnOnce(S) -> Result<U, Error>) -> Result<TargetPlan<U>, Error> {
        let kind = match self.kind {
            PlannedKind::Offscreen(device) => PlannedKind::Offscreen(device),
            PlannedKind::Surface { surface, device } => PlannedKind::Surface { surface: f(surface)?, device },
            PlannedKind::Borrowed { ring, device, producer } => PlannedKind::Borrowed { ring, device, producer },
            PlannedKind::Exported { ring, device, kind, producer } => {
                PlannedKind::Exported { ring, device, kind, producer }
            }
        };
        Ok(TargetPlan { size: self.size, ring: self.ring, kind })
    }

    /// Wraps any host device in a revocable [`DeviceLease`].
    #[must_use]
    pub fn lease_devices(self) -> (Self, DeviceLease) {
        #[cfg(not(has_any_backend))]
        {
            (self, DeviceLease::default())
        }
        #[cfg(has_any_backend)]
        {
            let lease_some = |device: Option<Device>| match device.map(Device::lease) {
                Some((device, lease)) => (Some(device), lease),
                None => (None, DeviceLease::default()),
            };
            let (kind, lease) = match self.kind {
                PlannedKind::Offscreen(device) => {
                    let (device, lease) = lease_some(device);
                    (PlannedKind::Offscreen(device), lease)
                }
                PlannedKind::Surface { surface, device } => {
                    let (device, lease) = lease_some(device);
                    (PlannedKind::Surface { surface, device }, lease)
                }
                PlannedKind::Borrowed { ring, device, producer } => {
                    let (device, lease) = device.lease();
                    (PlannedKind::Borrowed { ring, device, producer }, lease)
                }
                PlannedKind::Exported { ring, device, kind, producer } => {
                    let (device, lease) = device.lease();
                    (PlannedKind::Exported { ring, device, kind, producer }, lease)
                }
            };
            (TargetPlan { size: self.size, ring: self.ring, kind }, lease)
        }
    }

    /// On `wasm32`, whether building this plan needs an asynchronously
    /// requested browser WebGPU device.
    #[cfg(target_family = "wasm")]
    #[must_use]
    pub fn needs_web_gpu_device(&self, surface_uses_web_gpu: impl FnOnce(&S) -> bool) -> bool {
        match &self.kind {
            PlannedKind::Offscreen(None) => cfg!(feature = "webgpu"),
            PlannedKind::Surface { device: None, surface } => surface_uses_web_gpu(surface),
            _ => false,
        }
    }

    /// In the browser, a promise that resolves once the browser restores the
    /// lost WebGL2 context of the canvas that this plan presents to with a
    /// context of the library's, which building the plan waits for: `None`
    /// when there is nothing to wait for. `canvas_of` gives a surface's
    /// canvas.
    #[cfg(has_webgl)]
    #[must_use]
    pub fn web_gl_context_restored(
        &self,
        canvas_of: impl FnOnce(&S) -> Option<wasm_bindgen::JsValue>,
    ) -> Option<js_sys::Promise> {
        let PlannedKind::Surface { surface, device } = &self.kind else { return None };
        let library_context = match device {
            None => !cfg!(feature = "webgpu"),
            Some(Device::WebGl { wrapped: None, .. }) => true,
            Some(_) => false,
        };
        if !library_context {
            return None;
        }
        mln_gl::canvas_target::context_restored(&canvas_of(surface)?)
    }

    /// On `wasm32` with WebGPU enabled, installs a browser WebGPU device into
    /// a plan that requested one.
    #[cfg(has_wasm_webgpu)]
    pub fn set_web_gpu_device(&mut self, device: Device) {
        match &mut self.kind {
            PlannedKind::Offscreen(slot @ None) | PlannedKind::Surface { device: slot @ None, .. } => {
                *slot = Some(device);
            }
            _ => {}
        }
    }
}

impl TargetPlan<Surface> {
    /// On `wasm32`, asynchronously acquires a WebGPU device when needed, and
    /// waits for the browser to restore the lost WebGL2 context of the
    /// canvas that the plan presents to.
    #[cfg(target_family = "wasm")]
    #[cfg_attr(
        not(any(has_wasm_webgpu, has_webgl)),
        expect(
            clippy::unused_async,
            clippy::unused_async_trait_impl,
            reason = "awaits the browser's WebGPU device or WebGL2 context when either is enabled"
        )
    )]
    pub async fn prepare_web_gpu(&mut self) -> Result<(), Error> {
        #[cfg(has_wasm_webgpu)]
        if self.needs_web_gpu_device(Surface::presents_with_web_gpu) {
            let device = Device::request_web_gpu().await?;
            self.set_web_gpu_device(device);
        }
        #[cfg(has_webgl)]
        if let Some(restored) = self.web_gl_context_restored(Surface::canvas) {
            let _ = wasm_bindgen_futures::JsFuture::from(restored).await;
        }
        Ok(())
    }

    /// Builds the thread-local GPU target for this plan at `physical` pixels.
    pub fn build(self, physical: Size, overlay: Option<SurfaceOverlay>) -> Result<LocalTarget, Error> {
        match self.kind {
            PlannedKind::Offscreen(device) => LocalTarget::offscreen(device, physical),
            PlannedKind::Surface { surface, device } => LocalTarget::surface(surface, overlay, device, physical),
            PlannedKind::Borrowed { ring, device, producer } => LocalTarget::borrowed(device, ring, producer),
            PlannedKind::Exported { ring, device, kind, producer } => {
                LocalTarget::exported(device, &ring, kind, physical, producer)
            }
        }
    }
}

/// Dependencies needed to construct a [`Renderer`] on a [`LocalTarget`].
#[doc(hidden)]
#[derive(Clone)]
pub struct RendererFactory {
    pub(crate) glyph_cache: Arc<GlyphCache>,
    pub(crate) font_face_engine: Arc<dyn FontFaceEngine>,
    pub(crate) registry: Arc<Registry>,
    pub(crate) local_glyphs: LocalGlyphs,
    pub(crate) text_language: Option<Arc<str>>,
    pub(crate) pool: Pool,
    pub(crate) tile_worker_instances: usize,
    #[cfg(target_family = "wasm")]
    pub(crate) web_plugins: crate::web::tile_workers::WebPluginsHandle,
}

impl RendererFactory {
    /// Returns a clone of this factory using `local_glyphs`.
    #[must_use]
    pub fn with_local_glyphs(&self, local_glyphs: LocalGlyphs) -> Self {
        RendererFactory { local_glyphs, ..self.clone() }
    }

    /// Returns a clone of this factory shaping text in `text_language`.
    #[must_use]
    pub fn with_text_language(&self, text_language: Option<Arc<str>>) -> Self {
        RendererFactory { text_language, ..self.clone() }
    }

    /// The factory's shared [`Registry`].
    #[must_use]
    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    /// The factory's shared background [`Pool`].
    #[must_use]
    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    /// Installs a [`Renderer`] onto `local` if none is installed yet.
    pub fn install(
        &self,
        local: &mut LocalTarget,
        pixel_ratio: f32,
        tile_cache_enabled: bool,
        waker: &Waker,
        event_queue: Option<&RendererEvents>,
    ) {
        local.renderer_or(|gpu| {
            let mut renderer = Renderer::with_fonts(
                gpu,
                pixel_ratio,
                self.local_glyphs.clone(),
                Arc::clone(&self.glyph_cache),
                Arc::clone(&self.font_face_engine),
                Arc::clone(&self.registry),
                Arc::clone(waker),
                &self.pool,
            );
            renderer.set_tile_cache_enabled(tile_cache_enabled);
            renderer.set_text_language(self.text_language.as_deref());
            if let Some(events) = event_queue {
                renderer.set_event_queue(Some(events.clone()));
            } else {
                renderer.set_event_buffering(true);
            }
            set_tile_workers(
                &mut renderer,
                &self.registry,
                #[cfg(target_family = "wasm")]
                &self.web_plugins,
                self.tile_worker_instances,
            );
            renderer
        });
    }
}

fn set_tile_workers(
    renderer: &mut Renderer,
    registry: &Arc<Registry>,
    #[cfg(target_family = "wasm")] web_plugins: &crate::web::tile_workers::WebPluginsHandle,
    instances: usize,
) {
    #[cfg(target_family = "wasm")]
    {
        let _ = instances;
        if let Some(workers) = crate::web::tile_workers(registry, web_plugins) {
            renderer.set_tile_workers(workers);
        }
    }
    #[cfg(not(target_family = "wasm"))]
    if instances > 0 {
        use crate::worker::worker_codec::{RemoteWorkers, ThreadWorkerInstances};
        let layout = Arc::clone(registry);
        renderer.set_tile_workers(RemoteWorkers::new(Arc::clone(registry), move |replies| {
            Box::new(ThreadWorkerInstances::new(instances, layout, &replies))
        }));
    }
}

/// How a frame drawn against a pending still image ended.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub enum StillOutcome {
    /// The frame went through its handoff and may complete the still image.
    Handed,
    /// The frame was drawn for a host demand rather than the still image.
    ForDemand,
    /// A presenting surface dropped the frame.
    Dropped,
}

/// Clears `still_image` on frame-finished reports that must not
/// complete a pending still image: frames drawn for a host demand, or frames
/// dropped by a surface without an error.
#[doc(hidden)]
pub fn disown_still(events: &mut [RendererEvent], outcome: StillOutcome) {
    if matches!(outcome, StillOutcome::Handed) {
        return;
    }
    for event in events {
        if let RendererEvent::RenderFrameFinished { still_image, error, .. } = event
            && (matches!(outcome, StillOutcome::ForDemand) || error.is_none())
        {
            *still_image = None;
        }
    }
}

/// Parameters for one [`TargetAttachment::render_update`] call.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct RenderStep<'a> {
    pub origin: DemandOrigin,
    pub scale_factor: f64,
    pub generation: u64,
    pub next_frame_generation: u64,
    pub slot: Option<usize>,
    /// Whether this render owns any pending still image (and may complete it
    /// or drop replaced source data inline).
    pub still_owner: bool,
    /// When the renderer reports through an external [`RendererEvents`] queue,
    /// drain events from it instead of `Renderer::take_events`.
    pub queued_events: Option<&'a RendererEvents>,
}

/// Outcome of one [`TargetAttachment::render_update`] call.
#[doc(hidden)]
pub struct RenderedFrame {
    pub result: FrameResult,
    pub events: Vec<RendererEvent>,
    pub handoff: Option<Result<Handoff, Error>>,
    pub dropped: bool,
}

/// A thread-local [`LocalTarget`] paired with its [`Renderer`], factory, and
/// frame state.
#[doc(hidden)]
pub struct TargetAttachment {
    local: LocalTarget,
    factory: RendererFactory,
    rendered_update: u64,
    has_frame: bool,
    sources: Option<Arc<mln_style::SourceList>>,
}

impl TargetAttachment {
    /// How many graphics objects an attached target holds (the target itself
    /// and the renderer's resources).
    pub const GRAPHICS_OBJECTS: u32 = 2;

    /// Attaches a [`Renderer`] to `local` using `factory`.
    #[must_use]
    pub fn new(
        mut local: LocalTarget,
        factory: RendererFactory,
        pixel_ratio: f32,
        tile_cache_enabled: bool,
        waker: &Waker,
        event_queue: Option<&RendererEvents>,
    ) -> Self {
        factory.install(&mut local, pixel_ratio, tile_cache_enabled, waker, event_queue);
        TargetAttachment { local, factory, rendered_update: 0, has_frame: false, sources: None }
    }

    #[must_use]
    pub fn local(&self) -> &LocalTarget {
        &self.local
    }

    pub fn local_mut(&mut self) -> &mut LocalTarget {
        &mut self.local
    }

    #[must_use]
    pub fn rendered_update(&self) -> u64 {
        self.rendered_update
    }

    #[must_use]
    pub fn has_frame(&self) -> bool {
        self.has_frame
    }

    pub fn clear_frame(&mut self) {
        self.has_frame = false;
    }

    #[must_use]
    pub fn sources(&self) -> Option<&Arc<mln_style::SourceList>> {
        self.sources.as_ref()
    }

    pub fn clear_sources(&mut self) {
        self.sources = None;
    }

    /// Reinstalls a renderer onto the current target (for example after a
    /// surface swap switched graphics backends).
    pub fn install_renderer(
        &mut self,
        pixel_ratio: f32,
        tile_cache_enabled: bool,
        waker: &Waker,
        event_queue: Option<&RendererEvents>,
    ) {
        self.factory.install(&mut self.local, pixel_ratio, tile_cache_enabled, waker, event_queue);
    }

    /// Updates the attached renderer's pixel ratio.
    pub fn set_pixel_ratio(&mut self, pixel_ratio: f32) {
        if let Some(renderer) = self.local.renderer_mut() {
            renderer.set_pixel_ratio(pixel_ratio);
        }
    }

    /// Draws `update` onto the attached target (optionally selecting a ring
    /// `slot`) and collects the resulting [`FrameResult`], [`RendererEvent`]s,
    /// and [`Handoff`].
    pub fn render_update(&mut self, update: &Update, step: RenderStep<'_>) -> RenderedFrame {
        if let Some(slot) = step.slot
            && self.local.select_slot(slot).is_err()
        {
            return RenderedFrame {
                result: FrameResult::unrendered(step.origin, FrameDisposition::TargetNotReady, update.generation),
                events: Vec::new(),
                handoff: None,
                dropped: false,
            };
        }
        if !self.local.ready_for_frame() {
            return RenderedFrame {
                result: FrameResult::unrendered(step.origin, FrameDisposition::TargetNotReady, update.generation),
                events: Vec::new(),
                handoff: None,
                dropped: false,
            };
        }

        let handoff = self.local.render(&update.parameters);
        let is_presenting = self.local.is_presenting();
        let mut events = match step.queued_events {
            Some(queue) => queue.take(),
            None => self.take_events(),
        };

        let dropped =
            matches!(handoff, Some(Err(_))) || (is_presenting && matches!(handoff, Some(Ok(Handoff::Dropped))));
        let outcome = if !step.still_owner {
            StillOutcome::ForDemand
        } else if dropped {
            StillOutcome::Dropped
        } else {
            StillOutcome::Handed
        };
        disown_still(&mut events, outcome);

        if dropped {
            return RenderedFrame {
                result: FrameResult::unrendered(step.origin, FrameDisposition::TargetNotReady, update.generation),
                events,
                handoff,
                dropped: true,
            };
        }

        let transform = self.local.renderer().and_then(Renderer::frame_transform);
        let sources = update.parameters.style.sources();
        if let Some(previous) = self.sources.replace(Arc::clone(sources))
            && !Arc::ptr_eq(&previous, sources)
            && let Some(renderer) = self.local.renderer()
        {
            if step.still_owner && update.parameters.still_image.is_some() {
                drop(previous);
            } else {
                renderer.drop_on_workers(previous);
            }
        }

        self.rendered_update = update.generation;
        let report = events.iter().rev().find_map(|event| match event {
            RendererEvent::RenderFrameFinished { mode, repaint, .. } => Some((*mode, *repaint != Repaint::Idle)),
            _ => None,
        });

        let result = match report {
            Some((mode, needs_repaint)) => {
                self.has_frame = true;
                FrameResult {
                    disposition: FrameDisposition::Rendered,
                    origin: step.origin,
                    map_update_generation: update.generation,
                    generation: step.generation,
                    frame_generation: step.next_frame_generation,
                    needs_repaint,
                    view: Some(update.parameters.view.map_view(step.scale_factor)),
                    mode,
                    transform,
                }
            }
            None => FrameResult::unrendered(step.origin, FrameDisposition::NoUpdate, update.generation),
        };

        RenderedFrame { result, events, handoff, dropped: false }
    }

    /// Replaces a presenting target's surface at `physical` pixels and
    /// reinstalls the renderer if the surface switched graphics backends.
    ///
    /// On failure, resizes the previous surface to `physical` and returns the
    /// error.
    pub fn set_surface(
        &mut self,
        surface: Surface,
        overlay: Option<SurfaceOverlay>,
        physical: Size,
        pixel_ratio: f32,
        waker: &Waker,
        event_queue: Option<&RendererEvents>,
    ) -> Result<(), Error> {
        if !self.local.is_presenting() {
            return Err(Error::unsupported("only a surface target presents to another surface"));
        }
        self.set_pixel_ratio(pixel_ratio);
        let tile_cache_enabled = self.local.renderer().is_some_and(Renderer::tile_cache_enabled);
        let replaced = self.local.set_surface(surface, overlay, physical);
        self.has_frame = false;
        match replaced {
            Ok(true) => {
                self.install_renderer(pixel_ratio, tile_cache_enabled, waker, event_queue);
                Ok(())
            }
            Ok(false) => Ok(()),
            Err(error) => {
                self.local.resize(physical);
                Err(error)
            }
        }
    }

    /// Resizes the target to `physical` pixels and updates the renderer's pixel
    /// ratio. For exported rings, returns whether new images were allocated.
    pub fn resize(&mut self, physical: Size, pixel_ratio: f32, held_exported_slots: &[usize]) -> Result<bool, Error> {
        let reallocated = match self.local.exported_size() {
            Some(current) if current == physical => false,
            Some(_) => self.local.resize_exported(physical, held_exported_slots)?,
            None => {
                self.local.resize(physical);
                false
            }
        };
        self.set_pixel_ratio(pixel_ratio);
        self.has_frame = false;
        Ok(reallocated)
    }

    /// Restores an exported ring's images at `physical` pixels after release.
    pub fn restore_exported(&mut self, physical: Size, pixel_ratio: f32) -> Result<(), Error> {
        self.local.restore_exported(physical)?;
        self.set_pixel_ratio(pixel_ratio);
        self.has_frame = false;
        Ok(())
    }

    /// Reads back the last rendered frame from an offscreen target.
    pub fn read_pixels(&mut self) -> Result<PremultipliedImage, Error> {
        if !self.local.is_offscreen() {
            return Err(Error::unsupported("only an offscreen target can read its frames back"));
        }
        if !self.has_frame {
            return Err(Error::invalid_state("the map has no rendered frame since its target was attached or resized"));
        }
        self.local.read_image()
    }

    /// Frees cached renderer memory and returns any renderer events produced.
    pub fn reduce_memory_use(&mut self) -> Vec<RendererEvent> {
        self.local
            .with_renderer(|renderer, gpu| {
                renderer.reduce_memory_use(gpu);
                renderer.take_events()
            })
            .unwrap_or_default()
    }

    /// Clears cached tiles, sources, and layers on the renderer, resets
    /// `rendered_update`, and returns any renderer events produced.
    pub fn clear_data(&mut self) -> Vec<RendererEvent> {
        self.rendered_update = 0;
        self.local
            .with_renderer(|renderer, gpu| {
                renderer.clear_data(gpu);
                renderer.take_events()
            })
            .unwrap_or_default()
    }

    /// Logs the attached renderer's sources and tiles.
    pub fn dump_debug_logs(&self) {
        if let Some(renderer) = self.local.renderer() {
            renderer.dump_debug_logs();
        }
    }

    /// Receives finished background tile/glyph replies and returns buffered
    /// renderer events.
    pub fn receive_tiles(&mut self) -> Vec<RendererEvent> {
        let Some(renderer) = self.local.renderer_mut() else {
            return Vec::new();
        };
        renderer.receive_tiles();
        renderer.take_events()
    }

    /// Drains buffered events from the attached renderer.
    pub fn take_events(&mut self) -> Vec<RendererEvent> {
        self.local.renderer_mut().map(Renderer::take_events).unwrap_or_default()
    }

    /// Queries rendered features intersecting `geometry`, clipped to
    /// `viewport_size`.
    pub fn query_rendered_features(
        &mut self,
        geometry: &RenderedQueryGeometry,
        viewport_size: Size,
        options: &RenderedQueryOptions,
    ) -> (Result<Vec<Feature>, Error>, Vec<RendererEvent>) {
        if let Err(error) = geometry.points() {
            return (Err(error), Vec::new());
        }
        let Some(clipped) = geometry.clone().within(viewport_size) else {
            return (Ok(Vec::new()), Vec::new());
        };
        let points = match clipped.points() {
            Ok(points) => points,
            Err(error) => return (Err(error), Vec::new()),
        };
        let Some(renderer) = self.local.renderer_mut() else {
            return (Err(Error::invalid_state("the map has no attached renderer")), Vec::new());
        };
        let result = renderer.query_rendered_features(&points, options);
        (result, renderer.take_events())
    }

    /// Queries features directly from a loaded source on the attached renderer.
    pub fn query_source_features(
        &mut self,
        source_id: &str,
        options: &SourceQueryOptions,
    ) -> (Result<Vec<Feature>, Error>, Vec<RendererEvent>) {
        let Some(renderer) = self.local.renderer_mut() else {
            return (Err(Error::invalid_state("the map has no attached renderer")), Vec::new());
        };
        let result = renderer.query_source_features(source_id, options);
        (result, renderer.take_events())
    }

    /// Queries a feature extension (such as `supercluster` children/leaves) on
    /// the attached renderer.
    pub fn query_feature_extensions(
        &self,
        source_id: &str,
        feature: &Feature,
        extension: &str,
        extension_field: &str,
        args: Option<&PropertyMap>,
    ) -> Result<FeatureExtensionValue, Error> {
        let Some(renderer) = self.local.renderer() else {
            return Err(Error::invalid_state("the map has no attached renderer"));
        };
        renderer.query_feature_extensions(source_id, feature, extension, extension_field, args)
    }

    /// Drains pending renderer events and tears down the renderer cleanly.
    #[must_use]
    pub fn tear_down(mut self) -> Vec<RendererEvent> {
        let events = self.take_events();
        self.local.tear_down_renderer();
        events
    }

    /// Tears down the renderer while returning the [`LocalTarget`] so open
    /// frame views can keep its sync/texture objects alive. When
    /// `lose_context` is true, marks the renderer's GPU context as lost first.
    #[must_use]
    pub fn tear_down_keeping_target(mut self, lose_context: bool) -> LocalTarget {
        if lose_context && let Some(renderer) = self.local.renderer_mut() {
            renderer.lose_context();
        }
        self.local.tear_down_renderer();
        self.local
    }

    /// Marks the renderer's GPU context as lost and either forgets or drops the
    /// target depending on `keep_graphics`.
    pub fn abandon(mut self, keep_graphics: bool) {
        if let Some(renderer) = self.local.renderer_mut() {
            renderer.lose_context();
        }
        if keep_graphics {
            std::mem::forget(self);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;
    use std::sync::Arc;

    use mln_style::error::Error;

    use super::{StillOutcome, disown_still};
    use crate::{RenderMode, RendererEvent, Repaint, StillImageId, UpdateId};

    fn still() -> StillImageId {
        StillImageId::new(NonZeroU64::new(7).expect("7 isn't 0"))
    }

    fn still_ended(failed: bool, outcome: StillOutcome) -> Option<StillImageId> {
        let mut events = [RendererEvent::RenderFrameFinished {
            mode: RenderMode::Full,
            repaint: Repaint::Idle,
            placement_changed: false,
            still_image: Some(still()),
            update_id: UpdateId::default(),
            stats: Arc::default(),
            error: failed.then(|| Box::new(Error::failed("the device was reset"))),
        }];
        disown_still(&mut events, outcome);
        let [RendererEvent::RenderFrameFinished { still_image, .. }] = events else { unreachable!() };
        still_image
    }

    #[test]
    fn a_frame_ends_its_still_when_handed_over_or_failed_but_not_for_a_demand() {
        for (failed, outcome, ended) in [
            (false, StillOutcome::Handed, true),
            (true, StillOutcome::Handed, true),
            (true, StillOutcome::Dropped, true),
            (false, StillOutcome::Dropped, false),
            (false, StillOutcome::ForDemand, false),
            (true, StillOutcome::ForDemand, false),
        ] {
            assert_eq!(ended.then(still), still_ended(failed, outcome), "failed {failed}, {outcome:?}");
        }
    }
}
