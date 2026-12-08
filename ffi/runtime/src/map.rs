//! A handle to a map that lives on its runtime's thread.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(not(target_family = "wasm"))]
use std::sync::{Arc, OnceLock, Weak};
#[cfg(target_family = "wasm")]
use std::sync::{Arc, Weak};

use mln_engine::camera::{
    BoundOptions, Camera, CameraCommandId, CameraDelta, CameraFitOptions, CameraOptions, CameraUpdate, Elevation,
    FrameClock, FreeCameraOptions, LogicalExtent, MapProjection, MapView, ProjectionMode, TransitionEnd,
    TransitionOutcome, ViewProjection,
};
use mln_engine::exec::event_queue::Waker;
use mln_engine::exec::pool::Pool;
#[cfg(not(target_family = "wasm"))]
use mln_engine::exec::queue::TimedTask;
use mln_engine::exec::sync::{Mutex, MutexGuard};
use mln_engine::map::{MapEvent, MapMode, MapSnapshot};
use mln_engine::text::GlyphCache;
use mln_engine::text::font_face_engine::FontFaceEngine;
use mln_engine::text::local_fonts::LocalGlyphs;
use mln_engine::{Registry, RendererEvents, UpdateReader};
use mln_style::Edit;
#[cfg(target_family = "wasm")]
use mln_style::collections::VecMap as CameraCommandMap;
use mln_style::error::{Error, ErrorKind};
use mln_style::geo::LatLngBounds;
#[cfg(not(target_family = "wasm"))]
use mln_style::hash::HashMap as CameraCommandMap;
use mln_style::size::Size;
use mln_style::time::Instant;
use mln_style::types::ProjectionDefinition;

use crate::camera::{self, CameraFitArea, CameraFitUpdate, TileOptions, ViewportOptions};
use crate::completion::{BoxedValue, Completion, CompletionInner, Resolver, box_result};
#[cfg(not(target_family = "wasm"))]
use crate::completion::{Home, ResolverInner};
use crate::event::{EventMask, EventSource, RuntimeEvent, RuntimeEventKind};
#[cfg(not(target_family = "wasm"))]
use crate::feature_state::SelectorKey;
use crate::feature_state::{FeatureState, FeatureStateSelector};
#[cfg(target_family = "wasm")]
use crate::render::Wake;
use crate::render::{Abandoner, AttachOptions, RenderSession, RenderTarget, SessionId, SessionShared};
#[cfg(not(target_family = "wasm"))]
use crate::render::{ResizeKind, ResizeLanding, SessionQueue, WorkId, WorkerTask, worker_post};
#[cfg(not(target_family = "wasm"))]
use crate::runtime::{CoreQueue, RuntimeTask, post_task, post_task_at};
use crate::runtime::{Outbox, Runtime, RuntimeCore, RuntimeShared};
use crate::style::GeoJsonUpdates;
#[cfg(not(target_family = "wasm"))]
use crate::style::{StyleOp, execute_style_op};

/// The ID of a map, unique within its runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MapId(pub u64);

#[cfg(target_family = "wasm")]
type MapEntryOp<'a> = dyn FnMut(&mut MapEntry, &mut Outbox) -> Result<Option<BoxedValue>, Error> + 'a;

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
    /// The language the map shapes text from font files in, a BCP 47 tag
    /// such as "sr" or "zh-Hant" (`Renderer::set_text_language`): `None`, the
    /// default, for the fonts' default forms.
    pub text_language: Option<String>,
    /// Whether the map's render sessions keep tiles in memory after they
    /// leave the view, so they show again without loading. On by default.
    pub tile_cache_enabled: bool,
}

impl Default for MapOptions {
    fn default() -> Self {
        MapOptions {
            map: mln_engine::map::MapOptions::default(),
            event_mask: EventMask::default(),
            fallback_font_faces: None,
            system_fonts: true,
            local_ideographs: true,
            text_language: None,
            tile_cache_enabled: true,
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

/// Moves `map`'s camera to the one that fits `area`.
fn fit(
    map: &mut mln_engine::map::Map,
    area: &CameraFitArea,
    update: &CameraFitUpdate,
) -> Result<CameraCommandId, Error> {
    let CameraFitUpdate { mode, fit, animation } = *update;
    let mut camera = camera::camera_for(map, area, &fit)?;
    // A fit leaves running changes of the fields it keeps alone, but carries
    // on a change of the padding that its center stops.
    if fit.padding.is_none() && !map.center_stops_padding() {
        camera.padding = None;
    }
    if fit.bearing.is_none() {
        camera.bearing = None;
    }
    if fit.pitch.is_none() {
        camera.pitch = None;
    }
    Ok(map.update_camera(&CameraUpdate { mode, camera, animation, ..CameraUpdate::default() }))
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
    #[cfg(not(target_family = "wasm"))]
    updates: OnceLock<UpdateReader>,
    #[cfg(target_family = "wasm")]
    updates: crate::web::WasmOnceCell<UpdateReader>,
    /// The sequence number of the last command that ran and whose changes a
    /// frame can show.
    applied: AtomicU64,
    /// The map's frame clock, once the map is built: each frame demand sets
    /// it, unless it is held.
    #[cfg(not(target_family = "wasm"))]
    frame_clock: OnceLock<FrameClock>,
    #[cfg(target_family = "wasm")]
    frame_clock: crate::web::WasmOnceCell<FrameClock>,
    /// The frame samples that demands asked for, numbered from 1, and the
    /// last that the map took and a frame can show.
    #[cfg(not(target_family = "wasm"))]
    samples_requested: AtomicU64,
    #[cfg(not(target_family = "wasm"))]
    sampled: AtomicU64,
    /// Whether a sample is on its way to the runtime's thread, which takes
    /// the demands that ask meanwhile.
    #[cfg(not(target_family = "wasm"))]
    sample_queued: AtomicBool,
    event_mask: AtomicU64,
    /// The still image that waits for a frame, as the
    /// `still_image_request_id` of the updates that ask for it, or 0.
    still_image: AtomicU64,
}

/// The map's state as of a flush.
struct PublishedState {
    snapshot: MapSnapshot,
    /// The ground the map draws (`mln_engine::map::Map::ground`).
    ground: Option<Arc<dyn Elevation>>,
}

impl Published {
    /// The sequence number of the last command that ran and whose changes a
    /// frame can show.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn applied(&self) -> u64 {
        self.applied.load(Ordering::SeqCst)
    }

    /// The last frame sample that the map took and a frame can show.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn sampled(&self) -> u64 {
        self.sampled.load(Ordering::SeqCst)
    }

    /// Whether a camera command was still animating as of the map's last
    /// published state.
    pub(crate) fn animating(&self) -> bool {
        self.state.lock().as_ref().is_some_and(|state| state.snapshot.transition_in_progress)
    }

    /// The still image that waits for a frame, as the
    /// `still_image_request_id` of the updates that ask for it, or 0 when
    /// none waits.
    pub(crate) fn pending_still_image(&self) -> u64 {
        self.still_image.load(Ordering::SeqCst)
    }

    pub(crate) fn new(event_mask: EventMask) -> Self {
        Published {
            state: Mutex::new(None),
            #[cfg(not(target_family = "wasm"))]
            updates: OnceLock::new(),
            #[cfg(target_family = "wasm")]
            updates: crate::web::WasmOnceCell::new(),
            applied: AtomicU64::new(0),
            #[cfg(not(target_family = "wasm"))]
            frame_clock: OnceLock::new(),
            #[cfg(target_family = "wasm")]
            frame_clock: crate::web::WasmOnceCell::new(),
            #[cfg(not(target_family = "wasm"))]
            samples_requested: AtomicU64::new(0),
            #[cfg(not(target_family = "wasm"))]
            sampled: AtomicU64::new(0),
            #[cfg(not(target_family = "wasm"))]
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
    /// until a session's resize sends another.
    scale_factor: AtomicU64,
    tile_cache_enabled: bool,
    system_fonts: bool,
    local_ideographs: bool,
    text_language: Option<Arc<str>>,
    /// The render session attached to the map, from its attach until its
    /// detach completes.
    session: Mutex<Option<SessionClaim>>,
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
            session: Mutex::new(None),
            sent: Mutex::new(1),
            released: AtomicBool::new(false),
            removed: AtomicBool::new(false),
            published,
        }
    }

    /// A completion that the runtime's thread resolves, or with
    /// `discard`, one whose result is discarded, as
    /// [`Completion::discarded`] makes it.
    #[cfg_attr(target_family = "wasm", expect(clippy::unused_self, reason = "reads runtime thread on native"))]
    pub(crate) fn completion<R: Send + 'static>(&self, discard: Option<fn(Error)>) -> (Completion<R>, Resolver<R>) {
        match discard {
            Some(on_failure) => Completion::discarded(on_failure),
            #[cfg(not(target_family = "wasm"))]
            None => self.runtime.completion(),
            #[cfg(target_family = "wasm")]
            None => Completion::pending(),
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn completion_inner(&self, discard: Option<fn(Error)>) -> (CompletionInner, ResolverInner) {
        match discard {
            Some(on_failure) => CompletionInner::discarded(on_failure),
            None => CompletionInner::at(Home::Thread(self.runtime.thread())),
        }
    }

    pub(crate) fn reserve_send(&self) -> Result<(MutexGuard<'_, u64>, MapId, u64), Error> {
        let mut sent = self.sent.lock();
        if self.released.load(Ordering::SeqCst) {
            return Err(released());
        }
        self.runtime.check_running()?;
        *sent += 1;
        let sequence = *sent;
        Ok((sent, self.id, sequence))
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
        #[cfg(not(target_family = "wasm"))]
        self.runtime.post_task(RuntimeTask::MapRemove { id: self.id, done });
        #[cfg(target_family = "wasm")]
        {
            let mut done = done;
            let id = self.id;
            let ran = self.runtime.with_core_dyn(&mut |core, outbox| remove(core, id, done.take(), outbox));
            if !ran && let Some(done) = done {
                done.resolve(Ok(()));
            }
        }
        self.runtime.map_released();
    }
}

impl Drop for MapShared {
    fn drop(&mut self) {
        let _ = self.close();
        let deferred = self.session.get_mut().take().and_then(|claim| claim.removal);
        self.remove(deferred);
    }
}

/// A handle to a map, which lives on its runtime's thread.
///
/// Each command takes the next sequence number when it is sent and runs on
/// the runtime's thread after every command sent before it, to this map,
/// another map or the runtime. It returns a [`Completion`] of its result, or
/// an error when it can't be sent, and then never completes. A command sent
/// before the map is built waits for it. `Clone` is another handle to the
/// same map, and any thread may use one.
///
/// The map lives until [`release`](Self::release) or until its last handle
/// drops. A command on a released map fails with
/// [`ErrorKind::InvalidState`](mln_style::error::ErrorKind).
#[derive(Clone)]
pub struct Map {
    pub(crate) shared: Arc<MapShared>,
    /// Where the failures of the handle's commands go when it discards
    /// their results.
    discard: Option<fn(Error)>,
}

impl std::fmt::Debug for Map {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Map").field("id", &self.shared.id).field("discards_results", &self.discard.is_some()).finish()
    }
}

impl PartialEq for Map {
    fn eq(&self, other: &Map) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }
}

impl Eq for Map {}

fn released() -> Error {
    crate::rt_err!(InvalidState, "the map was released")
}

pub(crate) fn style_not_loaded() -> Error {
    crate::rt_err!(InvalidState, "style is not loaded")
}

