use std::sync::atomic::Ordering;

use mln_engine::target::{DemandMode, DemandOrigin, FrameDisposition, FrameResult, RenderStep, TargetAttachment};
use mln_engine::{RendererEvent, StillImageId, Update};
use mln_gfx::Handoff;
use mln_style::error::Error;

use super::{MapChannel, RendererReporting, Task, Turn, Worker};
use crate::render::session::{DemandGuard, Published, RenderSessionState};

/// A frame demand of the host or the pacer on its way, and the last command
/// sent before it.
pub(super) struct PendingDemand {
    pub(super) mode: DemandMode,
    pub(super) origin: DemandOrigin,
    /// How many of the session's resizes must land first.
    pub(super) resizes: u64,
    pub(super) sequence: u64,
    /// The map's frame sample that the demand waits for, or 0.
    pub(super) sample: u64,
    /// The demand's place among the demands that reached the session.
    pub(super) serial: u64,
    /// Counts this demand against the session's pending demands until it is
    /// evaluated or ended.
    _guard: DemandGuard,
}

/// The demand that renders the map's still image while the image waits for
/// a frame. Its result has the origin [`DemandOrigin::StillImage`].
pub(super) struct StillDemand {
    /// The still image request of the image.
    pub(super) request: StillImageId,
    /// The update that the demand tried and drew nothing of, since a
    /// resource that the image needs had yet to load. The demand waits for
    /// a newer one.
    pub(super) tried: Option<u64>,
}

/// A frame that the worker rendered, or tried to, and has yet to publish.
struct RenderedFrame {
    result: FrameResult,
    /// The renderer's events of the frame.
    events: Vec<RendererEvent>,
    /// The ring slot that the frame rendered into, with what the host may
    /// acquire of it.
    slot: Option<(usize, Option<Published>)>,
}

/// Work that waits for the work sent before it: resizes that haven't
/// landed, and demands that wait for the map's commands.
pub(super) struct Behind {
    /// How many of the session's resizes must land first.
    resizes: u64,
    /// How many demands reached the session before the work.
    demands: u64,
    task: Task,
}

/// The texture of a borrowed ring that the next frame renders into.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RingPick {
    /// The target isn't a ring.
    None,
    /// The ring's texture at this slot, which is now marked as rendering.
    Slot(usize),
    /// The host holds a frame in every texture it may render into.
    Full,
    /// No texture may be rendered into again.
    Quarantined,
}

impl Worker {
    fn resizes_landed(&self) -> u64 {
        match &self.channel {
            MapChannel::Caller(caller) => caller.resizes_landed,
            MapChannel::Core(_) | MapChannel::Unbound => 0,
        }
    }

    /// Whether the resizes and map work that `pending` waits for have landed:
    /// earlier resizes, commands sent before it, and its frame sample.
    fn ran(&self, pending: &PendingDemand, turn: &Turn<'_>) -> bool {
        match &self.channel {
            MapChannel::Core(_) => {
                let Some(entry) = self.core_entry(turn) else { return true };
                let published = entry.published();
                pending.sequence <= published.applied() && pending.sample <= published.sampled()
            }
            MapChannel::Caller(caller) => {
                pending.resizes <= caller.resizes_landed
                    && pending.sequence <= caller.map_applied
                    && pending.sample <= caller.map_sampled
            }
            MapChannel::Unbound => false,
        }
    }

