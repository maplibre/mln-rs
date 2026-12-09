//! GPU render target attachment, frame driving, and renderer queries on
//! [`Map`].

use std::sync::Arc;
use std::sync::atomic::Ordering;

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
    BackendRef, DemandMode, DemandOrigin, Device, FrameDisposition, FrameResult, RenderStep, RendererFactory, Surface,
    SurfaceOverlay, TargetAttachment, TargetPlan, physical_size,
};
use crate::text::local_fonts::LocalGlyphs;
use crate::tile::feature::Feature;
use crate::{RenderMode, RendererEvent, StillImageId, log_target};

/// GPU target and renderer currently attached to a [`Map`].
pub(super) struct AttachedTarget {
    pub(super) attachment: TargetAttachment,
    pub(super) target_generation: u64,
    pub(super) rendered_generation: u64,
    pub(super) frame_generation: u64,
    pub(super) still_rendered: Option<StillImageId>,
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
        self.attached = Some(AttachedTarget {
            attachment,
            target_generation: self.target_generation,
            rendered_generation: 0,
            frame_generation: 0,
            still_rendered: None,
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

    /// Resizes the map's logical extent and updates the attached renderer's
    /// pixel ratio and target framebuffer size in lockstep.
    pub fn resize(&mut self, extent: LogicalExtent) -> Result<(), Error> {
        let LogicalExtent { size, scale_factor } = extent;
        if size.is_empty() {
            return Err(Error::invalid_argument("logical size dimensions must be positive"));
        }
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return Err(Error::invalid_argument(format!("scale factor {scale_factor} isn't finite and positive")));
        }
        let physical = physical_size(size, scale_factor)?;
        let pixel_ratio = scale_factor as f32;
        let current = self.snapshot().view.extent;
        if current.size == size && current.scale_factor == f64::from(pixel_ratio) {
            return Ok(());
        }
        if current.size != size {
            self.set_size_logical(size)?;
        }
        self.set_pixel_ratio_logical(pixel_ratio)?;
        self.resize_attached_target(physical, pixel_ratio)
    }

    pub(super) fn resize_attached_target(&mut self, physical: Size, pixel_ratio: f32) -> Result<(), Error> {
        if let Some(attached) = self.attached.as_mut() {
            attached.attachment.resize(physical, pixel_ratio, &[])?;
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

        if let Some(error) = self.attached.as_ref().and_then(|attached| attached.attachment.local().device().lost()) {
            tracing::error!(target: log_target::RENDER, error = %error.message, "The render target's device was lost");
            self.abandon_target();
            if self.still_image_pending() {
                self.handle_renderer_event(RendererEvent::ResourceError(error.clone()));
            }
            return Err(error);
        }

        let ready = self.attached.as_mut().is_some_and(|attached| attached.attachment.local_mut().ready_for_frame());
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

        let Some(mut update) = self.latest_update() else {
            return Ok(FrameResult::unrendered(origin, FrameDisposition::NoUpdate, latest_generation));
        };

        let changed = self.attached.as_ref().is_some_and(|attached| {
            update.generation != attached.attachment.rendered_update()
                || attached.target_generation != attached.rendered_generation
        });
        if mode != DemandMode::Force && !changed {
            return Ok(FrameResult::unrendered(origin, FrameDisposition::NoUpdate, update.generation));
        }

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
                        slot: None,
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
                attached.rendered_generation = attached.target_generation;
                if rendered.result.disposition == FrameDisposition::Rendered {
                    attached.frame_generation = rendered.result.frame_generation;
                    if let Some(still_image) = still_image
                        && rendered.result.mode == RenderMode::Full
                    {
                        attached.still_rendered = attached.still_rendered.max(Some(still_image));
                    }
                    rendered.result.needs_repaint |= animating || newer_update || scheduled_repaint;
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
                if !*woken && !guard.map.has_reports() {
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
