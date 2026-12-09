//! A handle to a map that lives on its runtime's thread.

use std::num::NonZeroU64;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use mln_engine::camera::{
    BoundOptions, Camera, CameraCommandId, CameraDelta, CameraFitArea, CameraFitOptions, CameraFitUpdate,
    CameraOptions, CameraUpdate, Elevation, FrameClock, FreeCameraOptions, LogicalExtent, MapProjection, MapView,
    ProjectionMode, TileOptions, TransitionEnd, TransitionOutcome, ViewProjection, ViewportOptions,
};
use mln_engine::exec::event_queue::Waker;
use mln_engine::exec::queue::TimedTask;
use mln_engine::map::{FeatureState, FeatureStateSelector, MapEvent, MapMode, MapSnapshot};
use mln_engine::target::RendererFactory;
use mln_engine::{Registry, RendererEvent, StillImageId, UpdateReader};
use mln_style::error::{Error, ErrorKind};
use mln_style::expression::CubicBezierInterpolator;
use mln_style::geo::LatLngBounds;
use mln_style::hash::HashMap;
use mln_style::size::Size;
use mln_style::time::Instant;
use mln_style::types::ProjectionDefinition;
use mln_style::{HostTransitionSettings, StyleLoadError};
use parking_lot::Mutex;

use crate::completion::{Completion, Resolver};
use crate::event::{EventMask, EventSource, RuntimeEvent, RuntimeEventKind};
#[cfg(not(target_family = "wasm"))]
use crate::render::Driver;
use crate::render::{
    AttachOptions, CoreFinishGuard, CoreWorkGuard, RenderSessionState, RenderTarget, SessionId, SessionQueue,
    SessionShared, Turn, WorkId, Worker, build_core, post_caller, run_core, run_core_in_task,
};
use crate::runtime::{CoreQueue, Outbox, Runtime, RuntimeCore, RuntimeShared, post, post_at};
use crate::style::GeoJsonUpdates;

/// The ID of a map, unique within its runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MapId(pub u64);

/// How to create a map.
#[derive(Clone, Debug)]
pub struct MapOptions {
    pub map: mln_engine::map::MapOptions,
    /// The events that the map reports.
    pub event_mask: EventMask,
    /// JSON text of the font faces that the map falls back to for the text
    /// that the style's fonts don't draw, as `Map::set_fallback_font_faces`
    /// takes it: the text that glyph PBFs can't shape, all the text of a
    /// style without them, and the glyphs that come from local fonts, before
    /// the system's. With it, the map shapes no text with the system's fonts.
    pub fallback_font_faces: Option<String>,
    /// Whether the map draws from the system's fonts what the style's fonts
    /// and `fallback_font_faces` don't. It shapes with them the scripts that
    /// glyph PBFs can't shape, and all the text of a style without PBFs
    /// (`mln_engine::text::system_fonts::font_face`), from the fonts the labels'
    /// `text-font` names first; and draws from them the glyphs a style's
    /// PBFs lack, and with `local_ideographs`, CJK
    /// (`mln_engine::text::system_fonts::SystemFonts`). On by default. The first map that
    /// uses them waits for the platform's font matcher to load. In the
    /// browser, which has no font files to read, the browser draws each
    /// glyph of that text in the font stack's families, then its sans-serif
    /// font, unshaped.
    pub system_fonts: bool,
    /// Whether CJK ideographs, kana and hangul come from local fonts (the
    /// fallback font faces, then the system's) before glyph PBFs, rather than
    /// downloading a glyph PBF for every few characters. On by default.
    pub local_ideographs: bool,
    /// Whether the map's render sessions keep tiles in memory after they
    /// leave the view, so they show again without loading. On by default.
    pub tile_cache_enabled: bool,
    /// The language of the map's text, a BCP 47 tag such as `"sr"` or
    /// `"zh-Hant"` (`Renderer::set_text_language`): `None`, the default, draws
    /// each font's default forms.
    pub text_language: Option<String>,
}

impl Default for MapOptions {
    fn default() -> Self {
        MapOptions {
            map: mln_engine::map::MapOptions::default(),
            event_mask: EventMask::default(),
            fallback_font_faces: None,
            system_fonts: true,
            local_ideographs: true,
            tile_cache_enabled: true,
            text_language: None,
        }
    }
}

/// What a map command left behind once it ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    /// The command's place among the map's commands: the map's creation is
    /// 1, and each command takes the next number when it is sent.
    pub sequence: u64,
    /// The map's generation after the command: a snapshot with this
    /// generation or a later one includes the command.
    pub generation: u64,
    /// The map's update generation after the command: a frame that renders
    /// this update or a later one shows the command.
    pub render_update_generation: u64,
}

/// The camera, and the generation of the map that it belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraQuery {
    pub generation: u64,
    pub camera: Camera,
}

/// What the runtime's thread publishes for a map's handles.
pub(crate) struct Published {
    /// The map's snapshot and its ground as of its last flush, `None` until
    /// the map is built: one lock, so that a projection's view and ground
    /// come from the same flush.
    state: Mutex<Option<PublishedState>>,
    /// The map's updates for its renderer, once the map is built.
    updates: OnceLock<UpdateReader>,
    /// The sequence number of the last command that ran and whose changes a
    /// frame can show.
    applied: AtomicU64,
    /// The map's frame clock, once the map is built: each frame demand sets
    /// it, unless it is held.
    frame_clock: OnceLock<FrameClock>,
    /// The frame samples that demands asked for, numbered from 1, and the
    /// last that the map took and a frame can show.
    samples_requested: AtomicU64,
    sampled: AtomicU64,
    /// Whether a sample is on its way to the runtime's thread, which takes
    /// the demands that ask meanwhile.
    sample_queued: AtomicBool,
    event_mask: AtomicU64,
    /// The still image that waits for a frame, as the bits of its
    /// [`StillImageId`], or 0.
    still_image: AtomicU64,
}

/// The map's state as of a flush.
struct PublishedState {
    snapshot: MapSnapshot,
    /// The events that the map reported as of the flush.
    event_mask: EventMask,
    /// The ground the map draws (`mln_engine::map::Map::ground`).
    ground: Option<Arc<dyn Elevation>>,
}

impl Published {
    /// The sequence number of the last command that ran and whose changes a
    /// frame can show.
    pub(crate) fn applied(&self) -> u64 {
        self.applied.load(Ordering::SeqCst)
    }

    /// The last frame sample that the map took and a frame can show.
    pub(crate) fn sampled(&self) -> u64 {
        self.sampled.load(Ordering::SeqCst)
    }

    /// Whether a camera command was still animating as of the map's last
    /// published state.
    pub(crate) fn animating(&self) -> bool {
        self.state.lock().as_ref().is_some_and(|state| state.snapshot.transition_in_progress)
    }

    /// The still image that waits for a frame, which the updates that ask
    /// for it carry, or `None` when none waits.
    pub(crate) fn pending_still_image(&self) -> Option<StillImageId> {
        NonZeroU64::new(self.still_image.load(Ordering::SeqCst)).map(StillImageId::new)
    }

    /// Sets the still image that waits for a frame, and returns the one
    /// that waited before.
    fn swap_pending_still_image(&self, still_image: Option<StillImageId>) -> Option<StillImageId> {
        let bits = still_image.map_or(0, |still_image| still_image.get().get());
        NonZeroU64::new(self.still_image.swap(bits, Ordering::SeqCst)).map(StillImageId::new)
    }

    pub(crate) fn new(event_mask: EventMask) -> Self {
        Published {
            state: Mutex::new(None),
            updates: OnceLock::new(),
            applied: AtomicU64::new(0),
            frame_clock: OnceLock::new(),
            samples_requested: AtomicU64::new(0),
            sampled: AtomicU64::new(0),
            sample_queued: AtomicBool::new(false),
            event_mask: AtomicU64::new(event_mask.bits()),
            still_image: AtomicU64::new(0),
        }
    }
}

pub(crate) struct MapShared {
    id: MapId,
    runtime: Arc<RuntimeShared>,
    mode: MapMode,
    /// The map's scale factor, an `f64`'s bits: the options' pixel ratio,
    /// until a resize sends another.
    scale_factor: AtomicU64,
    tile_cache_enabled: bool,
    system_fonts: bool,
    local_ideographs: bool,
    text_language: Option<Arc<str>>,
    /// The current or most recent attached render target, if any.
    target: Mutex<Option<TargetSlot>>,
    /// Monotonic counter for target generations across attach, resize, and
    /// target replacement on this map.
    target_generation: AtomicU64,
    /// The sequence number of the last command sent. It stays locked while
    /// a command is numbered and posted, so the runtime's thread runs the
    /// map's commands in the order of their numbers.
    sent: Mutex<u64>,
    /// Whether the handles refuse commands.
    released: AtomicBool,
    /// Whether the map's removal was posted to the runtime's thread.
    removed: AtomicBool,
    published: Arc<Published>,
}

impl MapShared {
    pub(crate) fn new(id: MapId, runtime: Arc<RuntimeShared>, options: &MapOptions, published: Arc<Published>) -> Self {
        MapShared {
            id,
            runtime,
            mode: options.map.map_mode,
            scale_factor: AtomicU64::new(f64::from(options.map.pixel_ratio).to_bits()),
            tile_cache_enabled: options.tile_cache_enabled,
            system_fonts: options.system_fonts,
            local_ideographs: options.local_ideographs,
            text_language: options.text_language.as_deref().map(Arc::from),
            target: Mutex::new(None),
            target_generation: AtomicU64::new(0),
            sent: Mutex::new(1),
            released: AtomicBool::new(false),
            removed: AtomicBool::new(false),
            published,
        }
    }

    pub(crate) fn id(&self) -> MapId {
        self.id
    }

    pub(crate) fn next_target_generation(&self) -> u64 {
        self.target_generation.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub(crate) fn is_released(&self) -> bool {
        self.released.load(Ordering::SeqCst)
    }

    pub(crate) fn sent_sequence(&self) -> u64 {
        *self.sent.lock()
    }

    /// A completion that the runtime's thread resolves, or with
    /// `discard`, one whose result is discarded, as
    /// [`Completion::discarded`] makes it.
    pub(crate) fn completion<R: Send + 'static>(&self, discard: Option<fn(Error)>) -> (Completion<R>, Resolver<R>) {
        match discard {
            Some(on_failure) => Completion::discarded(on_failure),
            None => self.runtime.completion(),
        }
    }

