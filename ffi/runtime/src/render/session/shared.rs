use std::any::Any;
use std::cell::Cell;
use std::sync::Arc;
#[cfg(target_family = "wasm")]
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(not(target_family = "wasm"))]
use std::sync::{OnceLock, Weak};
#[cfg(not(target_family = "wasm"))]
use std::thread::ThreadId;
#[cfg(not(target_family = "wasm"))]
use std::time::Duration;

use mln_engine::exec::sync::Mutex;
#[cfg(not(target_family = "wasm"))]
use mln_engine::exec::sync::MutexGuard;
use mln_engine::exec::thread::Joined;
use mln_style::collections::VecMap;
use mln_style::error::Error;
use mln_style::size::Size;

use super::{DemandGuard, RenderSessionCapabilities, RenderSessionState};
use crate::completion::{Completion, CompletionInner, Home, Resolver, ResolverInner};
#[cfg(not(target_family = "wasm"))]
use crate::frame_pacer::{FramePacer, RefreshWaiter};
use crate::log_target;
use crate::map::Map;
use crate::render::frame::{DemandMode, DemandOrigin, FrameResult};
use crate::render::target::{DeviceLease, Driver, FrameTexture, GpuSync, Wake};
use crate::render::worker::{self, SessionQueue};
#[cfg(not(target_family = "wasm"))]
use crate::runtime::DetachedSessions;

/// The ID of a render session, unique in the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SessionId(pub(super) u64);

/// A frame of a borrowed ring that the session published, and what the
/// host waits for before it reads it.
#[derive(Clone, Debug)]
pub(crate) struct Published {
    pub(crate) result: FrameResult,
    pub(crate) sync: GpuSync,
    pub(crate) texture: Option<FrameTexture>,
}

/// One texture of a borrowed ring.
#[derive(Clone, Debug, Default)]
pub(crate) struct RingSlot {
    /// The newest frame rendered into the texture, which the host hasn't
    /// acquired.
    pub(crate) frame: Option<Published>,
    pub(crate) acquired: bool,
    pub(crate) rendering: bool,
    /// The host's GPU may still read the texture, so the session renders
    /// into it no more, even when a new ring has it again, until a release
    /// of the ring.
    pub(crate) quarantined: bool,
    /// The host holds an exported ring's image from before a resize, which
    /// gave the slot a new one that never reached the host: giving the old
    /// one up quarantines nothing.
    pub(crate) retired: bool,
}

impl RingSlot {
    pub(crate) fn busy(&self) -> bool {
        self.acquired || self.rendering || self.quarantined
    }
}

/// The ID of a piece of work that waits for a session's thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WorkId(u64);

/// The state that a session's handle and its thread share.
pub(crate) struct SessionState {
    pub(crate) lifecycle: RenderSessionState,
    pub(crate) released: bool,
    pub(crate) size: Size,
    /// The scale factor that the target has, as `size` does.
    pub(crate) scale_factor: f64,
    /// The scale factor of the last resize sent, which a later resize that
    /// names none keeps.
    pub(crate) sent_scale_factor: f64,
    pub(crate) generation: u64,
    pub(crate) frame_generation: u64,
    pub(crate) failure: Option<Error>,
    /// Whether the session has a target to render to: false from a release
    /// of its target until it gets a new one.
    pub(crate) has_target: bool,
    /// The frame results that wait for a drain.
    pub(crate) results: Vec<FrameResult>,
    /// Whether the frame wake ran since the last drain.
    pub(crate) frame_woken: bool,
    /// Whether the redraw wake may run: from the last demand until it runs.
    /// Once it ran, the map has something new to draw that no demand has
    /// answered.
    pub(crate) redraw_armed: bool,
    /// Host frame demands that haven't been evaluated or ended yet: while one
    /// is on its way, redraw wakes wait so that an earlier update can't disarm
    /// the wake that the demand answers.
    pub(crate) pending_demands: usize,
    /// The frame pacer that takes the redraw wake's place, while one paces
    /// the session.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) pacing: Option<Pacing>,
    /// The attach's completion, until the map binds the session.
    pub(crate) attach: Option<Resolver<()>>,
    /// The completions of the detaches on their way.
    pub(crate) detach_waiters: Vec<Resolver<()>>,
    /// The completions of the releases on their way.
    pub(crate) release_waiters: Vec<Resolver<()>>,
    /// The completions of the work that waits for the session's thread.
    pub(super) pending: VecMap<WorkId, ResolverInner>,
    pub(super) next_work: u64,
    /// The session's map, until the session lets go of it.
    pub(crate) map: Option<Map>,
    /// What the session's thread builds the renderer from, until it does:
    /// an [`Init`](crate::render::worker::Init). It is boxed as `Any` so that
    /// the state names no graphics types, whose auto traits are deep to prove
    /// for every type that holds a map handle.
    pub(crate) init: Option<Box<dyn Any + Send>>,
    /// Counts the resizes sent, which run on the map's thread before they
    /// reach the session's.
    pub(crate) resizes_sent: u64,
    /// How many graphics objects the session's thread holds.
    pub(crate) graphics_objects: u32,
    /// Whether the session's thread keeps its graphics objects until the
    /// process exits, instead of freeing them, when the session ends.
    pub(crate) keep_graphics: bool,
    /// Whether an abandon keeps the graphics objects on any thread, as
    /// `Device::abandon_keeps_graphics` says of the session's device.
    pub(crate) abandon_keeps_graphics: bool,
    /// The slots of a borrowed ring, and none for another target.
    pub(crate) ring: Vec<RingSlot>,
    /// How many of the ring's frames the host holds.
    pub(crate) acquired_frames: u32,
    /// The ring replacements and releases on their way: no frame is
    /// acquired until they ran, since the frames published before one name
    /// textures it replaces or lets go of.
    pub(crate) pending_retargets: u32,
    /// How many views are open on the session's acquired frames.
    pub(crate) views: u32,
    /// Whether the session's thread keeps graphics objects that the open
    /// views name, which it lets go of once the last view ends.
    pub(crate) viewed_teardown: bool,
    pub(crate) frame_wake: Option<Wake>,
    pub(crate) redraw_wake: Option<Wake>,
    /// On a core worker (where `SessionQueue` does not install a driver waker),
    /// keeps the host's `driver_work_wake` registration alive until teardown.
    pub(crate) driver_work_wake: Option<Wake>,
}

