use std::sync::Arc;

use mln_builtins::sources::{ClusterQueries, GeoJSONData};
use mln_engine::query::{RenderedQueryGeometry, RenderedQueryOptions, SourceQueryOptions};
use mln_engine::target::{FrameDisposition, physical_size};
use mln_engine::tile::feature::Feature;
use mln_gfx::{ConsumerSync, GpuSync, SyncKind};
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
use mln_style::size::Size;
use mln_style::source::SourceData;
use mln_style::sources::GeoJsonSourceType;

use super::frames::RingPick;
use super::{Turn, Worker, target_lost};
use crate::render::session::{Published, RenderSessionState};
use crate::render::target::{BorrowedRing, Surface};

impl Worker {
    // MARK: - Borrowed rings

    /// Picks the ring's texture that the next frame renders into, and marks
    /// it as rendering: one that holds no frame, or else the one with the
    /// oldest frame that the host didn't acquire.
    pub(super) fn pick_slot(&self) -> RingPick {
        let mut state = self.shared.state.lock();
        if state.ring.is_empty() {
            return RingPick::None;
        }
        if state.ring.iter().all(|slot| slot.quarantined) {
            return RingPick::Quarantined;
        }
        let free = state.ring.iter().enumerate().filter(|(_, slot)| !slot.busy());
        let index = free
            .clone()
            .find(|(_, slot)| slot.frame.is_none())
            .or_else(|| {
                free.min_by_key(|(_, slot)| slot.frame.as_ref().map_or(0, |frame| frame.result.frame_generation))
            })
            .map(|(index, _)| index);
        let Some(index) = index else { return RingPick::Full };
        let slot = &mut state.ring[index];
        slot.rendering = true;
        slot.frame = None;
        RingPick::Slot(index)
    }

    /// Ends a frame rendered into the ring's `slot`, which then holds
    /// `published` for the host to acquire.
    pub(super) fn end_slot(&self, slot: usize, published: Option<Published>) {
        let mut state = self.shared.state.lock();
        if let Some(entry) = state.ring.get_mut(slot) {
            entry.rendering = false;
            entry.frame = published;
        }
    }

    /// The host gave the ring's `slot` back with its `consumer` sync: the
    /// next frame rendered into it waits for that.
    pub(crate) fn release_slot(&mut self, slot: usize, consumer: ConsumerSync, turn: &mut Turn<'_>) {
        let kind = consumer.sync.kind;
        let released = match self.attachment.as_mut() {
            Some(attachment) if attachment.local().ring_released() => {
                let mut state = self.shared.state.lock();
                if let Some(entry) = state.ring.get_mut(slot) {
                    entry.acquired = false;
                    entry.quarantined |= kind != SyncKind::CpuComplete;
                }
                drop(state);
                return self.pump(turn);
            }
            Some(attachment) => attachment.local_mut().release_slot(slot, consumer),
            None => Err(Error::target_lost("the render session lost its renderer")),
        };
        let failure = {
            let mut state = self.shared.state.lock();
            if let Some(entry) = state.ring.get_mut(slot) {
                entry.acquired = false;
                entry.quarantined |= released.is_err() && kind != SyncKind::CpuComplete && !entry.retired;
                entry.retired = false;
            }
            match &released {
                Err(error) if self.attachment.is_some() && state.lifecycle == RenderSessionState::Attached => {
                    state.lifecycle = RenderSessionState::Failed;
                    state.failure = Some(error.clone());
                    true
                }
                _ => false,
            }
        };
        if failure {
            self.end_demands(FrameDisposition::Failed, turn);
            self.drop_gfx();
            return self.run_queued(turn);
        }
        self.pump(turn);
    }

    /// The host gave up the ring's `slot`, which the session quarantined.
    pub(crate) fn discard_slot(&mut self, slot: usize, turn: &mut Turn<'_>) {
        if let Some(attachment) = self.attachment.as_mut() {
            let _ = attachment.local_mut().discard_slot(slot);
        }
        self.pump(turn);
    }

