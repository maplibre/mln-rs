//! Render target attachment, frame demands, queries, and teardown methods on
//! [`Map`].

mod acquired;
mod attach;
mod shared;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use mln_engine::camera::LogicalExtent;
use mln_engine::query::{RenderedQueryGeometry, RenderedQueryOptions, SourceQueryOptions};
use mln_engine::target::{DemandOrigin, FrameDemand, FrameResult};
use mln_engine::tile::feature::Feature;
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
use mln_style::size::Size;

pub use self::acquired::{AcquiredFrame, FrameView};
pub(crate) use self::attach::attach;
pub(crate) use self::shared::{
    Abandoner, CoreFinishGuard, CoreWorkGuard, Published, RedrawAction, SessionId, SessionShared, WorkId,
    with_unlocked_wakes,
};
use self::shared::{Pacing, check_usable, released};
use super::driver::DriverWork;
use super::target::{
    BorrowedRing, Driver, ExportKind, ExportedRing, GpuSync, SentSurface, Surface, SyncKind, SyncKinds,
};
use super::worker::{self, SessionSink, Turn, Worker};
use crate::completion::Completion;
use crate::frame_pacer::FramePacer;
use crate::map::{Applied, Map};

/// Where an attached render target is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderSessionState {
    /// The target is starting: it builds its renderer and binds to its map.
    Attaching,
    Attached,
    /// A detach or release is on its way.
    Detaching,
    /// The target let go of its map and its graphics objects.
    Detached,
    /// The target couldn't build its renderer, or failed while it rendered,
    /// as when a panic in its work stopped it. Its snapshot says why.
    Failed,
    Abandoned,
}

/// The state of a map's attached render target at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderSessionSnapshot {
    pub state: RenderSessionState,
    /// The target's logical size, and the map's pixel ratio.
    pub extent: LogicalExtent,
    /// Grows each time the target changes size or is replaced.
    pub generation: u64,
    /// Counts the frames that the target rendered.
    pub frame_generation: u64,
    /// Why the target failed.
    pub failure: Option<Error>,
    /// Whether the target is attached and has a surface/ring/offscreen target
    /// to render into. False from [`Map::release_target`] until
    /// [`Map::set_surface`], [`Map::set_ring`], or [`Map::set_exported`]
    /// restores one.
    pub has_target: bool,
    /// How many of a borrowed/exported ring's frames the host holds.
    pub acquired_frames: u32,
}

/// What a map's attached render target can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RenderSessionCapabilities {
    pub driver: Driver,
    /// How many textures the target's texture ring has.
    pub texture_ring_depth: u32,
    /// Whether the host can take the frames it renders.
    pub frame_acquisition: bool,
    /// Whether [`Map::read_texture`] can read its pixels.
    pub readback: bool,
    /// Whether it shows frames on a surface.
    pub presentation: bool,
    /// The kind of sync that a borrowed/exported ring's frames carry.
    pub producer_sync_kind: Option<SyncKind>,
    /// The kinds of sync that [`AcquiredFrame::release`] takes.
    pub consumer_sync_kinds: SyncKinds,
    /// How an exported ring shares its images, for an exported ring.
    pub export_kind: Option<ExportKind>,
}

fn no_target() -> Error {
    Error::invalid_state("the map has no attached render target")
}

fn map_released() -> Error {
    Error::invalid_state("the map was released")
}

impl Map {
    fn require_target(&self) -> Result<Arc<SessionShared>, Error> {
        if self.is_released() {
            return Err(map_released());
        }
        self.shared().target().ok_or_else(no_target)
    }

    /// The attachment ID of the map's current or most recent target, if any.
    #[must_use]
    pub fn target_id(&self) -> Option<u64> {
        self.shared().target().map(|target| target.id.0)
    }

