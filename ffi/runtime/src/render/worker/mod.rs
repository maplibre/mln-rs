//! A render session's thread: its renderer, its frame demands, and the work
//! that the handle sends it.

mod frames;
mod init;
mod ops;

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use mln_engine::exec::queue::Queue;
use mln_engine::query::{RenderedQueryOptions, SourceQueryOptions};
use mln_engine::{RendererEvent, RendererEvents, Update, UpdateReader};
use mln_gfx::ConsumerSync;
use mln_style::error::Error;
use mln_style::size::Size;

use self::frames::{Behind, PendingDemand, StillDemand};
use self::init::Gfx;
#[cfg(target_family = "wasm")]
pub(crate) use self::init::prepare;
pub(crate) use self::init::{Init, TargetInit, build};
#[cfg(not(panic = "abort"))]
use super::frame::FrameResult;
use super::frame::{DemandMode, DemandOrigin, FrameDisposition};
use super::local::LocalTarget;
use super::query::RenderedQueryGeometry;
use super::session::{DemandGuard, RedrawAction, RenderSessionState, RetargetGuard, SessionShared, WorkId};
use super::target::{BorrowedRing, Driver, SentSurface, SurfaceOverlay};
use crate::completion::{BoxedValue, box_result};
use crate::log_target;
use crate::map::{Applied, Published as MapPublished};
use crate::runtime::Outbox;

/// The work of the thread that runs a session, which owns the session's
/// worker once it is built.
pub(crate) type SessionQueue = Queue<Option<Worker>>;

/// An operation queued on a render session behind earlier resizes and demands.
#[cfg(all(feature = "bench", not(target_family = "wasm")))]
pub(crate) type CustomWorkerFn = Box<dyn FnOnce(&mut Worker, &mut Outbox) -> Result<BoxedValue, Error> + Send>;

pub(crate) enum SessionOp {
    ReleaseTarget(Option<RetargetGuard>),
    Barrier,
    ReduceMemoryUse,
    ClearData,
    DumpDebugLogs,
    ReadTexture,
    QueryRenderedFeatures(RenderedQueryGeometry, RenderedQueryOptions),
    QuerySourceFeatures(String, SourceQueryOptions),
    ClusterChildren(String, u32),
    ClusterLeaves(String, u32, u32, u32),
    ClusterExpansionZoom(String, u32),
    #[cfg(all(feature = "bench", not(target_family = "wasm")))]
    Custom(CustomWorkerFn),
}

/// Which resize/retarget action follows a map resize.
pub(crate) enum ResizeKind {
    Resize,
    SetRing(BorrowedRing, RetargetGuard),
    SetSurface(SentSurface),
    RestoreExported(RetargetGuard),
}

/// All work sent to a render session's worker thread, dispatched through one
/// concrete enum instead of per-call closure monomorphizations.
pub(crate) enum WorkerTask {
    Op {
        work: WorkId,
        resizes: u64,
        op: SessionOp,
    },
    ResizeResult {
        work: WorkId,
        size: Size,
        scale_factor: f64,
        result: Result<Applied, Error>,
        kind: ResizeKind,
        landing: ResizeLanding,
    },
    Bound(Result<(u64, UpdateReader, RendererEvents, Arc<MapPublished>), Error>),
    MapApplied(u64),
    MapSampled(u64),
    OnUpdate,
    Pump,
    ForwardEvents,
    StillImageChanged,
    ResizeLanded,
    ReleaseViewed,
    Detach,
    Finish,
    Demand {
        mode: DemandMode,
        origin: DemandOrigin,
        resizes: u64,
        sequence: u64,
        sample: u64,
        guard: DemandGuard,
    },
    ReleaseSlot {
        slot: usize,
        consumer: ConsumerSync,
    },
    DiscardSlot {
        slot: usize,
    },
    #[cfg(not(target_family = "wasm"))]
    Signal(std::sync::mpsc::SyncSender<()>),
    #[cfg(target_family = "wasm")]
    Noop,
}

/// Runs `task` on the session whose thread runs `queue`, after the work sent
/// before.
pub(crate) fn post(queue: &SessionQueue, task: WorkerTask) {
    queue.post(move |worker| run_task(worker, task));
}