    /// Renders into `ring` from now on, at `size` logical pixels, after the
    /// map resized.
    pub(crate) fn set_ring(
        &mut self,
        size: Size,
        scale_factor: f64,
        ring: &BorrowedRing,
        turn: &mut Turn<'_>,
    ) -> Result<GpuSync, Error> {
        let same_size = self.size() == size;
        let attachment = self.attachment.as_mut().ok_or_else(target_lost)?;
        if scale_factor != self.scale_factor {
            attachment.set_pixel_ratio(scale_factor as f32);
            self.scale_factor = scale_factor;
        }
        if self.ring.as_ref() == Some(ring) && !attachment.local().ring_released() && same_size {
            let latest = self.latest_generation(turn);
            for (_, seen) in &mut self.waiting {
                *seen = latest;
            }
            return Ok(GpuSync::of(SyncKind::CpuComplete));
        }
        let sync = attachment.local_mut().set_ring(ring.clone())?;
        attachment.clear_frame();
        let old = self.ring.replace(ring.clone());
        {
            let mut state = self.shared.state.lock();
            let quarantined: Vec<bool> = (0..state.ring.len())
                .map(|slot| {
                    old.as_ref().is_some_and(|old| {
                        state
                            .ring
                            .iter()
                            .enumerate()
                            .any(|(old_slot, entry)| entry.quarantined && ring.same_texture(slot, old, old_slot))
                    })
                })
                .collect();
            for (entry, quarantined) in state.ring.iter_mut().zip(quarantined) {
                entry.frame = None;
                entry.quarantined = quarantined;
            }
        }
        self.target_changed(size, Some(true));
        self.wake_for_redraw(turn);
        let waiting: Vec<_> = self.waiting.drain(..).map(|(pending, _)| pending).collect();
        self.parked.extend(waiting);
        self.pump(turn);
        self.shared.sink.post(Worker::still_image_changed);
        Ok(sync)
    }

    // MARK: - Target and renderer operations

    /// The target's size in logical pixels.
    pub(crate) fn size(&self) -> Size {
        self.shared.state.lock().size
    }

    /// Resizes the target, and draws at `scale_factor`, after the map resized.
    pub(crate) fn resize(&mut self, size: Size, scale_factor: f64, turn: &mut Turn<'_>) -> Result<(), Error> {
        let physical = physical_size(size, scale_factor)?;
        if self.size() == size && self.scale_factor == scale_factor {
            let _ = self.attachment.as_ref().ok_or_else(target_lost)?;
            return Ok(());
        }
        let attachment = self.attachment.as_mut().ok_or_else(target_lost)?;
        let held: Vec<usize> = if attachment.local().exported_size().is_some_and(|current| current != physical) {
            let mut state = self.shared.state.lock();
            for slot in state.ring.iter_mut().filter(|slot| !slot.acquired) {
                slot.frame = None;
            }
            state.ring.iter().enumerate().filter(|(_, slot)| slot.acquired).map(|(index, _)| index).collect()
        } else {
            Vec::new()
        };
        let resized = attachment.resize(physical, scale_factor as f32, &held);
        self.scale_factor = scale_factor;
        match resized {
            Ok(true) => {
                let mut state = self.shared.state.lock();
                for slot in &mut state.ring {
                    if slot.acquired {
                        slot.retired = true;
                    } else {
                        slot.quarantined = false;
                    }
                }
            }
            Ok(false) => {}
            Err(error) => {
                self.fail(error.clone(), turn);
                return Err(error);
            }
        }
        self.target_changed(size, None);
        self.wake_for_redraw(turn);
        Ok(())
    }

    /// Gives an exported ring new images of `size` logical pixels at
    /// `scale_factor`, also after a release, and renders the demands that wait.
    pub(crate) fn restore_exported(&mut self, size: Size, scale_factor: f64, turn: &mut Turn<'_>) -> Result<(), Error> {
        let physical = physical_size(size, scale_factor)?;
        let attachment = self.attachment.as_mut().ok_or_else(target_lost)?;
        let restored = attachment.restore_exported(physical, scale_factor as f32);
        self.scale_factor = scale_factor;
        if let Err(error) = restored {
            self.fail(error.clone(), turn);
            return Err(error);
        }
        for slot in &mut self.shared.state.lock().ring {
            slot.frame = None;
            slot.quarantined = false;
        }
        self.target_changed(size, Some(true));
        self.wake_for_redraw(turn);
        let waiting: Vec<_> = self.waiting.drain(..).map(|(pending, _)| pending).collect();
        self.parked.extend(waiting);
        self.pump(turn);
        self.shared.sink.post(Worker::still_image_changed);
        Ok(())
    }

    /// The target changed to `size`, and has a surface again when
    /// `has_target` says so.
    fn target_changed(&mut self, size: Size, has_target: Option<bool>) {
        if let Some(attachment) = self.attachment.as_mut() {
            attachment.clear_frame();
        }
        let mut state = self.shared.state.lock();
        state.size = size;
        state.scale_factor = self.scale_factor;
        state.generation = state.map.as_ref().map_or(state.generation + 1, |map| map.next_target_generation());
        if let Some(has_target) = has_target {
            state.has_target = has_target;
        }
    }

    /// Lets go of a surface session's surface, or of a ring's textures, and
    /// ends the demands on their way.
    pub(crate) fn release_target(&mut self, turn: &mut Turn<'_>) -> Result<Option<GpuSync>, Error> {
        let attachment = self.attachment.as_mut().ok_or_else(target_lost)?;
        let sync = attachment.local_mut().release_surface()?;
        attachment.clear_frame();
        self.ring = None;
        {
            let mut state = self.shared.state.lock();
            state.has_target = false;
            state.redraw_armed = true;
            if let Some(pacing) = state.pacing.as_mut() {
                pacing.clear();
            }
            for slot in &mut state.ring {
                slot.frame = None;
                slot.quarantined = false;
            }
        }
        self.end_demands(FrameDisposition::TargetNotReady, turn);
        Ok(sync)
    }