impl SessionState {
    /// Keeps `resolver` until the session's thread takes it.
    pub(super) fn register_inner(&mut self, resolver: ResolverInner) -> WorkId {
        self.next_work += 1;
        let id = WorkId(self.next_work);
        self.pending.insert(id, resolver);
        id
    }

    /// What an end of the session completes, once the state is unlocked.
    pub(crate) fn take_waiters(&mut self) -> Waiters {
        Waiters {
            attach: self.attach.take(),
            pending: std::mem::take(&mut self.pending).into_iter().map(|(_, resolver)| resolver).collect(),
            detaches: std::mem::take(&mut self.detach_waiters),
            releases: std::mem::take(&mut self.release_waiters),
        }
    }

    /// Retires the host wake registrations so their user data drops during
    /// teardown even if the caller still holds a `RenderSession` clone.
    pub(crate) fn take_wakes(&mut self) -> (Option<Wake>, Option<Wake>, Option<Wake>) {
        (self.frame_wake.take(), self.redraw_wake.take(), self.driver_work_wake.take())
    }
}

/// The completions that wait for a session when it ends.
pub(crate) struct Waiters {
    attach: Option<Resolver<()>>,
    pending: Vec<ResolverInner>,
    detaches: Vec<Resolver<()>>,
    releases: Vec<Resolver<()>>,
}

impl Waiters {
    /// Completes the releases, and the detaches with `detached`. The attach
    /// and the work that never ran fail with `lost`.
    pub(crate) fn settle(self, detached: &Result<(), Error>, lost: impl Fn() -> Error) {
        self.settle_dyn(detached, &lost);
    }

    fn settle_dyn(self, detached: &Result<(), Error>, lost: &dyn Fn() -> Error) {
        if let Some(attach) = self.attach {
            attach.resolve(Err(lost()));
        }
        for work in self.pending {
            work.resolve(Err(lost()));
        }
        for waiter in self.detaches {
            waiter.resolve(detached.clone());
        }
        for waiter in self.releases {
            waiter.resolve(Ok(()));
        }
    }
}

/// Who abandons a session.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Abandoner {
    /// The host, through the handle.
    Host,
    /// The library, for a session that the host released, or stopped
    /// servicing.
    Library,
}

/// Where a paced session is across consecutive display refreshes.
///
/// After demanding a frame on a refresh, the session asks the pacer for one
/// follow-up refresh (`FollowUp`). If that refresh fires before the host's
/// next update lands (as when host UI and the pacer share a display vsync),
/// the session holds that refresh's unused slot as `Credit` and schedules one
/// final refresh. The next redraw wake spends the credit immediately instead
/// of waiting for the following refresh; if no update arrives before the final
/// refresh, the credit expires back to `Idle` and the pacer sleeps.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PacingPhase {
    Idle,
    FollowUp,
    Credit,
}