/// Runs `task` on the session, then delivers what it sends to the host, with
/// the session unlocked: a driver call, which the delivery is part of. A
/// session that was abandoned lets go of its graphics objects first.
fn run_task(worker: &mut Option<Worker>, task: WorkerTask) {
    let Some(worker) = worker.as_mut() else { return };
    let shared = Arc::clone(&worker.shared);
    let _call = shared.enter_call();
    let mut outbox = Outbox::default();
    {
        #[cfg(not(target_family = "wasm"))]
        let _gate = shared.gate.lock();
        let ran = mln_engine::exec::panic::catch(|| {
            if !worker.torn_down && shared.state.lock().lifecycle == RenderSessionState::Abandoned {
                worker.tear_down(&mut outbox);
            }
            worker.dispatch(task, &mut outbox);
        });
        #[cfg(not(panic = "abort"))]
        if let Err(message) = ran {
            worker.fail_after_panic(&message, &mut outbox);
        }
        #[cfg(panic = "abort")]
        let _ = ran;
    }
    shared.wait_for_senders();
    outbox.deliver();
}

/// Tells the session's thread that a resize sent to the map has landed:
/// [`land`](Self::land) when the resize reaches the session, or on drop
/// when it never does.
pub(crate) struct ResizeLanding(Option<SessionQueue>);

impl ResizeLanding {
    pub(crate) fn new(queue: SessionQueue) -> Self {
        ResizeLanding(Some(queue))
    }

    pub(crate) fn land(mut self, worker: &mut Worker, outbox: &mut Outbox) {
        self.0 = None;
        worker.resize_landed(outbox);
    }
}

impl Drop for ResizeLanding {
    fn drop(&mut self) {
        if let Some(queue) = self.0.take() {
            post(&queue, WorkerTask::ResizeLanded);
        }
    }
}

/// A render session on its thread.
pub(crate) struct Worker {
    shared: Arc<SessionShared>,
    /// `None` once the session failed to build it, or let go of it.
    gfx: Option<Gfx>,
    /// What the host draws over the frames presented to the next surface
    /// that the session makes ([`DriverWork::set_overlay`](super::DriverWork::set_overlay)).
    pub(crate) overlay: Option<SurfaceOverlay>,
    /// The scale factor that the renderer draws at.
    scale_factor: f64,
    reader: Option<UpdateReader>,
    /// The map's queue for the renderer's events.
    map_events: Option<RendererEvents>,
    /// The renderer's own queue, which the session reads before it passes
    /// the events on to the map.
    renderer_events: RendererEvents,
    update_scheduled: Arc<AtomicBool>,
    /// The sequence number of the map's last command that ran.
    map_applied: u64,
    /// The map's last frame sample.
    map_sampled: u64,
    /// What the map publishes, from the bind on: the last command that ran.
    map_published: Option<Arc<MapPublished>>,
    /// The demands in the order they came, each waiting until the map ran
    /// the commands sent before it.
    queue: VecDeque<PendingDemand>,
    /// The demands that wait for a newer update than the one they found.
    waiting: Vec<(PendingDemand, u64)>,
    /// The demands that wait for a borrowed ring to free a texture, ahead of
    /// the queue.
    parked: VecDeque<PendingDemand>,
    /// The origin of the host's or the pacer's demand that the session is
    /// rendering, which a panic on the way ends with the others.
    rendering: Option<DemandOrigin>,
    /// The textures of a borrowed ring.
    ring: Option<BorrowedRing>,
    /// The update generation and session generation of the last render.
    rendered_update: u64,
    rendered_generation: u64,
    /// The demand of the map's still image, while the image waits for a
    /// frame.
    still: Option<StillDemand>,
    /// The `still_image_request_id` of the last still image that the
    /// session rendered.
    still_rendered: u64,
    /// The `still_image_request_id` of the still image that a resource error
    /// on its way to the map fails. The session draws no frame for it.
    still_failing: Cell<u64>,
    /// Whether the target holds a frame since it attached or resized.
    has_frame: bool,
    /// The sources of the last render.
    sources: Option<Arc<mln_style::SourceList>>,
    torn_down: bool,
    /// Whether the map refused to bind the session, which then never gets
    /// an update to render.
    unbound: bool,
    /// Whether the session ended: its thread has no more work for it.
    pub(crate) finished: bool,
    /// Counts the resizes that landed, of those that the session sent.
    resizes_landed: u64,
    /// Counts the host's demands that reached the session.
    demands_received: u64,
    /// The work that waits for the work sent before it, in the order sent.
    behind: VecDeque<Behind>,
    /// The target that a teardown keeps while views name their sync
    /// objects, until the last view ends.
    viewed: Option<LocalTarget>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.drop_gfx();
    }
}