    /// Takes a demand of `origin` in `mode`, which supersedes the demands
    /// with its mode on their way unless it forces a frame.
    #[expect(clippy::too_many_arguments, reason = "the demand, what it waits for, and where its result goes")]
    pub(crate) fn demand(
        &mut self,
        mode: DemandMode,
        origin: DemandOrigin,
        resizes: u64,
        sequence: u64,
        sample: u64,
        guard: DemandGuard,
        turn: &mut Turn<'_>,
    ) {
        if self.torn_down {
            let result = FrameResult::unrendered(origin, FrameDisposition::TargetNotReady, 0);
            return self.publish(&result, turn);
        }
        if mode != DemandMode::Force {
            let latest = self.latest_generation(turn);
            let (superseded, kept): (Vec<_>, Vec<_>) = self.queue.drain(..).partition(|pending| pending.mode == mode);
            self.queue = kept.into();
            let (waiting_superseded, waiting): (Vec<_>, Vec<_>) =
                self.waiting.drain(..).partition(|(pending, _)| pending.mode == mode);
            self.waiting = waiting;
            let superseded = superseded.into_iter().chain(waiting_superseded.into_iter().map(|(pending, _)| pending));
            for pending in superseded {
                let result = FrameResult::unrendered(pending.origin, FrameDisposition::Superseded, latest);
                self.publish(&result, turn);
            }
        }
        self.demands_received += 1;
        self.queue.push_back(PendingDemand {
            mode,
            origin,
            resizes,
            sequence,
            sample,
            serial: self.demands_received,
            _guard: guard,
        });
        self.pump(turn);
    }

    /// Evaluates the demands whose commands ran, then the demand of a still
    /// image that the map waits for, then the demands whose update came: an
    /// update that the image's frame showed is no news to them.
    pub(crate) fn pump(&mut self, turn: &mut Turn<'_>) {
        if self.torn_down {
            return;
        }
        if !self.is_bound() {
            // A demand that came after a failed bind ends at once.
            if self.unbound {
                self.end_demands(FrameDisposition::Failed, turn);
            }
            return self.run_queued(turn);
        }
        while let Some(pending) = self.parked.pop_front() {
            if let Some(pending) = self.evaluate(pending, turn) {
                self.parked.push_front(pending);
                self.run_queued(turn);
                return self.serve_still(turn);
            }
        }
        self.run_queued(turn);
        self.serve_still(turn);
        let latest = self.latest_generation(turn);
        let retargeting = self.retargeting();
        let (updated, waiting): (Vec<_>, Vec<_>) =
            self.waiting.drain(..).partition(|(_, seen)| !retargeting && latest > *seen);
        self.waiting = waiting;
        for (pending, _) in updated {
            if let Some(pending) = self.evaluate(pending, turn) {
                self.parked.push_back(pending);
            }
        }
    }

    /// Whether a ring replacement is on its way, which gives the demands
    /// that wait a new target: they render to it once it lands.
    fn retargeting(&self) -> bool {
        self.shared.state.lock().pending_retargets != 0
    }

    /// Runs the demands whose map commands ran and the work that waits
    /// behind earlier work, in the order they came, until each has to wait:
    /// a demand for the map's commands or for a parked demand, and other
    /// work for a resize to land or a demand sent before it that waits for
    /// the map's commands. Work doesn't wait for a ring to free a texture,
    /// as a parked demand and those behind it do.
    pub(super) fn run_queued(&mut self, turn: &mut Turn<'_>) {
        if !matches!(self.channel, MapChannel::Caller(_)) {
            self.run_ready(turn);
            return;
        }
        // A sample that the map took before the session bound to it told no
        // session.
        if let MapChannel::Caller(caller) = &mut self.channel {
            caller.map_sampled = caller.map_sampled.max(caller.map_published.sampled());
        }
        loop {
            self.run_ready(turn);
            let MapChannel::Caller(caller) = &mut self.channel else { return };
            // The map tells the session of the commands that the demands
            // left wait for. One may have run before it could.
            let awaited = self
                .queue
                .iter()
                .map(|pending| pending.sequence)
                .filter(|sequence| *sequence > caller.map_applied)
                .min()
                .unwrap_or(u64::MAX);
            self.shared.awaited_command.store(awaited, Ordering::SeqCst);
            let applied = caller.map_published.applied();
            if awaited == u64::MAX || applied < awaited {
                return;
            }
            caller.map_applied = applied;
        }
    }