/// A session's frame pacer, and what waits for its refreshes.
#[cfg(not(target_family = "wasm"))]
pub(crate) struct Pacing {
    pub(super) pacer: Arc<FramePacer>,
    /// The session, as the pacer calls it back. Each pacing has its own, so
    /// a refresh that an earlier pacing asked for demands nothing.
    waiter: Arc<dyn RefreshWaiter>,
    phase: PacingPhase,
}

#[cfg(not(target_family = "wasm"))]
impl Pacing {
    pub(super) fn new(pacer: Arc<FramePacer>, session: Weak<SessionShared>) -> Self {
        Self { pacer, waiter: Arc::new(PacedSession(session)), phase: PacingPhase::Idle }
    }

    /// Drops any follow-up or refresh credit so the next update waits for its
    /// own refresh.
    pub(crate) fn clear(&mut self) {
        self.phase = PacingPhase::Idle;
    }

    /// Drops an unspent refresh credit without cancelling an already-scheduled
    /// follow-up refresh.
    pub(crate) fn clear_credit(&mut self) {
        if self.phase == PacingPhase::Credit {
            self.phase = PacingPhase::Idle;
        }
    }

    /// What asks the pacer for a refresh, in place of the redraw wake.
    pub(super) fn request(&self) -> Wake {
        let (pacer, waiter) = (Arc::clone(&self.pacer), Arc::clone(&self.waiter));
        Arc::new(move || pacer.request(&waiter))
    }
}

/// What a redraw wake should do: notify the host/pacer, or immediately spend a
/// paced session's unspent refresh credit.
pub(crate) enum RedrawAction {
    Wake(Wake),
    Demand {
        mode: DemandMode,
        origin: DemandOrigin,
        resizes: u64,
        sequence: u64,
        sample: u64,
        guard: DemandGuard,
        follow_up: Wake,
    },
}

/// A paced session, as its pacer holds it while it waits for a refresh.
#[cfg(not(target_family = "wasm"))]
struct PacedSession(Weak<SessionShared>);

#[cfg(not(target_family = "wasm"))]
impl RefreshWaiter for PacedSession {
    fn refresh(&self, _time: Duration) {
        if let Some(shared) = self.0.upgrade() {
            shared.demand_paced(self);
        }
    }
}

pub(crate) struct SessionShared {
    pub(crate) id: SessionId,
    pub(crate) driver: Driver,
    /// The work of the thread that runs the session.
    pub(crate) queue: SessionQueue,
    /// The thread that runs the session's work, once it is known: a core
    /// worker's from the attach, and a caller thread's from when the host
    /// takes the driver work.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) thread: Arc<OnceLock<ThreadId>>,
    /// The thread of the map's runtime, which runs the map's side of the
    /// session's work.
    #[cfg(not(target_family = "wasm"))]
    pub(super) runtime_thread: ThreadId,
    /// Where orderly `RenderSession::release` hands a core worker's OS thread
    /// handle so the runtime thread joins it once it exits (and before orderly
    /// `Runtime::release` completes).
    #[cfg(not(target_family = "wasm"))]
    pub(super) detached_sessions: DetachedSessions,
    /// Set by the core-worker thread under `detached_sessions`'s lock once its
    /// queue is closed and its `Worker` has dropped.
    #[cfg(not(target_family = "wasm"))]
    pub(super) thread_exited: Arc<AtomicBool>,
    pub(crate) state: Mutex<SessionState>,
    /// Held while the session's thread runs a task, so an abandon waits for
    /// the graphics work in progress.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) gate: Mutex<()>,
    /// The session's lease on the host's device, which an abandon revokes,
    /// since graphics objects that it keeps hold the device.
    pub(super) lease: DeviceLease,
    /// Held while [`RenderSession::send_then`](super::RenderSession::send_then)
    /// sends a command and attaches its callback, and while an attach hands
    /// its completion out, which the session's thread waits for before it
    /// delivers results.
    #[cfg(not(target_family = "wasm"))]
    pub(super) sending: Mutex<()>,
    /// Nesting depth of [`hold_sending`](Self::hold_sending) on single-threaded
    /// `wasm32`, so an abandon inside `attach_then`/`send_then` skips running
    /// the session synchronously.
    #[cfg(target_family = "wasm")]
    pub(super) sending_depth: AtomicU32,
    /// Whether the session's thread is inside a driver call: a core worker
    /// running a task and delivering what it sent the host, or a service of
    /// a caller-driven session.
    pub(crate) in_call: AtomicBool,
    pub(super) capabilities: RenderSessionCapabilities,
    pub(super) driver_work_taken: AtomicBool,
    /// Whether the driver-work wake may run: from the start of the last
    /// service until it runs.
    pub(crate) driver_armed: Arc<AtomicBool>,
    /// The first of the map's commands that the session's work waits for,
    /// or `u64::MAX` for none: the map tells the session's thread when it
    /// ran a command only from that one on, so a command that no work waits
    /// for wakes no caller's driver.
    pub(crate) awaited_command: Arc<AtomicU64>,
    /// In the browser, whether a caller-driven session waits for the device
    /// that it asked the browser's WebGPU for: its services build nothing
    /// until the device is there, and the driver-work wake runs then.
    pub(crate) preparing: AtomicBool,
}