/// The error of a command whose map failed to be built, or was released
/// while the command was on its way.
pub(crate) fn missing_map() -> Error {
    crate::rt_err!(InvalidState, "the map failed to be built or was released")
}

/// Delivers [`WorkerTask::Bound`] to a render session, or `Cancelled` if the
/// runtime stops before the bind command runs.
#[cfg(not(target_family = "wasm"))]
struct BindReply(Option<SessionQueue>);

#[cfg(not(target_family = "wasm"))]
impl BindReply {
    fn new(queue: SessionQueue) -> Self {
        BindReply(Some(queue))
    }

    fn send(mut self, result: Result<(u64, UpdateReader, RendererEvents, Arc<Published>), Error>) {
        if let Some(queue) = self.0.take() {
            worker_post(&queue, WorkerTask::Bound(result));
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for BindReply {
    fn drop(&mut self) {
        if let Some(queue) = self.0.take() {
            let error = crate::rt_err!(Cancelled, "the runtime stopped before the command ran");
            worker_post(&queue, WorkerTask::Bound(Err(error)));
        }
    }
}

/// Payload for [`RuntimeTask::MapBindSession`].
#[cfg(not(target_family = "wasm"))]
pub(crate) struct BindSessionTask {
    map_id: MapId,
    sequence: u64,
    id: SessionId,
    queue: SessionQueue,
    awaited: Arc<AtomicU64>,
    size: Size,
    reply: BindReply,
}

/// Posts [`WorkerTask::Finish`] on drop, whether the unbind ran on the
/// runtime's thread, the runtime shut down first, or a panic dropped the task.
#[cfg(not(target_family = "wasm"))]
pub(crate) struct FinishGuard(SessionQueue);

#[cfg(not(target_family = "wasm"))]
impl Drop for FinishGuard {
    fn drop(&mut self) {
        worker_post(&self.0, WorkerTask::Finish);
    }
}

/// Delivers [`WorkerTask::ResizeResult`] to a render session, or `Cancelled`
/// if the runtime stops before the resize command runs.
#[cfg(not(target_family = "wasm"))]
struct ResizeReply(Option<ResizeReplyInner>);

#[cfg(not(target_family = "wasm"))]
struct ResizeReplyInner {
    queue: SessionQueue,
    work: WorkId,
    size: Size,
    scale_factor: f64,
    kind: ResizeKind,
    landing: ResizeLanding,
}

#[cfg(not(target_family = "wasm"))]
impl ResizeReply {
    fn send(mut self, result: Result<Applied, Error>) {
        if let Some(inner) = self.0.take() {
            worker_post(
                &inner.queue,
                WorkerTask::ResizeResult {
                    work: inner.work,
                    size: inner.size,
                    scale_factor: inner.scale_factor,
                    result,
                    kind: inner.kind,
                    landing: inner.landing,
                },
            );
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for ResizeReply {
    fn drop(&mut self) {
        if let Some(inner) = self.0.take() {
            let error = crate::rt_err!(Cancelled, "the runtime stopped before the command ran");
            worker_post(
                &inner.queue,
                WorkerTask::ResizeResult {
                    work: inner.work,
                    size: inner.size,
                    scale_factor: inner.scale_factor,
                    result: Err(error),
                    kind: inner.kind,
                    landing: inner.landing,
                },
            );
        }
    }
}

/// Payload for [`RuntimeTask::MapResizeForSession`].
#[cfg(not(target_family = "wasm"))]
pub(crate) struct ResizeForSessionTask {
    map_id: MapId,
    sequence: u64,
    size: Size,
    scale_factor: f64,
    reply: ResizeReply,
}

/// All commands and queries dispatched to a map on the runtime's thread.
#[cfg(not(target_family = "wasm"))]
pub(crate) enum MapOp {
    WithCore(Box<dyn FnOnce(&mut mln_engine::map::Map) -> BoxedValue + Send>),
    Resize { size: Size, scale_factor: f64 },
    RequestRepaint,
    BeginCommandGroup,
    EndCommandGroup,
    SetEventMask(EventMask),
    RequestStillImage,
    SetFeatureState(Box<(SelectorKey, FeatureState)>),
    FeatureState(Box<SelectorKey>),
    RemoveFeatureState(Box<SelectorKey>),
    LoadStyle(StyleLoad),
    LoadedStyleJson,
    StyleUrl,
    AddStyleSourceJson { source_id: String, json: String },
    RemoveStyleSource(String),
    AddStyleLayerJson { json: String, before_layer_id: Option<String> },
    AddStyleLayer { layer: Box<mln_style::layer::Layer>, before_layer_id: Option<String> },
    RemoveStyleLayer(String),
    StyleLayerJson(String),
    SetStyleLayerProperty { layer_id: String, name: String, json: String },
    StyleLayerProperty { layer_id: String, name: String },
    SetStyleRootProperty { name: String, json: String },
    StyleRootProperty(String),
    UpdateCamera { update: Box<CameraUpdate>, end: Option<Resolver<TransitionEnd>> },
    ApplyCameraDelta { delta: Box<CameraDelta>, end: Option<Resolver<TransitionEnd>> },
    CameraFor { area: CameraFitArea, options: Box<CameraFitOptions> },
    FitCamera { area: CameraFitArea, update: Box<CameraFitUpdate>, end: Option<Resolver<TransitionEnd>> },
    CancelCameraTransitions,
    CancelCameraTransitionsWithId(u64),
    Camera,
    LatLngBoundsForCamera(Box<CameraOptions>),
    SetBounds(Box<BoundOptions>),
    SetFreeCameraOptions(Box<FreeCameraOptions>),
    SetViewportOptions(Box<ViewportOptions>),
    SetTileOptions(Box<TileOptions>),
    SetProjectionMode(ProjectionMode),
    DumpDebugLogs,
    Style(StyleOp),
}

/// How [`execute_op`] resolves the command's completion after flushing.
#[cfg(not(target_family = "wasm"))]
pub(crate) enum OpOutcome {
    Applied(Result<(), Error>),
    CameraQuery,
    Value(Result<BoxedValue, Error>),
    Deferred(Option<Resolver<Applied>>),
}

impl Map {
    pub(crate) fn new(shared: MapShared) -> Self {
        Map { shared: Arc::new(shared), discard: None }
    }

    /// A handle to the same map whose commands discard their results, for a
    /// caller that doesn't need them: each command's completion acts as one
    /// whose result was taken, and costs no allocation, and a failure,
    /// cancellations included, goes to `on_failure` on the runtime's thread.
    #[must_use]
    pub fn discarding_results(&self, on_failure: fn(Error)) -> Map {
        Map { shared: Arc::clone(&self.shared), discard: Some(on_failure) }
    }

    /// Numbers `op` and posts it to the runtime's thread.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn send_op(&self, op: MapOp) -> Result<CompletionInner, Error> {
        let (_sent, id, sequence) = self.shared.reserve_send()?;
        let (completion, resolver) = self.shared.completion_inner(self.discard);
        self.shared.runtime.post_task(RuntimeTask::MapOp { id, sequence, op: Box::new(op), resolver });
        Ok(completion)
    }

    /// Numbers an [`Applied`] command and posts it to the runtime's thread.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn send_applied(&self, op: MapOp) -> Result<Completion<Applied>, Error> {
        self.send_op(op).map(Completion::from_inner)
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    pub(crate) fn finish_ready_inner(&self, result: Result<BoxedValue, Error>) -> CompletionInner {
        match self.discard {
            Some(on_failure) => {
                if let Err(error) = result {
                    on_failure(error);
                }
                CompletionInner::discarded_ready()
            }
            None => CompletionInner::ready(result),
        }
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    fn run_entry_dyn(&self, op: &mut dyn FnMut(&mut MapEntry, &mut Outbox)) -> Result<Option<Applied>, Error> {
        let (_sent, id, sequence) = self.shared.reserve_send()?;
        let mut applied = None;
        self.shared.runtime.with_core_dyn(&mut |core, outbox| {
            let Some(entry) = begin_command(core, id, outbox) else { return };
            op(entry, outbox);
            if let Some(entry) = core.maps.get_mut(&id) {
                entry.applied = sequence;
                entry.published.applied.store(sequence, Ordering::SeqCst);
            }
            flush(core, id, outbox);
            applied = core.maps.get(&id).map(MapEntry::applied);
        });
        Ok(applied)
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    fn run_deferred_entry<T: Send + 'static>(
        &self,
        op: &mut dyn FnMut(&mut MapEntry, &mut Outbox, Resolver<T>),
    ) -> Result<Completion<T>, Error> {
        let (completion, resolver) = self.shared.completion(self.discard);
        let mut resolver = Some(resolver);
        let applied = self.run_entry_dyn(&mut |entry, outbox| {
            if let Some(resolver) = resolver.take() {
                op(entry, outbox, resolver);
            }
        })?;
        if applied.is_none()
            && let Some(resolver) = resolver.take()
        {
            resolver.resolve(Err(missing_map()));
        }
        Ok(completion)
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    fn run_on_entry(&self, op: &mut MapEntryOp<'_>) -> Result<CompletionInner, Error> {
        let mut outcome: Result<Option<BoxedValue>, Error> = Ok(None);
        let applied = self.run_entry_dyn(&mut |entry, outbox| {
            outcome = op(entry, outbox);
        })?;
        let result: Result<BoxedValue, Error> = match (applied, outcome) {
            (Some(applied), Ok(None)) => Ok(Box::new(applied)),
            (Some(_), Ok(Some(value))) => Ok(value),
            (Some(_), Err(error)) => Err(error),
            (None, _) => Err(missing_map()),
        };
        Ok(self.finish_ready_inner(result))
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    pub(crate) fn run_applied_dyn(
        &self,
        op: &mut dyn FnMut(&mut MapEntry, &mut Outbox) -> Result<(), Error>,
    ) -> Result<Completion<Applied>, Error> {
        self.run_on_entry(&mut |entry, outbox| op(entry, outbox).map(|()| None)).map(Completion::from_inner)
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    pub(crate) fn run_applied_fn(
        &self,
        op: fn(&mut MapEntry) -> Result<(), Error>,
    ) -> Result<Completion<Applied>, Error> {
        self.run_on_entry(&mut |entry, _| op(entry).map(|()| None)).map(Completion::from_inner)
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn run_applied(
        &self,
        mut op: impl FnMut(&mut MapEntry, &mut Outbox) -> Result<(), Error>,
    ) -> Result<Completion<Applied>, Error> {
        self.run_applied_dyn(&mut op)
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    pub(crate) fn run_query_dyn(
        &self,
        op: &mut dyn FnMut(&mut MapEntry) -> Result<BoxedValue, Error>,
    ) -> Result<CompletionInner, Error> {
        self.run_on_entry(&mut |entry, _| op(entry).map(Some))
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    pub(crate) fn run_query_fn(
        &self,
        op: fn(&mut MapEntry) -> Result<BoxedValue, Error>,
    ) -> Result<CompletionInner, Error> {
        self.run_on_entry(&mut |entry, _| op(entry).map(Some))
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn run_query<R: Send + 'static>(
        &self,
        mut op: impl FnMut(&mut MapEntry) -> Result<R, Error>,
    ) -> Result<Completion<R>, Error> {
        self.run_query_dyn(&mut |entry| box_result(op(entry))).map(Completion::from_inner)
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    pub(crate) fn run_style_edit(&self, loaded_only: bool, edit: Edit) -> Result<Completion<Applied>, Error> {
        let mut edit = Some(edit);
        self.run_applied_dyn(&mut |entry, _| match edit.take() {
            Some(edit) => {
                if !loaded_only && !entry.core.style_document_loaded() {
                    return Err(style_not_loaded());
                }
                apply_style_edit(&mut entry.core, loaded_only, edit)
            }
            None => Ok(()),
        })
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    pub(crate) fn run_loaded_style_dyn(
        &self,
        op: &mut dyn FnMut(&mut mln_style::Style) -> Result<(), Error>,
    ) -> Result<Completion<Applied>, Error> {
        self.run_applied_dyn(&mut |entry, _| edit_loaded_style_dyn(&mut entry.core, op))
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn discard_handler(&self) -> Option<fn(Error)> {
        self.discard
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn runtime_shared(&self) -> &Arc<RuntimeShared> {
        &self.shared.runtime
    }

    #[must_use]
    pub fn id(&self) -> MapId {
        self.shared.id
    }

    /// When the map renders, as its options set it.
    #[must_use]
    pub fn mode(&self) -> MapMode {
        self.shared.mode
    }

    /// The runtime that the map lives on.
    #[must_use]
    pub fn runtime(&self) -> Runtime {
        Runtime { shared: Arc::clone(&self.shared.runtime) }
    }

    /// The sequence number of the last command sent to the map.
    #[must_use]
    pub fn sent_sequence(&self) -> u64 {
        *self.shared.sent.lock()
    }

    /// The sequence number of the last command that ran. While the
    /// runtime's thread runs several queued commands as one burst, they
    /// count once the frame that shows them all can.
    #[must_use]
    pub fn applied_sequence(&self) -> u64 {
        self.shared.published.applied.load(Ordering::SeqCst)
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
        let mut snapshot = self.published(|state| state.snapshot.clone())?;
        // The map publishes an update, which the renderer may draw at once,
        // before it copies the snapshot: count the updates as they are now, so
        // a frame never shows a later update than the snapshot.
        if let Some(updates) = self.shared.published.updates.get() {
            snapshot.update_generation = updates.generation();
        }
        Ok(snapshot)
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
        if self.shared.released.load(Ordering::SeqCst) {
            return Err(released());
        }
        self.shared
            .published
            .state
            .lock()
            .as_ref()
            .map(read)
            .ok_or_else(|| crate::rt_err!(InvalidState, "the map isn't built"))
    }

    /// The events that the map reports, as of the last command that ran.
    #[must_use]
    pub fn event_mask(&self) -> EventMask {
        EventMask::from_bits(self.shared.published.event_mask.load(Ordering::SeqCst)).unwrap_or_default()
    }

    /// Runs `f` on the map itself, on the runtime's thread, in its place
    /// among the map's commands. It sees the effects of the commands sent
    /// before it. The map handles what `f` changed, and reports its events,
    /// before the completion.
    pub fn with_core<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut mln_engine::map::Map) -> R + Send + 'static,
    ) -> Result<Completion<R>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::WithCore(Box::new(move |map| Box::new(f(map))))).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            let mut f = Some(f);
            self.run_query(move |entry| match f.take() {
                Some(f) => Ok(f(&mut entry.core)),
                None => Err(missing_map()),
            })
        }
    }

    /// Releases the map. The completion reports when the runtime has let go
    /// of it. A render session that was released, but hasn't let go of the
    /// map yet, is abandoned, as
    /// [`RenderSession::abandon`](crate::RenderSession::abandon) does: a
    /// caller-driven one that the host stopped servicing would otherwise
    /// hold the map for good.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when the
    /// map was released already, or while a render session that wasn't
    /// released is attached to it.
    pub fn release(&self) -> Result<Completion<()>, Error> {
        self.release_with(false)
    }

    /// Releases the map whatever its state, as dropping its last handle
    /// does, and lets the runtime finish in the background: the completion
    /// reports when the runtime has let go of it, and may be dropped. Every
    /// command fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind)
    /// from now on. A render session that is attached and wasn't released
    /// keeps drawing the map's last update, and the runtime lets go of the
    /// map once the session detaches or is abandoned. A released one is
    /// abandoned, as [`release`](Self::release) does.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when the
    /// map was released already.
    pub fn dispose(&self) -> Result<Completion<()>, Error> {
        self.release_with(true)
    }

    fn release_with(&self, in_any_state: bool) -> Result<Completion<()>, Error> {
        let (completion, resolver) = self.shared.completion(self.discard);
        let claimed = {
            let mut claim = self.shared.session.lock();
            match claim.as_mut() {
                None => None,
                Some(held) => match held.session.upgrade() {
                    // Abandoned now, or ended already and about to let go.
                    Some(session) if session.is_released() => Some((held.id, Some(session))),
                    // The session lets go of the map when it ends, and the
                    // map is removed then.
                    Some(_) if in_any_state => {
                        self.shared.close()?;
                        held.removal = Some(resolver);
                        return Ok(completion);
                    }
                    Some(_) => return Err(crate::rt_err!(InvalidState, "map still has an attached render session")),
                    // The session is gone without letting go of the map.
                    None => Some((held.id, None)),
                },
            }
        };
        if let Some((id, session)) = claimed {
            if let Some(session) = session {
                let _ = session.abandon(Abandoner::Library);
            }
            self.release_session_claim(id);
        }
        self.shared.release(Some(resolver))?;
        Ok(completion)
    }

    // MARK: - Map

    /// Sets the map's size and scale factor. The map keeps its tiles, and a
    /// resize to the extent the map has changes nothing, so it renders
    /// nothing. Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind)
    /// while a render session is attached, since the session sizes the map
    /// to its target: resize the session instead. Fails with
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for an empty size,
    /// or a scale factor that isn't finite and positive.
    pub fn resize(&self, extent: LogicalExtent) -> Result<Completion<Applied>, Error> {
        let LogicalExtent { size, scale_factor } = extent;
        if self.shared.session.lock().is_some() {
            return Err(crate::rt_err!(InvalidState, "the map has a render session: resize the session instead"));
        }
        if size.is_empty() {
            return Err(crate::rt_err!(InvalidArgument, "logical size dimensions must be positive"));
        }
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return Err(crate::rt_err!(InvalidArgument, "scale factor {scale_factor} isn't finite and positive"));
        }
        // The scale factor that a session attached later renders at.
        self.shared.scale_factor.store(scale_factor.to_bits(), Ordering::SeqCst);
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::Resize { size, scale_factor })
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                if entry.core.snapshot().view.extent.size != size {
                    entry.core.set_size(size)?;
                }
                entry.core.set_pixel_ratio(scale_factor as f32)
            })
        }
    }

    /// Renders a new frame of a continuous map, even when nothing changed.
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) for a
    /// static or tile map, which renders only still images.
    pub fn request_repaint(&self) -> Result<Completion<Applied>, Error> {
        if self.shared.mode != MapMode::Continuous {
            return Err(crate::rt_err!(InvalidState, "map is not in continuous mode"));
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::RequestRepaint)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied_fn(|entry| {
                entry.core.trigger_repaint();
                Ok(())
            })
        }
    }

    /// Holds the map's changes back from rendering until the matching
    /// [`end_command_group`](Self::end_command_group), so that they show in
    /// the same frame. Groups nest, and the changes show when the outermost
    /// group ends.
    pub fn begin_command_group(&self) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::BeginCommandGroup)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied_fn(|entry| {
                entry.core.begin_command_group();
                Ok(())
            })
        }
    }

    /// Ends the group that [`begin_command_group`](Self::begin_command_group)
    /// began. Completes with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind)
    /// when no group is open.
    pub fn end_command_group(&self) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::EndCommandGroup)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied_fn(|entry| entry.core.end_command_group())
        }
    }

    /// Begins a command group that ends when the guard drops, or with
    /// [`CommandGroup::end`].
    pub fn command_group(&self) -> Result<CommandGroup, Error> {
        drop(self.begin_command_group()?);
        Ok(CommandGroup { map: Some(self.clone()) })
    }

    /// Selects the events that the map reports.
    pub fn set_event_mask(&self, mask: EventMask) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::SetEventMask(mask))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                if entry.mask != mask {
                    entry.mask = mask;
                    entry.published.event_mask.store(mask.bits(), Ordering::SeqCst);
                    entry.core.record_change();
                }
                Ok(())
            })
        }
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
    /// target, a [`Surface::wgpu`](crate::Surface::wgpu) without the
    /// host's device, or a Win32 window with a pixel format of its own that
    /// OpenGL would present to. The completion fails as
    /// [`Device::new`](crate::Device::new) does when the
    /// session has to create its device and can't, with
    /// [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) when the window or
    /// surface had no area to present to by then, with
    /// [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) when no GPU can present
    /// to a window, and with [`ErrorKind::Failed`](mln_style::error::ErrorKind) when
    /// the window has no surface to give.
    pub fn attach(
        &self,
        target: RenderTarget,
        options: AttachOptions,
    ) -> Result<(RenderSession, Completion<()>), Error> {
        crate::render::attach(self, target, options, |session, attached| (session.clone(), attached))
    }

    /// Attaches a render session as [`attach`](Self::attach) does, and calls
    /// `then` with it and the attach's completion before the session's
    /// thread may deliver the attach's result. A callback that `then`
    /// attaches with [`Completion::on_complete`] runs where the session
    /// delivers it: on the session's thread, inside its driver call, even
    /// when the session attaches before `then` runs. One attached after
    /// `attach` returned would run at once on this thread instead.
    ///
    /// `then` keeps the session with a clone of it: the session is released
    /// once its last handle drops. Fails as `attach` does, before `then`
    /// runs.
    pub fn attach_then<R>(
        &self,
        target: RenderTarget,
        options: AttachOptions,
        then: impl FnOnce(&RenderSession, Completion<()>) -> R,
    ) -> Result<R, Error> {
        crate::render::attach(self, target, options, then)
    }

    /// Renders a still image of a static or tile map, once every resource
    /// that it needs has loaded. The map's render session draws it, and
    /// [`RenderSession::read_texture`] reads its pixels once the completion
    /// reports success.
    ///
    /// While the image waits, the session has a demand of its own for it,
    /// whose [`FrameResult`](crate::FrameResult) has the origin
    /// [`DemandOrigin::StillImage`](crate::DemandOrigin::StillImage). The demand
    /// waits for the map to load what the image needs, and parks while a
    /// borrowed ring has no texture to render into. It finishes with the
    /// image's frame, which completes the image once its result is queued:
    /// a frame of the host's demands completes none. The host's demands
    /// neither replace it nor are replaced by it. When the session ends its
    /// demands, by a barrier, a target's release or a detach, the demand
    /// ends too, and the image waits for the next one: once the barrier ran,
    /// the target came back, or the next session attached.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) for a
    /// continuous map. Completes with
    /// [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) while another image
    /// is on its way or a command group is open,
    /// [`ErrorKind::Failed`](mln_style::error::ErrorKind) when the
    /// style or a resource that the image needs fails to load, and
    /// [`ErrorKind::Cancelled`](mln_style::error::ErrorKind) when the map is released
    /// first.
    pub fn request_still_image(&self) -> Result<Completion<()>, Error> {
        if self.shared.mode == MapMode::Continuous {
            return Err(crate::rt_err!(InvalidState, "the map is not in static or tile mode"));
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::RequestStillImage).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_deferred_entry(&mut |entry, outbox, resolver| {
                if entry.pending_still.is_some() {
                    outbox.resolve(
                        resolver,
                        Err(crate::rt_err!(InvalidState, "the map is rendering a still image already")),
                    );
                } else if entry.core.command_group_depth() > 0 {
                    outbox.resolve(
                        resolver,
                        Err(crate::rt_err!(InvalidState, "a still image can't render while a command group is open")),
                    );
                } else {
                    let refused = entry.core.render_still().err().map(|error| Err(still_image_error(error)));
                    entry.pending_still = Some(PendingStill { resolver, refused });
                }
            })
        }
    }

    /// Whether the map was released or disposed.
    pub(crate) fn is_released(&self) -> bool {
        self.shared.released.load(Ordering::SeqCst)
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn runtime_thread(&self) -> std::thread::ThreadId {
        self.shared.runtime.thread()
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn detached_sessions(&self) -> crate::runtime::DetachedSessions {
        self.shared.runtime.detached_sessions()
    }

    /// The map's scale factor: device pixels per logical pixel. It is the
    /// pixel ratio of the map's options until a render session's
    /// [`resize`](crate::RenderSession::resize) sets another, and the map's
    /// next session renders at it.
    #[must_use]
    pub fn scale_factor(&self) -> f64 {
        f64::from_bits(self.shared.scale_factor.load(Ordering::SeqCst))
    }

    pub(crate) fn tile_cache_enabled(&self) -> bool {
        self.shared.tile_cache_enabled
    }

    pub(crate) fn text_language(&self) -> Option<Arc<str>> {
        self.shared.text_language.clone()
    }

    /// Holds the map's frame clock at `time` (see [`FrameClock::hold`]).
    #[cfg(any(feature = "bench", feature = "testing"))]
    pub(crate) fn hold_frame_clock(&self, time: Instant) {
        if let Some(clock) = self.shared.published.frame_clock.get() {
            clock.hold(Some(time));
        }
    }

    /// How many worker instances behind the worker codec the tile workers
    /// of a session's renderer run in, or 0 for the runtime's pool.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn tile_worker_instances(&self) -> usize {
        self.shared.runtime.tile_worker_instances.load(Ordering::SeqCst)
    }

    /// How the map's renderers draw glyphs from local fonts: with system
    /// fonts, from the fonts the system chooses, or in the browser, which
    /// has no font files, from the browser's canvas, falling back to its
    /// sans-serif font.
    pub(crate) fn local_glyphs(&self) -> LocalGlyphs {
        let mut local = LocalGlyphs { ideographs: self.shared.local_ideographs, ..LocalGlyphs::default() };
        if self.shared.system_fonts {
            #[cfg(not(target_family = "wasm"))]
            {
                local.chooser = Some(Arc::new(mln_engine::text::system_fonts::SystemFonts));
            }
            #[cfg(target_family = "wasm")]
            {
                let font_family = "sans-serif".to_owned();
                local.rasterizer = Some(Arc::new(
                    mln_engine::text::browser_glyph_rasterizer::BrowserGlyphRasterizer::new(font_family),
                ));
            }
        }
        local
    }

    pub(crate) fn glyph_cache(&self) -> Arc<GlyphCache> {
        Arc::clone(&self.shared.runtime.glyph_cache)
    }

    /// Where the runtime's background work runs.
    pub(crate) fn pool(&self) -> Pool {
        self.shared.runtime.pool.clone()
    }

    /// What the renderers of the runtime's maps load font faces with.
    pub(crate) fn font_face_engine(&self) -> Arc<dyn FontFaceEngine> {
        Arc::clone(&self.shared.runtime.font_face_engine)
    }

    /// What the map parses its style against, its renderer draws and its
    /// tile workers lay out: its runtime's
    /// [`registry`](crate::Runtime::registry). A filter for a query parses
    /// against its functions.
    #[must_use]
    pub fn registry(&self) -> &Arc<Registry> {
        &self.shared.runtime.registry
    }

    /// Reserves the map for the session `id`.
    pub(crate) fn claim_session(&self, id: SessionId, session: Weak<SessionShared>) -> Result<(), Error> {
        let mut claim = self.shared.session.lock();
        if self.shared.released.load(Ordering::SeqCst) {
            return Err(released());
        }
        if claim.is_some() {
            return Err(crate::rt_err!(InvalidState, "the map already has an attached render session"));
        }
        *claim = Some(SessionClaim { id, session, removal: None });
        Ok(())
    }

    /// Lets another session attach once the session `id` is gone, and
    /// removes the map when a dispose waited for the session.
    pub(crate) fn release_session_claim(&self, id: SessionId) {
        let claim = {
            let mut session = self.shared.session.lock();
            if session.as_ref().is_some_and(|claim| claim.id == id) { session.take() } else { None }
        };
        if let Some(removal) = claim.and_then(|claim| claim.removal) {
            self.shared.remove(Some(removal));
        }
    }

    /// Sends the command that binds the session `id`, whose thread runs
    /// `queue`, to the map: it sizes the map to `size`, and hands the
    /// session the map's updates. The map tells the session of the commands
    /// it runs from `awaited` on.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn bind_session(
        &self,
        id: SessionId,
        queue: SessionQueue,
        awaited: Arc<AtomicU64>,
        size: Size,
    ) -> Result<(), Error> {
        let (_sent, map_id, sequence) = self.shared.reserve_send()?;
        let reply = BindReply::new(queue.clone());
        self.shared.runtime.post_task(RuntimeTask::MapBindSession(BindSessionTask {
            map_id,
            sequence,
            id,
            queue,
            awaited,
            size,
            reply,
        }));
        Ok(())
    }

    /// Directly binds the session `id` to this map on single-threaded `wasm32`.
    #[cfg(target_family = "wasm")]
    pub(crate) fn bind_session_now(
        &self,
        id: SessionId,
        size: Size,
        still_wake: Wake,
    ) -> Result<(UpdateReader, RendererEvents, Arc<Published>), Error> {
        let mut still_wake = Some(still_wake);
        let mut out = None;
        self.run_entry_dyn(&mut |entry, _| {
            if let Some(still_wake) = still_wake.take() {
                entry.session = Some(SessionLink { id, still_wake });
            }
            let resized = entry.core.set_size(size);
            let reader = entry.core.update_reader();
            let events = entry.core.renderer_events();
            let published = Arc::clone(&entry.published);
            out = Some(resized.map(|()| (reader, events, published)));
        })?;
        out.unwrap_or_else(|| Err(missing_map()))
    }

    /// Unbinds the session `id` from the map on the runtime's thread, after
    /// the commands sent before.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn unbind_session(&self, id: SessionId) {
        self.shared.runtime.post_task_if_live(RuntimeTask::MapUnbindSession {
            map_id: self.shared.id,
            id,
            finish: None,
        });
    }

    /// Directly unbinds the session `id` from this map on single-threaded `wasm32`.
    #[cfg(target_family = "wasm")]
    pub(crate) fn unbind_session_now(&self, id: SessionId) {
        let map_id = self.shared.id;
        let _ = self.shared.runtime.with_core_dyn(&mut |core, _outbox| unbind(core, map_id, id));
    }

    /// Unbinds the session `id` as [`unbind_session`](Self::unbind_session)
    /// does, then posts [`WorkerTask::Finish`] to `queue`.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn unbind_session_and_finish(&self, id: SessionId, queue: SessionQueue) {
        // A runtime that shut down or stopped has no map to unbind from, and
        // `FinishGuard`'s drop posts `WorkerTask::Finish`.
        self.shared.runtime.post_task_if_live(RuntimeTask::MapUnbindSession {
            map_id: self.shared.id,
            id,
            finish: Some(FinishGuard(queue)),
        });
    }

    /// For a frame demanded now: sets the map's frame clock, which its
    /// animations sample at and its camera commands start from, and while
    /// an animation runs, has the map sample it at this time. Returns the
    /// sample that the frame waits for, or 0 for none. The demands that ask
    /// before the runtime's thread takes a sample share it.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn frame_demanded(&self) -> u64 {
        let published = &self.shared.published;
        if let Some(clock) = published.frame_clock.get() {
            clock.set(Some(Instant::now()));
        }
        // A still map has nothing to sample, and its frames don't wait for
        // the runtime's thread.
        if self.shared.mode != MapMode::Continuous || !published.animating() {
            return 0;
        }
        let sample = published.samples_requested.fetch_add(1, Ordering::SeqCst) + 1;
        if !published.sample_queued.swap(true, Ordering::SeqCst) {
            self.shared.runtime.post_task_apart(RuntimeTask::MapSampleFrame(self.shared.id));
        }
        sample
    }

    /// Sets the map's frame clock and synchronously samples running animations
    /// on single-threaded `wasm32`.
    #[cfg(target_family = "wasm")]
    pub(crate) fn sample_frame_now(&self) {
        let published = &self.shared.published;
        if let Some(clock) = published.frame_clock.get() {
            clock.set(Some(Instant::now()));
        }
        if self.shared.mode != MapMode::Continuous || !published.animating() {
            return;
        }
        let id = self.shared.id;
        let _ = self.shared.runtime.with_core_dyn(&mut |core, outbox| {
            let Some(entry) = begin_command(core, id, outbox) else { return };
            entry.core.sample_frame();
            flush(core, id, outbox);
        });
    }

    /// Sends a command that resizes the map to `size` at `scale_factor`,
    /// then posts [`WorkerTask::ResizeResult`] with its outcome to `queue`,
    /// before the session learns of any later command.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn resize_for_session(
        &self,
        work: WorkId,
        size: Size,
        scale_factor: f64,
        queue: SessionQueue,
        kind: ResizeKind,
        landing: ResizeLanding,
    ) -> Result<(), Error> {
        // The scale factor that a session attached later renders at.
        self.shared.scale_factor.store(scale_factor.to_bits(), Ordering::SeqCst);
        let (_sent, map_id, sequence) = self.shared.reserve_send()?;
        let reply = ResizeReply(Some(ResizeReplyInner { queue, work, size, scale_factor, kind, landing }));
        self.shared.runtime.post_task(RuntimeTask::MapResizeForSession(ResizeForSessionTask {
            map_id,
            sequence,
            size,
            scale_factor,
            reply,
        }));
        Ok(())
    }

    /// Directly resizes the map for an attached session on single-threaded `wasm32`.
    #[cfg(target_family = "wasm")]
    pub(crate) fn resize_for_session_now(&self, size: Size, scale_factor: f64) -> Result<Applied, Error> {
        self.shared.scale_factor.store(scale_factor.to_bits(), Ordering::SeqCst);
        let mut resized = Ok(());
        let applied = self.run_entry_dyn(&mut |entry, _| {
            let pixel_ratio = scale_factor as f32;
            let extent = entry.core.snapshot().view.extent;
            if extent.size != size || extent.scale_factor != f64::from(pixel_ratio) {
                resized = entry.core.set_size(size).and_then(|()| entry.core.set_pixel_ratio(pixel_ratio));
            }
        })?;
        resized?;
        applied.ok_or_else(missing_map)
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
        let key = selector.key(true)?;
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::SetFeatureState(Box::new((key, state))))
        }
        #[cfg(target_family = "wasm")]
        {
            let mut state = Some(state);
            self.run_applied(move |entry, _| {
                if let Some(state) = state.take() {
                    let feature_id = key.feature_id.as_deref().unwrap_or_default();
                    entry.core.set_feature_state(&key.source_id, Some(&key.source_layer_id), feature_id, state);
                }
                Ok(())
            })
        }
    }

    /// The state of the feature that `selector` names, empty when it has
    /// none. Fails with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind)
    /// for a selector without a feature.
    pub fn feature_state(&self, selector: &FeatureStateSelector) -> Result<Completion<FeatureState>, Error> {
        let key = selector.key(true)?;
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::FeatureState(Box::new(key))).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| {
                let feature_id = key.feature_id.as_deref().unwrap_or_default();
                Ok(entry.core.feature_state(&key.source_id, Some(&key.source_layer_id), feature_id))
            })
        }
    }

    /// Removes the state that `selector` selects: one key of a feature, all
    /// of a feature's state, or that of every feature in a source layer.
    /// The removal reaches the render session as
    /// [`set_feature_state`](Self::set_feature_state) describes, and a
    /// removal of no state publishes no update. Fails with
    /// [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for a state key
    /// without a feature.
    pub fn remove_feature_state(&self, selector: &FeatureStateSelector) -> Result<Completion<Applied>, Error> {
        let key = selector.key(false)?;
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::RemoveFeatureState(Box::new(key)))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                entry.core.remove_feature_state(
                    &key.source_id,
                    Some(&key.source_layer_id),
                    key.feature_id.as_deref(),
                    key.state_key.as_deref(),
                );
                Ok(())
            })
        }
    }

    // MARK: - Style

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    fn load_style_direct(&self, load: StyleLoad) -> Result<Completion<Applied>, Error> {
        let mut load = Some(load);
        self.run_deferred_entry(&mut |entry, outbox, resolver| {
            let Some(load) = load.take() else { return };
            let from_json = matches!(load, StyleLoad::Json(_));
            if let Some(previous) = entry.pending_style.replace(PendingStyle { resolver, from_json }) {
                outbox.resolve(previous.resolver, Err(crate::rt_err!(Cancelled, "another style load started")));
            }
            match load {
                StyleLoad::Url(url) => entry.core.load_style_url(&url),
                StyleLoad::Json(json) => entry.core.load_style_json(&json),
            }
        })
    }

    /// Loads the map's style from `url`.
    pub fn set_style_url(&self, url: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let url = url.into();
        if url.is_empty() {
            return Err(crate::rt_err!(InvalidArgument, "style URL must not be empty"));
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::LoadStyle(StyleLoad::Url(url)))
        }
        #[cfg(target_family = "wasm")]
        {
            self.load_style_direct(StyleLoad::Url(url))
        }
    }

    /// Loads the map's style from JSON text.
    pub fn set_style_json(&self, json: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let json = json.into();
        if json.is_empty() {
            return Err(crate::rt_err!(InvalidArgument, "style JSON must not be empty"));
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::LoadStyle(StyleLoad::Json(json)))
        }
        #[cfg(target_family = "wasm")]
        {
            self.load_style_direct(StyleLoad::Json(json))
        }
    }

    /// The JSON of the style that the map loaded, without the changes made
    /// since.
    pub fn loaded_style_json(&self) -> Result<Completion<String>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::LoadedStyleJson).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query_fn(|entry| Ok(Box::new(entry.core.style().json().to_owned()))).map(Completion::from_inner)
        }
    }

    /// The URL of the map's style, or `None` for a style loaded from JSON.
    pub fn style_url(&self) -> Result<Completion<Option<String>>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::StyleUrl).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query_fn(|entry| {
                Ok(Box::new(entry.core.style_url().filter(|url| !url.is_empty()).map(str::to_owned)))
            })
            .map(Completion::from_inner)
        }
    }

    /// Adds a source to the style from its JSON. See
    /// `mln_engine::map::Map::add_source_json` for the errors.
    pub fn add_style_source_json(
        &self,
        source_id: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        let json = json.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::AddStyleSourceJson { source_id, json })
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| entry.core.add_source_json(&source_id, &json))
        }
    }

    /// Removes a source from the style.
    pub fn remove_style_source(&self, source_id: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let source_id = source_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::RemoveStyleSource(source_id))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                let map = &mut entry.core;
                if !map.style_document_loaded() {
                    return Err(style_not_loaded());
                }
                if map.source(&source_id).is_none() {
                    return Err(crate::rt_err!(NotFound, "source \"{source_id}\" does not exist"));
                }
                if map.style().layers().any(|layer| layer.source_id() == source_id) {
                    return Err(crate::rt_err!(InvalidState, "source \"{source_id}\" is used by layer"));
                }
                map.remove_source(&source_id);
                entry.core.remove_source_feature_state(&source_id);
                Ok(())
            })
        }
    }

    /// Adds a layer to the style from its JSON, below `before_layer_id` or
    /// above every layer. See `Style::add_layer_json` for the errors.
    #[cfg_attr(target_family = "wasm", expect(clippy::needless_pass_by_value, reason = "public API matches native"))]
    pub fn add_style_layer_json(
        &self,
        json: impl Into<String>,
        before_layer_id: Option<String>,
    ) -> Result<Completion<Applied>, Error> {
        let json = json.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::AddStyleLayerJson { json, before_layer_id })
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_loaded_style_dyn(&mut |style| style.add_layer_json(&json, before_layer_id.as_deref()))
        }
    }

    /// Adds `layer` to the style, below `before_layer_id` or above every
    /// layer, such as one of a type that isn't made from JSON. See
    /// `Style::add_layer` for the errors.
    #[cfg_attr(target_family = "wasm", expect(clippy::needless_pass_by_value, reason = "public API matches native"))]
    pub fn add_style_layer(
        &self,
        layer: mln_style::layer::Layer,
        before_layer_id: Option<String>,
    ) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::AddStyleLayer { layer: Box::new(layer), before_layer_id })
        }
        #[cfg(target_family = "wasm")]
        {
            let mut layer = Some(layer);
            self.run_loaded_style_dyn(&mut |style| match layer.take() {
                Some(layer) => style.add_layer(layer, before_layer_id.as_deref()),
                None => Ok(()),
            })
        }
    }

    /// Removes a layer from the style.
    pub fn remove_style_layer(&self, layer_id: impl Into<String>) -> Result<Completion<Applied>, Error> {
        let layer_id = layer_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::RemoveStyleLayer(layer_id))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_style_edit(true, Edit::RemoveLayer(layer_id))
        }
    }

    /// A layer of the style as JSON, or `None` when the style has no such
    /// layer.
    pub fn style_layer_json(&self, layer_id: impl Into<String>) -> Result<Completion<Option<String>>, Error> {
        let layer_id = layer_id.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::StyleLayerJson(layer_id)).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| Ok(entry.core.style().layer_json(&layer_id)))
        }
    }

    /// Sets a property of a layer to a JSON value. See
    /// `Style::set_layer_property_json` for the errors.
    pub fn set_style_layer_property(
        &self,
        layer_id: impl Into<String>,
        name: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let layer_id = layer_id.into();
        let name = name.into();
        let json = json.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::SetStyleLayerProperty { layer_id, name, json })
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_loaded_style_dyn(&mut |style| style.set_layer_property_json(&layer_id, &name, &json))
        }
    }

    /// A property of a layer as JSON, or `None` when the layer doesn't set
    /// it. See `Style::layer_property_json` for the errors.
    pub fn style_layer_property(
        &self,
        layer_id: impl Into<String>,
        name: impl Into<String>,
    ) -> Result<Completion<Option<String>>, Error> {
        let layer_id = layer_id.into();
        let name = name.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::StyleLayerProperty { layer_id, name }).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| entry.core.style().layer_property_json(&layer_id, &name))
        }
    }

    /// Sets a root property of the style to a JSON value, without
    /// reloading the style. See `Style::set_root_property_json` for the
    /// properties that change and the errors.
    pub fn set_style_root_property(
        &self,
        name: impl Into<String>,
        json: impl Into<String>,
    ) -> Result<Completion<Applied>, Error> {
        let name = name.into();
        let json = json.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::SetStyleRootProperty { name, json })
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_loaded_style_dyn(&mut |style| style.set_root_property_json(&name, &json))
        }
    }

    /// A root property of the style as JSON, or `None` when neither the
    /// style nor the map sets it. See `Style::root_property_json`.
    pub fn style_root_property(&self, name: impl Into<String>) -> Result<Completion<Option<String>>, Error> {
        let name = name.into();
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::StyleRootProperty(name)).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| entry.core.style().root_property_json(&name))
        }
    }

    // MARK: - Camera

    #[cfg_attr(target_family = "wasm", expect(clippy::unused_self, reason = "uses runtime thread on native"))]
    #[inline(never)]
    fn end_resolver_erased(&self, on_end: crate::completion::ErasedCallback) -> Resolver<TransitionEnd> {
        #[cfg(not(target_family = "wasm"))]
        let (ended, end) = self.shared.runtime.completion();
        #[cfg(target_family = "wasm")]
        let (ended, end) = Completion::<TransitionEnd>::pending();
        ended.on_complete_erased(on_end);
        end
    }

    fn end_resolver(
        &self,
        on_end: impl FnOnce(Result<TransitionEnd, Error>) + Send + 'static,
    ) -> Resolver<TransitionEnd> {
        self.end_resolver_erased(crate::completion::erase_callback(on_end))
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    fn run_camera_command(
        &self,
        run: &mut dyn FnMut(&mut mln_engine::map::Map) -> Result<CameraCommandId, Error>,
        end: Option<Resolver<TransitionEnd>>,
    ) -> Result<Completion<Applied>, Error> {
        let mut end = end;
        self.run_applied_dyn(&mut |entry, outbox| {
            let result = run(&mut entry.core);
            let end = end.take();
            match (result, end) {
                (Ok(command), Some(end)) => {
                    entry.camera_commands.insert(command, end);
                    Ok(())
                }
                (Ok(_), None) => Ok(()),
                (Err(error), end) => {
                    if let Some(end) = end {
                        let generation = entry.core.generation();
                        let cancelled =
                            TransitionEnd { outcome: TransitionOutcome::Cancelled, generation, ..Default::default() };
                        outbox.resolve(end, Ok(cancelled));
                    }
                    Err(error)
                }
            }
        })
    }

    #[cfg_attr(target_family = "wasm", expect(clippy::needless_pass_by_value, reason = "public API matches native"))]
    #[inline(never)]
    fn update_camera_inner(
        &self,
        update: CameraUpdate,
        end: Option<Resolver<TransitionEnd>>,
    ) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::UpdateCamera { update: Box::new(update), end })
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_camera_command(&mut |map| Ok(map.update_camera(&update)), end)
        }
    }

    /// Moves the camera to absolute values, by a jump, an ease or a flight.
    pub fn update_camera(&self, update: CameraUpdate) -> Result<Completion<Applied>, Error> {
        self.update_camera_inner(update, None)
    }

    /// Moves the camera as [`update_camera`](Self::update_camera) does, and
    /// calls `on_end` with how the change ended.
    pub fn update_camera_then(
        &self,
        update: CameraUpdate,
        on_end: impl FnOnce(Result<TransitionEnd, Error>) + Send + 'static,
    ) -> Result<Completion<Applied>, Error> {
        let end = Some(self.end_resolver(on_end));
        self.update_camera_inner(update, end)
    }

    #[cfg_attr(target_family = "wasm", expect(clippy::needless_pass_by_value, reason = "public API matches native"))]
    #[inline(never)]
    fn apply_camera_delta_inner(
        &self,
        delta: CameraDelta,
        end: Option<Resolver<TransitionEnd>>,
    ) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::ApplyCameraDelta { delta: Box::new(delta), end })
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_camera_command(
                &mut |map| {
                    map.apply_camera_delta(&delta).map_err(|error| {
                        let _ = error;
                        crate::rt_err!(InvalidArgument, "{error}")
                    })
                },
                end,
            )
        }
    }

    /// Moves the camera relative to where it is, as a gesture does.
    pub fn apply_camera_delta(&self, delta: CameraDelta) -> Result<Completion<Applied>, Error> {
        self.apply_camera_delta_inner(delta, None)
    }

    /// Applies `delta` as [`apply_camera_delta`](Self::apply_camera_delta)
    /// does, and calls `on_end` with how the change ended.
    pub fn apply_camera_delta_then(
        &self,
        delta: CameraDelta,
        on_end: impl FnOnce(Result<TransitionEnd, Error>) + Send + 'static,
    ) -> Result<Completion<Applied>, Error> {
        let end = Some(self.end_resolver(on_end));
        self.apply_camera_delta_inner(delta, end)
    }

    /// The camera that fits `area` in the map's view.
    pub fn camera_for(
        &self,
        area: CameraFitArea,
        options: CameraFitOptions,
    ) -> Result<Completion<CameraOptions>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::CameraFor { area, options: Box::new(options) }).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| camera::camera_for(&entry.core, &area, &options))
        }
    }

    #[cfg_attr(target_family = "wasm", expect(clippy::needless_pass_by_value, reason = "public API matches native"))]
    #[inline(never)]
    fn fit_camera_inner(
        &self,
        area: CameraFitArea,
        update: &CameraFitUpdate,
        end: Option<Resolver<TransitionEnd>>,
    ) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::FitCamera { area, update: Box::new(*update), end })
        }
        #[cfg(target_family = "wasm")]
        {
            let update = *update;
            self.run_camera_command(&mut |map| fit(map, &area, &update), end)
        }
    }

    /// Moves the camera to the one that [`camera_for`](Self::camera_for)
    /// finds once the commands sent before have run.
    pub fn fit_camera(&self, area: CameraFitArea, update: &CameraFitUpdate) -> Result<Completion<Applied>, Error> {
        self.fit_camera_inner(area, update, None)
    }

    /// Fits the camera as [`fit_camera`](Self::fit_camera) does, and calls
    /// `on_end` with how the change ended.
    pub fn fit_camera_then(
        &self,
        area: CameraFitArea,
        update: &CameraFitUpdate,
        on_end: impl FnOnce(Result<TransitionEnd, Error>) + Send + 'static,
    ) -> Result<Completion<Applied>, Error> {
        let end = Some(self.end_resolver(on_end));
        self.fit_camera_inner(area, update, end)
    }

    /// Stops every camera animation.
    pub fn cancel_camera_transitions(&self) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::CancelCameraTransitions)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied_fn(|entry| {
                entry.core.cancel_transitions();
                Ok(())
            })
        }
    }

    /// Stops the camera animations whose transition ID is `transition_id`.
    pub fn cancel_camera_transitions_with_id(&self, transition_id: u64) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::CancelCameraTransitionsWithId(transition_id))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                entry.core.cancel_transitions_with_id(transition_id);
                Ok(())
            })
        }
    }

    /// The camera after the commands sent before.
    pub fn camera(&self) -> Result<Completion<CameraQuery>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::Camera).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query_fn(|entry| {
                Ok(Box::new(CameraQuery {
                    generation: entry.core.generation(),
                    camera: entry.core.snapshot().view.camera,
                }))
            })
            .map(Completion::from_inner)
        }
    }

    /// The area that `camera` would show.
    pub fn lat_lng_bounds_for_camera(&self, camera: CameraOptions) -> Result<Completion<LatLngBounds>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_op(MapOp::LatLngBoundsForCamera(Box::new(camera))).map(Completion::from_inner)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_query(move |entry| entry.core.lat_lng_bounds_for_camera_unwrapped(&camera))
        }
    }

    /// Sets the limits on the camera.
    pub fn set_bounds(&self, bounds: BoundOptions) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::SetBounds(Box::new(bounds)))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| entry.core.set_bounds(&bounds))
        }
    }

    /// Sets the camera's position and orientation in three dimensions.
    pub fn set_free_camera_options(&self, camera: FreeCameraOptions) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::SetFreeCameraOptions(Box::new(camera)))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                entry.core.set_free_camera_options(&camera);
                Ok(())
            })
        }
    }

    /// Sets how the map orients and constrains its view.
    pub fn set_viewport_options(&self, options: ViewportOptions) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::SetViewportOptions(Box::new(options)))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                camera::set_viewport(&mut entry.core, &options);
                Ok(())
            })
        }
    }

    /// Sets how the map picks the tiles to load.
    pub fn set_tile_options(&self, options: TileOptions) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::SetTileOptions(Box::new(options)))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                camera::set_tile_options(&mut entry.core, &options);
                Ok(())
            })
        }
    }

    pub fn set_projection_mode(&self, mode: ProjectionMode) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::SetProjectionMode(mode))
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied(move |entry, _| {
                entry.core.set_projection_mode(&mode);
                Ok(())
            })
        }
    }

    /// Logs the style's sources and their state.
    pub fn dump_debug_logs(&self) -> Result<Completion<Applied>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.send_applied(MapOp::DumpDebugLogs)
        }
        #[cfg(target_family = "wasm")]
        {
            self.run_applied_fn(|entry| {
                entry.core.dump_debug_logs();
                Ok(())
            })
        }
    }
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
            None => Err(crate::rt_err!(InvalidState, "the group ended already")),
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