fn target_lost() -> Error {
    crate::rt_err!(TargetLost, "the render session lost its renderer")
}

impl Worker {
    fn new(shared: Arc<SessionShared>, init: Init, overlay: Option<SurfaceOverlay>, outbox: &mut Outbox) -> Worker {
        let renderer_events = RendererEvents::new();
        let queue = shared.queue.clone();
        renderer_events.set_waker(Some(Arc::new(move || {
            post(&queue, WorkerTask::ForwardEvents);
        })));
        // A session that a detach or abandon reached first needs no renderer.
        let attaching = shared.state.lock().lifecycle == RenderSessionState::Attaching;
        let scale_factor = init.scale_factor;
        let ring = match &init.target {
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            TargetInit::Borrowed { ring, .. } => Some(ring.clone()),
            _ => None,
        };
        let built = attaching.then(|| Gfx::new(init, overlay, &renderer_events));
        let gfx = match built {
            Some(Ok(gfx)) => {
                let mut state = shared.state.lock();
                state.graphics_objects = Gfx::OBJECTS - 1;
                state.abandon_keeps_graphics = gfx.target.device().abandon_keeps_graphics();
                drop(state);
                Some(gfx)
            }
            Some(Err(error)) => {
                let attach = {
                    let mut state = shared.state.lock();
                    if state.lifecycle == RenderSessionState::Attaching {
                        state.lifecycle = RenderSessionState::Failed;
                    }
                    state.failure = Some(error.clone());
                    state.attach.take()
                };
                if let Some(attach) = attach {
                    outbox.resolve(attach, Err(error));
                }
                None
            }
            None => None,
        };
        Worker {
            shared,
            gfx,
            overlay: None,
            scale_factor,
            reader: None,
            map_events: None,
            renderer_events,
            update_scheduled: Arc::new(AtomicBool::new(false)),
            map_applied: 0,
            map_sampled: 0,
            map_published: None,
            queue: VecDeque::new(),
            waiting: Vec::new(),
            parked: VecDeque::new(),
            rendering: None,
            ring,
            rendered_update: 0,
            rendered_generation: 0,
            still: None,
            still_rendered: 0,
            still_failing: Cell::new(0),
            has_frame: false,
            sources: None,
            torn_down: false,
            unbound: false,
            finished: false,
            resizes_landed: 0,
            demands_received: 0,
            behind: VecDeque::new(),
            viewed: None,
        }
    }

