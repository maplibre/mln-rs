//! A handle to a map that lives on its runtime's thread.

mod actor;
mod shared;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use mln_engine::Registry;
use mln_engine::camera::{
    BoundOptions, Camera, CameraCommandId, CameraDelta, CameraFitArea, CameraFitOptions, CameraFitUpdate,
    CameraOptions, CameraUpdate, FreeCameraOptions, LogicalExtent, MapView, TileOptions, TransitionEnd,
    TransitionOutcome, ViewConverter, ViewportOptions,
};
use mln_engine::map::{FeatureState, FeatureStateSelector, MapMode, MapSnapshot};
use mln_engine::target::RendererFactory;
use mln_style::HostTransitionSettings;
use mln_style::error::Error;
use mln_style::expression::CubicBezierInterpolator;
use mln_style::geo::LatLngBounds;
use mln_style::size::Size;

pub(crate) use self::actor::{
    MapEntry, SessionLink, apply_command, create, flush, flush_core_events, report_held, run_command, unbind,
};
use self::actor::{PendingStill, StyleLoad, bind_core_on_queue, load_style, still_image_error};
use self::shared::{MapHandle, PublishedState, SessionReply, released};
pub(crate) use self::shared::{MapShared, Published, missing_map, style_not_loaded};
use crate::completion::{Completion, Resolver};
use crate::event::EventMask;
use crate::render::{AttachOptions, CoreFinishGuard, RenderTarget, SessionId, SessionQueue, SessionShared, build_core};
use crate::runtime::{CoreQueue, Outbox, Runtime, RuntimeCore};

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

    /// A converter for `view`, or for the map's view as of
    /// [`snapshot`](Self::snapshot) for `None`, on the ground the map drew
    /// then (`mln_engine::map::Map::ground`): it converts as the map does, in
    /// the view's projection, over terrain on the ground the renderer drew
    /// when `view` shares its coordinate system, else on the flat map. It is
    /// the caller's, and doesn't follow the map.
    ///
    /// Fails as [`snapshot`](Self::snapshot) does, and for `view` as
    /// [`MapView::to_state`](mln_engine::camera::MapView::to_state).
    pub fn view_converter(&self, view: Option<&MapView>) -> Result<ViewConverter, Error> {
        let (snapshot_view, ground) = self.published(|state| (state.snapshot.view.clone(), state.ground.clone()))?;
        Ok(ViewConverter::from_view(view.unwrap_or(&snapshot_view))?.with_ground(ground))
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

    /// Applies a gesture delta after filtering continuous axes through
    /// `detents` (`[zoom, bearing, pitch]`) against the map's live pose in
    /// command order.
    pub(crate) fn apply_gesture_delta(
        &self,
        delta: CameraDelta,
        detents: [Option<mln_engine::gestures::Detent>; 3],
    ) -> Result<Completion<Applied>, Error> {
        self.camera_command(move |map| {
            let camera = CameraOptions::from(map.camera());
            let filtered = mln_engine::gestures::apply_detents(&camera, &delta, detents);
            map.apply_camera_delta(&filtered).map_err(|error| Error::invalid_argument(error.to_string()))
        })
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
    pub fn set_bounds(&self, bounds: &BoundOptions) -> Result<Completion<Applied>, Error> {
        let bounds = *bounds;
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
                let sets_lowest_zoom = settings.viewport.north_orientation.is_some();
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