    /// Numbers a command and posts it to the runtime's thread.
    pub(crate) fn send<R: Send + 'static>(
        &self,
        discard: Option<fn(Error)>,
        command: impl FnOnce(&mut RuntimeCore, &mut Outbox, MapId, u64, Resolver<R>) + Send + 'static,
    ) -> Result<Completion<R>, Error> {
        let mut sent = self.sent.lock();
        if self.released.load(Ordering::SeqCst) {
            return Err(released());
        }
        self.runtime.check_running()?;
        let (completion, resolver) = self.completion(discard);
        let id = self.id;
        *sent += 1;
        let sequence = *sent;
        self.runtime.post(move |core, outbox| command(core, outbox, id, sequence, resolver));
        Ok(completion)
    }

    /// Releases the map: no command is sent after its removal. Fails when
    /// the map was released already.
    fn release(&self, done: Option<Resolver<()>>) -> Result<(), Error> {
        self.close()?;
        self.remove(done);
        Ok(())
    }

    /// Refuses the commands sent from now on. Fails when the map was
    /// released already.
    fn close(&self) -> Result<(), Error> {
        let _sent = self.sent.lock();
        if self.released.swap(true, Ordering::SeqCst) {
            return Err(released());
        }
        Ok(())
    }

    /// Removes the closed map from its runtime's thread, after the commands
    /// sent before, once.
    fn remove(&self, done: Option<Resolver<()>>) {
        if self.removed.swap(true, Ordering::SeqCst) {
            return;
        }
        let id = self.id;
        // A runtime that a panic stopped let go of the map already.
        self.runtime.post_or_stopped(
            done,
            move |core, outbox, done| remove(core, id, done, outbox),
            |done| {
                if let Some(done) = done {
                    done.resolve(Ok(()));
                }
            },
        );
        self.runtime.map_released();
    }

    /// Reserves the map for the target `session`.
    pub(crate) fn claim_target(&self, session: Arc<SessionShared>) -> Result<(), Error> {
        let mut slot = self.target.lock();
        if self.released.load(Ordering::SeqCst) {
            return Err(released());
        }
        if slot.as_ref().is_some_and(|existing| existing.claimed) {
            return Err(Error::invalid_state("the map already has an attached render target"));
        }
        *slot = Some(TargetSlot { session, claimed: true, removal: None });
        Ok(())
    }

    /// Reverts a target claim when binding fails before the target started.
    /// If a concurrent release or dispose deferred its removal onto this slot,
    /// completes that removal so `live_maps` and its completion are never
    /// stranded.
    pub(crate) fn clear_target_on_error(&self, id: SessionId) {
        let removal = {
            let mut slot = self.target.lock();
            if slot.as_ref().is_some_and(|existing| existing.session.id == id) {
                slot.take().and_then(|existing| existing.removal)
            } else {
                None
            }
        };
        if let Some(removal) = removal {
            self.remove(Some(removal));
        }
    }

    /// Marks the target `id` as no longer claiming the map so another target
    /// may attach, keeping its terminal snapshot readable until replaced, and
    /// removes the map when a release or dispose waited for it.
    pub(crate) fn release_target_claim(&self, id: SessionId) {
        let removal = {
            let mut slot = self.target.lock();
            match slot.as_mut() {
                Some(existing) if existing.session.id == id => {
                    existing.claimed = false;
                    existing.removal.take()
                }
                _ => None,
            }
        };
        if let Some(removal) = removal {
            self.remove(Some(removal));
        }
    }

    /// Returns the map's current or most recent target, if any.
    pub(crate) fn target(&self) -> Option<Arc<SessionShared>> {
        self.target.lock().as_ref().map(|slot| Arc::clone(&slot.session))
    }

    /// Returns the map's active (claimed) target, if any.
    pub(crate) fn active_target(&self) -> Option<Arc<SessionShared>> {
        self.target.lock().as_ref().filter(|slot| slot.claimed).map(|slot| Arc::clone(&slot.session))
    }

    /// Unbinds the target `id` from the map on the runtime's thread, after
    /// the commands sent before.
    pub(crate) fn unbind_session(&self, id: SessionId) {
        let map_id = self.id;
        // A runtime that shut down has no map to unbind from.
        self.runtime.post_or((), move |core, _, ()| unbind(core, map_id, id), |()| {});
    }

    /// Unbinds a caller-driven target `id` as [`unbind_session`](Self::unbind_session)
    /// does, then runs `then` on the target's thread.
    pub(crate) fn unbind_caller_session_then(
        &self,
        id: SessionId,
        queue: SessionQueue,
        then: impl FnOnce(&mut Worker, &mut Turn<'_>) + Send + 'static,
    ) {
        let map_id = self.id;
        let reply = SessionReply::new(queue, move |worker, _: Result<(), Error>, turn| then(worker, turn));
        // A runtime that shut down or stopped has no map to unbind from, and
        // the reply's drop runs `then`.
        self.runtime.post_or(
            reply,
            move |core, _, reply| {
                unbind(core, map_id, id);
                reply.send(Ok(()));
            },
            drop,
        );
    }

    /// For a frame demanded now: sets the map's frame clock, which its
    /// animations sample at and its camera commands start from, and while
    /// an animation runs, has the map sample it at this time. Returns the
    /// sample that the frame waits for, or 0 for none.
    pub(crate) fn frame_demanded(&self) -> u64 {
        let published = &self.published;
        if let Some(clock) = published.frame_clock.get() {
            clock.set(Some(Instant::now()));
        }
        if self.mode != MapMode::Continuous || !published.animating() {
            return 0;
        }
        let sample = published.samples_requested.fetch_add(1, Ordering::SeqCst) + 1;
        if !published.sample_queued.swap(true, Ordering::SeqCst) {
            let id = self.id;
            self.runtime.post_apart(move |core, outbox| sample_frame(core, id, outbox));
        }
        sample
    }

    /// Resizes the map to `size` at `scale_factor` and runs `change` on the
    /// core-worker target in a single FIFO step on the runtime's queue.
    pub(crate) fn resize_for_core_session<T: Send + 'static>(
        &self,
        size: Size,
        scale_factor: f64,
        shared: Arc<SessionShared>,
        work: WorkId,
        change: impl FnOnce(&mut Worker, Size, f64, Applied, &mut Turn<'_>) -> Result<T, Error> + Send + 'static,
    ) -> Result<(), Error> {
        self.scale_factor.store(scale_factor.to_bits(), Ordering::SeqCst);
        let mut guard = CoreWorkGuard::new(&shared, work);
        let sent = self.send(Some(drop), move |core, outbox, map_id, sequence, resolver: Resolver<()>| {
            drop(resolver);
            let id = shared.id;
            if shared.state.lock().lifecycle == RenderSessionState::Abandoned {
                guard.disarm();
                run_core_in_task(core, id, |_, _| {}, outbox);
                return;
            }
            if !core.maps.contains_key(&map_id) {
                guard.disarm();
                if let Some(resolver) = shared.take_work::<T>(work) {
                    let shared = Arc::clone(&shared);
                    outbox.push(move || {
                        let _call = shared.enter_call();
                        shared.wait_for_senders();
                        resolver.resolve(Err(missing_map()));
                    });
                }
                return;
            }
            let mut outcome = None;
            apply_command(
                core,
                map_id,
                sequence,
                outbox,
                move |entry, _| {
                    let pixel_ratio = scale_factor as f32;
                    let extent = entry.map.snapshot().view.extent;
                    if extent.size == size && extent.scale_factor == f64::from(pixel_ratio) {
                        return Ok(());
                    }
                    entry.map.set_size(size)?;
                    entry.map.set_pixel_ratio(pixel_ratio)
                },
                |_, resized, applied, _| {
                    outcome = Some(resized.map(|()| applied));
                },
            );
            let result = outcome.unwrap_or_else(|| Err(missing_map()));
            run_core_in_task(
                core,
                id,
                move |worker, turn| {
                    guard.disarm();
                    if let Some(resolver) = worker.take_work::<T>(work) {
                        let result = result.and_then(|applied| change(worker, size, scale_factor, applied, turn));
                        turn.resolve(resolver, result);
                    }
                },
                outbox,
            );
        });
        sent.map(drop)
    }

    /// Sends a command that resizes the map to `size` at `scale_factor`,
    /// then runs `resize` with its outcome on the thread of the caller-driven
    /// target that `queue` runs, before the target learns of any later
    /// command.
    pub(crate) fn resize_for_caller_session(
        &self,
        size: Size,
        scale_factor: f64,
        queue: SessionQueue,
        resize: impl FnOnce(&mut Worker, Result<Applied, Error>, &mut Turn<'_>) + Send + 'static,
    ) -> Result<(), Error> {
        self.scale_factor.store(scale_factor.to_bits(), Ordering::SeqCst);
        let reply = SessionReply::new(queue, resize);
        let sent = self.send(Some(drop), move |core, outbox, id, sequence, resolver: Resolver<()>| {
            drop(resolver);
            if !core.maps.contains_key(&id) {
                return reply.send(Err(missing_map()));
            }
            apply_command(
                core,
                id,
                sequence,
                outbox,
                move |entry, _| {
                    let pixel_ratio = scale_factor as f32;
                    let extent = entry.map.snapshot().view.extent;
                    if extent.size == size && extent.scale_factor == f64::from(pixel_ratio) {
                        return Ok(());
                    }
                    entry.map.set_size(size)?;
                    entry.map.set_pixel_ratio(pixel_ratio)
                },
                move |_, resized, applied, _| reply.send(resized.map(|()| applied)),
            );
        });
        sent.map(drop)
    }
}

impl Drop for MapShared {
    fn drop(&mut self) {
        let _ = self.close();
        let deferred = self.target.get_mut().take().and_then(|slot| slot.removal);
        self.remove(deferred);
    }
}

/// Tears down any active target and closes the map when the last external
/// [`Map`] handle drops.
struct MapHandle {
    shared: Arc<MapShared>,
}

impl Drop for MapHandle {
    fn drop(&mut self) {
        if self.shared.released.load(Ordering::SeqCst) {
            return;
        }
        let _ = self.shared.close();
        let target = self.shared.target();
        if let Some(target) = target {
            #[cfg(not(target_family = "wasm"))]
            let wait = target.driver == Driver::CoreWorker
                && !mln_engine::exec::thread::is_library_thread()
                && !target.is_released();
            #[cfg(target_family = "wasm")]
            let wait = false;
            if wait {
                let (done, resolver) = target.completion();
                if target.dispose(Some(resolver)).is_ok() {
                    let _ = done.wait();
                }
            } else {
                let _ = target.dispose(None);
            }
        }
        let deferred = self.shared.target.lock().as_mut().and_then(|slot| slot.removal.take());
        self.shared.remove(deferred);
    }
}

/// A handle to a map, which lives on its runtime's thread and may have an
/// attached GPU render target.
///
/// Each command takes the next sequence number when it is sent and runs on
/// the runtime's thread after every command sent before it, to this map,
/// another map or the runtime. It returns a [`Completion`] of its result, or
/// an error when it can't be sent, and then never completes. A command sent
/// before the map is built waits for it. `Clone` is another handle to the
/// same map, and any thread may use one.
///
/// The map lives until [`release`](Self::release), [`dispose`](Self::dispose),
/// or until its last handle drops. A command on a released map fails with
/// [`ErrorKind::InvalidState`](mln_style::error::ErrorKind).
#[derive(Clone)]
pub struct Map {
    handle: Arc<MapHandle>,
    /// Where the failures of the handle's commands go when it discards
    /// their results.
    discard: Option<fn(Error)>,
}

impl std::fmt::Debug for Map {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Map")
            .field("id", &self.shared().id)
            .field("discards_results", &self.discard.is_some())
            .finish_non_exhaustive()
    }
}