    /// Dispatches a [`WorkerTask`] on the session's thread.
    fn dispatch(&mut self, task: WorkerTask, outbox: &mut Outbox) {
        match task {
            WorkerTask::Op { work, resizes, op } => self.after_earlier_work(resizes, work, op, outbox),
            WorkerTask::ResizeResult { work, size, scale_factor, result, kind, landing } => {
                if let Some(resolver) = self.take_work_inner(work) {
                    let outcome: Result<BoxedValue, Error> = result.and_then(|applied| match kind {
                        ResizeKind::Resize => {
                            self.resize(size, scale_factor, outbox)?;
                            box_result(Ok(applied))
                        }
                        ResizeKind::SetRing(ring, _guard) => {
                            let sync = self.set_ring(size, scale_factor, &ring, outbox)?;
                            box_result(Ok((applied, sync)))
                        }
                        ResizeKind::SetSurface(surface) => {
                            self.set_surface(size, scale_factor, surface.receive()?, outbox)?;
                            box_result(Ok(applied))
                        }
                        ResizeKind::RestoreExported(_guard) => {
                            self.restore_exported(size, scale_factor, outbox)?;
                            box_result(Ok(applied))
                        }
                    });
                    outbox.resolve_inner(resolver, outcome);
                }
                landing.land(self, outbox);
            }
            WorkerTask::Bound(Ok((sequence, reader, events, published))) => {
                self.bound(sequence, reader, events, published, outbox);
            }
            WorkerTask::Bound(Err(error)) => self.bind_failed(error, outbox),
            WorkerTask::MapApplied(sequence) => self.map_applied(sequence, outbox),
            WorkerTask::MapSampled(sample) => self.map_sampled(sample, outbox),
            WorkerTask::OnUpdate => self.on_update(outbox),
            WorkerTask::Pump => self.pump(outbox),
            WorkerTask::ForwardEvents => self.forward_events(),
            WorkerTask::StillImageChanged => self.still_image_changed(outbox),
            WorkerTask::ResizeLanded => self.resize_landed(outbox),
            WorkerTask::ReleaseViewed => self.release_viewed(),
            WorkerTask::Detach => self.detach(outbox),
            WorkerTask::Finish => self.finish(outbox),
            WorkerTask::Demand { mode, origin, resizes, sequence, sample, guard } => {
                self.demand(mode, origin, resizes, sequence, sample, guard, outbox);
            }
            WorkerTask::ReleaseSlot { slot, consumer } => self.release_slot(slot, consumer, outbox),
            WorkerTask::DiscardSlot { slot } => self.discard_slot(slot, outbox),
            #[cfg(not(target_family = "wasm"))]
            WorkerTask::Signal(sender) => {
                let _ = sender.send(());
            }
            #[cfg(target_family = "wasm")]
            WorkerTask::Noop => {}
        }
    }

    /// Runs a queued [`SessionOp`] and resolves its work completion.
    pub(super) fn run_session_op(&mut self, work: WorkId, op: SessionOp, outbox: &mut Outbox) {
        let Some(resolver) = self.take_work_inner(work) else { return };
        let result: Result<BoxedValue, Error> = match op {
            SessionOp::ReleaseTarget(_guard) => box_result(self.release_target(outbox)),
            SessionOp::Barrier => {
                self.barrier(outbox);
                Ok(Box::new(()))
            }
            SessionOp::ReduceMemoryUse => box_result(self.reduce_memory_use()),
            SessionOp::ClearData => box_result(self.clear_data(outbox)),
            SessionOp::DumpDebugLogs => box_result(self.dump_debug_logs()),
            SessionOp::ReadTexture => box_result(self.read_texture()),
            SessionOp::QueryRenderedFeatures(geometry, options) => {
                let features = match geometry.within(self.size()).map(|geometry| geometry.points()) {
                    Some(points) => points.and_then(|pts| self.renderer()?.query_rendered_features(&pts, &options)),
                    None => Ok(Vec::new()),
                };
                box_result(features)
            }
            SessionOp::QuerySourceFeatures(source_id, options) => {
                box_result(self.renderer().and_then(|r| r.query_source_features(&source_id, &options)))
            }
            SessionOp::ClusterChildren(source_id, cluster_id) => {
                box_result(self.cluster(&source_id, cluster_id, |_, children| Ok(children)))
            }
            SessionOp::ClusterLeaves(source_id, cluster_id, limit, offset) => {
                box_result(
                    self.cluster(&source_id, cluster_id, |clusters, _| clusters.leaves(cluster_id, limit, offset)),
                )
            }
            SessionOp::ClusterExpansionZoom(source_id, cluster_id) => {
                box_result(self.cluster(&source_id, cluster_id, |clusters, _| clusters.expansion_zoom(cluster_id)))
            }
            #[cfg(all(feature = "bench", not(target_family = "wasm")))]
            SessionOp::Custom(task) => task(self, outbox),
        };
        outbox.resolve_inner(resolver, result);
    }

    /// The type-erased completion of the work `id`, unless an abandon completed it.
    pub(crate) fn take_work_inner(&self, id: WorkId) -> Option<crate::completion::ResolverInner> {
        self.shared.take_work_inner(id)
    }

    // MARK: - The map