    /// Runs what [`run_queued`](Self::run_queued) runs, with the map's
    /// commands that the session knows ran.
    fn run_ready(&mut self, turn: &mut Turn<'_>) {
        loop {
            let front = self.queue.front().map(|pending| (pending.serial, self.ran(pending, turn)));
            let work_first =
                self.behind.front().is_some_and(|behind| front.is_none_or(|(serial, _)| behind.demands < serial));
            let evaluable = !self.torn_down && self.is_bound() && self.parked.is_empty();
            if !work_first && evaluable && front.is_some_and(|(_, ready)| ready) {
                if let Some(pending) = self.queue.pop_front()
                    && let Some(pending) = self.evaluate(pending, turn)
                {
                    self.parked.push_back(pending);
                }
                continue;
            }
            let resizes_landed = self.resizes_landed();
            let waits = |behind: &Behind| {
                behind.resizes > resizes_landed
                    || self.queue.iter().any(|pending| pending.serial <= behind.demands && !self.ran(pending, turn))
            };
            match self.behind.front() {
                Some(behind) if !waits(behind) => {
                    if let Some(behind) = self.behind.pop_front() {
                        (behind.task)(self, turn);
                    }
                }
                _ => return,
            }
        }
    }

    /// Renders the demand, or ends it, or has it wait for an update. Returns
    /// it when it waits for the ring to free a texture.
    fn evaluate(&mut self, pending: PendingDemand, turn: &mut Turn<'_>) -> Option<PendingDemand> {
        let origin = pending.origin;
        let latest = self.latest(turn);
        let latest_generation = latest.as_ref().map_or(0, |update| update.generation);
        self.fail_if_device_lost(turn);
        if self.attachment.is_none() {
            let failed = self.shared.state.lock().lifecycle == RenderSessionState::Failed;
            let disposition = if failed { FrameDisposition::Failed } else { FrameDisposition::TargetNotReady };
            self.publish(&FrameResult::unrendered(origin, disposition, latest_generation), turn);
            return None;
        }
        let rendered_update = self.attachment.as_ref().map_or(0, TargetAttachment::rendered_update);
        let changed = latest_generation != rendered_update || self.generation() != self.rendered_generation;
        let rendered = match latest {
            Some(update) if pending.mode == DemandMode::Force || changed => {
                // The texture is picked and marked in one step, so the host
                // can't acquire it in between.
                let slot = match self.pick_slot() {
                    RingPick::Full => return Some(pending),
                    RingPick::Quarantined => {
                        let result =
                            FrameResult::unrendered(origin, FrameDisposition::TargetNotReady, latest_generation);
                        self.publish(&result, turn);
                        return None;
                    }
                    RingPick::None => None,
                    RingPick::Slot(slot) => Some(slot),
                };
                self.rendering = Some(origin);
                let frame = self.render(origin, &update, slot);
                self.rendering = None;
                let rendered = frame.result.disposition == FrameDisposition::Rendered;
                self.publish_rendered(frame, turn);
                rendered
            }
            _ if pending.mode == DemandMode::WaitForUpdate => {
                self.waiting.push((pending, latest_generation));
                return None;
            }
            _ => {
                self.publish(&FrameResult::unrendered(origin, FrameDisposition::NoUpdate, latest_generation), turn);
                false
            }
        };
        drop(pending);
        // An update published after `self.latest()` above had its redraw wake
        // held back while this demand was pending; and a running animation
        // moves only when a demand samples it, so the frame wakes the host for
        // the next.
        if self.latest_generation(turn) != latest_generation || (rendered && self.map_animating(turn)) {
            self.wake_for_redraw(turn);
        }
        None
    }

    /// The map's still image changed: one waits for a frame, or none does.
    pub(crate) fn still_image_changed(&mut self, turn: &mut Turn<'_>) {
        self.serve_still(turn);
    }

    /// The still image that waits for a frame, which the updates that ask
    /// for it carry, or `None`.
    pub(super) fn pending_still_image(&self, turn: &Turn<'_>) -> Option<StillImageId> {
        match &self.channel {
            MapChannel::Core(_) => self.core_entry(turn)?.published().pending_still_image(),
            MapChannel::Caller(caller) => caller.map_published.pending_still_image(),
            MapChannel::Unbound => None,
        }
    }