impl PartialEq for Map {
    fn eq(&self, other: &Map) -> bool {
        Arc::ptr_eq(&self.handle, &other.handle)
    }
}

impl Eq for Map {}

fn released() -> Error {
    Error::invalid_state("the map was released")
}

pub(crate) fn style_not_loaded() -> Error {
    Error::invalid_state("style is not loaded")
}

/// The error of a command whose map failed to be built, or was released
/// while the command was on its way.
pub(crate) fn missing_map() -> Error {
    Error::invalid_state("the map failed to be built or was released")
}

/// What a render session runs with the outcome of a command it waits for.
type Reply<T> = Box<dyn FnOnce(&mut Worker, Result<T, Error>, &mut Turn<'_>) + Send>;

/// What a render session waits for from a command on the runtime's thread:
/// `reply` runs on the session's thread with the command's outcome, or with
/// an error if the command drops without one, as when a panic stopped the
/// runtime.
struct SessionReply<T: Send + 'static> {
    queue: SessionQueue,
    reply: Option<Reply<T>>,
}

impl<T: Send + 'static> SessionReply<T> {
    fn new(
        queue: SessionQueue,
        reply: impl FnOnce(&mut Worker, Result<T, Error>, &mut Turn<'_>) + Send + 'static,
    ) -> Self {
        SessionReply { queue, reply: Some(Box::new(reply)) }
    }

    fn send(mut self, result: Result<T, Error>) {
        if let Some(reply) = self.reply.take() {
            post_caller(&self.queue, move |worker, turn| reply(worker, result, turn));
        }
    }
}

impl<T: Send + 'static> Drop for SessionReply<T> {
    fn drop(&mut self) {
        if let Some(reply) = self.reply.take() {
            let error = Error::cancelled("the runtime stopped before the command ran");
            post_caller(&self.queue, move |worker, turn| reply(worker, Err(error), turn));
        }
    }
}

impl Map {
    pub(crate) fn new(shared: MapShared) -> Self {
        Map { handle: Arc::new(MapHandle { shared: Arc::new(shared) }), discard: None }
    }

    pub(crate) fn shared(&self) -> &Arc<MapShared> {
        &self.handle.shared
    }

    /// A handle to the same map whose commands discard their results, for a
    /// caller that doesn't need them: each command's completion acts as one
    /// whose result was taken, and costs no allocation, and a failure,
    /// cancellations included, goes to `on_failure` on the runtime's thread.
    #[must_use]
    pub fn discarding_results(&self, on_failure: fn(Error)) -> Map {
        Map { handle: Arc::clone(&self.handle), discard: Some(on_failure) }
    }