impl SessionShared {
    /// A type-erased completion that the session's thread resolves.
    pub(super) fn completion_inner(&self) -> (CompletionInner, ResolverInner) {
        #[cfg(not(target_family = "wasm"))]
        let home = Home::Later(Arc::clone(&self.thread), self.runtime_thread);
        #[cfg(target_family = "wasm")]
        let home = Home;
        CompletionInner::at(home)
    }

    /// A completion that the session's thread resolves.
    pub(super) fn completion<T: Send + 'static>(&self) -> (Completion<T>, Resolver<T>) {
        let (completion, resolver) = self.completion_inner();
        (Completion::from_inner(completion), Resolver::from_inner(resolver))
    }

    /// The completion of the work `id`, unless an end of the session
    /// completed it first.
    pub(crate) fn take_work_inner(&self, id: WorkId) -> Option<ResolverInner> {
        self.state.lock().pending.remove(&id)
    }

    pub(crate) fn is_released(&self) -> bool {
        self.state.lock().released
    }

    /// Takes the action for a redraw wake on the worker thread: either a wake
    /// for the host/pacer, or an immediate demand that spends an unspent
    /// refresh credit inline before later queued work (such as a barrier).
    pub(crate) fn take_redraw_action(self: &Arc<Self>) -> Option<RedrawAction> {
        let mut state = self.state.lock();
        let wake = state.redraw_armed
            && state.pending_demands == 0
            && state.has_target
            && state.lifecycle == RenderSessionState::Attached;
        if !wake {
            return None;
        }
        if state.pacing.as_ref().is_some_and(|pacing| pacing.phase == PacingPhase::Credit) {
            if let Ok((resizes, sequence, sample, guard)) = self.prepare_demand_locked(&mut state)
                && let Some(pacing) = state.pacing.as_mut()
            {
                pacing.phase = PacingPhase::FollowUp;
                return Some(RedrawAction::Demand {
                    mode: DemandMode::IfChanged,
                    origin: DemandOrigin::Paced,
                    resizes,
                    sequence,
                    sample,
                    guard,
                    follow_up: pacing.request(),
                });
            }
            return None;
        }
        state.redraw_armed = false;
        match &state.pacing {
            Some(pacing) => Some(RedrawAction::Wake(pacing.request())),
            None => state.redraw_wake.clone().map(RedrawAction::Wake),
        }
    }

    /// The redraw wake that tells the host the map has something new to
    /// draw, unless the host was told since its last demand, a demand is on
    /// its way, or the session has no target. The host isn't told again until
    /// its next demand.
    ///
    /// When a paced session holds an unspent refresh credit, this spends it by
    /// queuing the frame demand and returns the follow-up refresh request.
    pub(crate) fn take_redraw_wake(self: &Arc<Self>) -> Option<Wake> {
        with_unlocked_wakes(|| match self.take_redraw_action()? {
            RedrawAction::Wake(wake) => Some(wake),
            RedrawAction::Demand { mode, origin, resizes, sequence, sample, guard, follow_up } => {
                worker::post(
                    &self.queue,
                    worker::WorkerTask::Demand { mode, origin, resizes, sequence, sample, guard },
                );
                Some(follow_up)
            }
        })
    }

    /// Records a demand against the session's state and returns its ordering
    /// markers and pending guard. The state is locked.
    fn prepare_demand_locked(
        self: &Arc<Self>,
        state: &mut SessionState,
    ) -> Result<(u64, u64, u64, DemandGuard), Error> {
        check_usable(state)?;
        if !state.ring.is_empty() && state.ring.iter().all(|slot| slot.quarantined) {
            return Err(crate::rt_err!(
                InvalidState,
                "every texture of the ring is quarantined: give the session new textures"
            ));
        }
        let resizes = state.resizes_sent;
        let (sequence, sample) = state.map.as_ref().map_or((0, 0), |map| (map.sent_sequence(), map.frame_demanded()));
        state.redraw_armed = true;
        state.pending_demands += 1;
        Ok((resizes, sequence, sample, DemandGuard(Arc::clone(self))))
    }

    /// Sends a demand of `origin` in `mode` to the session's thread. The
    /// state is locked.
    pub(super) fn demand_locked(
        self: &Arc<Self>,
        state: &mut SessionState,
        mode: DemandMode,
        origin: DemandOrigin,
    ) -> Result<(), Error> {
        let (resizes, sequence, sample, guard) = self.prepare_demand_locked(state)?;
        worker::post(&self.queue, worker::WorkerTask::Demand { mode, origin, resizes, sequence, sample, guard });
        Ok(())
    }

    /// Demands the frame that the map has to draw at `waiter`'s refresh,
    /// unless a demand came first or `waiter`'s pacing ended.
    #[cfg(not(target_family = "wasm"))]
    fn demand_paced(self: &Arc<Self>, waiter: &PacedSession) {
        with_unlocked_wakes(|| {
            let next_refresh = {
                let mut state = self.state.lock();
                let current = state
                    .pacing
                    .as_ref()
                    .is_some_and(|pacing| core::ptr::addr_eq(Arc::as_ptr(&pacing.waiter), core::ptr::from_ref(waiter)));
                if !current {
                    return;
                }
                if state.redraw_armed || !state.has_target {
                    let has_target = state.has_target;
                    let Some(pacing) = state.pacing.as_mut() else { return };
                    match pacing.phase {
                        PacingPhase::FollowUp if has_target => {
                            pacing.phase = PacingPhase::Credit;
                            Some(pacing.request())
                        }
                        PacingPhase::FollowUp | PacingPhase::Credit | PacingPhase::Idle => {
                            pacing.phase = PacingPhase::Idle;
                            None
                        }
                    }
                } else if self.demand_locked(&mut state, DemandMode::IfChanged, DemandOrigin::Paced).is_ok()
                    && let Some(pacing) = state.pacing.as_mut()
                {
                    pacing.phase = PacingPhase::FollowUp;
                    Some(pacing.request())
                } else {
                    state.redraw_armed = true;
                    None
                }
            };
            if let Some(request) = next_refresh {
                request();
            }
        });
    }

    /// Starts a detach on the session's thread, after the work sent before.
    /// The state is locked, and the session usable or failed.
    pub(super) fn start_detach(&self, state: &mut SessionState) {
        state.lifecycle = RenderSessionState::Detaching;
        worker::post(&self.queue, worker::WorkerTask::Detach);
    }

    /// Releases the session without waiting: it detaches, unless it is
    /// detached or abandoned already, and every call on it fails after. A
    /// caller-driven session that isn't attached, or whose map was released,
    /// is abandoned instead, so the release doesn't wait for the host to
    /// service it.
    pub(super) fn dispose(self: &Arc<Self>, done: Option<Resolver<()>>) -> Result<(), Error> {
        with_unlocked_wakes(|| self.dispose_locked(done, None, false))
    }

    /// Orderly release: rejects while the host holds acquired frames, and
    /// hands a core worker's thread handle to the runtime so `Runtime::release`
    /// joins it before completing.
    pub(super) fn release(self: &Arc<Self>, done: Resolver<()>, thread_end: Option<&Arc<Joined>>) -> Result<(), Error> {
        with_unlocked_wakes(|| self.dispose_locked(Some(done), thread_end, true))
    }

    /// Releases the session without waiting and without graphics calls past
    /// the one in progress: a session that hasn't ended is abandoned, and
    /// keeps its graphics objects until the process exits.
    pub(super) fn dispose_keeping_graphics(&self) -> Result<(), Error> {
        with_unlocked_wakes(|| {
            {
                let mut state = self.state.lock();
                if state.released {
                    return Err(released());
                }
                state.released = true;
                #[cfg(not(target_family = "wasm"))]
                {
                    state.pacing = None;
                }
                state.keep_graphics = true;
                if matches!(state.lifecycle, RenderSessionState::Detached | RenderSessionState::Abandoned) {
                    return Ok(());
                }
            }
            if self.abandon_locked(Abandoner::Library, true).is_err() {
                // Only the session's own work could hold the gate here: the
                // session detaches after it, keeping its graphics objects.
                let mut state = self.state.lock();
                if !matches!(
                    state.lifecycle,
                    RenderSessionState::Detaching | RenderSessionState::Detached | RenderSessionState::Abandoned
                ) {
                    self.start_detach(&mut state);
                }
            }
            Ok(())
        })
    }

    fn dispose_locked(
        self: &Arc<Self>,
        done: Option<Resolver<()>>,
        thread_end: Option<&Arc<Joined>>,
        check_frames: bool,
    ) -> Result<(), Error> {
        let mut state = self.state.lock();
        if state.released {
            return Err(released());
        }
        if check_frames
            && matches!(state.lifecycle, RenderSessionState::Attaching | RenderSessionState::Attached)
            && state.acquired_frames != 0
        {
            return Err(crate::rt_err!(InvalidState, "release every acquired frame before the session is released"));
        }
        state.released = true;
        #[cfg(not(target_family = "wasm"))]
        {
            state.pacing = None;
        }
        #[cfg(not(target_family = "wasm"))]
        if done.is_some()
            && let Some(thread) = thread_end
        {
            if self.driver == Driver::CoreWorker && state.views == 0 {
                if let Some(handle) = thread.take() {
                    self.detached_sessions.track(handle, &self.thread_exited);
                }
            } else {
                thread.detach();
            }
        }
        #[cfg(target_family = "wasm")]
        let _ = thread_end;
        // A released map waits for no service of its session's detach.
        let map_released = state.map.as_ref().is_some_and(Map::is_released);
        match state.lifecycle {
            RenderSessionState::Detached | RenderSessionState::Abandoned => {
                drop(state);
                self.queue.set_waker(None);
                if let Some(done) = done {
                    done.resolve(Ok(()));
                }
                return Ok(());
            }
            RenderSessionState::Detaching => {}
            RenderSessionState::Attaching | RenderSessionState::Failed if self.driver == Driver::CallerThread => {
                state.release_waiters.extend(done);
                drop(state);
                self.abandon_or_detach();
                return Ok(());
            }
            RenderSessionState::Attached if self.driver == Driver::CallerThread && map_released => {
                state.release_waiters.extend(done);
                drop(state);
                self.abandon_or_detach();
                return Ok(());
            }
            RenderSessionState::Attaching | RenderSessionState::Attached | RenderSessionState::Failed => {
                self.start_detach(&mut state);
            }
        }
        state.release_waiters.extend(done);
        Ok(())
    }

    /// Abandons the released session, or detaches it when its own work
    /// holds the gate, which only it could here.
    fn abandon_or_detach(&self) {
        if self.abandon(Abandoner::Library).is_err() {
            let mut state = self.state.lock();
            if state.lifecycle != RenderSessionState::Abandoned {
                self.start_detach(&mut state);
            }
        }
    }

    /// Stops the session at once, as [`RenderSession::abandon`](super::RenderSession::abandon)
    /// documents, and returns how many graphics objects it keeps. The library
    /// may abandon a released session too.
    pub(crate) fn abandon(&self, by: Abandoner) -> Result<u32, Error> {
        with_unlocked_wakes(|| self.abandon_locked(by, false))
    }

    /// Waits for a [`RenderSession::send_then`](super::RenderSession::send_then)
    /// in progress to attach its callback. The session's thread calls it before
    /// it delivers what it sent the host, so that a command's result reaches
    /// the callback there, inside the driver call.
    pub(crate) fn wait_for_senders(&self) {
        #[cfg(not(target_family = "wasm"))]
        drop(self.sending.lock());
    }

    /// Takes the sending lock, which the session's thread waits for before
    /// it delivers results, unless this thread holds it already: a send
    /// inside another, such as from a completion that a release settles at
    /// once on this thread, is delivered after the outer one too.
    pub(super) fn hold_sending(&self) -> Option<Sending<'_>> {
        #[cfg(not(target_family = "wasm"))]
        {
            if with_sending(|sending| sending.contains(&self.id)) {
                return None;
            }
            let guard = self.sending.lock();
            with_sending(|sending| sending.push(self.id));
            Some(Sending { id: self.id, _guard: guard })
        }
        #[cfg(target_family = "wasm")]
        {
            self.sending_depth.fetch_add(1, Ordering::Relaxed);
            Some(Sending { depth: &self.sending_depth })
        }
    }

    /// Marks the session's thread as inside a driver call until the guard
    /// drops.
    pub(crate) fn enter_call(&self) -> InCall<'_> {
        InCall { shared: self, previous: self.in_call.swap(true, Ordering::SeqCst) }
    }

    /// Abandons the session, which keeps its graphics objects until the
    /// process exits if `keep_graphics`, and returns how many it keeps.
    ///
    /// A driver call can't be waited for on its own thread, where the
    /// session's callbacks run inside it, and a host's service on another
    /// thread is the host's to end, so either is busy. A core worker's call
    /// on another thread is waited for. A caller-driven session that is
    /// abandoned off its thread keeps its graphics objects, which only its
    /// thread may free: once this returns, the host may destroy what they
    /// were made on.
    pub(super) fn abandon_locked(&self, by: Abandoner, keep_graphics: bool) -> Result<u32, Error> {
        #[cfg(not(target_family = "wasm"))]
        let on_driver = self.thread.get() == Some(&std::thread::current().id());
        #[cfg(target_family = "wasm")]
        let on_driver = self.driver == Driver::CoreWorker || self.driver_work_taken.load(Ordering::Relaxed);
        if self.in_call.load(Ordering::SeqCst) {
            if on_driver {
                return Err(crate::rt_err!(Busy, "the render session's driver call is running on this thread"));
            }
            if self.driver == Driver::CallerThread && by == Abandoner::Host {
                return Err(crate::rt_err!(Busy, "the render session's driver work is running on another thread"));
            }
        }
        let off_thread = self.driver == Driver::CallerThread && !on_driver;
        #[cfg(not(target_family = "wasm"))]
        let gate = if on_driver {
            self.gate
                .try_lock()
                .ok_or_else(|| crate::rt_err!(Busy, "the render session is rendering on this thread"))?
        } else {
            self.gate.lock()
        };
        let (waiters, map, wakes, kept) = {
            let mut state = self.state.lock();
            if by == Abandoner::Host && state.released {
                return Err(released());
            }
            match state.lifecycle {
                RenderSessionState::Attaching
                | RenderSessionState::Attached
                | RenderSessionState::Detaching
                | RenderSessionState::Failed => {}
                RenderSessionState::Detached | RenderSessionState::Abandoned => {
                    return Err(crate::rt_err!(InvalidState, "the render session was detached or abandoned"));
                }
            }
            // The views keep the frames' sync objects in place, which the
            // abandon would let go of. A library's abandon, of a session
            // that the host released, keeps them until the views end.
            if by == Abandoner::Host && state.views != 0 {
                return Err(crate::rt_err!(Busy, "a view is open on one of the render session's acquired frames"));
            }
            state.lifecycle = RenderSessionState::Abandoned;
            state.keep_graphics |= keep_graphics || off_thread || state.abandon_keeps_graphics;
            let kept = if state.keep_graphics { state.graphics_objects } else { 0 };
            (state.take_waiters(), state.map.take(), state.take_wakes(), kept)
        };
        match &map {
            // The map unbinds the session before another can attach.
            Some(map) => {
                map.unbind_session_and_finish(self.id, self.queue.clone());
                map.release_session_claim(self.id);
            }
            None => worker::post(&self.queue, worker::WorkerTask::Finish),
        }
        // A core worker lets go of its graphics objects at its next task,
        // which runs before this returns: the host may destroy what they were
        // made on once it does.
        // In the browser the session's queue runs on this thread, which runs
        // that task here instead, unless it is inside the session's work.
        #[cfg(target_family = "wasm")]
        let run_now = self.driver == Driver::CoreWorker
            && !self.in_call.load(Ordering::SeqCst)
            && self.sending_depth.load(Ordering::Relaxed) == 0;
        #[cfg(not(target_family = "wasm"))]
        let torn_down = (self.driver == Driver::CoreWorker && !on_driver).then(|| {
            let (sender, receiver) = std::sync::mpsc::sync_channel::<()>(1);
            worker::post(&self.queue, worker::WorkerTask::Signal(sender));
            receiver
        });
        #[cfg(not(target_family = "wasm"))]
        drop(gate);
        #[cfg(not(target_family = "wasm"))]
        if let Some(receiver) = torn_down {
            // A worker that ended drops the task, and the sender with it.
            let _ = receiver.recv();
        }
        #[cfg(target_family = "wasm")]
        if run_now {
            worker::post(&self.queue, worker::WorkerTask::Noop);
            crate::web::run_session_now(self.id);
        }
        // Off the session's thread, the session makes no more graphics
        // calls: a core worker tore down above, and a caller-driven session
        // keeps its graphics objects. On it, the teardown that follows
        // still needs the device.
        if !on_driver {
            self.lease.revoke();
        }
        if kept != 0 {
            let reason = if keep_graphics {
                "it was abandoned without graphics calls"
            } else if off_thread {
                "only the thread that services it may free them"
            } else {
                "only a detach frees OpenGL and WebGPU objects"
            };
            mln_engine::log_warn!(
                target: log_target::RENDER,
                count = kept,
                reason,
                "An abandoned render session keeps graphics objects until the process exits"
            );
        }
        let lost = || crate::rt_err!(TargetLost, "the render session was abandoned");
        drop(wakes);
        if by == Abandoner::Library {
            self.queue.set_waker(None);
        }
        drop(map);
        waiters.settle(&Err(lost()), lost);
        Ok(kept)
    }
}