#[cfg(target_family = "wasm")]
#[inline(never)]
pub(crate) fn apply_style_edit(map: &mut mln_engine::map::Map, loaded_only: bool, edit: Edit) -> Result<(), Error> {
    if loaded_only {
        map.edit_loaded_style(|style| style.apply(edit))
    } else {
        map.edit_style(|style| style.apply(edit))
    }
}

#[cfg(target_family = "wasm")]
#[inline(never)]
pub(crate) fn edit_loaded_style_dyn(
    map: &mut mln_engine::map::Map,
    f: &mut dyn FnMut(&mut mln_style::Style) -> Result<(), Error>,
) -> Result<(), Error> {
    map.edit_loaded_style(|style| f(style))
}

pub(crate) enum StyleLoad {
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

/// The render session that a map is reserved for.
struct SessionClaim {
    id: SessionId,
    session: Weak<SessionShared>,
    /// The completion of a dispose that waits for the session to end.
    removal: Option<Resolver<()>>,
}

/// Forgets the session `id` on the runtime's thread, unless the map has
/// bound another since.
pub(crate) fn unbind(core: &mut RuntimeCore, map_id: MapId, id: SessionId) {
    if let Some(entry) = core.maps.get_mut(&map_id)
        && entry.session.as_ref().is_some_and(|link| link.id == id)
    {
        entry.session = None;
    }
}

/// The render session bound to a map, as the runtime's thread knows it.
#[cfg(not(target_family = "wasm"))]
pub(crate) struct SessionLink {
    id: SessionId,
    queue: SessionQueue,
    /// The session's `awaited_command`.
    awaited: Arc<AtomicU64>,
}

/// The render session bound to a map on single-threaded `wasm32`.
#[cfg(target_family = "wasm")]
pub(crate) struct SessionLink {
    id: SessionId,
    still_wake: Wake,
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
    pub(crate) core: mln_engine::map::Map,
    published: Arc<Published>,
    mask: EventMask,
    /// The sequence number of the last command that ran.
    pub(crate) applied: u64,
    /// The last command and frame sample that ran while a burst held the
    /// map's updates back, which the session learns of once they show.
    #[cfg(not(target_family = "wasm"))]
    held_applied: Option<u64>,
    #[cfg(not(target_family = "wasm"))]
    held_sampled: Option<u64>,
    /// The style load in progress.
    pending_style: Option<PendingStyle>,
    pending_still: Option<PendingStill>,
    /// The render session that draws the map.
    session: Option<SessionLink>,
    /// Set while the map has reported something that no flush has taken.
    pub(crate) flush_pending: FlushFlag,
    /// The camera commands whose change hasn't ended.
    camera_commands: CameraCommandMap<CameraCommandId, Resolver<TransitionEnd>>,
    /// The GeoJSON data that commands set and that is still being built.
    pub(crate) geojson_updates: GeoJsonUpdates,
    /// The repaint posted for when the map changes next on its own
    /// ([`mln_engine::map::Map::repaint_at`]).
    #[cfg(not(target_family = "wasm"))]
    repaint: Option<(Instant, TimedTask)>,
    /// When the map next needs a repaint on single-threaded `wasm32`.
    #[cfg(target_family = "wasm")]
    pub(crate) repaint_at: Option<Instant>,
}

impl MapEntry {
    pub(crate) fn applied(&self) -> Applied {
        Applied {
            sequence: self.applied,
            generation: self.core.generation(),
            render_update_generation: self.core.pending_update_generation(),
        }
    }
}

/// Whether a map reported something that no flush has taken: what its
/// reports waker sets. Reports that come before the flush they posted runs
/// share it.
#[derive(Clone, Default)]
pub(crate) struct FlushFlag(Arc<AtomicBool>);

impl FlushFlag {
    /// The map `id`'s reports waker: it sets the flag, and posts a flush to
    /// `queue` when the flag was clear. The posted flush does nothing once
    /// another flush took the reports.
    #[cfg(not(target_family = "wasm"))]
    fn waker(&self, queue: &CoreQueue, id: MapId) -> Waker {
        let (flag, queue) = (self.clone(), queue.downgrade());
        Arc::new(move || {
            if !flag.0.swap(true, Ordering::SeqCst)
                && let Some(queue) = queue.upgrade()
            {
                post_task(&queue, RuntimeTask::MapFlushIfPending { id, flag: flag.clone() });
            }
        })
    }