    /// Serves the map's still image: demands a frame for it while it waits
    /// for one, and renders the demand once the target can take a frame and
    /// the map has an update that it hasn't tried. The demand finishes with
    /// the image's frame. One that draws nothing, because a resource that
    /// the image needs is still loading, waits for the map's next update,
    /// and one that finds the ring full parks until the host releases a
    /// frame. An offscreen target that can't begin a frame fails the image
    /// rather than waits. A host's demands neither replace nor wait for it.
    /// Ending the demands on their way ends it too, until the session can
    /// render again: a barrier demands the image again once it ran, a new
    /// target once it lands, and the next session once it attaches.
    fn serve_still(&mut self, turn: &mut Turn<'_>) {
        let pending = self.pending_still_image(turn);
        // The image completed or failed meanwhile, and the next one, if one
        // waits, gets a demand of its own.
        if self.still.as_ref().is_some_and(|still| Some(still.request) != pending) {
            self.still = None;
            let result = FrameResult::unrendered(
                DemandOrigin::StillImage,
                FrameDisposition::NoUpdate,
                self.latest_generation(turn),
            );
            self.publish(&result, turn);
        }
        let Some(pending) = pending else {
            return;
        };
        if self.still.is_none() {
            if self.still_rendered.is_some_and(|rendered| pending <= rendered) || !self.can_render() {
                return;
            }
            self.still = Some(StillDemand { request: pending, tried: None });
        }
        // The demand ends once the map fails the image.
        if Some(pending) == self.still_failing.get() {
            return;
        }
        let Some(update) = self.latest(turn) else { return };
        // The update that asks for the image comes before the map says that
        // the image waits.
        let asks = update.parameters.still_image == Some(pending);
        let tried = self.still.as_ref().and_then(|still| still.tried);
        if !asks || tried == Some(update.generation) || self.retargeting() {
            return;
        }
        let ready = self.attachment.as_mut().is_some_and(|attachment| attachment.local_mut().ready_for_frame());
        // Beginning the frame can be what finds the device lost, and a lost
        // device's target never gets ready.
        if self.fail_if_device_lost(turn) {
            return;
        }
        if !ready {
            // An offscreen target that can't begin a frame won't by waiting:
            // the map fails the image on the error, with the demand's result
            // queued first.
            if self.attachment.as_ref().is_some_and(|attachment| attachment.local().is_offscreen()) {
                self.still = None;
                self.still_rendered = Some(pending);
                self.publish(
                    &FrameResult::unrendered(DemandOrigin::StillImage, FrameDisposition::NoUpdate, update.generation),
                    turn,
                );
                let error = Error::invalid_state(
                    "the offscreen target has no pixels at its size and scale factor, or more than the device's textures take",
                );
                self.forward(vec![RendererEvent::ResourceError(error)], turn);
            }
            return;
        }
        let slot = match self.pick_slot() {
            RingPick::Full => return,
            RingPick::Quarantined => {
                self.still = None;
                let result = FrameResult::unrendered(
                    DemandOrigin::StillImage,
                    FrameDisposition::TargetNotReady,
                    update.generation,
                );
                return self.publish(&result, turn);
            }
            RingPick::None => None,
            RingPick::Slot(slot) => Some(slot),
        };
        let frame = self.render(DemandOrigin::StillImage, &update, slot);
        // A tile that failed during the frame counts as loaded, so the frame
        // drew the map without it, but the map fails the image on the error,
        // as it does on the image's frame's own failure on the GPU. The
        // demand ends first, so that the image fails with its result queued.
        let fails = frame.events.iter().any(|event| match event {
            RendererEvent::ResourceError(_) => true,
            RendererEvent::RenderFrameFinished { error, still_image, .. } => {
                error.is_some() && *still_image == Some(pending)
            }
            _ => false,
        });
        if fails {
            self.still = None;
            self.still_rendered = Some(pending);
            let result =
                FrameResult::unrendered(DemandOrigin::StillImage, FrameDisposition::NoUpdate, update.generation);
            self.publish_frame(frame.slot.map(|(slot, _)| (slot, None)), &result, turn);
            return self.forward(frame.events, turn);
        }
        match frame.result.disposition {
            FrameDisposition::Rendered => {
                self.still = None;
                self.still_rendered = Some(pending);
                self.publish_rendered(frame, turn);
            }
            disposition => {
                // A frame that a surface dropped is tried again.
                if disposition == FrameDisposition::NoUpdate
                    && let Some(still) = self.still.as_mut()
                {
                    still.tried = Some(update.generation);
                }
                if let Some((slot, published)) = frame.slot {
                    self.end_slot(slot, published);
                }
                self.forward(frame.events, turn);
            }
        }
    }