    /// Sends a target command with `send`, such as
    /// [`render_barrier`](Self::render_barrier), and calls `callback` once
    /// with its result where the target delivers it: on the target's thread,
    /// inside its driver call, even when the command runs before `send`
    /// returns.
    pub fn send_target_then<T: Send + 'static>(
        &self,
        send: impl FnOnce(&Map) -> Result<Completion<T>, Error>,
        callback: impl FnOnce(Result<T, Error>) + Send + 'static,
    ) -> Result<(), Error> {
        let target = self.require_target()?;
        with_unlocked_wakes(|| {
            let ready = {
                let _sending = target.hold_sending();
                send(self)?.on_complete_unless_ready(callback)
            };
            if let Some((callback, result)) = ready {
                callback(result);
            }
            Ok(())
        })
    }

    /// Sends `task` to the target's worker, after the work sent before,
    /// resizes included, and completes with its result.
    pub(crate) fn target_operation<T: Send + 'static>(
        &self,
        task: impl FnOnce(&mut Worker, &mut Turn<'_>) -> Result<T, Error> + Send + 'static,
    ) -> Result<Completion<T>, Error> {
        let shared = self.require_target()?;
        with_unlocked_wakes(|| {
            let mut state = shared.state.lock();
            check_usable(&state)?;
            let (completion, resolver) = shared.completion();
            let work = state.register(resolver);
            match &shared.sink {
                SessionSink::Core { queue, id } => {
                    let id = *id;
                    let mut guard = CoreWorkGuard::new(&shared, work);
                    queue.post(move |core| {
                        worker::run_core(core, id, move |worker, turn| {
                            worker.after_earlier_work(
                                0,
                                move |worker, turn| {
                                    guard.disarm();
                                    let Some(resolver) = worker.take_work(work) else { return };
                                    let result = task(worker, turn);
                                    turn.resolve(resolver, result);
                                },
                                turn,
                            );
                        });
                    });
                }
                SessionSink::Caller(queue) => {
                    let resizes = state.resizes_sent;
                    worker::post_caller(queue, move |worker, turn| {
                        worker.after_earlier_work(
                            resizes,
                            move |worker, turn| {
                                let Some(resolver) = worker.take_work(work) else { return };
                                let result = task(worker, turn);
                                turn.resolve(resolver, result);
                            },
                            turn,
                        );
                    });
                }
            }
            drop(state);
            Ok(completion)
        })
    }

    /// Hands out the work of a [`Driver::CallerThread`] target, for the
    /// calling thread to run.
    pub fn take_driver_work(&self) -> Result<DriverWork, Error> {
        let shared = self.require_target()?;
        if shared.driver != Driver::CallerThread {
            return Err(Error::unsupported("the render session runs on a core worker"));
        }
        if shared.driver_work_taken.swap(true, Ordering::SeqCst) {
            return Err(Error::invalid_state("the render session's driver work was taken already"));
        }
        let _ = shared.thread.set(std::thread::current().id());
        Ok(DriverWork::new(shared))
    }

    /// What the map's attached render target can do.
    pub fn render_capabilities(&self) -> Result<RenderSessionCapabilities, Error> {
        let shared = self.require_target()?;
        let state = shared.state.lock();
        if state.released {
            return Err(released());
        }
        Ok(shared.capabilities)
    }

    /// The state of the map's current or most recent render target, or `None`
    /// if no target has been attached yet.
    pub fn render_snapshot(&self) -> Result<Option<RenderSessionSnapshot>, Error> {
        if self.is_released() {
            return Err(map_released());
        }
        let Some(shared) = self.shared().target() else {
            return Ok(None);
        };
        let state = shared.state.lock();
        if state.released {
            return Err(released());
        }
        Ok(Some(RenderSessionSnapshot {
            state: state.lifecycle,
            extent: LogicalExtent { size: state.size, scale_factor: state.scale_factor },
            generation: state.generation,
            frame_generation: state.frame_generation,
            failure: state.failure.clone(),
            has_target: state.lifecycle == RenderSessionState::Attached && state.has_target,
            acquired_frames: state.acquired_frames,
        }))
    }

    /// Takes the newest frame that a borrowed or exported ring rendered, if
    /// one waits.
    pub fn acquire_frame(&self) -> Result<Option<AcquiredFrame>, Error> {
        let shared = self.require_target()?;
        let mut state = shared.state.lock();
        check_usable(&state)?;
        if !shared.capabilities.frame_acquisition {
            return Err(Error::unsupported("render session does not expose acquired texture frames"));
        }
        if state.pending_retargets != 0 {
            return Ok(None);
        }
        let newest = state
            .ring
            .iter()
            .enumerate()
            .filter(|(_, slot)| !slot.acquired && slot.frame.is_some())
            .max_by_key(|(_, slot)| slot.frame.as_ref().map_or(0, |frame| frame.result.frame_generation))
            .map(|(index, _)| index);
        let Some(index) = newest else { return Ok(None) };
        for (other, slot) in state.ring.iter_mut().enumerate() {
            if other != index && !slot.acquired {
                slot.frame = None;
            }
        }
        let slot = &mut state.ring[index];
        let Some(frame) = slot.frame.take() else { return Ok(None) };
        slot.acquired = true;
        state.acquired_frames += 1;
        drop(state);
        Ok(Some(AcquiredFrame { shared, slot: index, frame, done: false }))
    }

    /// Gives a borrowed ring new textures of `size` logical pixels.
    pub fn set_ring(&self, size: Size, ring: BorrowedRing) -> Result<Completion<(Applied, GpuSync)>, Error> {
        let shared = self.require_target()?;
        {
            let mut state = shared.state.lock();
            check_usable(&state)?;
            if shared.capabilities.readback {
                return Err(Error::unsupported("an offscreen session keeps its target"));
            }
            if !shared.capabilities.frame_acquisition {
                return Err(Error::unsupported("a surface session takes no caller-owned texture"));
            }
            if shared.capabilities.export_kind.is_some() {
                return Err(Error::unsupported("an exported ring takes an exported ring, not the host's textures"));
            }
            if state.acquired_frames != 0 {
                return Err(Error::invalid_state("cannot replace the render target while a texture frame is acquired"));
            }
            if ring.depth() != state.ring.len() {
                return Err(Error::invalid_argument(
                    "texture_count must equal the ring depth the session attached with",
                ));
            }
            state.pending_retargets += 1;
        }
        let guard = RetargetGuard(Arc::clone(&shared));
        resize_target_then(&shared, size, None, move |worker, size, scale_factor, applied, turn| {
            let _guard = guard;
            Ok((applied, worker.set_ring(size, scale_factor, &ring, turn)?))
        })
    }

    /// Asks the map's attached render target to draw a frame.
    pub fn demand_frame(&self, demand: FrameDemand) -> Result<(), Error> {
        let shared = self.require_target()?;
        with_unlocked_wakes(|| {
            let mut state = shared.state.lock();
            shared.demand_locked(&mut state, demand.mode, DemandOrigin::Host(demand.token))?;
            if let Some(pacing) = state.pacing.as_mut() {
                pacing.clear();
            }
            Ok(())
        })
    }

    /// Paces the map's attached render target with `pacer`, or stops pacing
    /// with `None`.
    pub fn set_frame_pacer(&self, pacer: Option<Arc<FramePacer>>) -> Result<(), Error> {
        let shared = self.require_target()?;
        let request = {
            let mut state = shared.state.lock();
            check_usable(&state)?;
            if state.redraw_wake.is_some() {
                return Err(Error::invalid_state("a render session with a redraw wake takes no frame pacer"));
            }
            let same = match (&state.pacing, &pacer) {
                (Some(pacing), Some(pacer)) => Arc::ptr_eq(&pacing.pacer, pacer),
                (None, None) => true,
                _ => false,
            };
            if same {
                return Ok(());
            }
            state.pacing = pacer.map(|pacer| Pacing::new(pacer, Arc::downgrade(&shared)));
            state.pacing.as_ref().filter(|_| !state.redraw_armed).map(Pacing::request)
        };
        if let Some(request) = request {
            request();
        }
        Ok(())
    }

    /// Takes waiting frame results, oldest first.
    pub fn drain_frame_results(&self) -> Result<Vec<FrameResult>, Error> {
        if self.is_released() {
            return Err(map_released());
        }
        let Some(shared) = self.shared().target() else {
            return Ok(Vec::new());
        };
        let mut state = shared.state.lock();
        if state.released {
            return Err(released());
        }
        state.frame_woken = false;
        Ok(std::mem::take(&mut state.results))
    }

    pub(crate) fn resize_target(
        shared: &Arc<SessionShared>,
        extent: LogicalExtent,
    ) -> Result<Completion<Applied>, Error> {
        check_usable(&shared.state.lock())?;
        let capabilities = shared.capabilities;
        if capabilities.frame_acquisition && capabilities.export_kind.is_none() {
            return Err(Error::unsupported("a borrowed ring is sized by its owner: give it new textures instead"));
        }
        let LogicalExtent { size, scale_factor } = extent;
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return Err(Error::invalid_argument(format!("scale factor {scale_factor} isn't finite and positive")));
        }
        resize_target_then(shared, size, Some(scale_factor), |worker, size, scale_factor, applied, turn| {
            worker.resize(size, scale_factor, turn).map(|()| applied)
        })
    }

    /// Releases the attached surface or ring target while keeping the
    /// renderer and its loaded tiles alive.
    pub fn release_target(&self) -> Result<Completion<Option<GpuSync>>, Error> {
        let shared = self.require_target()?;
        let capabilities = shared.capabilities;
        if !capabilities.presentation && !capabilities.frame_acquisition {
            check_usable(&shared.state.lock())?;
            return Err(Error::unsupported("an offscreen session keeps its target"));
        }
        let guard = {
            let mut state = shared.state.lock();
            check_usable(&state)?;
            if state.acquired_frames != 0 {
                return Err(Error::invalid_state("release every acquired frame before the target"));
            }
            if let Some(pacing) = state.pacing.as_mut() {
                pacing.clear();
            }
            capabilities.frame_acquisition.then(|| {
                state.pending_retargets += 1;
                RetargetGuard(Arc::clone(&shared))
            })
        };
        self.target_operation(move |worker, turn| {
            let _guard = guard;
            worker.release_target(turn)
        })
    }

    /// Gives an exported-ring target new images of `size` logical pixels.
    pub fn set_exported(&self, size: Size, ring: &ExportedRing) -> Result<Completion<Applied>, Error> {
        let shared = self.require_target()?;
        {
            let mut state = shared.state.lock();
            check_usable(&state)?;
            let capabilities = shared.capabilities;
            let Some(kind) = capabilities.export_kind else {
                return Err(Error::unsupported("only a session that exports its ring takes an exported ring"));
            };
            if ring.depth != capabilities.texture_ring_depth as usize || !ring.kinds.contains(kind) {
                return Err(Error::invalid_argument(
                    "an exported ring takes the depth and kinds that it attached with",
                ));
            }
            if state.acquired_frames != 0 {
                return Err(Error::invalid_state("release every acquired frame before the target"));
            }
            state.pending_retargets += 1;
        }
        let guard = RetargetGuard(Arc::clone(&shared));
        resize_target_then(&shared, size, None, move |worker, size, scale_factor, applied, turn| {
            let _guard = guard;
            worker.restore_exported(size, scale_factor, turn).map(|()| applied)
        })
    }

    /// Gives a surface target a new surface of `size` logical pixels.
    pub fn set_surface(&self, size: Size, surface: Surface) -> Result<Completion<Applied>, Error> {
        let shared = self.require_target()?;
        check_usable(&shared.state.lock())?;
        let capabilities = shared.capabilities;
        if capabilities.frame_acquisition {
            return Err(Error::unsupported("a borrowed texture session takes no native surface"));
        }
        if !capabilities.presentation {
            return Err(Error::unsupported("an offscreen session keeps its target"));
        }
        surface.check_area()?;
        let surface = SentSurface::new(surface);
        resize_target_then(&shared, size, None, move |worker, size, scale_factor, applied, turn| {
            worker.set_surface(size, scale_factor, surface.receive()?, turn).map(|()| applied)
        })
    }

    /// Ends pending frame demands and completes once earlier target work has
    /// run.
    pub fn render_barrier(&self) -> Result<Completion<()>, Error> {
        self.target_operation(|worker, turn| {
            worker.barrier(turn);
            Ok(())
        })
    }

    /// Frees memory that the attached renderer can rebuild, such as caches.
    pub fn reduce_memory_use(&self) -> Result<Completion<()>, Error> {
        self.target_operation(Worker::reduce_memory_use)
    }

    /// Clears what the attached renderer holds, such as loaded tiles.
    pub fn clear_data(&self) -> Result<Completion<()>, Error> {
        self.target_operation(Worker::clear_data)
    }

    /// Logs the attached renderer's sources and tiles.
    pub fn dump_render_debug_logs(&self) -> Result<Completion<()>, Error> {
        self.target_operation(|worker, _| worker.dump_debug_logs())
    }

    /// Reads back the pixels of the last frame rendered on an offscreen target.
    pub fn read_texture(&self) -> Result<Completion<PremultipliedImage>, Error> {
        let shared = self.require_target()?;
        check_usable(&shared.state.lock())?;
        if !shared.capabilities.readback {
            return Err(Error::unsupported("a surface session can't read its frames back"));
        }
        self.target_operation(|worker, _| worker.read_texture())
    }

    /// Queries rendered features drawn in `geometry` on the attached target.
    pub fn query_rendered_features(
        &self,
        geometry: RenderedQueryGeometry,
        options: RenderedQueryOptions,
    ) -> Result<Completion<Vec<Feature>>, Error> {
        geometry.points()?;
        self.target_operation(move |worker, turn| worker.query_rendered_features(&geometry, &options, turn))
    }

    /// Queries loaded source features on the attached target.
    pub fn query_source_features(
        &self,
        source_id: impl Into<String>,
        options: SourceQueryOptions,
    ) -> Result<Completion<Vec<Feature>>, Error> {
        let source_id = source_id_of(source_id)?;
        self.target_operation(move |worker, turn| worker.query_source_features(&source_id, &options, turn))
    }

    /// Queries the immediate children of a cluster in a clustered GeoJSON
    /// source on the attached target.
    pub fn cluster_children(
        &self,
        source_id: impl Into<String>,
        cluster_id: u32,
    ) -> Result<Completion<Vec<mln_style::feature::Feature<f64>>>, Error> {
        let source_id = source_id_of(source_id)?;
        self.target_operation(move |worker, _| worker.cluster(&source_id, cluster_id, |_, children| Ok(children)))
    }

    /// Queries the leaf points of a cluster in a clustered GeoJSON source on
    /// the attached target.
    pub fn cluster_leaves(
        &self,
        source_id: impl Into<String>,
        cluster_id: u32,
        limit: u32,
        offset: u32,
    ) -> Result<Completion<Vec<mln_style::feature::Feature<f64>>>, Error> {
        let source_id = source_id_of(source_id)?;
        self.target_operation(move |worker, _| {
            worker.cluster(&source_id, cluster_id, |clusters, _| clusters.leaves(cluster_id, limit, offset))
        })
    }

    /// Queries the zoom level at which a cluster expands on the attached
    /// target.
    pub fn cluster_expansion_zoom(
        &self,
        source_id: impl Into<String>,
        cluster_id: u32,
    ) -> Result<Completion<u8>, Error> {
        let source_id = source_id_of(source_id)?;
        self.target_operation(move |worker, _| {
            worker.cluster(&source_id, cluster_id, |clusters, _| clusters.expansion_zoom(cluster_id))
        })
    }

    /// Detaches the attached render target and frees its graphics objects.
    pub fn detach_target(&self) -> Result<Completion<()>, Error> {
        let shared = self.require_target()?;
        with_unlocked_wakes(|| {
            let mut state = shared.state.lock();
            if !matches!(state.lifecycle, RenderSessionState::Failed) {
                check_usable(&state)?;
            } else if state.released {
                return Err(released());
            }
            if state.acquired_frames != 0 {
                return Err(Error::invalid_state("release every acquired frame before the session detaches"));
            }
            let (completion, resolver) = shared.completion();
            state.detach_waiters.push(resolver);
            shared.start_detach(&mut state);
            Ok(completion)
        })
    }

    /// Abandons the attached render target at once without running pending
    /// graphics work, returning how many graphics objects are kept until
    /// process exit.
    pub fn abandon_target(&self) -> Result<u32, Error> {
        let shared = self.require_target()?;
        shared.abandon(Abandoner::Host)
    }

    /// Abandons the attached render target without making further graphics
    /// calls, keeping its graphics objects until process exit.
    pub fn abandon_target_keeping_graphics(&self) -> Result<u32, Error> {
        let shared = self.require_target()?;
        with_unlocked_wakes(|| shared.abandon_locked(Abandoner::Host, true))
    }
}