/// Marks a session's thread as inside a driver call, as
/// [`SessionShared::enter_call`] does.
pub(crate) struct InCall<'a> {
    shared: &'a SessionShared,
    previous: bool,
}

impl Drop for InCall<'_> {
    fn drop(&mut self) {
        self.shared.in_call.store(self.previous, Ordering::SeqCst);
    }
}

pub(super) fn released() -> Error {
    crate::rt_err!(InvalidState, "the render session was released")
}

/// Fails unless the session takes work: it is attaching or attached, and
/// not released.
pub(super) fn check_usable(state: &SessionState) -> Result<(), Error> {
    if state.released {
        return Err(released());
    }
    match state.lifecycle {
        RenderSessionState::Attaching | RenderSessionState::Attached => Ok(()),
        RenderSessionState::Failed => {
            Err(state.failure.clone().unwrap_or_else(|| crate::rt_err!(Failed, "the render session failed")))
        }
        RenderSessionState::Detaching | RenderSessionState::Detached | RenderSessionState::Abandoned => {
            Err(crate::rt_err!(InvalidState, "the render session is not attached: it was detached or abandoned"))
        }
    }
}

thread_local! {
    /// The driver wakes that this thread's posts asked for during a handle
    /// call, which may hold the session's locks.
    static DEFERRED_WAKES: Cell<Option<Vec<Wake>>> = const { Cell::new(None) };
    /// The sessions whose sending lock this thread holds.
    #[cfg(not(target_family = "wasm"))]
    static SENDING: Cell<Vec<SessionId>> = const { Cell::new(Vec::new()) };
}