    /// The map bound the session in its command `sequence`: from now on the
    /// session draws its updates and reports to it.
    pub(crate) fn bound(
        &mut self,
        sequence: u64,
        reader: UpdateReader,
        events: RendererEvents,
        published: Arc<MapPublished>,
        outbox: &mut Outbox,
    ) {
        if self.torn_down {
            return;
        }
        self.map_applied = self.map_applied.max(sequence);
        self.map_published = Some(published);
        let scheduled = Arc::clone(&self.update_scheduled);
        let queue = self.shared.queue.clone();
        // A caller-driven session's thread runs only when the host services
        // it, which the host may do only once it knows to draw, so the map's
        // thread tells it of the update.
        let redraw = (self.shared.driver == Driver::CallerThread).then(|| Arc::downgrade(&self.shared));
        reader.set_waker(Some(Arc::new(move || {
            if let Some(wake) = redraw.as_ref().and_then(Weak::upgrade).and_then(|shared| shared.take_redraw_wake()) {
                wake();
            }
            if !scheduled.swap(true, Ordering::SeqCst) {
                post(&queue, WorkerTask::OnUpdate);
            }
        })));
        self.reader = Some(reader);
        self.map_events = Some(events);
        let attach = {
            let mut state = self.shared.state.lock();
            if state.lifecycle == RenderSessionState::Attaching {
                state.lifecycle = RenderSessionState::Attached;
            }
            state.attach.take()
        };
        if let Some(attach) = attach {
            outbox.resolve(attach, Ok(()));
        }
        // A new session has the map's latest update to draw.
        if self.gfx.is_some() && self.latest().is_some() {
            self.wake_for_redraw(outbox);
        }
        // The demands that came while the session attached wait for the
        // attach to complete, which the outbox delivers once this task ends,
        // so they render in a task of their own.
        post(&self.shared.queue, WorkerTask::Pump);
    }

    /// The map couldn't bind the session.
    pub(crate) fn bind_failed(&mut self, error: Error, outbox: &mut Outbox) {
        let attach = {
            let mut state = self.shared.state.lock();
            if state.lifecycle == RenderSessionState::Attaching {
                state.lifecycle = RenderSessionState::Failed;
                state.failure = Some(error.clone());
            }
            state.attach.take()
        };
        self.unbound = true;
        self.drop_gfx();
        if let Some(attach) = attach {
            outbox.resolve(attach, Err(error));
        }
        self.end_demands(FrameDisposition::Failed, outbox);
        self.run_queued(outbox);
    }

    /// The map ran its command `sequence`, and published what it changed.
    pub(crate) fn map_applied(&mut self, sequence: u64, outbox: &mut Outbox) {
        self.map_applied = self.map_applied.max(sequence);
        self.pump(outbox);
    }

    /// The map took its frame sample `sample`, and published the update.
    pub(crate) fn map_sampled(&mut self, sample: u64, outbox: &mut Outbox) {
        self.map_sampled = self.map_sampled.max(sample);
        self.pump(outbox);
    }

    /// The map published an update.
    fn on_update(&mut self, outbox: &mut Outbox) {
        self.update_scheduled.store(false, Ordering::SeqCst);
        self.pump(outbox);
        // A demand that is already queued or parked answers this update once
        // its map work lands; waking for a redraw meanwhile would disarm
        // `redraw_armed` and make a frame pacer demand a duplicate frame.
        if self.gfx.is_some()
            && self.queue.is_empty()
            && self.parked.is_empty()
            && self.latest().is_some_and(|update| update.generation != self.rendered_update)
        {
            self.wake_for_redraw(outbox);
        }
    }

    /// Tells the host that the map has something new to draw, unless it was
    /// told since its last demand, or the session has no target. When a paced
    /// session has an unspent refresh credit, runs the demand inline so work
    /// queued behind this task (such as a barrier) sees the frame.
    fn wake_for_redraw(&mut self, outbox: &mut Outbox) {
        match self.shared.take_redraw_action() {
            Some(RedrawAction::Wake(wake)) => outbox.push(move || wake()),
            Some(RedrawAction::Demand { mode, origin, resizes, sequence, sample, guard, follow_up }) => {
                outbox.push(move || follow_up());
                self.demand(mode, origin, resizes, sequence, sample, guard, outbox);
            }
            None => {}
        }
    }