    #[cfg(target_family = "wasm")]
    fn waker(&self) -> Waker {
        let flag = self.clone();
        Arc::new(move || {
            if !flag.0.swap(true, Ordering::SeqCst) {
                crate::web::pump::wake();
            }
        })
    }

    pub(crate) fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    fn clear(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn create_entry(
    core: &mut RuntimeCore,
    id: MapId,
    options: &MapOptions,
    published: Arc<Published>,
    outbox: &mut Outbox,
) -> Result<Applied, Error> {
    let registry = Arc::clone(&core.registry);
    let mut map = mln_engine::map::Map::with_file_source(Arc::clone(core.loader()), options.map, registry, &core.pool)?;
    if let Some(json) = &options.fallback_font_faces {
        map.set_fallback_font_faces(json)?;
    } else if options.system_fonts {
        map.set_fallback_font_face_list(mln_engine::text::system_fonts::font_face().into_iter().collect());
    }
    let _ = published.updates.set(map.update_reader());
    let _ = published.frame_clock.set(map.frame_clock());
    let flush_pending = FlushFlag::default();
    #[cfg(not(target_family = "wasm"))]
    map.set_reports_waker(Some(flush_pending.waker(&core.queue, id)));
    #[cfg(target_family = "wasm")]
    map.set_reports_waker(Some(flush_pending.waker()));
    published.applied.store(1, Ordering::SeqCst);
    core.maps.insert(
        id,
        MapEntry {
            core: map,
            published,
            mask: options.event_mask,
            applied: 1,
            #[cfg(not(target_family = "wasm"))]
            held_applied: None,
            #[cfg(not(target_family = "wasm"))]
            held_sampled: None,
            pending_style: None,
            pending_still: None,
            session: None,
            flush_pending,
            camera_commands: CameraCommandMap::default(),
            geojson_updates: GeoJsonUpdates::default(),
            #[cfg(not(target_family = "wasm"))]
            repaint: None,
            #[cfg(target_family = "wasm")]
            repaint_at: None,
        },
    );
    flush(core, id, outbox);
    core.maps.get(&id).map(MapEntry::applied).ok_or_else(missing_map)
}

/// Builds the map `id` on the runtime's thread.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn create(
    core: &mut RuntimeCore,
    id: MapId,
    options: &MapOptions,
    published: Arc<Published>,
    resolver: Resolver<Applied>,
    outbox: &mut Outbox,
) {
    let result = create_entry(core, id, options, published, outbox);
    outbox.resolve(resolver, result);
}

/// Builds the map `id` directly on single-threaded `wasm32`.
#[cfg(target_family = "wasm")]
pub(crate) fn create_direct(
    core: &mut RuntimeCore,
    id: MapId,
    options: &MapOptions,
    published: Arc<Published>,
    outbox: &mut Outbox,
) -> Result<Applied, Error> {
    create_entry(core, id, options, published, outbox)
}

#[inline(never)]
fn begin_command<'a>(core: &'a mut RuntimeCore, id: MapId, outbox: &mut Outbox) -> Option<&'a mut MapEntry> {
    // What the runtime's calls change, a flush in the same task takes. What
    // came since then, the map reported: the report posted a flush, or is
    // queued with its waker still on its way.
    if core.maps.get(&id).is_some_and(|entry| entry.flush_pending.is_set() || entry.core.has_reports()) {
        flush(core, id, outbox);
    }
    core.maps.get_mut(&id)
}