#[cfg(not(target_family = "wasm"))]
fn with_sending<R>(f: impl FnOnce(&mut Vec<SessionId>) -> R) -> R {
    SENDING.with(|sending| {
        let mut ids = sending.take();
        let result = f(&mut ids);
        sending.set(ids);
        result
    })
}

/// A session's sending lock, which [`SessionShared::hold_sending`] took.
#[cfg(not(target_family = "wasm"))]
pub(super) struct Sending<'a> {
    id: SessionId,
    _guard: MutexGuard<'a, ()>,
}

#[cfg(not(target_family = "wasm"))]
impl Drop for Sending<'_> {
    fn drop(&mut self) {
        with_sending(|sending| sending.retain(|id| *id != self.id));
    }
}

#[cfg(target_family = "wasm")]
pub(super) struct Sending<'a> {
    depth: &'a AtomicU32,
}

#[cfg(target_family = "wasm")]
impl Drop for Sending<'_> {
    fn drop(&mut self) {
        self.depth.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) struct WakeScope {
    outer: Option<Vec<Wake>>,
}

impl WakeScope {
    #[inline(never)]
    pub(super) fn enter() -> Self {
        Self { outer: DEFERRED_WAKES.with(|deferred| deferred.replace(Some(Vec::new()))) }
    }
}

impl Drop for WakeScope {
    #[inline(never)]
    fn drop(&mut self) {
        let outer = self.outer.take();
        let wakes = DEFERRED_WAKES.with(|deferred| {
            let wakes = deferred.take().unwrap_or_default();
            match outer {
                // The outer call runs them.
                Some(mut outer) => {
                    outer.extend(wakes);
                    deferred.set(Some(outer));
                    Vec::new()
                }
                None => wakes,
            }
        });
        for wake in wakes {
            wake();
        }
    }
}

/// Runs `call`, which may post to a session's queue with the session's locks
/// held, then the driver wakes that its posts asked for, with nothing locked.
#[inline]
pub(super) fn with_unlocked_wakes<R>(call: impl FnOnce() -> R) -> R {
    let _scope = WakeScope::enter();
    call()
}

/// Runs `wake` now, or once the handle call on this thread returns.
pub(super) fn wake_unlocked(wake: &Wake) {
    let deferred = DEFERRED_WAKES.with(|deferred| match deferred.take() {
        Some(mut wakes) => {
            wakes.push(Arc::clone(wake));
            deferred.set(Some(wakes));
            true
        }
        None => false,
    });
    if !deferred {
        wake();
    }
}