    /// Presents to `surface` from now on, at `size` logical pixels, after
    /// the map resized.
    pub(crate) fn set_surface(
        &mut self,
        size: Size,
        scale_factor: f64,
        surface: Surface,
        turn: &mut Turn<'_>,
    ) -> Result<(), Error> {
        let physical = physical_size(size, scale_factor)?;
        let (waker, event_queue) = self.reporting.waker_and_queue();
        let attachment = self.attachment.as_mut().ok_or_else(target_lost)?;
        if !attachment.local().is_presenting() {
            return Err(Error::unsupported("only a surface target presents to another surface"));
        }
        let replaced = attachment.set_surface(surface, None, physical, scale_factor as f32, &waker, event_queue);
        self.scale_factor = scale_factor;
        self.target_changed(size, replaced.is_ok().then_some(true));
        if replaced.is_ok() {
            self.wake_for_redraw(turn);
            self.shared.sink.post(Worker::still_image_changed);
        }
        replaced
    }

    pub(crate) fn reduce_memory_use(&mut self, turn: &mut Turn<'_>) -> Result<(), Error> {
        let events = self.attachment.as_mut().ok_or_else(target_lost)?.reduce_memory_use();
        self.forward(events, turn);
        Ok(())
    }

    pub(crate) fn clear_data(&mut self, turn: &mut Turn<'_>) -> Result<(), Error> {
        let events = self.attachment.as_mut().ok_or_else(target_lost)?.clear_data();
        self.forward(events, turn);
        if let Some(still) = self.still.as_mut() {
            still.tried = None;
            self.shared.sink.post(Worker::still_image_changed);
        }
        self.wake_for_redraw(turn);
        Ok(())
    }

    pub(crate) fn dump_debug_logs(&mut self) -> Result<(), Error> {
        self.attachment.as_ref().ok_or_else(target_lost)?.dump_debug_logs();
        Ok(())
    }

    pub(crate) fn read_texture(&mut self) -> Result<PremultipliedImage, Error> {
        self.attachment.as_mut().ok_or_else(target_lost)?.read_pixels()
    }

    pub(crate) fn query_rendered_features(
        &mut self,
        geometry: &RenderedQueryGeometry,
        options: &RenderedQueryOptions,
        turn: &mut Turn<'_>,
    ) -> Result<Vec<Feature>, Error> {
        let size = self.size();
        let (result, events) =
            self.attachment.as_mut().ok_or_else(target_lost)?.query_rendered_features(geometry, size, options);
        self.forward(events, turn);
        result
    }

    pub(crate) fn query_source_features(
        &mut self,
        source_id: &str,
        options: &SourceQueryOptions,
        turn: &mut Turn<'_>,
    ) -> Result<Vec<Feature>, Error> {
        let (result, events) =
            self.attachment.as_mut().ok_or_else(target_lost)?.query_source_features(source_id, options);
        self.forward(events, turn);
        result
    }

    /// Runs `read` on the clusters of the clustered GeoJSON source `source_id`
    /// of the last render, with the children of its cluster `cluster_id`.
    pub(crate) fn cluster<T>(
        &mut self,
        source_id: &str,
        cluster_id: u32,
        read: impl FnOnce(&dyn ClusterQueries, Vec<mln_style::feature::Feature<f64>>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        const ZOOM_BITS: u32 = 0x1F;

        let attachment = self.attachment.as_ref().ok_or_else(target_lost)?;
        let source = attachment
            .sources()
            .and_then(|sources| sources.get(source_id))
            .ok_or_else(|| Error::not_found(format!("the session's last render has no source named {source_id}")))?;
        let geojson = SourceData::<GeoJsonSourceType>::recover(source)
            .ok_or_else(|| Error::invalid_argument(format!("source {source_id} is not a GeoJSON source")))?;
        if !geojson.options.options.cluster {
            return Err(Error::invalid_argument(format!("GeoJSON source {source_id} does not cluster")));
        }
        let data = geojson.description::<Arc<dyn GeoJSONData>>().cloned();
        let clusters = data.as_deref().and_then(|data| data.clusters()).filter(|_| cluster_id & ZOOM_BITS != 0);
        let children =
            clusters.and_then(|clusters| clusters.children(cluster_id).ok()).filter(|children| !children.is_empty());
        match (clusters, children) {
            (Some(clusters), Some(children)) => read(clusters, children),
            _ => Err(Error::not_found(format!("the source has no cluster with ID {cluster_id}"))),
        }
    }
}