    /// Numbers a command and posts it to the runtime's thread, with a
    /// completion as the handle makes them.
    pub(crate) fn post<R: Send + 'static>(
        &self,
        command: impl FnOnce(&mut RuntimeCore, &mut Outbox, MapId, u64, Resolver<R>) + Send + 'static,
    ) -> Result<Completion<R>, Error> {
        self.shared().send(self.discard, command)
    }

    #[must_use]
    pub fn id(&self) -> MapId {
        self.shared().id
    }

    /// When the map renders, as its options set it.
    #[must_use]
    pub fn mode(&self) -> MapMode {
        self.shared().mode
    }

    /// The runtime that the map lives on.
    #[must_use]
    pub fn runtime(&self) -> Runtime {
        Runtime { shared: Arc::clone(&self.shared().runtime) }
    }

    /// The sequence number of the last command sent to the map.
    #[must_use]
    pub fn sent_sequence(&self) -> u64 {
        self.shared().sent_sequence()
    }

    /// The sequence number of the last command that ran. While the
    /// runtime's thread runs several queued commands as one burst, they
    /// count once the frame that shows them all can.
    #[must_use]
    pub fn applied_sequence(&self) -> u64 {
        self.shared().published.applied.load(Ordering::SeqCst)
    }

    /// The map's state after the last command that ran, without waiting for
    /// the commands still on their way. To read the state after them, send a
    /// command and read the snapshot once it completes, or use a query such
    /// as [`camera`](Self::camera). Its `update_generation` counts the
    /// renderer's updates as they are when it is read, which can be later
    /// than the rest of the state.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) until the
    /// map is built, and after it is released.
    pub fn snapshot(&self) -> Result<MapSnapshot, Error> {
        self.snapshot_and_event_mask().map(|(snapshot, _)| snapshot)
    }

    /// The [`snapshot`](Self::snapshot) and the events that the map reported
    /// at the same point, so both show the same commands.
    ///
    /// Fails as [`snapshot`](Self::snapshot) does.
    pub fn snapshot_and_event_mask(&self) -> Result<(MapSnapshot, EventMask), Error> {
        let (mut snapshot, event_mask) = self.published(|state| (state.snapshot.clone(), state.event_mask))?;
        // The map publishes an update, which the renderer may draw at once,
        // before it copies the snapshot: count the updates as they are now, so
        // a frame never shows a later update than the snapshot.
        if let Some(updates) = self.shared().published.updates.get() {
            snapshot.update_generation = updates.generation();
        }
        Ok((snapshot, event_mask))
    }

    /// A projection of `view`, or of the map's view as of
    /// [`snapshot`](Self::snapshot) for `None`, on the ground the map drew
    /// then (`mln_engine::map::Map::ground`): it converts as the map does, in
    /// the view's projection, over terrain on the ground the renderer drew,
    /// else on the flat map. It is the caller's, and doesn't follow the map.
    ///
    /// Fails as [`snapshot`](Self::snapshot) does, and for `view` as
    /// [`MapView::to_state`](mln_engine::camera::MapView::to_state).
    pub fn projection(&self, view: Option<&MapView>) -> Result<MapProjection, Error> {
        let (snapshot_view, ground) = self.published(|state| (state.snapshot.view.clone(), state.ground.clone()))?;
        Ok(MapProjection::from_view(view.unwrap_or(&snapshot_view))?.with_ground(ground))
    }

    /// What `read` takes from the map's last flush. Fails with
    /// [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) until the map is
    /// built, and after it is released.
    fn published<T>(&self, read: impl FnOnce(&PublishedState) -> T) -> Result<T, Error> {
        if self.shared().released.load(Ordering::SeqCst) {
            return Err(released());
        }
        self.shared()
            .published
            .state
            .lock()
            .as_ref()
            .map(read)
            .ok_or_else(|| Error::invalid_state("the map isn't built"))
    }

    /// The events that the map reports, as of the last command that ran.
    #[must_use]
    pub fn event_mask(&self) -> EventMask {
        EventMask::from_bits(self.shared().published.event_mask.load(Ordering::SeqCst)).unwrap_or_default()
    }

    /// Sends a command that runs `apply` on the map's entry, and completes
    /// with what `finish` makes of its result and the map after it.
    pub(crate) fn send<T: 'static, R: Send + 'static>(
        &self,
        apply: impl FnOnce(&mut MapEntry, &mut Outbox) -> Result<T, Error> + Send + 'static,
        finish: impl FnOnce(T, &MapEntry) -> R + Send + 'static,
    ) -> Result<Completion<R>, Error> {
        self.post(move |core, outbox, id, sequence, resolver| {
            run_command(core, id, sequence, apply, finish, resolver, outbox);
        })
    }

    /// A command that changes the map.
    pub(crate) fn command(
        &self,
        apply: impl FnOnce(&mut mln_engine::Map) -> Result<(), Error> + Send + 'static,
    ) -> Result<Completion<Applied>, Error> {
        self.send(move |entry, _| apply(&mut entry.map), |(), entry| entry.applied())
    }

    /// A command that reads the map.
    pub(crate) fn query<T: Send + 'static>(
        &self,
        read: impl FnOnce(&mut mln_engine::Map) -> Result<T, Error> + Send + 'static,
    ) -> Result<Completion<T>, Error> {
        self.send(move |entry, _| read(&mut entry.map), |value, _| value)
    }

    /// Runs `f` on the map itself, on the runtime's thread, in its place
    /// among the map's commands. It sees the effects of the commands sent
    /// before it. The map handles what `f` changed, and reports its events,
    /// before the completion.
    pub fn with_core<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut mln_engine::map::Map) -> R + Send + 'static,
    ) -> Result<Completion<R>, Error> {
        self.query(move |map| Ok(f(map)))
    }

    /// Releases the map and any attached render target in order. The
    /// completion reports once both the target (if attached) and the map have
    /// been torn down.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind)
    /// when the map was released already or while the host still holds an
    /// acquired frame from the map's render target.
    pub fn release(&self) -> Result<Completion<()>, Error> {
        self.release_inner(|_| {}, false, false)
    }

    /// Releases the map as [`release`](Self::release) does, calling
    /// `on_retiring` with the active target's attachment ID (if any) once
    /// release has been accepted and before the target's thread can resolve
    /// the completion, and calling `callback` with the completion's result.
    pub fn release_then(
        &self,
        on_retiring: impl FnOnce(Option<u64>),
        callback: impl FnOnce(Result<(), Error>) + Send + 'static,
    ) -> Result<(), Error> {
        let target = self.shared().active_target();
        if let Some(target) = target {
            crate::render::with_unlocked_wakes(|| {
                let ready = {
                    let _sending = target.hold_sending();
                    let completion = self.release_inner(on_retiring, false, false)?;
                    completion.on_complete_unless_ready(callback)
                };
                if let Some((callback, result)) = ready {
                    callback(result);
                }
                Ok(())
            })
        } else {
            let completion = self.release_inner(on_retiring, false, false)?;
            completion.on_complete(callback);
            Ok(())
        }
    }

    /// Releases the map and any attached render target in any state, without
    /// waiting: a caller-driven target is abandoned immediately so teardown
    /// does not wait for another service call.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind)
    /// when the map was released already.
    pub fn dispose(&self) -> Result<Completion<()>, Error> {
        self.release_inner(|_| {}, true, false)
    }

    /// Releases the map in any state, abandoning any attached target without
    /// making further graphics calls (keeping its graphics objects until
    /// process exit), for host shutdown and GC finalizers.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind)
    /// when the map was released already.
    pub fn dispose_keeping_graphics(&self) -> Result<Completion<()>, Error> {
        self.release_inner(|_| {}, true, true)
    }

    /// Releases the map and any attached render target in any state, calling
    /// `on_retiring` with the retiring target's ID before starting teardown so
    /// FFI callers can keep a caller-driven target serviceable if teardown must
    /// still be driven to completion.
    pub fn dispose_then(
        &self,
        keep_graphics: bool,
        on_retiring: impl FnOnce(Option<u64>),
        on_complete: impl FnOnce(Result<(), Error>) + Send + 'static,
    ) -> Result<(), Error> {
        let completion = self.release_inner(on_retiring, true, keep_graphics)?;
        completion.on_complete(on_complete);
        Ok(())
    }

    fn release_inner(
        &self,
        on_retiring: impl FnOnce(Option<u64>),
        force: bool,
        keep_graphics: bool,
    ) -> Result<Completion<()>, Error> {
        let (completion, active) = {
            let mut slot = self.shared().target.lock();
            if self.shared().released.load(Ordering::SeqCst) {
                return Err(released());
            }
            match slot.as_mut() {
                Some(held) if held.claimed => {
                    held.session.reserve_for_map_release(!force, keep_graphics)?;
                    self.shared().close()?;
                    let (completion, resolver) = match self.discard {
                        Some(on_failure) => Completion::discarded(on_failure),
                        None if !force => held.session.completion(),
                        None => self.shared().completion(None),
                    };
                    held.removal = Some(resolver);
                    (completion, Some(Arc::clone(&held.session)))
                }
                _ => {
                    let (completion, resolver) = self.shared().completion(self.discard);
                    self.shared().release(Some(resolver))?;
                    (completion, None)
                }
            }
        };
        if let Some(session) = active {
            on_retiring(Some(session.id.0));
            session.finish_release_for_map(None, force, keep_graphics);
            // If the target had already finished racing right before our
            // dispose call, remove the map now so the completion never stalls.
            let stale = {
                let mut slot = self.shared().target.lock();
                slot.as_mut().filter(|held| !held.claimed).and_then(|held| held.removal.take())
            };
            if let Some(removal) = stale {
                self.shared().remove(Some(removal));
            }
        } else {
            on_retiring(None);
        }
        Ok(completion)
    }

    // MARK: - Map

    /// Sets the map's size and scale factor. When a render target is attached,
    /// resizes both the map and the target in lockstep; otherwise updates the
    /// logical map. Fails with
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for an
    /// empty size or non-positive/non-finite scale factor, and with
    /// [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) for a borrowed
    /// texture ring (which [`set_ring`](Self::set_ring) resizes).
    pub fn resize(&self, extent: LogicalExtent) -> Result<Completion<Applied>, Error> {
        if self.shared().is_released() {
            return Err(released());
        }
        if let Some(target) = self.shared().active_target() {
            return Self::resize_target(&target, extent);
        }
        let LogicalExtent { size, scale_factor } = extent;
        if size.is_empty() {
            return Err(Error::invalid_argument("logical size dimensions must be positive"));
        }
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return Err(Error::invalid_argument(format!("scale factor {scale_factor} isn't finite and positive")));
        }
        // The scale factor that a target attached later renders at.
        self.shared().scale_factor.store(scale_factor.to_bits(), Ordering::SeqCst);
        self.command(move |map| {
            if map.snapshot().view.extent.size != size {
                map.set_size(size)?;
            }
            map.set_pixel_ratio(scale_factor as f32)
        })
    }

    /// Renders a new frame of a continuous map, even when nothing changed.
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) for a
    /// static or tile map, which renders only still images.
    pub fn request_repaint(&self) -> Result<Completion<Applied>, Error> {
        if self.shared().mode != MapMode::Continuous {
            return Err(Error::invalid_state("map is not in continuous mode"));
        }
        self.command(mln_engine::Map::request_repaint)
    }

    /// Holds the map's changes back from rendering until the matching
    /// [`end_command_group`](Self::end_command_group), so that they show in
    /// the same frame. Groups nest, and the changes show when the outermost
    /// group ends.
    pub fn begin_command_group(&self) -> Result<Completion<Applied>, Error> {
        self.command(|map| {
            map.begin_command_group();
            Ok(())
        })
    }

    /// Ends the group that [`begin_command_group`](Self::begin_command_group)
    /// began. Completes with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind)
    /// when no group is open.
    pub fn end_command_group(&self) -> Result<Completion<Applied>, Error> {
        self.command(mln_engine::Map::end_command_group)
    }

    /// Begins a command group that ends when the guard drops, or with
    /// [`CommandGroup::end`].
    pub fn command_group(&self) -> Result<CommandGroup, Error> {
        drop(self.begin_command_group()?);
        Ok(CommandGroup { map: Some(self.clone()) })
    }

    /// Selects the events that the map reports.
    pub fn set_event_mask(&self, mask: EventMask) -> Result<Completion<Applied>, Error> {
        self.send(
            move |entry, _| {
                if entry.mask != mask {
                    entry.mask = mask;
                    entry.published.event_mask.store(mask.bits(), Ordering::SeqCst);
                    entry.map.record_change();
                }
                Ok(())
            },
            |(), entry| entry.applied(),
        )
    }

    // MARK: - Rendering

    /// Attaches a render session, which renders the map into `target`, and
    /// sizes the map to the target. A map has one session at a time. The
    /// session takes frame demands and other work at once, and runs them
    /// once the completion reports it ready.
    ///
    /// The session renders on a thread of its own, or, with
    /// [`Driver::CallerThread`](crate::Driver::CallerThread), on the thread
    /// that takes its [`DriverWork`](crate::DriverWork): the attach completes
    /// in that thread's first service.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when the
    /// map already has a session or was released, or a window is minimized
    /// or has no client area, and with
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for an empty
    /// target, a `Surface::wgpu` without the
    /// host's device, or a Win32 window with a pixel format of its own that
    /// OpenGL would present to. The completion fails as
    /// [`Device::new`](crate::Device::new) does when the
    /// session has to create its device and can't, with
    /// [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when the window or
    /// surface had no area to present to by then, with
    /// [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) when no GPU can present
    /// to a window, and with [`ErrorKind::Failed`](mln_style::error::ErrorKind) when
    /// the window has no surface to give.
    pub fn attach_target(&self, target: RenderTarget, options: AttachOptions) -> Result<Completion<()>, Error> {
        crate::render::attach(self, target, options, |_, attached| attached)
    }

    /// Attaches a render target as [`attach_target`](Self::attach_target) does,
    /// calling `then` with the attachment ID and attach completion before the
    /// target's thread may deliver the attach's result or a caller-driven
    /// target's driver-work wake may run.
    pub fn attach_target_then<R>(
        &self,
        target: RenderTarget,
        options: AttachOptions,
        then: impl FnOnce(u64, Completion<()>) -> R,
    ) -> Result<R, Error> {
        crate::render::attach(self, target, options, then)
    }

    /// Renders a still image of a static or tile map, once every resource
    /// that it needs has loaded. The map's attached render target draws it,
    /// and [`read_texture`](Self::read_texture) reads its pixels once the
    /// completion reports success.
    pub fn request_still_image(&self) -> Result<Completion<()>, Error> {
        if self.shared().mode == MapMode::Continuous {
            return Err(Error::invalid_state("the map is not in static or tile mode"));
        }
        self.post(move |core, outbox, id, sequence, resolver| {
            if !core.maps.contains_key(&id) {
                return outbox.resolve(resolver, Err(missing_map()));
            }
            apply_command(
                core,
                id,
                sequence,
                outbox,
                move |entry, outbox| {
                    if entry.pending_still.is_some() {
                        let error = Error::invalid_state("the map is rendering a still image already");
                        return outbox.resolve(resolver, Err(error));
                    }
                    // The group holds back the update that the image needs.
                    if entry.map.command_group_depth() > 0 {
                        let error = Error::invalid_state("a still image can't render while a command group is open");
                        return outbox.resolve(resolver, Err(error));
                    }
                    let refused = entry.map.request_still_image().err().map(|error| Err(still_image_error(error)));
                    entry.pending_still = Some(PendingStill { resolver, refused });
                },
                |_, (), _, _| {},
            );
        })
    }

    /// Whether the map was released or disposed.
    pub(crate) fn is_released(&self) -> bool {
        self.shared().is_released()
    }

    pub(crate) fn core_queue(&self) -> CoreQueue {
        self.shared().runtime.queue()
    }

    pub(crate) fn runtime_thread(&self) -> std::thread::ThreadId {
        self.shared().runtime.thread()
    }

    /// The map's scale factor: device pixels per logical pixel. It is the
    /// pixel ratio of the map's options until [`resize`](Self::resize) sets
    /// another.
    #[must_use]
    pub fn scale_factor(&self) -> f64 {
        f64::from_bits(self.shared().scale_factor.load(Ordering::SeqCst))
    }

    pub(crate) fn tile_cache_enabled(&self) -> bool {
        self.shared().tile_cache_enabled
    }

    /// The renderer factory for targets attached to this map, carrying its
    /// runtime's shared caches, registry, pool, and this map's local-glyph
    /// configuration.
    pub(crate) fn renderer_factory(&self) -> RendererFactory {
        let local_glyphs =
            mln_engine::Map::local_glyphs_for(self.shared().system_fonts, self.shared().local_ideographs);
        self.shared()
            .runtime
            .renderer_factory
            .with_local_glyphs(local_glyphs)
            .with_text_language(self.shared().text_language.clone())
    }

    /// What the map parses its style against, its renderer draws and its
    /// tile workers lay out: its runtime's
    /// [`registry`](crate::Runtime::registry).
    #[must_use]
    pub fn registry(&self) -> &Arc<Registry> {
        self.shared().runtime.renderer_factory.registry()
    }

    /// Builds and binds a core-worker render target directly on the runtime's
    /// queue in one FIFO step.
    pub(crate) fn bind_core_session(&self, shared: Arc<SessionShared>, size: Size) -> Result<(), Error> {
        let mut guard = CoreFinishGuard::new(&shared);
        let sent = self.shared().send(Some(drop), move |core, outbox, map_id, sequence, resolver: Resolver<()>| {
            drop(resolver);
            guard.disarm();
            let id = shared.id;
            build_core(core, &shared, outbox);
            bind_core_on_queue(core, map_id, sequence, id, Arc::clone(&shared.awaited_command), size, outbox);
        });
        sent.map(drop)
    }

    /// On `wasm32`, binds a core-worker target whose async WebGPU device is
    /// still being requested.
    #[cfg(target_family = "wasm")]
    pub(crate) fn bind_core_session_preparing(&self, shared: Arc<SessionShared>, size: Size) -> Result<(), Error> {
        let mut guard = CoreFinishGuard::new(&shared);
        let sent = self.shared().send(Some(drop), move |core, outbox, map_id, sequence, resolver: Resolver<()>| {
            drop(resolver);
            guard.disarm();
            let id = shared.id;
            core.core_sessions.insert(id, crate::render::CoreSession::Preparing(std::collections::VecDeque::new()));
            bind_core_on_queue(core, map_id, sequence, id, Arc::clone(&shared.awaited_command), size, outbox);
        });
        sent.map(drop)
    }

    /// Sends the command that binds a caller-driven target `id` to the map.
    pub(crate) fn bind_caller_session(
        &self,
        id: SessionId,
        queue: SessionQueue,
        awaited: Arc<AtomicU64>,
        size: Size,
    ) -> Result<(), Error> {
        let reply = SessionReply::new(queue.clone(), |worker, bound, turn| match bound {
            Ok((sequence, reader, events, published)) => {
                worker.bound_caller(sequence, reader, events, published, turn);
            }
            Err(error) => worker.bind_failed(error, turn),
        });
        let sent = self.shared().send(Some(drop), move |core, outbox, map_id, sequence, resolver: Resolver<()>| {
            drop(resolver);
            if !core.maps.contains_key(&map_id) {
                return reply.send(Err(missing_map()));
            }
            let link = SessionLink::Caller { id, queue, awaited };
            apply_command(
                core,
                map_id,
                sequence,
                outbox,
                move |entry, _| {
                    entry.session = Some(link);
                    let resized = entry.map.set_size(size);
                    (resized, entry.map.update_reader(), entry.map.renderer_events(), Arc::clone(&entry.published))
                },
                move |_, (resized, reader, events, published), _, _| {
                    reply.send(resized.map(|()| (sequence, reader, events, published)));
                },
            );
        });
        sent.map(drop)
    }

    // MARK: - Feature state

    /// Merges `state` into the state of the feature that `selector` names:
    /// its keys replace the same keys of the feature's state, and the other
    /// keys stay.
    ///
    /// The map keeps the state until it is removed, its source leaves the
    /// style, or a style loads: [`remove_style_source`](Self::remove_style_source)
    /// removes the state of the source's features, and a style that loads
    /// removes the state of every source. To set state for a new style's
    /// sources, wait until [`set_style_url`](Self::set_style_url) or
    /// [`set_style_json`](Self::set_style_json) completes.
    ///
    /// The map's next update for its render session carries the state, so a
    /// frame shows it, and a rendered query reads it, once the frame renders
    /// that update. A command that changes no state publishes no update: an
    /// empty `state` merges nothing.
    ///
    /// Fails with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for a
    /// selector without a feature.
    pub fn set_feature_state(
        &self,
        selector: &FeatureStateSelector,
        state: FeatureState,
    ) -> Result<Completion<Applied>, Error> {
        let _ = selector.key(true)?;
        let selector = selector.clone();
        self.command(move |map| {
            let _ = map.set_feature_state(&selector, state)?;
            Ok(())
        })
    }

    /// The state of the feature that `selector` names, empty when it has
    /// none. Fails with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind)
    /// for a selector without a feature.
    pub fn feature_state(&self, selector: &FeatureStateSelector) -> Result<Completion<FeatureState>, Error> {
        let _ = selector.key(true)?;
        let selector = selector.clone();
        self.query(move |map| map.feature_state(&selector))
    }

    /// Removes the state that `selector` selects: one key of a feature, all
    /// of a feature's state, or that of every feature in a source layer.
    /// The removal reaches the render session as
    /// [`set_feature_state`](Self::set_feature_state) describes, and a
    /// removal of no state publishes no update. Fails with
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for a state key
    /// without a feature.
    pub fn remove_feature_state(&self, selector: &FeatureStateSelector) -> Result<Completion<Applied>, Error> {
        let _ = selector.key(false)?;
        let selector = selector.clone();
        self.command(move |map| {
            let _ = map.remove_feature_state(&selector)?;
            Ok(())
        })
    }

    // MARK: - Style

    /// Loads the map's style from `url`.
    ///
    /// Completes once the style document has loaded and parsed, with
    /// [`ErrorKind::Failed`](mln_style::error::ErrorKind) when it fails to, and with
    /// [`ErrorKind::Cancelled`](mln_style::error::ErrorKind) when another style load
    /// starts or the map is released first. The style's sources, sprites and
    /// glyphs then load in the background. Commands that change the style
    /// fail with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) until the
    /// document has parsed.
    pub fn set_style_url(&self, url: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let url = url.into();
        if url.is_empty() {
            return Err(Error::invalid_argument("style URL must not be empty"));
        }
        self.load_style(StyleLoad::Url(url))
    }

    /// Loads the map's style from JSON text. Completes as
    /// [`set_style_url`](Self::set_style_url) does, once the style has
    /// parsed, but with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind)
    /// for JSON that isn't a valid style. A style that fails to parse leaves
    /// the map's style as it was.
    pub fn set_style_json(&self, json: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let json = json.into();
        if json.is_empty() {
            return Err(Error::invalid_argument("style JSON must not be empty"));
        }
        self.load_style(StyleLoad::Json(json))
    }

    fn load_style(&self, load: StyleLoad) -> Result<Completion<Applied>, Error> {
        self.post(move |core, outbox, id, sequence, resolver| {
            load_style(core, id, sequence, load, resolver, outbox);
        })
    }

    /// The JSON of the style that the map loaded, without the changes made
    /// since.
    pub fn loaded_style_json(&self) -> Result<Completion<String>, Error> {
        self.query(|map| Ok(map.style().json().to_owned()))
    }

    /// The URL of the map's style, or `None` for a style loaded from JSON.
    pub fn style_url(&self) -> Result<Completion<Option<String>>, Error> {
        self.query(|map| Ok(map.style_url().filter(|url| !url.is_empty()).map(str::to_owned)))
    }

    /// Adds a source to the style from its JSON. See
    /// `mln_engine::map::Map::add_source_json` for the errors.
    pub fn add_style_source_json(
        &self,
        source_id: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let (source_id, json) = (source_id.into(), json.into());
        self.command(move |map| map.add_style_source_json(&source_id, &json))
    }

    /// Removes a source from the style. Completes with
    /// [`ErrorKind::NotFound`](mln_style::error::ErrorKind) when the style has no
    /// such source, and [`ErrorKind::InvalidState`](mln_style::error::ErrorKind)
    /// when a layer uses it or the style isn't loaded. The source's features
    /// lose their state.
    pub fn remove_style_source(&self, source_id: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        self.command(move |map| map.remove_style_source(&source_id))
    }

    /// Adds a layer to the style from its JSON, below `before_layer_id` or
    /// above every layer. See `Style::add_layer_json` for the errors.
    pub fn add_style_layer_json(
        &self,
        json: impl Into<String>,
        before_layer_id: Option<String>,
    ) -> Result<Completion<Applied>, Error> {
        let json = json.into();
        self.command(move |map| map.add_style_layer_json(&json, before_layer_id.as_deref()))
    }

    /// Adds `layer` to the style, below `before_layer_id` or above every
    /// layer, such as one of a type that isn't made from JSON. See
    /// `Style::add_layer` for the errors.
    pub fn add_style_layer(
        &self,
        layer: mln_style::layer::Layer,
        before_layer_id: Option<String>,
    ) -> Result<Completion<Applied>, Error> {
        self.command(move |map| map.add_style_layer(layer, before_layer_id.as_deref()))
    }

    /// Removes a layer from the style. Completes with
    /// [`ErrorKind::NotFound`](mln_style::error::ErrorKind) when the style has no
    /// such layer, and [`ErrorKind::InvalidState`](mln_style::error::ErrorKind)
    /// while the style isn't loaded.
    pub fn remove_style_layer(&self, layer_id: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let layer_id = layer_id.into();
        self.command(move |map| map.remove_style_layer(&layer_id))
    }

    /// A layer of the style as JSON, or `None` when the style has no such
    /// layer.
    pub fn style_layer_json(&self, layer_id: impl Into<String>) -> Result<Completion<Option<String>>, Error> {
        let layer_id = layer_id.into();
        self.query(move |map| Ok(map.style().layer_json(&layer_id)))
    }

    /// Sets a property of a layer to a JSON value. See
    /// `Style::set_layer_property_json` for the errors.
    pub fn set_style_layer_property(
        &self,
        layer_id: impl Into<String>,
        name: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let (layer_id, name, json) = (layer_id.into(), name.into(), json.into());
        self.command(move |map| map.set_style_layer_property(&layer_id, &name, &json))
    }

    /// A property of a layer as JSON, or `None` when the layer doesn't set
    /// it. See `Style::layer_property_json` for the errors.
    pub fn style_layer_property(
        &self,
        layer_id: impl Into<String>,
        name: impl Into<String>,
    ) -> Result<Completion<Option<String>>, Error> {
        let (layer_id, name) = (layer_id.into(), name.into());
        self.query(move |map| map.style().layer_property_json(&layer_id, &name))
    }

    /// Sets a root property of the style to a JSON value, without
    /// reloading the style. See `Style::set_root_property_json` for the
    /// properties that change and the errors.
    pub fn set_style_root_property(
        &self,
        name: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let (name, json) = (name.into(), json.into());
        self.command(move |map| map.set_style_root_property(&name, &json))
    }

    /// A root property of the style as JSON, or `None` when neither the
    /// style nor the map sets it. See `Style::root_property_json`.
    pub fn style_root_property(&self, name: impl Into<String>) -> Result<Completion<Option<String>>, Error> {
        let name = name.into();
        self.query(move |map| map.style_root_property(&name))
    }

    // MARK: - Camera

    /// A command that moves the camera: `apply` starts a camera command,
    /// whose end nobody waits for.
    fn camera_command(
        &self,
        apply: impl FnOnce(&mut mln_engine::Map) -> Result<CameraCommandId, Error> + Send + 'static,
    ) -> Result<Completion<Applied>, Error> {
        self.send_camera(apply, None)
    }

    /// A command that moves the camera, whose end `on_end` receives. `on_end`
    /// is in place before the command is sent, so it runs on the runtime's
    /// thread, or on this one with
    /// [`ErrorKind::Cancelled`](mln_style::error::ErrorKind) when the send fails.
    fn camera_command_then(
        &self,
        apply: impl FnOnce(&mut mln_engine::Map) -> Result<CameraCommandId, Error> + Send + 'static,
        on_end: impl FnOnce(Result<TransitionEnd, Error>) + Send + 'static,
    ) -> Result<Completion<Applied>, Error> {
        let (ended, end) = self.shared().runtime.completion();
        ended.on_complete(on_end);
        self.send_camera(apply, Some(end))
    }

    /// Sends a camera command, and `end`, if any, the command's end: a
    /// failure ends it as cancelled.
    fn send_camera(
        &self,
        apply: impl FnOnce(&mut mln_engine::Map) -> Result<CameraCommandId, Error> + Send + 'static,
        end: Option<Resolver<TransitionEnd>>,
    ) -> Result<Completion<Applied>, Error> {
        self.send(
            move |entry, outbox| match (apply(&mut entry.map), end) {
                (Ok(command), Some(end)) => {
                    entry.camera_commands.insert(command, end);
                    Ok(())
                }
                (Ok(_), None) => Ok(()),
                (Err(error), end) => {
                    if let Some(end) = end {
                        let generation = entry.map.generation();
                        let cancelled =
                            TransitionEnd { outcome: TransitionOutcome::Cancelled, generation, ..Default::default() };
                        outbox.resolve(end, Ok(cancelled));
                    }
                    Err(error)
                }
            },
            |(), entry| entry.applied(),
        )
    }

    /// Moves the camera to absolute values, by a jump, an ease or a flight.
    pub fn update_camera(&self, update: CameraUpdate) -> Result<Completion<Applied>, Error> {
        self.camera_command(move |map| Ok(map.update_camera(&update)))
    }

    /// Moves the camera as [`update_camera`](Self::update_camera) does, and
    /// calls `on_end` with how the change ended, on the runtime's thread:
    /// once the map has published the snapshot that shows where the change
    /// left the camera, whose generation the end reports, and before the
    /// returned completion when the change ends within the command. A
    /// command that fails ends as cancelled, and one that the map's release
    /// ends as closed, with generation 0. `on_end` runs on this thread only
    /// with [`ErrorKind::Cancelled`](mln_style::error::ErrorKind), when the send
    /// fails.
    pub fn update_camera_then(
        &self,
        update: CameraUpdate,
        on_end: impl FnOnce(Result<TransitionEnd, Error>) + Send + 'static,
    ) -> Result<Completion<Applied>, Error> {
        self.camera_command_then(move |map| Ok(map.update_camera(&update)), on_end)
    }

    /// Moves the camera relative to where it is, as a gesture does.
    /// Completes with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for
    /// a delta that the camera can't apply.
    pub fn apply_camera_delta(&self, delta: CameraDelta) -> Result<Completion<Applied>, Error> {
        self.camera_command(move |map| {
            map.apply_camera_delta(&delta).map_err(|error| Error::invalid_argument(error.to_string()))
        })
    }

    /// Applies `delta` as [`apply_camera_delta`](Self::apply_camera_delta)
    /// does, and calls `on_end` with how the change ended, as
    /// [`update_camera_then`](Self::update_camera_then) does.
    pub fn apply_camera_delta_then(
        &self,
        delta: CameraDelta,
        on_end: impl FnOnce(Result<TransitionEnd, Error>) + Send + 'static,
    ) -> Result<Completion<Applied>, Error> {
        self.camera_command_then(
            move |map| map.apply_camera_delta(&delta).map_err(|error| Error::invalid_argument(error.to_string())),
            on_end,
        )
    }

    /// The camera that fits `area` in the map's view, after the commands
    /// sent before, as [`mln_engine::map::Map::camera_for_lat_lngs`] fits
    /// it. Its zoom stays within the map's zoom limits.
    ///
    /// Completes with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for
    /// an empty area, and for padding and margin that leave no room for it.
    pub fn camera_for(
        &self,
        area: CameraFitArea,
        options: CameraFitOptions,
    ) -> Result<Completion<CameraOptions>, Error> {
        self.query(move |map| map.camera_for(&area, &options))
    }

    /// Moves the camera to the one that [`camera_for`](Self::camera_for)
    /// finds once the commands sent before have run, as
    /// [`update_camera`](Self::update_camera) moves it.
    ///
    /// Completes as `camera_for` fails, and then leaves the camera where it
    /// is and ends the animation as cancelled.
    pub fn fit_camera(&self, area: CameraFitArea, update: &CameraFitUpdate) -> Result<Completion<Applied>, Error> {
        let update = *update;
        self.camera_command(move |map| map.fit_camera(&area, &update))
    }

    /// Fits the camera as [`fit_camera`](Self::fit_camera) does, and calls
    /// `on_end` with how the change ended, as
    /// [`update_camera_then`](Self::update_camera_then) does.
    pub fn fit_camera_then(
        &self,
        area: CameraFitArea,
        update: &CameraFitUpdate,
        on_end: impl FnOnce(Result<TransitionEnd, Error>) + Send + 'static,
    ) -> Result<Completion<Applied>, Error> {
        let update = *update;
        self.camera_command_then(move |map| map.fit_camera(&area, &update), on_end)
    }

    /// Stops every camera animation.
    pub fn cancel_camera_transitions(&self) -> Result<Completion<Applied>, Error> {
        self.command(|map| {
            map.cancel_transitions();
            Ok(())
        })
    }

    /// Stops the camera animations whose transition ID is `transition_id`.
    pub fn cancel_camera_transitions_with_id(&self, transition_id: u64) -> Result<Completion<Applied>, Error> {
        self.command(move |map| {
            map.cancel_transitions_with_id(transition_id);
            Ok(())
        })
    }

    /// The camera after the commands sent before.
    pub fn camera(&self) -> Result<Completion<CameraQuery>, Error> {
        self.send(
            |_, _| Ok(()),
            |(), entry| CameraQuery { generation: entry.map.generation(), camera: entry.map.camera() },
        )
    }

    /// The area that `camera` would show, with the fields that `camera`
    /// leaves out from the map's camera. It holds every corner of a rotated
    /// view, and its longitudes can pass ±180, so a view across the
    /// antimeridian gives one continuous range.
    pub fn lat_lng_bounds_for_camera(&self, camera: CameraOptions) -> Result<Completion<LatLngBounds>, Error> {
        self.query(move |map| map.lat_lng_bounds_for_camera_unwrapped(&camera))
    }

    /// Sets the limits on the camera.
    pub fn set_bounds(&self, bounds: BoundOptions) -> Result<Completion<Applied>, Error> {
        self.command(move |map| map.set_bounds(&bounds))
    }

    /// Sets the camera's position and orientation in three dimensions.
    pub fn set_free_camera_options(&self, camera: FreeCameraOptions) -> Result<Completion<Applied>, Error> {
        self.command(move |map| {
            map.set_free_camera_options(&camera);
            Ok(())
        })
    }

    /// Sets how the map orients and constrains its view.
    pub fn set_viewport_options(&self, options: ViewportOptions) -> Result<Completion<Applied>, Error> {
        self.command(move |map| {
            map.set_viewport_options(&options);
            Ok(())
        })
    }

    /// Sets how the map picks the tiles to load.
    pub fn set_tile_options(&self, options: TileOptions) -> Result<Completion<Applied>, Error> {
        self.command(move |map| {
            map.set_tile_options(&options);
            Ok(())
        })
    }

    pub fn set_projection_mode(&self, mode: ProjectionMode) -> Result<Completion<Applied>, Error> {
        self.command(move |map| {
            map.set_projection_mode(&mode);
            Ok(())
        })
    }

    /// Changes the settings that `settings` sets, in one command. When it
    /// sets bounds, the north orientation or the constrain mode, fails as
    /// [`set_bounds`](Self::set_bounds) does under the viewport that
    /// `settings` leaves, changing nothing.
    pub fn set_settings(&self, settings: &MapSettings) -> Result<Completion<Applied>, Error> {
        let settings = *settings;
        self.send(
            move |entry, _| {
                let map = &mut entry.map;
                // A command that changes the limits or the settings that
                // decide the lowest zoom checks the limits against the
                // viewport it sets before anything changes, so a failure
                // changes nothing. Other viewport settings never fail, even
                // when a resize has left the limits short of the lowest zoom.
                let sets_viewport = settings.viewport != ViewportOptions::default();
                let sets_bounds = settings.bounds != BoundOptions::default();
                let sets_lowest_zoom =
                    settings.viewport.north_orientation.is_some() || settings.viewport.constrain_mode.is_some();
                if sets_bounds || sets_lowest_zoom {
                    map.check_bounds_with_viewport(&settings.viewport, &settings.bounds)?;
                }
                if sets_viewport {
                    map.set_viewport_options(&settings.viewport);
                }
                if sets_bounds {
                    map.set_bounds(&settings.bounds)?;
                }
                if settings.tiles != TileOptions::default() {
                    map.set_tile_options(&settings.tiles);
                }
                if settings.projection_mode != ProjectionMode::default() {
                    map.set_projection_mode(&settings.projection_mode);
                }
                if settings.transition_easing.is_some() || settings.placement_transitions.is_some() {
                    let current = map.style().host_transition_settings();
                    map.set_host_transition_settings(HostTransitionSettings {
                        easing: settings.transition_easing.or(current.easing),
                        placement_transitions: settings.placement_transitions.unwrap_or(current.placement_transitions),
                    });
                }
                if let Some(mask) = settings.event_mask
                    && entry.mask != mask
                {
                    entry.mask = mask;
                    entry.published.event_mask.store(mask.bits(), Ordering::SeqCst);
                    entry.map.record_change();
                }
                Ok(())
            },
            |(), entry| entry.applied(),
        )
    }
}