/// Counts a host's frame demand until the target evaluates or ends it, or
/// drops it unrun.
pub(crate) struct DemandGuard(Arc<SessionShared>);

impl Drop for DemandGuard {
    fn drop(&mut self) {
        let mut state = self.0.state.lock();
        state.pending_demands = state.pending_demands.saturating_sub(1);
    }
}

/// Counts a ring replacement or release on its way until it runs, or never
/// will.
struct RetargetGuard(Arc<SessionShared>);

impl Drop for RetargetGuard {
    fn drop(&mut self) {
        let mut state = self.0.state.lock();
        state.pending_retargets = state.pending_retargets.saturating_sub(1);
    }
}

fn resize_target_then<T: Send + 'static>(
    shared: &Arc<SessionShared>,
    size: Size,
    scale_factor: Option<f64>,
    change: impl FnOnce(&mut Worker, Size, f64, Applied, &mut Turn<'_>) -> Result<T, Error> + Send + 'static,
) -> Result<Completion<T>, Error> {
    if size.is_empty() {
        return Err(Error::invalid_argument("the target's size must not be empty"));
    }
    with_unlocked_wakes(|| {
        let mut state = shared.state.lock();
        check_usable(&state)?;
        let map = state.map.clone().ok_or_else(|| Error::invalid_state("the render session has no map"))?;
        let scale_factor = scale_factor.unwrap_or(state.sent_scale_factor);
        state.sent_scale_factor = scale_factor;
        let (completion, resolver) = shared.completion();
        let work = state.register(resolver);
        match &shared.sink {
            SessionSink::Core { .. } => {
                // Drop `state` before posting: if `resize_for_core_session`
                // rejects the send (closed map or failed runtime), its
                // `CoreWorkGuard` cancels `work` by locking `shared.state`.
                drop(state);
                map.resize_for_core_session(size, scale_factor, Arc::clone(shared), work, change)?;
            }
            SessionSink::Caller(queue) => {
                state.resizes_sent += 1;
                let landing = worker::ResizeLanding::new(queue.clone());
                let sent =
                    map.resize_for_caller_session(size, scale_factor, queue.clone(), move |worker, result, turn| {
                        if let Some(resolver) = worker.take_work::<T>(work) {
                            let result = result.and_then(|applied| change(worker, size, scale_factor, applied, turn));
                            turn.resolve(resolver, result);
                        }
                        landing.land(worker, turn);
                    });
                if let Err(error) = sent {
                    state.pending.remove(&work);
                    return Err(error);
                }
                drop(state);
            }
        }
        Ok(completion)
    })
}