#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn middle_command<'a>(
    core: &'a mut RuntimeCore,
    id: MapId,
    sequence: u64,
    outbox: &mut Outbox,
) -> Option<(bool, &'a mut MapEntry)> {
    if let Some(entry) = core.maps.get_mut(&id) {
        entry.applied = sequence;
    }
    flush(core, id, outbox);
    let holding = core.holding_updates();
    core.maps.get_mut(&id).map(|entry| (holding, entry))
}

#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn end_command(entry: &mut MapEntry, holding: bool, sequence: u64) {
    if holding {
        entry.held_applied = Some(sequence);
    } else {
        report_applied(entry, sequence);
    }
}

/// Tells the map's session that the command `sequence` ran, once a frame can
/// show it.
#[cfg(not(target_family = "wasm"))]
fn report_applied(entry: &MapEntry, sequence: u64) {
    entry.published.applied.store(sequence, Ordering::SeqCst);
    if let Some(link) = &entry.session
        && sequence >= link.awaited.load(Ordering::SeqCst)
    {
        worker_post(&link.queue, WorkerTask::MapApplied(sequence));
    }
}

/// Tells the map's session that the map took the frame sample `sample`, once
/// a frame can show it.
#[cfg(not(target_family = "wasm"))]
fn report_sampled(entry: &MapEntry, sample: u64) {
    entry.published.sampled.fetch_max(sample, Ordering::SeqCst);
    if let Some(link) = &entry.session {
        worker_post(&link.queue, WorkerTask::MapSampled(sample));
    }
}

