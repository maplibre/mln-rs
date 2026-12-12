//! GPU render target attachment, frame driving, and renderer queries on
//! [`Map`].

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use mln_gfx::Handoff;
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
use mln_style::feature::PropertyMap;
use mln_style::size::Size;
use mln_style::time::Instant;

#[cfg(feature = "bench")]
use crate::Renderer;
#[cfg(feature = "bench")]
use crate::RenderingStats;
use crate::camera::LogicalExtent;
use crate::exec::event_queue::Waker;
use crate::map::Map;
use crate::map::map::MAX_GROUND_MOVES_PER_STILL;
use crate::map::options::MapMode;
use crate::query::{FeatureExtensionValue, RenderedQueryGeometry, RenderedQueryOptions, SourceQueryOptions};
pub use crate::target::MapTarget;
use crate::target::{
    AcquiredFrame, BackendRef, BorrowedRing, ConsumerSync, DemandMode, DemandOrigin, Device, DiscardFrameError,
    FrameDisposition, FrameResult, GpuSync, PublishedFrame, ReleaseFrameError, RenderStep, RendererFactory, RingPick,
    RingPlan, RingState, Surface, SurfaceOverlay, SyncKind, TargetAttachment, TargetPlan, physical_size,
};
use crate::text::local_fonts::LocalGlyphs;
use crate::tile::feature::Feature;
use crate::{RenderMode, RendererEvent, StillImageId, log_target};

fn next_ring_id() -> u64 {
    static NEXT_RING_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_RING_ID.fetch_add(1, Ordering::Relaxed)
}

/// Ring-specific state for an attached borrowed or exported texture ring.
pub(super) struct AttachedRing {
    pub(super) id: u64,
    pub(super) plan: RingPlan,
    pub(super) state: RingState,
    pub(super) borrowed: Option<BorrowedRing>,
}

/// GPU target and renderer currently attached to a [`Map`].
pub(super) struct AttachedTarget {
    pub(super) attachment: TargetAttachment,
    pub(super) target_generation: u64,
    pub(super) rendered_generation: u64,
    pub(super) frame_generation: u64,
    pub(super) still_rendered: Option<StillImageId>,
    pub(super) ring: Option<AttachedRing>,
}

impl AttachedTarget {
    pub(super) fn has_unrendered_change(&self, generation: u64) -> bool {
        generation > 0
            && (generation != self.attachment.rendered_update() || self.target_generation != self.rendered_generation)
    }
}

impl Map {
    // MARK: - Target lifecycle

    /// Attaches a GPU render target and creates a [`Renderer`] for it, tearing
    /// down any previously attached target on success.
    ///
    /// Resizes the logical map to the target's logical size.
    pub fn set_target(&mut self, target: MapTarget) -> Result<(), Error> {
        let plan = target.plan()?;
        self.attach_planned_target(plan)
    }

    /// In the browser, asynchronously acquires a WebGPU device when needed and
    /// attaches `target`, then completes synchronously as
    /// [`set_target`](Self::set_target).
    #[cfg(target_family = "wasm")]
    pub async fn set_target_async(&mut self, target: MapTarget) -> Result<(), Error> {
        let mut plan = target.plan()?;
        plan.prepare_web_gpu().await?;
        self.attach_planned_target(plan)
    }

    fn attach_planned_target(&mut self, plan: TargetPlan<Surface>) -> Result<(), Error> {
        let factory = self.renderer_factory()?;
        let size = plan.size();
        let scale_factor = self.scale_factor();
        let physical = physical_size(size, scale_factor)?;
        let ring_plan = plan.ring().copied();
        let borrowed_ring = plan.borrowed_ring().cloned();
        let overlay = plan.is_presenting().then(|| self.overlay.take()).flatten();
        let local = plan.build(physical, overlay)?;
        let waker = self.renderer_waker();
        let attachment =
            TargetAttachment::new(local, factory, self.pixel_ratio(), self.tile_cache_enabled, &waker, None);

        if self.snapshot().view.extent.size != size {
            self.set_size_logical(size)?;
        }

        self.clear_target();
        self.target_generation += 1;
        let ring = ring_plan.map(|plan| AttachedRing {
            id: next_ring_id(),
            plan,
            state: RingState::new(plan.depth),
            borrowed: borrowed_ring,
        });
        self.attached = Some(AttachedTarget {
            attachment,
            target_generation: self.target_generation,
            rendered_generation: 0,
            frame_generation: 0,
            still_rendered: None,
            ring,
        });
        Ok(())
    }