fn source_id_of(source_id: impl Into<String>) -> Result<String, Error> {
    let source_id = source_id.into();
    if source_id.is_empty() {
        return Err(Error::invalid_argument("the source ID must not be empty"));
    }
    Ok(source_id)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc::channel;

    use mln_style::size::Size;

    use crate::{AttachOptions, Map, MapOptions, RenderTarget, Runtime, RuntimeOptions};

    #[test]
    fn a_detached_target_has_let_go_of_its_map_when_the_detach_completes() {
        let runtime = Runtime::new(&RuntimeOptions::default()).unwrap();
        let options = MapOptions {
            map: mln_engine::map::MapOptions { size: Size::new(64, 64), ..Default::default() },
            ..Default::default()
        };
        let (map, created) = runtime.create_map(options).unwrap();
        created.wait().unwrap();
        let unattached = Arc::strong_count(map.shared());
        let target = RenderTarget::Offscreen { size: Size::new(64, 64), device: None };
        map.attach_target(target, AttachOptions::default()).unwrap().wait().unwrap();

        let (open, gate) = channel::<()>();
        map.send_target_then(Map::render_barrier, move |_| gate.recv().unwrap()).unwrap();
        let (held, holders) = channel();
        let shared = Arc::clone(map.shared());
        map.detach_target().unwrap().on_complete(move |_| held.send(Arc::strong_count(&shared) - 1).unwrap());
        open.send(()).unwrap();
        assert_eq!(holders.recv().unwrap(), unattached);
    }
}