/// Tells the map's session what ran while a burst held the map's updates
/// back, now that they show.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn report_held(entry: &mut MapEntry) {
    if let Some(sequence) = entry.held_applied.take() {
        report_applied(entry, sequence);
    }
    if let Some(sample) = entry.held_sampled.take() {
        report_sampled(entry, sample);
    }
}

/// Has the map `id` sample its animations at its frame clock's time for the
/// frame samples that demands asked for.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn sample_frame(core: &mut RuntimeCore, id: MapId, outbox: &mut Outbox) {
    let Some(entry) = core.maps.get(&id) else { return };
    // A demand from now on asks for another sample.
    entry.published.sample_queued.store(false, Ordering::SeqCst);
    let sample = entry.published.samples_requested.load(Ordering::SeqCst);
    if entry.flush_pending.is_set() || entry.core.has_reports() {
        flush(core, id, outbox);
    }
    let Some(entry) = core.maps.get_mut(&id) else { return };
    entry.core.sample_frame();
    flush(core, id, outbox);
    let holding = core.holding_updates();
    let Some(entry) = core.maps.get_mut(&id) else { return };
    if holding {
        entry.held_sampled = Some(sample);
    } else {
        report_sampled(entry, sample);
    }
}

#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn resolve_missing_map(resolver: ResolverInner, outbox: &mut Outbox) {
    outbox.resolve_inner(resolver, Err(missing_map()));
}