    /// Replaces the surface of an attached presenting target at logical `size`.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when
    /// no target is attached, and
    /// [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) when the
    /// attached target is not a surface target.
    pub fn set_surface(&mut self, size: Size, surface: Surface) -> Result<(), Error> {
        if size.is_empty() {
            return Err(Error::invalid_argument("the target's size must not be empty"));
        }
        let scale_factor = self.scale_factor();
        let physical = physical_size(size, scale_factor)?;
        {
            let attached =
                self.attached.as_ref().ok_or_else(|| Error::invalid_state("the map has no attached render target"))?;
            if !attached.attachment.local().is_presenting() {
                return Err(Error::unsupported("only a surface target presents to another surface"));
            }
        }
        if self.snapshot().view.extent.size != size {
            self.set_size_logical(size)?;
        }
        let overlay = self.overlay.take();
        let waker = self.renderer_waker();
        let pixel_ratio = self.pixel_ratio();
        let Some(attached) = self.attached.as_mut() else {
            return Err(Error::invalid_state("the map has no attached render target"));
        };
        let result = attached.attachment.set_surface(surface, overlay, physical, pixel_ratio, &waker, None);
        self.target_generation += 1;
        attached.target_generation = self.target_generation;
        result
    }

    /// Sets the overlay drawn over frames presented to the next surface target
    /// attached via [`set_target`](Self::set_target) or
    /// [`set_surface`](Self::set_surface).
    pub fn set_overlay(&mut self, overlay: Option<SurfaceOverlay>) {
        self.overlay = overlay;
    }

    /// Tears down and detaches the current render target, preserving the map's
    /// style, camera, and feature state.
    pub fn clear_target(&mut self) {
        if let Some(attached) = self.attached.take() {
            let events = attached.attachment.tear_down();
            for event in events {
                self.handle_renderer_event(event);
            }
        }
    }

    /// Detaches the current render target after a lost or abandoned GPU
    /// context, calling `lose_context` instead of destroying dead GPU objects.
    pub fn abandon_target(&mut self) {
        if let Some(attached) = self.attached.take() {
            let keep = attached.attachment.local().device().abandon_keeps_graphics();
            attached.attachment.abandon(keep);
        }
    }

    /// Whether a GPU render target is currently attached.
    #[must_use]
    pub fn has_target(&self) -> bool {
        self.attached.is_some()
    }