/// The settings that [`Map::set_settings`] changes. Each `None`, and each
/// member of the options that is `None`, keeps the map's current setting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapSettings {
    pub viewport: ViewportOptions,
    pub tiles: TileOptions,
    pub bounds: BoundOptions,
    pub projection_mode: ProjectionMode,
    /// The events that the map reports.
    pub event_mask: Option<EventMask>,
    /// The curve that eases the style's property transitions.
    pub transition_easing: Option<CubicBezierInterpolator>,
    /// Whether symbols fade in and out as their placements change.
    pub placement_transitions: Option<bool>,
}

/// A command group of a map that ends when it drops.
#[must_use = "the group ends when it drops"]
pub struct CommandGroup {
    map: Option<Map>,
}

impl CommandGroup {
    /// Ends the group, as [`Map::end_command_group`] does.
    pub fn end(mut self) -> Result<Completion<Applied>, Error> {
        match self.map.take() {
            Some(map) => map.end_command_group(),
            None => Err(Error::invalid_state("the group ended already")),
        }
    }
}

impl Drop for CommandGroup {
    fn drop(&mut self) {
        if let Some(map) = self.map.take() {
            let _ = map.end_command_group();
        }
    }
}

enum StyleLoad {
    Url(String),
    Json(String),
}

/// A style load that hasn't completed.
struct PendingStyle {
    resolver: Resolver<Applied>,
    /// Whether the caller passed the style document, which then is the
    /// argument that fails to parse.
    from_json: bool,
}