#[cfg(not(target_family = "wasm"))]
fn finish_camera_command(
    entry: &mut MapEntry,
    result: Result<CameraCommandId, Error>,
    end: Option<Resolver<TransitionEnd>>,
    outbox: &mut Outbox,
) -> OpOutcome {
    match (result, end) {
        (Ok(command), Some(end)) => {
            entry.camera_commands.insert(command, end);
            OpOutcome::Applied(Ok(()))
        }
        (Ok(_), None) => OpOutcome::Applied(Ok(())),
        (Err(error), end) => {
            if let Some(end) = end {
                let generation = entry.core.generation();
                let cancelled =
                    TransitionEnd { outcome: TransitionOutcome::Cancelled, generation, ..Default::default() };
                outbox.resolve(end, Ok(cancelled));
            }
            OpOutcome::Applied(Err(error))
        }
    }
}

/// Runs `op` on the map `id`, flushes state/events, resolves `resolver`, and
/// reports the sequence number to any attached render session.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn execute_op(
    core: &mut RuntimeCore,
    id: MapId,
    sequence: u64,
    op: MapOp,
    resolver: ResolverInner,
    outbox: &mut Outbox,
) {
    let background = match &op {
        MapOp::Style(style_op) if style_op.needs_background() => Some(core.background()),
        _ => None,
    };
    let Some(entry) = begin_command(core, id, outbox) else {
        return resolve_missing_map(resolver, outbox);
    };
    let mut resolver = Some(resolver);
    let outcome = match op {
        MapOp::WithCore(f) => OpOutcome::Value(Ok(f(&mut entry.core))),
        MapOp::Resize { size, scale_factor } => OpOutcome::Applied((|| {
            if entry.core.snapshot().view.extent.size != size {
                entry.core.set_size(size)?;
            }
            entry.core.set_pixel_ratio(scale_factor as f32)
        })()),
        MapOp::RequestRepaint => {
            entry.core.trigger_repaint();
            OpOutcome::Applied(Ok(()))
        }
        MapOp::BeginCommandGroup => {
            entry.core.begin_command_group();
            OpOutcome::Applied(Ok(()))
        }
        MapOp::EndCommandGroup => OpOutcome::Applied(entry.core.end_command_group()),
        MapOp::SetEventMask(mask) => {
            if entry.mask != mask {
                entry.mask = mask;
                entry.published.event_mask.store(mask.bits(), Ordering::SeqCst);
                entry.core.record_change();
            }
            OpOutcome::Applied(Ok(()))
        }
        MapOp::RequestStillImage => {
            if let Some(resolver) = resolver.take() {
                if entry.pending_still.is_some() {
                    outbox.resolve_inner(
                        resolver,
                        Err(crate::rt_err!(InvalidState, "the map is rendering a still image already")),
                    );
                } else if entry.core.command_group_depth() > 0 {
                    // The group holds back the update that the image needs.
                    outbox.resolve_inner(
                        resolver,
                        Err(crate::rt_err!(InvalidState, "a still image can't render while a command group is open")),
                    );
                } else {
                    let refused = entry.core.render_still().err().map(|error| Err(still_image_error(error)));
                    entry.pending_still = Some(PendingStill { resolver: Resolver::from_inner(resolver), refused });
                }
            }
            OpOutcome::Deferred(None)
        }
        MapOp::SetFeatureState(boxed) => {
            let (key, state) = *boxed;
            let feature_id = key.feature_id.as_deref().unwrap_or_default();
            entry.core.set_feature_state(&key.source_id, Some(&key.source_layer_id), feature_id, state);
            OpOutcome::Applied(Ok(()))
        }
        MapOp::FeatureState(key) => {
            let feature_id = key.feature_id.as_deref().unwrap_or_default();
            OpOutcome::Value(Ok(Box::new(entry.core.feature_state(
                &key.source_id,
                Some(&key.source_layer_id),
                feature_id,
            ))))
        }
        MapOp::RemoveFeatureState(key) => {
            entry.core.remove_feature_state(
                &key.source_id,
                Some(&key.source_layer_id),
                key.feature_id.as_deref(),
                key.state_key.as_deref(),
            );
            OpOutcome::Applied(Ok(()))
        }
        MapOp::LoadStyle(load) => {
            if let Some(resolver) = resolver.take() {
                let from_json = matches!(load, StyleLoad::Json(_));
                if let Some(previous) =
                    entry.pending_style.replace(PendingStyle { resolver: Resolver::from_inner(resolver), from_json })
                {
                    outbox.resolve(previous.resolver, Err(crate::rt_err!(Cancelled, "another style load started")));
                }
                match load {
                    StyleLoad::Url(url) => entry.core.load_style_url(&url),
                    StyleLoad::Json(json) => entry.core.load_style_json(&json),
                }
            }
            OpOutcome::Deferred(None)
        }
        MapOp::LoadedStyleJson => OpOutcome::Value(Ok(Box::new(entry.core.style().json().to_owned()))),
        MapOp::StyleUrl => {
            OpOutcome::Value(Ok(Box::new(entry.core.style_url().filter(|url| !url.is_empty()).map(str::to_owned))))
        }
        MapOp::AddStyleSourceJson { source_id, json } => {
            OpOutcome::Applied(entry.core.add_source_json(&source_id, &json))
        }
        MapOp::RemoveStyleSource(source_id) => OpOutcome::Applied((|| {
            let map = &mut entry.core;
            if !map.style_document_loaded() {
                return Err(style_not_loaded());
            }
            if map.source(&source_id).is_none() {
                return Err(crate::rt_err!(NotFound, "source \"{source_id}\" does not exist"));
            }
            if let Some(layer) = map.style().layers().find(|layer| layer.source_id() == source_id) {
                #[cfg(target_family = "wasm")]
                let _ = layer;
                return Err(crate::rt_err!(InvalidState, "source \"{source_id}\" is used by layer \"{}\"", layer.id()));
            }
            map.remove_source(&source_id);
            entry.core.remove_source_feature_state(&source_id);
            Ok(())
        })()),
        MapOp::AddStyleLayerJson { json, before_layer_id } => OpOutcome::Applied(
            entry.core.edit_loaded_style(|style| style.add_layer_json(&json, before_layer_id.as_deref())),
        ),
        MapOp::AddStyleLayer { layer, before_layer_id } => OpOutcome::Applied(
            entry.core.edit_loaded_style(|style| style.add_layer(*layer, before_layer_id.as_deref())),
        ),
        MapOp::RemoveStyleLayer(layer_id) => {
            OpOutcome::Applied(entry.core.edit_loaded_style(|style| style.apply(Edit::RemoveLayer(layer_id))))
        }
        MapOp::StyleLayerJson(layer_id) => OpOutcome::Value(Ok(Box::new(entry.core.style().layer_json(&layer_id)))),
        MapOp::SetStyleLayerProperty { layer_id, name, json } => OpOutcome::Applied(
            entry.core.edit_loaded_style(|style| style.set_layer_property_json(&layer_id, &name, &json)),
        ),
        MapOp::StyleLayerProperty { layer_id, name } => {
            OpOutcome::Value(box_result(entry.core.style().layer_property_json(&layer_id, &name)))
        }
        MapOp::SetStyleRootProperty { name, json } => {
            OpOutcome::Applied(entry.core.edit_loaded_style(|style| style.set_root_property_json(&name, &json)))
        }
        MapOp::StyleRootProperty(name) => OpOutcome::Value(box_result(entry.core.style().root_property_json(&name))),
        MapOp::UpdateCamera { update, end } => {
            let result = Ok(entry.core.update_camera(&update));
            finish_camera_command(entry, result, end, outbox)
        }
        MapOp::ApplyCameraDelta { delta, end } => {
            let result = entry.core.apply_camera_delta(&delta).map_err(|error| {
                let _ = error;
                crate::rt_err!(InvalidArgument, "{error}")
            });
            finish_camera_command(entry, result, end, outbox)
        }
        MapOp::CameraFor { area, options } => {
            OpOutcome::Value(box_result(camera::camera_for(&entry.core, &area, &options)))
        }
        MapOp::FitCamera { area, update, end } => {
            let result = fit(&mut entry.core, &area, &update);
            finish_camera_command(entry, result, end, outbox)
        }
        MapOp::CancelCameraTransitions => {
            entry.core.cancel_transitions();
            OpOutcome::Applied(Ok(()))
        }
        MapOp::CancelCameraTransitionsWithId(transition_id) => {
            entry.core.cancel_transitions_with_id(transition_id);
            OpOutcome::Applied(Ok(()))
        }
        MapOp::Camera => OpOutcome::CameraQuery,
        MapOp::LatLngBoundsForCamera(camera) => {
            OpOutcome::Value(box_result(entry.core.lat_lng_bounds_for_camera_unwrapped(&camera)))
        }
        MapOp::SetBounds(bounds) => OpOutcome::Applied(entry.core.set_bounds(&bounds)),
        MapOp::SetFreeCameraOptions(camera) => {
            entry.core.set_free_camera_options(&camera);
            OpOutcome::Applied(Ok(()))
        }
        MapOp::SetViewportOptions(options) => {
            camera::set_viewport(&mut entry.core, &options);
            OpOutcome::Applied(Ok(()))
        }
        MapOp::SetTileOptions(options) => {
            camera::set_tile_options(&mut entry.core, &options);
            OpOutcome::Applied(Ok(()))
        }
        MapOp::SetProjectionMode(mode) => {
            entry.core.set_projection_mode(&mode);
            OpOutcome::Applied(Ok(()))
        }
        MapOp::DumpDebugLogs => {
            entry.core.dump_debug_logs();
            OpOutcome::Applied(Ok(()))
        }
        MapOp::Style(style_op) => execute_style_op(entry, id, style_op, &mut resolver, background, outbox),
    };
    let Some((holding, entry)) = middle_command(core, id, sequence, outbox) else { return };
    match outcome {
        OpOutcome::Applied(result) => {
            if let Some(resolver) = resolver {
                outbox.resolve_inner(resolver, box_result(result.map(|()| entry.applied())));
            }
        }
        OpOutcome::CameraQuery => {
            if let Some(resolver) = resolver {
                let query =
                    CameraQuery { generation: entry.core.generation(), camera: entry.core.snapshot().view.camera };
                outbox.resolve_inner(resolver, Ok(Box::new(query)));
            }
        }
        OpOutcome::Value(result) => {
            if let Some(resolver) = resolver {
                outbox.resolve_inner(resolver, result);
            }
        }
        OpOutcome::Deferred(installed) => {
            if let Some(resolver) = installed {
                outbox.resolve(resolver, Ok(entry.applied()));
            }
        }
    }
    end_command(entry, holding, sequence);
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn execute_bind_session(core: &mut RuntimeCore, task: BindSessionTask, outbox: &mut Outbox) {
    let BindSessionTask { map_id, sequence, id, queue, awaited, size, reply } = task;
    let Some(entry) = begin_command(core, map_id, outbox) else {
        return reply.send(Err(missing_map()));
    };
    entry.session = Some(SessionLink { id, queue, awaited });
    let resized = entry.core.set_size(size);
    let reader = entry.core.update_reader();
    let events = entry.core.renderer_events();
    let published = Arc::clone(&entry.published);
    let Some((holding, entry)) = middle_command(core, map_id, sequence, outbox) else { return };
    reply.send(resized.map(|()| (sequence, reader, events, published)));
    end_command(entry, holding, sequence);
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn execute_resize_for_session(core: &mut RuntimeCore, task: ResizeForSessionTask, outbox: &mut Outbox) {
    let ResizeForSessionTask { map_id, sequence, size, scale_factor, reply } = task;
    let Some(entry) = begin_command(core, map_id, outbox) else {
        return reply.send(Err(missing_map()));
    };
    // A host may hand the session the target it has, such as on every frame.
    // That changes nothing, so it publishes no update, which a demand sent
    // before would draw.
    let pixel_ratio = scale_factor as f32;
    let extent = entry.core.snapshot().view.extent;
    let resized = if extent.size == size && extent.scale_factor == f64::from(pixel_ratio) {
        Ok(())
    } else {
        entry.core.set_size(size).and_then(|()| entry.core.set_pixel_ratio(pixel_ratio))
    };
    let Some((holding, entry)) = middle_command(core, map_id, sequence, outbox) else { return };
    let applied = entry.applied();
    reply.send(resized.map(|()| applied));
    end_command(entry, holding, sequence);
}

/// Handles what the map's style and renderer reported, publishes its state
/// if it changed, and sends its events. A flush with nothing to handle and no
/// change to publish costs little, so callers flush whenever they may need
/// to.
pub(crate) fn flush(core: &mut RuntimeCore, id: MapId, outbox: &mut Outbox) {
    let Some(entry) = core.maps.get_mut(&id) else { return };
    // The flush takes what the map reported so far, and what it reports from
    // now on posts another.
    entry.flush_pending.clear();
    let events = entry.core.drain_events();
    // A held clock moves only when its holder moves it, so the system's
    // clock doesn't repaint the map.
    let repaint_at = entry.core.repaint_at().filter(|_| entry.core.frame_clock().held().is_none());
    #[cfg(not(target_family = "wasm"))]
    if entry.repaint.as_ref().map(|(at, _)| *at) != repaint_at {
        if let Some((_, task)) = entry.repaint.take() {
            core.queue.cancel(task);
        }
        entry.repaint = repaint_at.map(|at| (at, post_task_at(&core.queue, at, RuntimeTask::MapRepaint(id))));
    }
    #[cfg(target_family = "wasm")]
    if entry.repaint_at != repaint_at {
        entry.repaint_at = repaint_at;
        if let Some(at) = repaint_at {
            crate::web::pump::wake_at(at);
        }
    }
    // The GeoJSON data that waits for sources that left the style, by a
    // command or a style load, is cancelled before anything reports the
    // change.
    crate::style::reconcile(entry, outbox);
    let generation = entry.core.generation();
    // The camera commands that ended report the snapshot that shows them.
    let mut ends = Vec::new();
    for end in entry.core.drain_command_ends() {
        if let Some(resolver) = entry.camera_commands.remove(&end.command) {
            ends.push((resolver, TransitionEnd { generation, ..end.end }));
        }
    }
    // Each change to the state grows the generation, so a snapshot of the
    // same generation shows the state as it is.
    let mut published = entry.published.state.lock();
    let snapshot = match &*published {
        Some(state) if state.snapshot.generation == generation => state.snapshot.clone(),
        _ => entry.core.snapshot(),
    };
    // The renderer's ground changes the map's conversions, though not
    // always its state.
    *published = Some(PublishedState { snapshot, ground: entry.core.ground() });
    drop(published);

    let mut style_outcome = None;
    let from_json = entry.pending_style.as_ref().is_some_and(|pending| pending.from_json);
    for event in &events {
        match event {
            MapEvent::StyleLoaded => style_outcome = Some(Ok(())),
            MapEvent::LoadingFailed(error) if from_json && error.is_parse() => {
                style_outcome = Some(Err(Error::invalid_argument(error.message())));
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
            .or_else(|| entry.core.take_still_image().map(|result| result.map_err(still_image_error))),
        None => None,
    };
    let still = still_outcome.and_then(|outcome| Some((outcome, entry.pending_still.take()?.resolver)));
    // The session demands a frame for the image while it waits, and lets
    // the demand go once it doesn't.
    let still_image = entry.pending_still.as_ref().and(entry.core.pending_still_image()).unwrap_or(0);
    if entry.published.still_image.swap(still_image, Ordering::SeqCst) != still_image
        && let Some(link) = &entry.session
    {
        #[cfg(not(target_family = "wasm"))]
        worker_post(&link.queue, WorkerTask::StillImageChanged);
        #[cfg(target_family = "wasm")]
        {
            let wake = Arc::clone(&link.still_wake);
            outbox.push(move || wake());
        }
    }

    let mask = entry.mask;
    let mut out_events = Vec::new();
    for event in events {
        let kind = RuntimeEventKind::Map(event);
        if mask.contains(kind.event_type()) {
            out_events.push(RuntimeEvent { source: EventSource::Map { id, generation }, kind });
        }
    }
    core.send_events(out_events, outbox);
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
#[cfg(not(target_family = "wasm"))]
pub(crate) fn repaint(core: &mut RuntimeCore, id: MapId, outbox: &mut Outbox) {
    let Some(entry) = core.maps.get_mut(&id) else { return };
    entry.repaint = None;
    // A timer set before the clock was held doesn't move the held map.
    if entry.core.repaint_at().is_some() && entry.core.frame_clock().held().is_none() {
        entry.core.trigger_repaint();
    }
    flush(core, id, outbox);
}

/// Lets go of the map `id`, after sending the events it still had.
pub(crate) fn remove(core: &mut RuntimeCore, id: MapId, done: Option<Resolver<()>>, outbox: &mut Outbox) {
    flush(core, id, outbox);
    if let Some(mut entry) = core.maps.remove(&id) {
        #[cfg(not(target_family = "wasm"))]
        if let Some((_, task)) = entry.repaint.take() {
            core.queue.cancel(task);
        }
        entry.core.set_waker(None);
        // The handles, which may outlive the map, keep no ground or
        // registered projection alive.
        if let Some(state) = &mut *entry.published.state.lock() {
            state.ground = None;
            state.snapshot.view.projection = ViewProjection::BuiltIn(ProjectionDefinition::default());
        }
        if let Some(pending) = entry.pending_style.take() {
            outbox.resolve(pending.resolver, Err(crate::rt_err!(Cancelled, "the map was released")));
        }
        if let Some(pending) = entry.pending_still.take() {
            outbox.resolve(pending.resolver, Err(crate::rt_err!(Cancelled, "the map was released")));
        }
        crate::style::release(&mut entry, outbox);
        // The map's camera changes end as closed as it drops, with no
        // snapshot to show them.
        entry.core.close_camera();
        for end in entry.core.drain_command_ends() {
            if let Some(resolver) = entry.camera_commands.remove(&end.command) {
                outbox.resolve(resolver, Ok(end.end));
            }
        }
    }
    if let Some(done) = done {
        outbox.resolve(done, Ok(()));
    }
}