    fn latest(&self) -> Option<Update> {
        self.reader.as_ref()?.latest()
    }

    fn latest_generation(&self) -> u64 {
        self.reader.as_ref().map_or(0, UpdateReader::generation)
    }

    /// Passes the renderer's events on to the map. The renderer asks for an
    /// update when something arrives for its tiles: it takes it in now, so
    /// that the work it starts runs before the next frame.
    fn forward_events(&mut self) {
        if let Some(renderer) = self.gfx.as_mut().and_then(|gfx| gfx.target.renderer_mut()) {
            renderer.receive_tiles();
        }
        let events = self.renderer_events.take();
        self.forward(events);
    }

    fn forward(&self, events: Vec<RendererEvent>) {
        // The map fails the still image that waits when it takes a resource
        // error, so a frame for that image drawn before the map says so would
        // show a failed image.
        if events.iter().any(|event| matches!(event, RendererEvent::ResourceError(_))) {
            self.still_failing.set(self.pending_still_image());
        }
        if let Some(map_events) = &self.map_events {
            for event in events {
                map_events.push(event);
            }
        }
    }

    // MARK: - Failure and lifecycle

    /// Fails the attached session when its device was lost, which it can't
    /// render on again. Returns whether it failed.
    fn fail_if_device_lost(&mut self, outbox: &mut Outbox) -> bool {
        let Some(error) = self.gfx.as_ref().and_then(|gfx| gfx.target.device().lost()) else { return false };
        mln_engine::log_error!(target: log_target::RENDER, error = %error.message, "The render session's device was lost");
        self.fail(error, outbox);
        true
    }

    /// Fails the attached session with `error`, ending the demands on their
    /// way, and lets go of its renderer and target.
    fn fail(&mut self, error: Error, outbox: &mut Outbox) {
        let failed = {
            let mut state = self.shared.state.lock();
            let attached = self.gfx.is_some() && state.lifecycle == RenderSessionState::Attached;
            if attached {
                state.lifecycle = RenderSessionState::Failed;
                state.failure = Some(error);
            }
            attached
        };
        if failed {
            self.end_demands(FrameDisposition::Failed, outbox);
            self.drop_gfx();
            self.run_queued(outbox);
        }
    }

    /// Fails the session after a panic in its work, a bug in the library:
    /// it lets go of its renderer and target, which the panic may have left
    /// half-changed, and ends the attach and the demands on their way. A
    /// detach or release still ends the session.
    #[cfg(not(panic = "abort"))]
    fn fail_after_panic(&mut self, message: &str, outbox: &mut Outbox) {
        let error = Error::failed(format!("the render session stopped after a panic in the library: {message}"));
        tracing::error!(target: log_target::CRASH, error = message, "The render session stopped after a panic in the library");
        let attach = {
            let mut state = self.shared.state.lock();
            if matches!(state.lifecycle, RenderSessionState::Attaching | RenderSessionState::Attached) {
                state.lifecycle = RenderSessionState::Failed;
                state.failure = Some(error.clone());
            }
            state.attach.take()
        };
        if let Some(attach) = attach {
            outbox.resolve(attach, Err(error));
        }
        // These run on the state that the panic left, so they may panic too.
        let _ = mln_engine::exec::panic::catch(|| {
            if let Some(origin) = self.rendering.take() {
                let result = FrameResult::unrendered(origin, FrameDisposition::Failed, self.latest_generation());
                self.publish(&result, outbox);
            }
            self.end_demands(FrameDisposition::Failed, outbox);
            self.drop_gfx();
            self.run_queued(outbox);
        });
    }

    /// Lets go of the map's updates and the graphics objects, and ends the
    /// demands on their way.
    pub(crate) fn tear_down(&mut self, outbox: &mut Outbox) {
        self.end_demands(FrameDisposition::TargetNotReady, outbox);
        self.torn_down = true;
        if let Some(reader) = self.reader.take() {
            reader.set_waker(None);
        }
        self.renderer_events.set_waker(None);
        self.forward_events();
        self.drop_gfx();
        self.map_events = None;
        self.sources = None;
        self.has_frame = false;
        let attach = self.shared.state.lock().attach.take();
        if let Some(attach) = attach {
            outbox.resolve(attach, Err(crate::rt_err!(TargetLost, "the render session ended before it attached")));
        }
    }