    /// Whether the session can render a frame for a demand of its own: it
    /// attached, has a target, and a ring with a texture it may render into.
    fn can_render(&self) -> bool {
        if self.torn_down || !self.is_bound() || self.attachment.is_none() {
            return false;
        }
        let state = self.shared.state.lock();
        state.lifecycle == RenderSessionState::Attached
            && state.has_target
            && (state.ring.is_empty() || !state.ring.iter().all(|slot| slot.quarantined))
    }

    fn generation(&self) -> u64 {
        self.shared.state.lock().generation
    }

    /// Renders `update` for the demand of `origin` into the ring's `slot`,
    /// which [`pick_slot`](Self::pick_slot) marked, or into a target without
    /// a ring. Returns the frame, which
    /// [`publish_rendered`](Self::publish_rendered) publishes.
    fn render(&mut self, origin: DemandOrigin, update: &Update, slot: Option<usize>) -> RenderedFrame {
        let Some(attachment) = self.attachment.as_mut() else {
            if let Some(slot) = slot {
                self.end_slot(slot, None);
            }
            let result = FrameResult::unrendered(origin, FrameDisposition::TargetNotReady, update.generation);
            return RenderedFrame { result, events: Vec::new(), slot: None };
        };
        let (generation, next_frame_generation) = {
            let state = self.shared.state.lock();
            (state.generation, state.frame_generation + 1)
        };
        let queued_events = match &self.reporting {
            RendererReporting::Direct { .. } => None,
            RendererReporting::Queued(events) => Some(events),
        };
        let rendered = attachment.render_update(
            update,
            RenderStep {
                origin,
                scale_factor: self.scale_factor,
                generation,
                next_frame_generation,
                slot,
                still_owner: origin == DemandOrigin::StillImage,
                queued_events,
            },
        );
        if rendered.result.disposition == FrameDisposition::TargetNotReady && !rendered.dropped {
            if let Some(slot) = slot {
                self.end_slot(slot, None);
            }
            return RenderedFrame { result: rendered.result, events: rendered.events, slot: None };
        }
        {
            let mut state = self.shared.state.lock();
            state.graphics_objects = state.graphics_objects.max(TargetAttachment::GRAPHICS_OBJECTS);
        }
        if rendered.dropped {
            let slot = slot.map(|slot| (slot, None));
            return RenderedFrame { result: rendered.result, events: rendered.events, slot };
        }
        self.rendered_generation = generation;
        let result = rendered.result;
        let slot = slot.map(|slot| {
            let published = match rendered.handoff {
                Some(Ok(Handoff::GivenBack { slot: given, sync })) if given == slot && result.view.is_some() => {
                    let device = self.attachment.as_ref().map(|a| a.local().device().clone());
                    let texture = self.ring.as_ref().zip(device).and_then(|(ring, device)| ring.texture(slot, &device));
                    Some(Published { result: result.clone(), sync, texture })
                }
                Some(Ok(Handoff::Queued { slot: given, sync })) if given == slot && result.view.is_some() => {
                    let texture = self.attachment.as_ref().and_then(|a| a.local().exported_texture(slot));
                    Some(Published { result: result.clone(), sync, texture })
                }
                _ => None,
            };
            (slot, published)
        });
        RenderedFrame { result, events: rendered.events, slot }
    }