/// The render target slot owned by [`MapShared`].
struct TargetSlot {
    session: Arc<SessionShared>,
    /// True from [`MapShared::claim_target`] until [`MapShared::release_target_claim`].
    claimed: bool,
    /// Deferred map removal waiting for the target to finish tearing down.
    removal: Option<Resolver<()>>,
}

/// Binds a core-worker session `id` to `map_id` directly on `CoreQueue`.
fn bind_core_on_queue(
    core: &mut RuntimeCore,
    map_id: MapId,
    sequence: u64,
    id: SessionId,
    awaited: Arc<AtomicU64>,
    size: Size,
    outbox: &mut Outbox,
) {
    if !core.maps.contains_key(&map_id) {
        run_core_in_task(core, id, |worker, turn| worker.bind_failed(missing_map(), turn), outbox);
        return;
    }
    let mut resized = None;
    apply_command(
        core,
        map_id,
        sequence,
        outbox,
        move |entry, _| entry.map.set_size(size),
        |_, result, _, _| {
            resized = Some(result);
        },
    );
    if let Some(resized) = resized {
        if resized.is_ok()
            && let Some(entry) = core.maps.get_mut(&map_id)
        {
            entry.session = Some(SessionLink::Core { id, notify_queued: false, awaited });
            entry.core_notified_update = entry.map.update_generation();
        }
        run_core_in_task(
            core,
            id,
            move |worker, turn| match resized {
                Ok(()) => worker.bound_core(map_id, turn),
                Err(error) => worker.bind_failed(error, turn),
            },
            outbox,
        );
    }
}