    /// The attached target's graphics backend, if a target is attached.
    #[must_use]
    pub fn backend(&self) -> Option<BackendRef<'_>> {
        self.attached.as_ref().map(|attached| attached.attachment.local().backend())
    }

    /// The attached target's GPU device, if a target is attached.
    #[must_use]
    pub fn device(&self) -> Option<&Device> {
        self.attached.as_ref().map(|attached| attached.attachment.local().device())
    }

    /// Negotiated configuration of the attached borrowed or exported texture
    /// ring, or `None` when no ring target is attached.
    #[must_use]
    pub fn ring_plan(&self) -> Option<RingPlan> {
        self.attached.as_ref().and_then(|attached| attached.ring.as_ref()).map(|ring| ring.plan)
    }

    /// Number of ring frames currently acquired by the host.
    #[must_use]
    pub fn acquired_frames(&self) -> usize {
        self.attached.as_ref().and_then(|attached| attached.ring.as_ref()).map_or(0, |ring| ring.state.acquired_count())
    }

    /// Takes the newest unacquired frame rendered into the attached borrowed
    /// or exported ring, discarding any older unacquired frames so the host
    /// always receives the latest one.
    ///
    /// Returns `Ok(None)` when no new frame has been rendered since the last
    /// acquisition, `Err(InvalidState)` when no target is attached, and
    /// `Err(Unsupported)` when the attached target is not a ring target.
    pub fn acquire_frame(&mut self) -> Result<Option<AcquiredFrame>, Error> {
        let attached =
            self.attached.as_mut().ok_or_else(|| Error::invalid_state("the map has no attached render target"))?;
        let ring =
            attached.ring.as_mut().ok_or_else(|| Error::unsupported("only a ring target exposes acquired frames"))?;
        let Some((slot, published)) = ring.state.acquire_newest() else {
            return Ok(None);
        };
        Ok(Some(AcquiredFrame::new(ring.id, slot, published, ring.plan.consumer)))
    }

    /// Hands an acquired ring `frame` back once the host's reads reach
    /// `consumer`: the target waits for `consumer` before rendering into the
    /// slot again, and takes ownership of any sync file or GL fence it names.
    ///
    /// When `frame` does not belong to this map's currently attached ring
    /// ([`ErrorKind::InvalidState`](mln_style::error::ErrorKind)) or the ring
    /// does not support `consumer.sync.kind`
    /// ([`ErrorKind::Unsupported`](mln_style::error::ErrorKind)), the error
    /// returns `frame` and `consumer` unconsumed so the caller can retry or
    /// call [`discard_frame`](Self::discard_frame). When installing the wait
    /// fails in the backend, the slot is un-acquired (and quarantined unless
    /// retired or [`SyncKind::CpuComplete`]) and `frame`/`consumer` are `None`.
    #[expect(
        clippy::result_large_err,
        reason = "returns the unconsumed frame and consumer sync so the caller can retry or discard it"
    )]
    pub fn release_frame(&mut self, frame: AcquiredFrame, consumer: ConsumerSync) -> Result<(), ReleaseFrameError> {
        let Some(attached) = self.attached.as_mut() else {
            return Err(ReleaseFrameError {
                error: Error::invalid_state("the map has no attached render target"),
                frame: Some(frame),
                consumer: Some(consumer),
            });
        };
        let Some(ring) = attached.ring.as_mut().filter(|ring| ring.id == frame.ring_id) else {
            return Err(ReleaseFrameError {
                error: Error::invalid_state("the frame does not belong to this map's current render target"),
                frame: Some(frame),
                consumer: Some(consumer),
            });
        };
        let kind = consumer.sync.kind;
        if !ring.plan.consumer.contains(kind) {
            return Err(ReleaseFrameError {
                error: Error::unsupported("render target does not support this gpu sync kind"),
                frame: Some(frame),
                consumer: Some(consumer),
            });
        }
        let slot = frame.slot();
        let released = attached.attachment.local_mut().release_slot(slot, consumer);
        ring.state.complete_release(slot, Some(kind), released.is_ok());
        released.map_err(|error| ReleaseFrameError { error, frame: None, consumer: None })
    }

    /// Gives an acquired ring `frame` up without a consumer sync: the target
    /// quarantines the slot and never renders into its texture again while it
    /// remains in the ring across [`set_ring`](Self::set_ring) replacements,
    /// until [`release_target`](Self::release_target) releases the ring or the
    /// texture is replaced with a different one, unless the frame was already
    /// retired by an exported-ring [`resize`](Self::resize).
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when
    /// `frame` does not belong to this map's currently attached ring, returning
    /// `frame` intact so the caller can pass it to its owning map.
    #[expect(
        clippy::result_large_err,
        reason = "returns the unconsumed frame so the caller can pass it to its owning map"
    )]
    pub fn discard_frame(&mut self, frame: AcquiredFrame) -> Result<(), DiscardFrameError> {
        let Some(attached) = self.attached.as_mut() else {
            return Err(DiscardFrameError {
                error: Error::invalid_state("the map has no attached render target"),
                frame,
            });
        };
        let Some(ring) = attached.ring.as_mut().filter(|ring| ring.id == frame.ring_id) else {
            return Err(DiscardFrameError {
                error: Error::invalid_state("the frame does not belong to this map's current render target"),
                frame,
            });
        };
        let slot = frame.slot();
        let _ = attached.attachment.local_mut().discard_slot(slot);
        ring.state.mark_discarded(slot);
        Ok(())
    }

    /// Replaces the textures of an attached borrowed ring and updates the
    /// map's logical `extent` in lockstep, keeping the renderer, tiles, and
    /// map state alive.
    ///
    /// Returns the [`GpuSync`] after which the map's own GPU work on textures
    /// removed from the ring has finished (or [`SyncKind::CpuComplete`] when
    /// the ring had already been released or was unchanged); any host reads
    /// left outstanding by [`discard_frame`](Self::discard_frame) must still
    /// complete before destroying or reusing those textures. Textures kept in
    /// the replacement ring remain in use by the map. Any object named by the
    /// returned sync belongs to the target and stays valid until the next
    /// `set_ring`, [`set_target`](Self::set_target) / `set_target_async`,
    /// [`release_target`](Self::release_target),
    /// [`clear_target`](Self::clear_target),
    /// [`abandon_target`](Self::abandon_target), or map drop.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when
    /// no target is attached or frames are still acquired, with
    /// [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) when the
    /// attached target is not a borrowed ring, and with
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) when
    /// `extent` is invalid or `ring`'s depth or pixel size is invalid.
    #[cfg_attr(
        not(has_any_backend),
        expect(unreachable_code, reason = "BorrowedRing is uninhabited when no graphics backend is enabled")
    )]
    pub fn set_ring(&mut self, extent: LogicalExtent, ring: BorrowedRing) -> Result<GpuSync, Error> {
        let LogicalExtent { size, scale_factor } = extent;
        if size.is_empty() {
            return Err(Error::invalid_argument("logical size dimensions must be positive"));
        }
        let pixel_ratio = scale_factor as f32;
        if !scale_factor.is_finite() || scale_factor <= 0.0 || !pixel_ratio.is_finite() || pixel_ratio <= 0.0 {
            return Err(Error::invalid_argument(format!("scale factor {scale_factor} isn't finite and positive")));
        }
        let effective_scale = f64::from(pixel_ratio);
        let _ = physical_size(size, effective_scale)?;
        let current = self.snapshot().view.extent;
        {
            let attached =
                self.attached.as_ref().ok_or_else(|| Error::invalid_state("the map has no attached render target"))?;
            let attached_ring = attached
                .ring
                .as_ref()
                .ok_or_else(|| Error::unsupported("only a borrowed ring target takes replacement textures"))?;
            if attached_ring.plan.export_kind.is_some() {
                return Err(Error::unsupported(
                    "an exported ring allocates its own images; use resize or restore_exported",
                ));
            }
            if attached_ring.state.acquired_count() != 0 {
                return Err(Error::invalid_state("release or discard every acquired frame before replacing the ring"));
            }
            if ring.depth() != attached_ring.plan.depth {
                return Err(Error::invalid_argument("replacement ring depth must match the attached ring depth"));
            }
            if ring.physical_size().is_empty() {
                return Err(Error::invalid_argument("a borrowed ring needs textures of a size"));
            }
            let same_extent = current.size == size && current.scale_factor == effective_scale;
            if attached_ring.borrowed.as_ref() == Some(&ring)
                && !attached.attachment.local().ring_released()
                && same_extent
            {
                return Ok(GpuSync::of(SyncKind::CpuComplete));
            }
        }
        let sync = {
            let Some(attached) = self.attached.as_mut() else {
                return Err(Error::invalid_state("the map has no attached render target"));
            };
            let sync = attached.attachment.local_mut().set_ring(ring.clone())?;
            attached.attachment.clear_frame();
            attached.attachment.set_pixel_ratio(pixel_ratio);
            if let Some(attached_ring) = attached.ring.as_mut() {
                attached_ring.state.on_set_ring(attached_ring.borrowed.as_ref(), &ring);
                attached_ring.borrowed = Some(ring);
            }
            sync
        };
        if current.size != size {
            self.set_size_logical(size)?;
        }
        self.set_pixel_ratio_logical(pixel_ratio)?;
        self.target_generation += 1;
        if let Some(attached) = self.attached.as_mut() {
            attached.target_generation = self.target_generation;
        }
        Ok(sync)
    }

    /// Releases the attached surface, borrowed ring textures, or exported ring
    /// images while keeping the renderer, cached tiles, and map state alive.
    ///
    /// For a borrowed ring, returns `Some(GpuSync)` after which the host may
    /// safely destroy or reuse its textures. Subsequent [`render`](Self::render)
    /// calls return [`FrameDisposition::TargetNotReady`] until
    /// [`set_surface`](Self::set_surface), [`set_ring`](Self::set_ring), or
    /// [`restore_exported`](Self::restore_exported) supplies a new target.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when
    /// no target is attached or ring frames are still acquired, and with
    /// [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) for an offscreen
    /// target.
    pub fn release_target(&mut self) -> Result<Option<GpuSync>, Error> {
        let attached =
            self.attached.as_mut().ok_or_else(|| Error::invalid_state("the map has no attached render target"))?;
        if attached.attachment.local().is_offscreen() {
            return Err(Error::unsupported("an offscreen target cannot release its backing image; use clear_target"));
        }
        if let Some(ring) = attached.ring.as_ref()
            && ring.state.acquired_count() != 0
        {
            return Err(Error::invalid_state("release or discard every acquired frame before releasing the target"));
        }
        let sync = attached.attachment.local_mut().release_surface()?;
        attached.attachment.clear_frame();
        if let Some(ring) = attached.ring.as_mut() {
            ring.borrowed = None;
            ring.state.reset_slots();
        }
        self.target_generation += 1;
        attached.target_generation = self.target_generation;
        Ok(sync)
    }

    /// Allocates fresh images for an attached exported ring at logical
    /// `extent` (for example after [`release_target`](Self::release_target)),
    /// keeping the renderer, tiles, and map state alive.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when
    /// no target is attached or ring frames are still acquired, and with
    /// [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) when the
    /// attached target is not an exported ring.
    pub fn restore_exported(&mut self, extent: LogicalExtent) -> Result<(), Error> {
        let LogicalExtent { size, scale_factor } = extent;
        if size.is_empty() {
            return Err(Error::invalid_argument("logical size dimensions must be positive"));
        }
        let pixel_ratio = scale_factor as f32;
        if !scale_factor.is_finite() || scale_factor <= 0.0 || !pixel_ratio.is_finite() || pixel_ratio <= 0.0 {
            return Err(Error::invalid_argument(format!("scale factor {scale_factor} isn't finite and positive")));
        }
        let physical = physical_size(size, f64::from(pixel_ratio))?;
        let current = self.snapshot().view.extent;
        {
            let attached =
                self.attached.as_mut().ok_or_else(|| Error::invalid_state("the map has no attached render target"))?;
            let attached_ring = attached
                .ring
                .as_mut()
                .filter(|ring| ring.plan.export_kind.is_some())
                .ok_or_else(|| Error::unsupported("only an exported ring target restores exported images"))?;
            if attached_ring.state.acquired_count() != 0 {
                return Err(Error::invalid_state(
                    "release or discard every acquired frame before restoring exported images",
                ));
            }
            attached.attachment.restore_exported(physical, pixel_ratio)?;
            attached_ring.state.reset_slots();
        }
        if current.size != size {
            self.set_size_logical(size)?;
        }
        self.set_pixel_ratio_logical(pixel_ratio)?;
        self.target_generation += 1;
        if let Some(attached) = self.attached.as_mut() {
            attached.target_generation = self.target_generation;
        }
        Ok(())
    }

    /// Resizes the map's logical extent and updates the attached renderer's
    /// pixel ratio and target framebuffer size in lockstep.
    ///
    /// For an exported ring, reallocates the ring's images at the new physical
    /// size while keeping any acquired frames' previous images alive until
    /// released or discarded. For a borrowed ring, fails with
    /// [`ErrorKind::Unsupported`](mln_style::error::ErrorKind): call
    /// [`set_ring`](Self::set_ring) with new textures instead.
    pub fn resize(&mut self, extent: LogicalExtent) -> Result<(), Error> {
        if self
            .attached
            .as_ref()
            .and_then(|attached| attached.ring.as_ref())
            .is_some_and(|ring| ring.plan.export_kind.is_none())
        {
            return Err(Error::unsupported(
                "a borrowed ring is sized by its owner: call set_ring with new textures instead",
            ));
        }
        let LogicalExtent { size, scale_factor } = extent;
        if size.is_empty() {
            return Err(Error::invalid_argument("logical size dimensions must be positive"));
        }
        let pixel_ratio = scale_factor as f32;
        if !scale_factor.is_finite() || scale_factor <= 0.0 || !pixel_ratio.is_finite() || pixel_ratio <= 0.0 {
            return Err(Error::invalid_argument(format!("scale factor {scale_factor} isn't finite and positive")));
        }
        let effective_scale = f64::from(pixel_ratio);
        let physical = physical_size(size, effective_scale)?;
        let current = self.snapshot().view.extent;
        if current.size == size && current.scale_factor == effective_scale {
            return Ok(());
        }
        self.resize_attached_target(physical, pixel_ratio)?;
        if current.size != size {
            self.set_size_logical(size)?;
        }
        self.set_pixel_ratio_logical(pixel_ratio)?;
        Ok(())
    }

    pub(super) fn resize_attached_target(&mut self, physical: Size, pixel_ratio: f32) -> Result<(), Error> {
        if let Some(attached) = self.attached.as_mut() {
            let held = if attached.attachment.local().exported_size().is_some_and(|current| current != physical) {
                attached.ring.as_ref().map_or_else(Vec::new, |ring| ring.state.held_slots())
            } else {
                Vec::new()
            };
            let reallocated = attached.attachment.resize(physical, pixel_ratio, &held)?;
            if reallocated && let Some(ring) = attached.ring.as_mut() {
                ring.state.on_exported_resized();
            }
            self.target_generation += 1;
            attached.target_generation = self.target_generation;
        }
        Ok(())
    }

    // MARK: - Rendering

    /// Advances the frame clock, receives any ready tiles, processes pending
    /// events, and draws a frame if `mode` and the map's state call for one.
    ///
    /// Returns [`FrameDisposition::TargetNotReady`] when no target is attached
    /// or the target cannot accept a frame right now, and
    /// [`FrameDisposition::NoUpdate`] when nothing changed and `mode` is not
    /// [`DemandMode::Force`].
    pub fn render(&mut self, mode: DemandMode) -> Result<FrameResult, Error> {
        self.frame_clock().set(Some(Instant::now()));
        if self.mode() == MapMode::Continuous {
            if self.is_animating() {
                self.sample_frame();
            }
            if let Some(at) = self.repaint_at() {
                let now = self.frame_clock().held().unwrap_or_else(Instant::now);
                if now >= at {
                    self.trigger_repaint();
                }
            }
        }
        self.process_events();

        let latest_generation = self.update_generation();
        let origin = if self.still_image_pending() { DemandOrigin::StillImage } else { DemandOrigin::Host(0) };

        if self.attached.is_none() {
            return Ok(FrameResult::unrendered(origin, FrameDisposition::TargetNotReady, latest_generation));
        }

        if let Some(error) = self.attached.as_ref().and_then(|attached| attached.attachment.local().lost()) {
            tracing::error!(target: log_target::RENDER, error = %error.message, "The render target's device was lost");
            // The lost device or context holds none of the target's graphics
            // objects any more, so the abandon keeps nothing.
            if let Some(attached) = self.attached.take() {
                attached.attachment.abandon(false);
            }
            if self.still_image_pending() {
                self.handle_renderer_event(RendererEvent::ResourceError(error.clone()));
            }
            return Err(error);
        }

        let is_ring = self.attached.as_ref().is_some_and(|attached| attached.ring.is_some());
        if is_ring {
            let ring_unavailable = self.attached.as_ref().is_some_and(|attached| {
                let Some(ring) = attached.ring.as_ref() else { return false };
                let local = attached.attachment.local();
                let released = if ring.plan.export_kind.is_some() {
                    local.exported_size().is_none()
                } else {
                    local.ring_released()
                };
                released || ring.state.all_quarantined()
            });
            if ring_unavailable {
                return Ok(FrameResult::unrendered(origin, FrameDisposition::TargetNotReady, latest_generation));
            }
        } else {
            let ready =
                self.attached.as_mut().is_some_and(|attached| attached.attachment.local_mut().ready_for_frame());
            if !ready {
                if self.still_image_pending()
                    && self.attached.as_ref().is_some_and(|attached| attached.attachment.local().is_offscreen())
                {
                    let error = Error::invalid_state(
                        "the offscreen target has no pixels at its size and scale factor, or more than the device's textures take",
                    );
                    self.handle_renderer_event(RendererEvent::ResourceError(error));
                }
                return Ok(FrameResult::unrendered(origin, FrameDisposition::TargetNotReady, latest_generation));
            }
        }

        let Some(mut update) = self.latest_update() else {
            return Ok(FrameResult::unrendered(origin, FrameDisposition::NoUpdate, latest_generation));
        };

        let changed = self.attached.as_ref().is_some_and(|attached| attached.has_unrendered_change(update.generation));
        if mode != DemandMode::Force && !changed {
            return Ok(FrameResult::unrendered(origin, FrameDisposition::NoUpdate, update.generation));
        }

        let selected_slot = if let Some(ring) = self.attached.as_mut().and_then(|attached| attached.ring.as_mut()) {
            match ring.state.pick_slot() {
                RingPick::Slot(slot) => Some(slot),
                RingPick::Full | RingPick::Quarantined => {
                    return Ok(FrameResult::unrendered(origin, FrameDisposition::TargetNotReady, update.generation));
                }
                RingPick::None => None,
            }
        } else {
            None
        };

        let mut ground_retries: u32 = 0;
        let max_retries = MAX_GROUND_MOVES_PER_STILL + 1;
        let scale_factor = self.scale_factor();

        loop {
            let mut rendered = {
                let Some(attached) = self.attached.as_mut() else {
                    return Ok(FrameResult::unrendered(origin, FrameDisposition::TargetNotReady, update.generation));
                };
                attached.attachment.render_update(
                    &update,
                    RenderStep {
                        origin,
                        scale_factor,
                        generation: attached.target_generation,
                        next_frame_generation: attached.frame_generation + 1,
                        slot: selected_slot,
                        still_owner: true,
                        queued_events: None,
                    },
                )
            };

            let saw_ground_or_sync = rendered
                .events
                .iter()
                .any(|event| matches!(event, RendererEvent::TerrainElevation(_) | RendererEvent::Invalidate));

            for event in rendered.events {
                self.handle_renderer_event(event);
            }
            self.process_reports();
            self.resolve_gesture_ends();

            if rendered.dropped {
                if let Some(slot) = selected_slot
                    && let Some(ring) = self.attached.as_mut().and_then(|attached| attached.ring.as_mut())
                {
                    ring.state.finish_slot(slot, None);
                }
                return Ok(rendered.result);
            }

            // Still images with terrain elevation or synchronous sources may
            // return `None` from `renderer.update()` while emitting
            // `TerrainElevation` or `Invalidate` that bumps the map's update.
            // Settle synchronously within the bounded ground-move budget.
            if rendered.handoff.is_none()
                && saw_ground_or_sync
                && self.still_image_pending()
                && ground_retries < max_retries
                && let Some(next_update) = self.latest_update()
                && next_update.generation > update.generation
            {
                ground_retries += 1;
                update = next_update;
                continue;
            }

            let animating = self.is_animating();
            let newer_update = self.update_generation() > update.generation;
            let scheduled_repaint = self.repaint_at().is_some();
            let still_image = update.parameters.still_image;

            if let Some(attached) = self.attached.as_mut() {
                if rendered.result.disposition != FrameDisposition::TargetNotReady {
                    attached.rendered_generation = attached.target_generation;
                }
                if rendered.result.disposition == FrameDisposition::Rendered {
                    attached.frame_generation = rendered.result.frame_generation;
                    if let Some(still_image) = still_image
                        && rendered.result.mode == RenderMode::Full
                    {
                        attached.still_rendered = attached.still_rendered.max(Some(still_image));
                    }
                    rendered.result.needs_repaint |= animating || newer_update || scheduled_repaint;
                }
                if let Some(slot) = selected_slot
                    && let Some(ring) = attached.ring.as_mut()
                {
                    let published = if rendered.result.disposition == FrameDisposition::Rendered
                        && rendered.result.view.is_some()
                    {
                        match rendered.handoff {
                            Some(Ok(Handoff::GivenBack { slot: given, sync })) if given == slot => {
                                let device = attached.attachment.local().device();
                                let texture = ring.borrowed.as_ref().and_then(|b| b.texture(slot, device));
                                Some(PublishedFrame { result: rendered.result.clone(), sync, texture })
                            }
                            Some(Ok(Handoff::Queued { slot: given, sync })) if given == slot => {
                                let texture = attached.attachment.local().exported_texture(slot);
                                Some(PublishedFrame { result: rendered.result.clone(), sync, texture })
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    ring.state.finish_slot(slot, published);
                }
            }
            return Ok(rendered.result);
        }
    }

    /// Renders a complete still image on an attached offscreen target and reads
    /// its pixels back.
    ///
    /// Requires a [`MapMode::Static`] or [`MapMode::Tile`] map with an attached
    /// offscreen target. On native targets, waits for asynchronous resources
    /// and tiles using a condition variable until the still image finishes or
    /// fails.
    pub fn render_still(&mut self) -> Result<PremultipliedImage, Error> {
        let Some(attached) = self.attached.as_ref() else {
            return Err(Error::invalid_state("the map has no attached render target"));
        };
        if !attached.attachment.local().is_offscreen() {
            return Err(Error::unsupported("only an offscreen target can read its still image pixels back"));
        }
        self.request_still_image()?;

        #[cfg(not(target_family = "wasm"))]
        {
            use parking_lot::{Condvar, Mutex};

            struct RestoreWaker<'a> {
                map: &'a mut Map,
                previous: Option<Waker>,
            }
            impl Drop for RestoreWaker<'_> {
                fn drop(&mut self) {
                    self.map.set_waker(self.previous.take());
                }
            }

            let signal = Arc::new((Mutex::new(false), Condvar::new()));
            let previous_waker = self.waker_slot.lock().clone();
            let wake_signal = Arc::clone(&signal);
            let chained = previous_waker.clone();
            let temp_waker: Waker = Arc::new(move || {
                *wake_signal.0.lock() = true;
                wake_signal.1.notify_one();
                if let Some(prev) = &chained {
                    prev();
                }
            });
            self.set_waker(Some(temp_waker));

            let guard = RestoreWaker { map: self, previous: previous_waker };
            loop {
                guard.map.process_events();
                if let Some(result) = guard.map.take_still_image() {
                    result?;
                    return guard.map.read_pixels();
                }
                if let Err(error) = guard.map.render(DemandMode::IfChanged) {
                    let _ = guard.map.take_still_image();
                    return Err(error);
                }
                if let Some(result) = guard.map.take_still_image() {
                    result?;
                    return guard.map.read_pixels();
                }
                if !guard.map.still_image_pending() {
                    return Err(Error::failed("the still image request ended without a result"));
                }
                let mut woken = signal.0.lock();
                if !*woken && !guard.map.has_pending_update() {
                    signal.1.wait(&mut woken);
                }
                *woken = false;
            }
        }

        #[cfg(target_family = "wasm")]
        {
            self.process_events();
            if let Err(error) = self.render(DemandMode::IfChanged) {
                let _ = self.take_still_image();
                return Err(error);
            }
            if let Some(result) = self.take_still_image() {
                result?;
                return self.read_pixels();
            }
            let error = Error::unsupported(
                "blocking render_still cannot wait for asynchronous resources on wasm; use request_still_image",
            );
            self.handle_renderer_event(RendererEvent::ResourceError(error.clone()));
            let _ = self.take_still_image();
            Err(error)
        }
    }

    /// Reads back the last rendered frame from an attached offscreen target.
    pub fn read_pixels(&mut self) -> Result<PremultipliedImage, Error> {
        let Some(attached) = self.attached.as_mut() else {
            return Err(Error::invalid_state("the map has no attached render target"));
        };
        attached.attachment.read_pixels()
    }

    /// Frees cached renderer memory and flushes released GPU objects.
    pub fn reduce_memory_use(&mut self) {
        let events = self.attached.as_mut().map(|attached| attached.attachment.reduce_memory_use()).unwrap_or_default();
        for event in events {
            self.handle_renderer_event(event);
        }
    }

    /// Clears the renderer's cached tiles, sources, and layers so the next
    /// render reloads them.
    pub fn clear_data(&mut self) {
        let events = self.attached.as_mut().map(|attached| attached.attachment.clear_data()).unwrap_or_default();
        for event in events {
            self.handle_renderer_event(event);
        }
    }

    // MARK: - Queries

    /// Queries rendered features intersecting `geometry` (in logical pixels).
    pub fn query_rendered_features(
        &mut self,
        geometry: &RenderedQueryGeometry,
        options: &RenderedQueryOptions,
    ) -> Result<Vec<Feature>, Error> {
        // Validate geometry up front even if no target is attached.
        let _ = geometry.points()?;
        let size = self.transform_state().view().size();
        let (result, events) = {
            let Some(attached) = self.attached.as_mut() else {
                return Err(Error::invalid_state("the map has no attached render target"));
            };
            attached.attachment.query_rendered_features(geometry, size, options)
        };
        for event in events {
            self.handle_renderer_event(event);
        }
        result
    }

    /// Queries features directly from a loaded source on the attached renderer.
    pub fn query_source_features(
        &mut self,
        source_id: &str,
        options: &SourceQueryOptions,
    ) -> Result<Vec<Feature>, Error> {
        let (result, events) = {
            let Some(attached) = self.attached.as_mut() else {
                return Err(Error::invalid_state("the map has no attached render target"));
            };
            attached.attachment.query_source_features(source_id, options)
        };
        for event in events {
            self.handle_renderer_event(event);
        }
        result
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
        let Some(attached) = self.attached.as_ref() else {
            return Err(Error::invalid_state("the map has no attached render target"));
        };
        attached.attachment.query_feature_extensions(source_id, feature, extension, extension_field, args)
    }

    // MARK: - Testing & bench helpers

    /// Holds the map's frame clock at `instant` for deterministic tests and
    /// benchmarks.
    #[cfg(any(test, feature = "testing", feature = "bench"))]
    #[doc(hidden)]
    pub fn hold_frame_clock(&mut self, instant: Instant) {
        self.frame_clock().hold(Some(instant));
    }

    /// Releases a previously held frame clock.
    #[cfg(any(test, feature = "testing", feature = "bench"))]
    #[doc(hidden)]
    pub fn release_frame_clock(&mut self) {
        self.frame_clock().hold(None);
    }

    /// Waits for all submitted GPU work on the attached target to complete.
    #[cfg(feature = "bench")]
    #[doc(hidden)]
    pub fn finish_gpu_work(&mut self) {
        if let Some(attached) = self.attached.as_mut() {
            attached.attachment.local_mut().with_gpu(|gpu| {
                let _ = gpu.flush(true);
            });
        }
    }

    /// Returns the attached renderer's [`RenderingStats`], or default stats if
    /// no target is attached.
    #[cfg(feature = "bench")]
    #[doc(hidden)]
    #[must_use]
    pub fn rendering_stats(&self) -> RenderingStats {
        self.attached
            .as_ref()
            .and_then(|attached| attached.attachment.local().renderer())
            .map(Renderer::rendering_stats)
            .unwrap_or_default()
    }

    /// Local glyph rasterizer and system-font chooser settings for `system_fonts`
    /// and `local_ideographs`.
    #[doc(hidden)]
    #[must_use]
    pub fn local_glyphs_for(system_fonts: bool, local_ideographs: bool) -> LocalGlyphs {
        #[cfg_attr(
            not(any(feature = "system-fonts", target_family = "wasm")),
            expect(unused_mut, reason = "only mutated with system-fonts or wasm rasterizer")
        )]
        let mut local = LocalGlyphs { ideographs: local_ideographs, ..LocalGlyphs::default() };
        if system_fonts {
            #[cfg(all(feature = "system-fonts", not(target_family = "wasm")))]
            {
                local.chooser = Some(Arc::new(crate::text::system_fonts::SystemFonts));
            }
            #[cfg(target_family = "wasm")]
            {
                let font_family = "sans-serif".to_owned();
                local.rasterizer =
                    Some(Arc::new(crate::text::browser_glyph_rasterizer::BrowserGlyphRasterizer::new(font_family)));
            }
        }
        local
    }

    // MARK: - Internal helpers

    fn renderer_factory(&self) -> Result<RendererFactory, Error> {
        let context = self
            .context
            .as_ref()
            .ok_or_else(|| Error::invalid_state("attaching a render target requires a Map created from a Context"))?;
        Ok(context
            .renderer_factory(Self::local_glyphs_for(self.system_fonts, self.local_ideographs))
            .with_text_language(self.text_language.clone()))
    }

    fn renderer_waker(&self) -> Waker {
        let tiles_dirty = Arc::clone(&self.tiles_dirty);
        let waker_slot = Arc::clone(&self.waker_slot);
        Arc::new(move || {
            tiles_dirty.store(true, Ordering::Release);
            let waker = waker_slot.lock().clone();
            if let Some(waker) = waker {
                waker();
            }
        })
    }

    pub(super) fn receive_tiles_and_drain(&mut self) {
        if !self.tiles_dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let events = self.attached.as_mut().map(|attached| attached.attachment.receive_tiles()).unwrap_or_default();
        for event in events {
            self.handle_renderer_event(event);
        }
    }
}