    /// Publishes a frame: its result and ring slot, then the renderer's
    /// events of the frame, which go to the map after the result, so that a
    /// still image completes with its frame's result queued.
    fn publish_rendered(&self, frame: RenderedFrame, turn: &mut Turn<'_>) {
        self.publish_frame(frame.slot, &frame.result, turn);
        self.forward(frame.events, turn);
    }

    /// Queues a frame result for the host, and wakes it unless it was woken
    /// since its last drain.
    pub(super) fn publish(&self, result: &FrameResult, turn: &mut Turn<'_>) {
        self.publish_frame(None, result, turn);
    }

    /// Publishes a frame: ends the ring `slot` it rendered into, with what
    /// the host may acquire of it, and queues its result as `publish` does.
    /// The slot, the result and the session's frame generation change under
    /// one lock, so a snapshot shows a frame only once its result can be
    /// drained and, in a ring, its slot acquired.
    fn publish_frame(&self, slot: Option<(usize, Option<Published>)>, result: &FrameResult, turn: &mut Turn<'_>) {
        let wake = {
            let mut state = self.shared.state.lock();
            if let Some((slot, published)) = slot
                && let Some(entry) = state.ring.get_mut(slot)
            {
                entry.rendering = false;
                entry.frame = published;
            }
            state.results.push(result.clone());
            state.frame_generation = state.frame_generation.max(result.frame_generation);
            let wake = !state.frame_woken;
            state.frame_woken = true;
            wake.then(|| state.frame_wake.clone()).flatten()
        };
        if let Some(wake) = wake {
            turn.push(move || wake());
        }
    }

    /// Ends every demand on its way with `disposition`, the still image's
    /// included, and reports whether any host demand ended.
    pub(crate) fn end_demands(&mut self, disposition: FrameDisposition, turn: &mut Turn<'_>) -> bool {
        let latest = self.latest_generation(turn);
        let pending: Vec<_> = self
            .parked
            .drain(..)
            .chain(self.queue.drain(..))
            .chain(self.waiting.drain(..).map(|(pending, _)| pending))
            .collect();
        let ended = !pending.is_empty();
        for pending in pending {
            self.publish(&FrameResult::unrendered(pending.origin, disposition, latest), turn);
        }
        if self.still.take().is_some() {
            self.publish(&FrameResult::unrendered(DemandOrigin::StillImage, disposition, latest), turn);
        }
        ended
    }

    /// Ends every demand on its way as a barrier does, then demands the
    /// still image again, if one waits, once the barrier ran.
    pub(crate) fn barrier(&mut self, turn: &mut Turn<'_>) {
        if let Some(pacing) = self.shared.state.lock().pacing.as_mut() {
            pacing.clear_credit();
        }
        let ended = self.end_demands(FrameDisposition::NoUpdate, turn);
        if ended
            && let Some(attachment) = self.attachment.as_ref()
            && self.latest(turn).is_some_and(|update| update.generation != attachment.rendered_update())
        {
            self.wake_for_redraw(turn);
        }
        self.shared.sink.post(Worker::still_image_changed);
    }

    /// Runs `task` after the work sent before it: once `resizes` of the
    /// session's resizes have landed, and the demands that came before it
    /// and wait for the map's commands have rendered or ended.
    pub(crate) fn after_earlier_work(
        &mut self,
        resizes: u64,
        task: impl FnOnce(&mut Worker, &mut Turn<'_>) + Send + 'static,
        turn: &mut Turn<'_>,
    ) {
        if self.behind.is_empty() && self.queue.is_empty() && resizes <= self.resizes_landed() {
            task(self, turn);
            return;
        }
        self.behind.push_back(Behind { resizes, demands: self.demands_received, task: Box::new(task) });
        self.run_queued(turn);
    }

    pub(super) fn resize_landed(&mut self, turn: &mut Turn<'_>) {
        if let MapChannel::Caller(caller) = &mut self.channel {
            caller.resizes_landed += 1;
        }
        self.pump(turn);
    }
}