    /// Lets go of the renderer and its target: frees them, unless the
    /// session keeps them until the process exits. While a view is open on
    /// one of the ring's frames, the target and its backend stay until the
    /// last view ends.
    fn drop_gfx(&mut self) {
        let Some(mut gfx) = self.gfx.take() else { return };
        let (keep, viewed, abandoned) = {
            let mut state = self.shared.state.lock();
            state.graphics_objects = 0;
            let viewed = state.views != 0 && !state.keep_graphics;
            state.viewed_teardown |= viewed;
            (state.keep_graphics, viewed, state.lifecycle == RenderSessionState::Abandoned)
        };
        // The host's graphics objects may be gone, so the layers' work after
        // the GPU forgets what it made instead of destroying it.
        if (keep || abandoned)
            && let Some(renderer) = gfx.target.renderer_mut()
        {
            renderer.lose_context();
        }
        if keep {
            // The host's graphics objects behind them may be gone already.
            std::mem::forget(gfx);
        } else if viewed {
            gfx.target.tear_down_renderer();
            self.viewed = Some(gfx.target);
        }
    }

    /// The last view of the session's frames ended: lets go of the target
    /// that a teardown kept for it, and ends a session that waited for that.
    pub(crate) fn release_viewed(&mut self) {
        if self.viewed.take().is_some() && self.finished && self.shared.driver == Driver::CoreWorker {
            self.shared.queue.stop();
        }
    }

    /// Whether the session's thread is done with it: the session ended, and
    /// no view keeps its target.
    pub(crate) fn is_done(&self) -> bool {
        self.finished && self.viewed.is_none()
    }

    /// Lets go of the session on its thread, which runs no more of its work.
    pub(crate) fn close(mut self, outbox: &mut Outbox) {
        if !self.torn_down {
            self.tear_down(outbox);
        }
    }

    /// Detaches the session: it lets go of its graphics objects and its map,
    /// and ends, without waiting for the map's thread, which a host's
    /// completion may hold. The map unbinds the session before it binds
    /// another.
    pub(crate) fn detach(&mut self, outbox: &mut Outbox) {
        // A panic in the teardown, such as a custom layer's, still detaches
        // the session.
        #[cfg(not(panic = "abort"))]
        if let Err(message) = mln_engine::exec::panic::catch(|| self.tear_down(outbox)) {
            self.fail_after_panic(&message, outbox);
        }
        #[cfg(panic = "abort")]
        self.tear_down(outbox);
        let map = self.shared.state.lock().map.clone();
        if let Some(map) = map {
            map.unbind_session(self.shared.id);
        }
        self.finish(outbox);
    }

    /// Ends the session: it lets go of the map and wakes, completes the detach
    /// and the releases, and stops the session's thread.
    pub(crate) fn finish(&mut self, outbox: &mut Outbox) {
        let (waiters, map, wakes) = {
            let mut state = self.shared.state.lock();
            (state.take_waiters(), state.map.take(), state.take_wakes())
        };
        if let Some(map) = &map {
            map.release_session_claim(self.shared.id);
        }
        let shared = Arc::clone(&self.shared);
        let clear_driver_waker = self.viewed.is_none().then(|| self.shared.queue.clone());
        // Keep the session in `Detaching` until the wakes have retired so a
        // racing `release()` queues here instead of resolving before `wakes`
        // and the caller-driven queue waker drop.
        outbox.push(move || {
            drop(wakes);
            if let Some(queue) = clear_driver_waker {
                queue.set_waker(None);
            }
            drop(map);
            let extra = {
                let mut state = shared.state.lock();
                if state.lifecycle == RenderSessionState::Detaching {
                    state.lifecycle = RenderSessionState::Detached;
                }
                state.take_waiters()
            };
            waiters.settle(&Ok(()), target_lost);
            extra.settle(&Ok(()), target_lost);
        });
        self.finished = true;
        // A target that views keep stops the queue once they end.
        if self.shared.driver == Driver::CoreWorker && self.viewed.is_none() {
            self.shared.queue.stop();
        }
    }
}