/// Forgets the session `id` on the runtime's thread, unless the map has
/// bound another since.
pub(crate) fn unbind(core: &mut RuntimeCore, map_id: MapId, id: SessionId) {
    if let Some(entry) = core.maps.get_mut(&map_id)
        && entry.session.as_ref().is_some_and(|link| link.id() == id)
    {
        entry.session = None;
    }
}

/// The render session bound to a map, as the runtime's thread knows it.
/// `awaited` is the session's first command that its demands wait for.
pub(crate) enum SessionLink {
    Core { id: SessionId, notify_queued: bool, awaited: Arc<AtomicU64> },
    Caller { id: SessionId, queue: SessionQueue, awaited: Arc<AtomicU64> },
}

impl SessionLink {
    fn id(&self) -> SessionId {
        match self {
            SessionLink::Core { id, .. } | SessionLink::Caller { id, .. } => *id,
        }
    }
}

/// A still image on its way, whose outcome the next flush that finds it
/// reports.
struct PendingStill {
    resolver: Resolver<()>,
    /// Why the map refused the image, which the flush after the command
    /// reports.
    refused: Option<Result<(), Error>>,
}

/// A still image's error as the handle reports it: a load failure is the
/// library's, whatever the core called it.
fn still_image_error(error: Error) -> Error {
    match error.kind {
        ErrorKind::InvalidState => error,
        _ => Error::failed(error.message),
    }
}

/// A map on the runtime's thread.
pub(crate) struct MapEntry {
    pub(crate) map: mln_engine::Map,
    published: Arc<Published>,
    mask: EventMask,
    /// The sequence number of the last command that ran.
    applied: u64,
    /// The last command and frame sample that ran while a burst held the
    /// map's updates back, which the session learns of once they show.
    held_applied: Option<u64>,
    held_sampled: Option<u64>,
    /// The last `update_generation` notified to a bound `CoreWorker` session.
    core_notified_update: u64,
    /// The style load in progress.
    pending_style: Option<PendingStyle>,
    pending_still: Option<PendingStill>,
    /// The render session that draws the map.
    session: Option<SessionLink>,
    /// Set while the map has reported something that no flush has taken.
    flush_pending: FlushFlag,
    /// The camera commands whose change hasn't ended.
    camera_commands: HashMap<CameraCommandId, Resolver<TransitionEnd>>,
    /// The GeoJSON data that commands set and that is still being built.
    pub(crate) geojson_updates: GeoJsonUpdates,
    /// The repaint posted for when the map changes next on its own
    /// ([`mln_engine::map::Map::repaint_at`]).
    repaint: Option<(Instant, TimedTask)>,
}

impl MapEntry {
    pub(crate) fn applied(&self) -> Applied {
        Applied {
            sequence: self.applied,
            generation: self.map.generation(),
            render_update_generation: self.map.pending_update_generation(),
        }
    }

    pub(crate) fn published(&self) -> &Arc<Published> {
        &self.published
    }

    pub(crate) fn clear_core_notify(&mut self) {
        if let Some(SessionLink::Core { notify_queued, .. }) = &mut self.session {
            *notify_queued = false;
        }
    }

    fn notify_core(&mut self, queue: &CoreQueue) {
        if let Some(SessionLink::Core { id, notify_queued, .. }) = &mut self.session
            && !*notify_queued
        {
            *notify_queued = true;
            let id = *id;
            queue.post(move |core| run_core(core, id, Worker::on_core_map_update));
        }
    }
}

/// Whether a map reported something that no flush has taken: what its
/// reports waker sets. Reports that come before the flush they posted runs
/// share it.
#[derive(Clone, Default)]
struct FlushFlag(Arc<AtomicBool>);

impl FlushFlag {
    /// The map `id`'s reports waker: it sets the flag, and posts a flush to
    /// `queue` when the flag was clear. The posted flush does nothing once
    /// another flush took the reports.
    fn waker(&self, queue: &CoreQueue, id: MapId) -> Waker {
        let (flag, queue) = (self.clone(), queue.downgrade());
        Arc::new(move || {
            if !flag.0.swap(true, Ordering::SeqCst)
                && let Some(queue) = queue.upgrade()
            {
                let flag = flag.clone();
                post(&queue, move |core, outbox| {
                    if flag.is_set() {
                        flush(core, id, outbox);
                    }
                });
            }
        })
    }

    fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    fn clear(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Builds the map `id` on the runtime's thread.
pub(crate) fn create(
    core: &mut RuntimeCore,
    id: MapId,
    options: &MapOptions,
    published: Arc<Published>,
    resolver: Resolver<Applied>,
    outbox: &mut Outbox,
) {
    let mut engine_options = options.map.clone();
    engine_options.fallback_font_faces = options.fallback_font_faces.clone();
    engine_options.system_fonts = options.system_fonts;
    engine_options.local_ideographs = options.local_ideographs;
    engine_options.tile_cache_enabled = options.tile_cache_enabled;
    let mut map = match core.context.create_map(engine_options) {
        Ok(map) => map,
        Err(error) => return outbox.resolve(resolver, Err(error)),
    };
    let _ = published.updates.set(map.update_reader());
    let _ = published.frame_clock.set(map.frame_clock());
    let flush_pending = FlushFlag::default();
    map.set_waker(Some(flush_pending.waker(&core.queue, id)));
    published.applied.store(1, Ordering::SeqCst);
    core.maps.insert(
        id,
        MapEntry {
            map,
            published,
            mask: options.event_mask,
            applied: 1,
            held_applied: None,
            held_sampled: None,
            core_notified_update: 0,
            pending_style: None,
            pending_still: None,
            session: None,
            flush_pending,
            camera_commands: HashMap::default(),
            geojson_updates: GeoJsonUpdates::default(),
            repaint: None,
        },
    );
    flush(core, id, outbox);
    if let Some(entry) = core.maps.get(&id) {
        outbox.resolve(resolver, Ok(entry.applied()));
    }
}

/// Runs a command on the map `id`, which must be there: handles what came
/// before it, applies it, publishes the map's state, sends its events, and
/// runs `after` with what `apply` returned. Then it tells the map's render
/// session that the command ran, so `after` can send the session what the
/// session must see first. While a burst holds the map's updates back, it
/// tells the session once they show, so that no frame that waits for the
/// command draws the update before it.
pub(crate) fn apply_command<T>(
    core: &mut RuntimeCore,
    id: MapId,
    sequence: u64,
    outbox: &mut Outbox,
    apply: impl FnOnce(&mut MapEntry, &mut Outbox) -> T,
    after: impl FnOnce(&MapEntry, T, Applied, &mut Outbox),
) {
    // What the runtime's calls change, a flush in the same task takes. What
    // came since then, the map reported: the report posted a flush, or is
    // queued with its waker still on its way.
    if core.maps.get(&id).is_some_and(|entry| entry.flush_pending.is_set() || entry.map.has_reports()) {
        flush(core, id, outbox);
    }
    let Some(entry) = core.maps.get_mut(&id) else { return };
    let value = apply(entry, outbox);
    entry.applied = sequence;
    flush(core, id, outbox);
    let holding = core.holding_updates();
    let queue = core.queue.clone();
    let Some(entry) = core.maps.get_mut(&id) else { return };
    after(entry, value, entry.applied(), outbox);
    if holding {
        entry.held_applied = Some(sequence);
    } else {
        report_applied(entry, sequence, &queue);
    }
}

/// Tells the map's session that the command `sequence` ran, once a frame can
/// show it.
fn report_applied(entry: &mut MapEntry, sequence: u64, queue: &CoreQueue) {
    entry.published.applied.store(sequence, Ordering::SeqCst);
    match &entry.session {
        Some(SessionLink::Caller { queue, awaited, .. }) if sequence >= awaited.load(Ordering::SeqCst) => {
            post_caller(queue, move |worker, turn| worker.map_applied(sequence, turn));
        }
        Some(SessionLink::Core { awaited, .. }) if sequence >= awaited.load(Ordering::SeqCst) => {
            entry.notify_core(queue);
        }
        _ => {}
    }
}

/// Tells the map's session that the map took the frame sample `sample`, once
/// a frame can show it.
fn report_sampled(entry: &mut MapEntry, sample: u64, queue: &CoreQueue) {
    entry.published.sampled.fetch_max(sample, Ordering::SeqCst);
    match &entry.session {
        Some(SessionLink::Caller { queue, .. }) => {
            post_caller(queue, move |worker, turn| worker.map_sampled(sample, turn));
        }
        Some(SessionLink::Core { .. }) => entry.notify_core(queue),
        None => {}
    }
}

/// Tells the map's session what ran while a burst held the map's updates
/// back, now that they show.
pub(crate) fn report_held(entry: &mut MapEntry, queue: &CoreQueue) {
    let applied = entry.held_applied.take();
    let sampled = entry.held_sampled.take();
    if let Some(sequence) = applied {
        report_applied(entry, sequence, queue);
    }
    if let Some(sample) = sampled {
        report_sampled(entry, sample, queue);
    }
    if applied.is_some() {
        entry.notify_core(queue);
    }
}

/// Has the map `id` sample its animations at its frame clock's time for the
/// frame samples that demands asked for.
fn sample_frame(core: &mut RuntimeCore, id: MapId, outbox: &mut Outbox) {
    let Some(entry) = core.maps.get(&id) else { return };
    // A demand from now on asks for another sample.
    entry.published.sample_queued.store(false, Ordering::SeqCst);
    let sample = entry.published.samples_requested.load(Ordering::SeqCst);
    if entry.flush_pending.is_set() || entry.map.has_reports() {
        flush(core, id, outbox);
    }
    let Some(entry) = core.maps.get_mut(&id) else { return };
    entry.map.sample_frame();
    flush(core, id, outbox);
    let holding = core.holding_updates();
    let queue = core.queue.clone();
    let Some(entry) = core.maps.get_mut(&id) else { return };
    if holding {
        entry.held_sampled = Some(sample);
    } else {
        report_sampled(entry, sample, &queue);
    }
}

/// Runs a command on the map `id` and completes with what `finish` makes of
/// its result and the map after it.
pub(crate) fn run_command<T, R: 'static>(
    core: &mut RuntimeCore,
    id: MapId,
    sequence: u64,
    apply: impl FnOnce(&mut MapEntry, &mut Outbox) -> Result<T, Error>,
    finish: impl FnOnce(T, &MapEntry) -> R,
    resolver: Resolver<R>,
    outbox: &mut Outbox,
) {
    if !core.maps.contains_key(&id) {
        return outbox.resolve(resolver, Err(missing_map()));
    }
    apply_command(core, id, sequence, outbox, apply, move |entry, result, _, outbox| {
        outbox.resolve(resolver, result.map(|value| finish(value, entry)));
    });
}

/// Starts a style load on the map `id`. Its completion waits for the load's
/// outcome, which a flush finds among the map's events.
fn load_style(
    core: &mut RuntimeCore,
    id: MapId,
    sequence: u64,
    load: StyleLoad,
    resolver: Resolver<Applied>,
    outbox: &mut Outbox,
) {
    if !core.maps.contains_key(&id) {
        return outbox.resolve(resolver, Err(missing_map()));
    }
    // The flush before the load sends the outcomes of earlier loads to their
    // own completions.
    apply_command(
        core,
        id,
        sequence,
        outbox,
        move |entry, outbox| {
            let from_json = matches!(load, StyleLoad::Json(_));
            if let Some(previous) = entry.pending_style.replace(PendingStyle { resolver, from_json }) {
                outbox.resolve(previous.resolver, Err(Error::cancelled("another style load started")));
            }
            match load {
                StyleLoad::Url(url) => entry.map.set_style_url(&url),
                StyleLoad::Json(json) => {
                    let _ = entry.map.set_style_json(&json);
                }
            }
        },
        |_, (), _, _| {},
    );
}

/// Handles what the map's style and renderer reported, publishes its state
/// if it changed, and sends its events. A flush with nothing to handle and no
/// change to publish costs little, so callers flush whenever they may need
/// to.
pub(crate) fn flush(core: &mut RuntimeCore, id: MapId, outbox: &mut Outbox) {
    flush_inner(core, id, outbox, true);
}

/// Feeds renderer `events` directly into map `id` from a `CoreWorker` turn and
/// flushes in the same turn. When `notify_core` is `false`, the caller handles
/// any resulting update/still change inline.
pub(crate) fn flush_core_events(
    core: &mut RuntimeCore,
    id: MapId,
    events: Vec<RendererEvent>,
    outbox: &mut Outbox,
    notify_core: bool,
) {
    let Some(entry) = core.maps.get_mut(&id) else { return };
    for event in events {
        entry.map.handle_renderer_event(event);
    }
    flush_inner(core, id, outbox, notify_core);
}

fn flush_inner(core: &mut RuntimeCore, id: MapId, outbox: &mut Outbox, notify_core: bool) {
    let holding = core.holding_updates();
    let Some(entry) = core.maps.get_mut(&id) else { return };
    // The flush takes what the map reported so far, and what it reports from
    // now on posts another.
    entry.flush_pending.clear();
    let events = entry.map.drain_events();
    // A held clock moves only when its holder moves it, so the system's
    // clock doesn't repaint the map.
    let repaint_at = entry.map.repaint_at().filter(|_| entry.map.frame_clock().held().is_none());
    if entry.repaint.as_ref().map(|(at, _)| *at) != repaint_at {
        if let Some((_, task)) = entry.repaint.take() {
            core.queue.cancel(task);
        }
        entry.repaint =
            repaint_at.map(|at| (at, post_at(&core.queue, at, move |core, outbox| repaint(core, id, outbox))));
    }
    // The GeoJSON data that waits for sources that left the style, by a
    // command or a style load, is cancelled before anything reports the
    // change.
    crate::style::reconcile(entry, outbox);
    let generation = entry.map.generation();
    // The camera commands that ended report the snapshot that shows them.
    let ends: Vec<_> = entry
        .map
        .drain_command_ends()
        .filter_map(|end| Some((entry.camera_commands.remove(&end.command)?, TransitionEnd { generation, ..end.end })))
        .collect();
    // Each change to the state grows the generation, so a snapshot of the
    // same generation shows the state as it is.
    let mut published = entry.published.state.lock();
    let snapshot = match &*published {
        Some(state) if state.snapshot.generation == generation => state.snapshot.clone(),
        _ => entry.map.snapshot(),
    };
    // The renderer's ground changes the map's conversions, though not
    // always its state.
    *published = Some(PublishedState { snapshot, event_mask: entry.mask, ground: entry.map.ground() });
    drop(published);

    let mut style_outcome = None;
    let from_json = entry.pending_style.as_ref().is_some_and(|pending| pending.from_json);
    for event in &events {
        match event {
            MapEvent::StyleLoaded => style_outcome = Some(Ok(())),
            MapEvent::LoadingFailed(StyleLoadError::Parse(message)) if from_json => {
                style_outcome = Some(Err(Error::invalid_argument(message)));
            }
            MapEvent::LoadingFailed(error) => style_outcome = Some(Err(Error::failed(error.message()))),
            _ => {}
        }
    }
    let style_outcome = style_outcome.map(|outcome| (outcome, entry.pending_style.take(), entry.applied()));
    let still_outcome = match &mut entry.pending_still {
        Some(pending) => pending
            .refused
            .take()
            .or_else(|| entry.map.take_still_image().map(|result| result.map_err(still_image_error))),
        None => None,
    };
    let still = still_outcome.and_then(|outcome| Some((outcome, entry.pending_still.take()?.resolver)));
    // The session demands a frame for the image while it waits, and lets
    // the demand go once it doesn't.
    let still_image = entry.pending_still.as_ref().and(entry.map.pending_still_image());
    let still_changed = entry.published.swap_pending_still_image(still_image) != still_image;
    let update_gen = entry.map.update_generation();
    let update_changed = !holding && update_gen != entry.core_notified_update;
    if update_changed {
        entry.core_notified_update = update_gen;
    }
    match &mut entry.session {
        Some(SessionLink::Core { id, notify_queued, .. }) => {
            if notify_core && (update_changed || still_changed) && !*notify_queued {
                *notify_queued = true;
                let id = *id;
                core.queue.post(move |core| run_core(core, id, Worker::on_core_map_update));
            }
        }
        Some(SessionLink::Caller { queue, .. }) if still_changed => {
            post_caller(queue, Worker::still_image_changed);
        }
        _ => {}
    }

    let mask = entry.mask;
    let events: Vec<RuntimeEvent> = events
        .into_iter()
        .map(RuntimeEventKind::Map)
        .filter(|kind| mask.contains(kind.event_type()))
        .map(|kind| RuntimeEvent { source: EventSource::Map { id, generation }, kind })
        .collect();
    core.send_events(events, outbox);
    for (resolver, end) in ends {
        outbox.resolve(resolver, Ok(end));
    }

    if let Some((outcome, Some(pending), applied)) = style_outcome {
        outbox.resolve(pending.resolver, outcome.map(|()| applied));
    }
    if let Some((outcome, resolver)) = still {
        outbox.resolve(resolver, outcome);
    }
}

/// Draws the map `id` once its last frame's time to change came.
fn repaint(core: &mut RuntimeCore, id: MapId, outbox: &mut Outbox) {
    let Some(entry) = core.maps.get_mut(&id) else { return };
    entry.repaint = None;
    // A timer set before the clock was held doesn't move the held map.
    if entry.map.repaint_at().is_some() && entry.map.frame_clock().held().is_none() {
        entry.map.trigger_repaint();
    }
    flush(core, id, outbox);
}

/// Lets go of the map `id`, after sending the events it still had.
fn remove(core: &mut RuntimeCore, id: MapId, done: Option<Resolver<()>>, outbox: &mut Outbox) {
    flush(core, id, outbox);
    if let Some(mut entry) = core.maps.remove(&id) {
        if let Some((_, task)) = entry.repaint.take() {
            core.queue.cancel(task);
        }
        entry.map.set_waker(None);
        // The handles, which may outlive the map, keep no ground or
        // registered projection alive.
        if let Some(state) = &mut *entry.published.state.lock() {
            state.ground = None;
            state.snapshot.view.projection = ViewProjection::BuiltIn(ProjectionDefinition::default());
        }
        if let Some(pending) = entry.pending_style.take() {
            outbox.resolve(pending.resolver, Err(Error::cancelled("the map was released")));
        }
        if let Some(pending) = entry.pending_still.take() {
            outbox.resolve(pending.resolver, Err(Error::cancelled("the map was released")));
        }
        crate::style::release(&mut entry, outbox);
        // The map's camera changes end as closed as it drops, with no
        // snapshot to show them.
        entry.map.close_camera();
        for end in entry.map.drain_command_ends() {
            if let Some(resolver) = entry.camera_commands.remove(&end.command) {
                outbox.resolve(resolver, Ok(end.end));
            }
        }
    }
    if let Some(done) = done {
        outbox.resolve(done, Ok(()));
    }
}
