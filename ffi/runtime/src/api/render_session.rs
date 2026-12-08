//! The life of a render session, its frame demands and results, and the work
//! it runs on its driver.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use mln_runtime::DemandMode;
use mln_style::error::{Error, ErrorKind};
use parking_lot::Mutex;

use crate::api::gpu_device::GpuDevice;
#[cfg(doc)]
use crate::api::gpu_device::GpuDeviceCapabilities;
use crate::api::map::{FrameProjection, LogicalExtent, Map, MapUpdate, MapView};
use crate::api::render_target::{
    GpuExportKind, GpuSync, GpuSyncKind, GpuSyncKinds, RenderDriverKind, RenderSessionCapabilities,
    RenderSessionCapabilityFlags, RenderTarget,
};
use crate::api::runtime::RenderMode;
use crate::ffi;
use crate::vocab::{Completion, NativePointer, Started, Wake, WeakWake, WebObject};

/// Options for attaching a render session to a map.
#[ffi::options]
#[derive(Clone, Debug, Default)]
pub struct RenderSessionAttachOptions {
    /// The thread that runs the session's graphics work, which depends on the
    /// target.
    ///
    /// A borrowed ring of WebGPU textures, and a XAML `SwapChainPanel` on the
    /// panel's UI thread, take [`RenderDriverKind::CallerGraphicsThread`]. An
    /// offscreen target, a window, a DirectComposition visual, and an exported
    /// ring take [`RenderDriverKind::CoreWorker`]. A web canvas and a borrowed
    /// ring of WebGL2 textures take either one: in a browser both run on the
    /// thread that loaded the library, [`RenderDriverKind::CoreWorker`] in the
    /// library's own tasks, and [`RenderDriverKind::CallerGraphicsThread`] when
    /// you service the session. A Metal layer, a Vulkan surface, an OpenGL
    /// surface, and a borrowed ring of Metal, Vulkan, D3D12, or OpenGL textures
    /// take either one too, but a build may drive these on
    /// [`RenderDriverKind::CoreWorker`] only, and fails an attach with
    /// [`RenderDriverKind::CallerGraphicsThread`] then. An attach with another
    /// driver fails as unsupported.
    pub driver: RenderDriverKind,
    /// The kinds of [`GpuSync`] that you can wait on before you read an
    /// acquired frame. The session uses one of them that its target supports.
    /// With none, the session picks a kind that names no object to wait on.
    pub producer_sync_kinds: GpuSyncKinds,
    /// Called when frame results are waiting for
    /// [`RenderSession::drain_frame_results`]. It isn't called again until a
    /// drain takes them. If the wake's call waits in a queue of yours, a drain
    /// that takes the results before the queue runs the call skips it.
    pub frame_wake: Wake,
    /// Called when the session has something new to draw. Demand a frame at
    /// your next display refresh. It isn't called again until you demand a
    /// frame, or while the session has no target. If the wake's call waits in
    /// a queue of yours, a demand before the queue runs the call skips it.
    pub redraw_wake: Wake,
    /// Called when a session driven by
    /// [`RenderDriverKind::CallerGraphicsThread`] has work for
    /// [`RenderSession::service_driver_work`]. It isn't called again until a
    /// service runs. It's never called on your graphics thread during a
    /// service: the service runs the work that comes while it runs, so you can
    /// service the session from the wake. If the wake's call waits in a
    /// queue of yours, a service before the queue runs the call skips it.
    pub driver_work_wake: Wake,
    /// Whether an exported ring keeps the depth and stencil of each frame for
    /// you, so that you can draw into the frame depth-tested against the map,
    /// as its [`FrameProjection`] says. An acquired frame's getter of the
    /// device's API, such as its Vulkan texture's, gets the frame's depth
    /// texture on the device, and its opaque file descriptor shares it across
    /// APIs when [`GpuDeviceCapabilities::depth_export_kinds`] has the ring's
    /// kind. Keeping depth costs memory bandwidth, most on tile-based GPUs. A
    /// borrowed ring keeps depth in the textures that you give it instead, a
    /// DXGI exported ring on OpenGL keeps none, and the other targets keep
    /// none, so an attach to them with [`keep_depth`](Self::keep_depth) fails
    /// as unsupported.
    pub keep_depth: bool,
}

#[ffi::export]
impl Map {
    /// Attaches a render session that renders the map into `target`.
    ///
    /// The session renders on `device`. Without a device, the session creates
    /// a device with the default options, and releases it when the session
    /// ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the target breaks a rule of its
    ///   kind, such as a borrowed ring with depth textures, but not one for
    ///   each of its textures, or when its size at the map's scale factor is
    ///   too large.
    /// - [`ErrorKind::InvalidState`] when the map already has a render
    ///   session, or a window is minimized or has no client area.
    /// - [`ErrorKind::Unsupported`] when the device's
    ///   [`GpuDeviceCapabilities::target_kinds`] lacks the target's kind, or,
    ///   without a device, when no backend of this build renders to it, when
    ///   [`RenderSessionAttachOptions::driver`] doesn't run sessions of the
    ///   target's kind, when [`RenderSessionAttachOptions::keep_depth`] is set
    ///   for a target other than an exported ring, or when a borrowed ring's
    ///   depth format
    ///   isn't one of the device's
    ///   [`GpuDeviceCapabilities::depth_stencil_formats`].
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidState`] when a window was minimized or had no
    ///   client area when the attach ran.
    /// - [`ErrorKind::Unsupported`] when the GPU or the graphics driver can't
    ///   present to the window.
    /// - [`ErrorKind::Failed`] when the session has no device and the platform
    ///   can't create one, or when the library can't create its graphics
    ///   context or present to the window.
    #[ffi(execution = operation)]
    pub fn attach(
        &self,
        target: RenderTarget,
        device: Option<&GpuDevice>,
        options: RenderSessionAttachOptions,
    ) -> Result<Started<RenderSession>, Error> {
        crate::render_session::attach(self, target, device, options)
    }
}

/// A render session: what draws a map's frames into a target, on a GPU
/// device.
#[ffi::object]
#[derive(Clone)]
pub struct RenderSession(Arc<SessionInner>);

/// What a render session and its clones share.
struct SessionInner {
    session: mln_runtime::RenderSession,
    /// The session's own number, which no other session of the process has,
    /// by which a thread that services the session keeps its driver work.
    id: u64,
    /// The session's map, whose snapshot gives the generations of the
    /// session's queries.
    map: Map,
    /// The host's wakes, whose queued calls a drain, a demand and a service
    /// withdraw. The runtime keeps them alive until the session's teardown
    /// retires them.
    wakes: SessionWakes,
    /// Whether the session's driver work finished, so that a service has
    /// none to take.
    driver_work_ended: std::sync::atomic::AtomicBool,
}

/// A session's wakes, as [`RenderSessionAttachOptions`] gives them, which
/// it holds without keeping them alive.
#[derive(Default)]
pub(crate) struct SessionWakes {
    pub(crate) frame: WeakWake,
    pub(crate) redraw: WeakWake,
    pub(crate) driver_work: WeakWake,
}

/// Disposes of the session unless it was released or disposed, so that
/// dropping the last handle never waits for the session's thread.
impl Drop for SessionInner {
    fn drop(&mut self) {
        // The only error is that the session was released or disposed
        // already.
        let _ = self.session.dispose();
    }
}

#[ffi::export]
impl RenderSession {
    /// Detaches the session from its map and frees its graphics objects.
    ///
    /// Release every acquired frame first. Pending frame demands finish as
    /// their target not being ready. Once the detach completes, the library no
    /// longer uses your graphics objects, and you can attach another session
    /// to the map. Release the session afterward.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the detach runs.
    #[ffi(execution = operation)]
    pub fn detach(&self) -> Result<Completion<()>, Error> {
        self.0.session.detach()
    }

    /// Releases the session, detaching it first when it is attached.
    ///
    /// Pending frame demands finish as their target not being ready. Once the
    /// release completes, the library no longer uses your graphics objects,
    /// and you can attach another session to the map.
    ///
    /// A session that your graphics thread drives detaches at your next
    /// service of its driver work, so keep servicing it until the release
    /// completes. When the session isn't attached, such as
    /// while it attaches or after it fails, or when you release or dispose its
    /// map before that service, the release abandons it.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] while you hold one of the session's
    ///   acquired frames, or when the session was released.
    pub fn release(&self) -> Result<Completion<()>, Error> {
        self.0.session.release()
    }

    /// Releases the session in any state, and finishes in the background.
    ///
    /// Use it from destructors and finalizers, and [`release`](Self::release)
    /// elsewhere. It ends the session as a release does, except that it
    /// abandons a session whose frames you hold, which ends those frames. Keep
    /// servicing a session that your graphics thread drives until its driver
    /// work no longer accepts it. A session that was released
    /// or disposed already is left as it is.
    pub fn dispose(&self) -> Result<Completion<()>, Error> {
        match self.0.session.dispose() {
            // The only error is that the session was released or disposed
            // already, which leaves its teardown as it is.
            Err(error) if error.kind == ErrorKind::InvalidState => {}
            result => result?,
        }
        self.0.session.ended()
    }

    /// Gives the session a window, surface, or ring to render to in place of
    /// its target, and resizes the map to it.
    ///
    /// Use it to give the session a target again after
    /// [`release_target`](Self::release_target), to move it to another window
    /// or surface, or to give a ring new textures, such as of a new size. The
    /// session renders to `target` with the device that it attached with.
    /// Once the replacement completes, the session no longer uses the old
    /// target. A borrowed ring takes only a ring of the kind it attached with,
    /// with as many textures, with depth textures only when it attached with
    /// them, and with the same formats, final layouts, and owner. An exported
    /// ring takes only an exported ring of the kind it attached with, with as
    /// many textures, and allocates new ones of `target`'s size. Release every
    /// acquired frame of a ring first.
    ///
    /// For a borrowed ring, the replacement completes with a [`GpuSync`]: wait
    /// for it before you reuse or destroy the textures that the new ring
    /// doesn't have, as [`release_target`](Self::release_target) says. When it
    /// lets go of no textures, such as after a release, the sync is
    /// [`GpuSyncKind::CpuComplete`]. The object that the sync names belongs to
    /// the session, as [`release_target`](Self::release_target) says. For
    /// another target, the completion has no value.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the target breaks a rule of its
    ///   kind, when its size at the session's scale factor is too large, when
    ///   a ring gets more or fewer textures than it attached with, when a
    ///   borrowed ring gets depth textures but not one for each texture, or
    ///   when an exported ring gets export kinds without its own.
    /// - [`ErrorKind::InvalidState`] when a window is minimized or has no
    ///   client area, or while you hold one of a ring's acquired frames.
    /// - [`ErrorKind::Unsupported`] when the session renders offscreen, when
    ///   `target` is offscreen, when a session that presents gets a ring, a
    ///   borrowed ring gets anything else, or an exported ring gets anything
    ///   else, or when no backend of this build renders to the target's kind.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::InvalidState`] when a window was minimized or had no
    ///   client area when the replacement ran.
    /// - [`ErrorKind::Unsupported`] when the session's device can't render to
    ///   `target`, the new target needs a different color format or
    ///   pre-rotation support than the old one, or a borrowed ring's new
    ///   textures differ from the old ones in their formats, final layouts, or
    ///   owner, or in having depth textures. Attach a new session instead.
    /// - [`ErrorKind::Failed`] when the library can't render to the new
    ///   target.
    #[ffi(execution = operation)]
    pub fn set_target(&self, target: RenderTarget) -> Result<Completion<Option<GpuSync>>, Error> {
        crate::render_session::set_target(self, target)
    }

    /// Runs the session's ready graphics work on your graphics thread.
    ///
    /// Use it for a session that
    /// [`RenderDriverKind::CallerGraphicsThread`] drives. Call it each time
    /// [`RenderSessionAttachOptions::driver_work_wake`] is called, even while
    /// you demand no frames, until a detach, release, or disposal of the
    /// session finishes. It returns once no work is ready.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Busy`] when called while a service of the session
    ///   already runs on this thread, from a callback that the service runs.
    /// - [`ErrorKind::InvalidState`] when a core worker drives the session.
    /// - [`ErrorKind::TargetLost`] once an abandon of the session took effect.
    #[ffi(thread_bound, after_release)]
    pub fn service_driver_work(&self) -> Result<(), Error> {
        crate::render_session::service(self)
    }
}

#[ffi::export]
impl RenderSession {
    /// Stops the session right away, without running its pending graphics
    /// work.
    ///
    /// Use it when the target's graphics objects are going away and a detach
    /// can't finish first. Pending work fails as the target being lost, and
    /// pending frame demands finish as their target not being ready. Once the
    /// call returns, the library no longer uses your graphics objects, and you
    /// can attach another session to the map. Release the session afterward.
    ///
    /// Abandon keeps the session's OpenGL and WebGPU objects until the
    /// process exits, and reports how many it kept. Detach the session
    /// instead to free them.
    ///
    /// A session lets go of your graphics objects later when you call this on
    /// the thread that runs its graphics work: from a callback that the
    /// session runs there, once the callback returns, and for a session that
    /// your graphics thread drives, at your next service of its driver work.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Busy`] while a service of the session's driver work
    ///   runs on another thread, or while a view of one of its acquired
    ///   frames is open.
    /// - [`ErrorKind::InvalidState`] when the session was detached,
    ///   abandoned, released, or disposed.
    pub fn abandon(&self) -> Result<RenderAbandonResult, Error> {
        Ok(RenderAbandonResult::kept(self.inner().abandon()?))
    }
}

/// What an abandon of a render session did with its graphics objects.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum RenderAbandonDisposition {
    Clean = 0,
    /// It kept some objects that it couldn't destroy safely. They stay
    /// allocated until the process exits.
    Quarantined = 1,
}

/// The outcome of an abandon of a render session.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RenderAbandonResult {
    pub disposition: RenderAbandonDisposition,
    pub quarantined_resource_count: u32,
}

impl RenderAbandonResult {
    /// The outcome of an abandon that kept `kept` graphics objects until the
    /// process exits.
    #[must_use]
    pub const fn kept(kept: u32) -> Self {
        let disposition =
            if kept == 0 { RenderAbandonDisposition::Clean } else { RenderAbandonDisposition::Quarantined };
        Self { disposition, quarantined_resource_count: kept }
    }
}

impl RenderSession {
    /// The session of `session` on `map`, which keeps `wakes` alive while
    /// it lives.
    pub(crate) fn new(session: mln_runtime::RenderSession, map: Map, wakes: SessionWakes) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        Self(Arc::new(SessionInner {
            session,
            id,
            map,
            wakes,
            driver_work_ended: std::sync::atomic::AtomicBool::new(false),
        }))
    }

    /// The session's wakes.
    pub(crate) fn wakes(&self) -> &SessionWakes {
        &self.0.wakes
    }

    /// The session's own number, which no other session of the process has.
    pub(crate) fn id(&self) -> u64 {
        self.0.id
    }

    /// Whether the session's driver work finished, so that a service has
    /// none to take.
    pub(crate) fn driver_work_ended(&self) -> &std::sync::atomic::AtomicBool {
        &self.0.driver_work_ended
    }

    /// The wrapped session of mln-rs's Rust API, for adapter code outside
    /// the binding surface.
    #[must_use]
    pub fn inner(&self) -> &mln_runtime::RenderSession {
        &self.0.session
    }

    /// The session's map.
    #[must_use]
    pub fn map(&self) -> &Map {
        &self.0.map
    }
}

impl std::fmt::Debug for RenderSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("RenderSession").field(&self.0.session).finish()
    }
}

/// Where a render session is in its life.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum RenderSessionState {
    Attaching = 1,
    Attached = 2,
    Detaching = 3,
    Detached = 4,
    Failed = 5,
    Abandoned = 6,
}

impl From<mln_runtime::RenderSessionState> for RenderSessionState {
    fn from(state: mln_runtime::RenderSessionState) -> Self {
        match state {
            mln_runtime::RenderSessionState::Attaching => Self::Attaching,
            mln_runtime::RenderSessionState::Attached => Self::Attached,
            mln_runtime::RenderSessionState::Detaching => Self::Detaching,
            mln_runtime::RenderSessionState::Detached => Self::Detached,
            mln_runtime::RenderSessionState::Failed => Self::Failed,
            mln_runtime::RenderSessionState::Abandoned => Self::Abandoned,
        }
    }
}

/// How a frame demand behaves.
///
/// Without flags, a demand draws a frame when the map changed since the last
/// one, and otherwise finishes as having no update. A session with a surface
/// target shows each frame that it draws.
#[ffi::flags(
    bits(
        /// Draws a frame even when nothing changed since the last one. It
        /// can't be combined with [`FrameDemandFlags::WAIT_FOR_UPDATE`].
        FORCE = 0,
        /// When the map has nothing new to draw, waits for its next update
        /// instead of finishing as having no update.
        WAIT_FOR_UPDATE = 1,
    ),
    c_bit_prefix = "frame_demand",
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FrameDemandFlags(u32);

/// The token of the frame results of the demand that a session holds for a
/// still image of its map, which says how that demand runs. Your own demands
/// can't use it.
#[ffi::constant]
pub const FRAME_DEMAND_TOKEN_STILL_IMAGE: u64 = 18_446_744_073_709_551_615;

/// The token of the frame results of the demands of a session's frame
/// pacing, which [`RenderSession::set_frame_pacing`] sets. Your own demands
/// can't use it.
#[ffi::constant]
pub const FRAME_DEMAND_TOKEN_PACED: u64 = 18_446_744_073_709_551_614;

/// A demand for one frame.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FrameDemand {
    pub flags: FrameDemandFlags,
    /// A value of your choice that the demand's frame result carries, other
    /// than [`FRAME_DEMAND_TOKEN_STILL_IMAGE`] and
    /// [`FRAME_DEMAND_TOKEN_PACED`].
    pub token: u64,
}

impl TryFrom<FrameDemand> for mln_runtime::FrameDemand {
    type Error = Error;

    fn try_from(demand: FrameDemand) -> Result<Self, Error> {
        let force = demand.flags.contains(FrameDemandFlags::FORCE);
        let mode = match (force, demand.flags.contains(FrameDemandFlags::WAIT_FOR_UPDATE)) {
            (false, false) => DemandMode::IfChanged,
            (true, false) => DemandMode::Force,
            (false, true) => DemandMode::WaitForUpdate,
            (true, true) => {
                return Err(Error::invalid_argument("a frame demand that waits for a map update cannot force"));
            }
        };
        match demand.token {
            FRAME_DEMAND_TOKEN_STILL_IMAGE => {
                return Err(Error::invalid_argument("the token is reserved for still images"));
            }
            FRAME_DEMAND_TOKEN_PACED => return Err(Error::invalid_argument("the token is reserved for paced frames")),
            _ => {}
        }
        Ok(Self::new(mode, demand.token))
    }
}

/// Options for a render session's frame pacing.
#[ffi::options]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FramePacingOptions {
    /// The most frames per second that the library demands, greater than
    /// zero. It skips display refreshes to stay within it. By default, it can
    /// demand a frame at every refresh.
    #[ffi(bit = 0)]
    pub maximum_frames_per_second: Option<u32>,
    /// The `NSView*` on macOS, or the `UIView*` on iOS and tvOS, that shows
    /// the session's frames, to pace them to its window's display rather than
    /// the main one. On iOS and tvOS, set the pacing again when the scene
    /// moves to another screen, as `windowScene:didUpdateEffectiveGeometry:`
    /// reports.
    #[ffi(bit = 1)]
    pub view: Option<NativePointer>,
}

/// How a frame demand finished.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum RenderResult {
    Rendered = 0,
    /// The map had nothing new to draw.
    NoUpdate = 1,
    /// The target couldn't take a frame, such as while a window is hidden or
    /// destroyed, or after a release of the session's target. Demand a frame
    /// again later.
    TargetNotReady = 2,
    /// A later demand with the same flags replaced this one.
    Superseded = 3,
    /// The session failed, and its failure says why. Once a release of the
    /// session completes, you can attach a new session.
    Failed = 4,
}

impl From<mln_runtime::FrameDisposition> for RenderResult {
    fn from(disposition: mln_runtime::FrameDisposition) -> Self {
        match disposition {
            mln_runtime::FrameDisposition::Rendered => Self::Rendered,
            mln_runtime::FrameDisposition::NoUpdate => Self::NoUpdate,
            mln_runtime::FrameDisposition::TargetNotReady => Self::TargetNotReady,
            mln_runtime::FrameDisposition::Superseded => Self::Superseded,
            mln_runtime::FrameDisposition::Failed => Self::Failed,
        }
    }
}

/// How one frame demand finished.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderFrameResult {
    pub disposition: RenderResult,
    /// The token of your demand, [`FRAME_DEMAND_TOKEN_PACED`] for a demand of
    /// the session's frame pacing, or [`FRAME_DEMAND_TOKEN_STILL_IMAGE`] for
    /// the session's demand of a still image.
    pub token: u64,
    /// The map update that a rendered frame shows. The frame includes a
    /// command's change when this is at least the command's
    /// [`MapUpdate::render_update_generation`].
    pub map_update_generation: u64,
    pub generation: u64,
    pub frame_generation: u64,
    pub needs_repaint: bool,
    /// The camera and extent that a rendered frame shows. None for a demand
    /// that rendered nothing.
    #[ffi(bit = 0)]
    pub view: Option<MapView>,
    /// Where a rendered frame drew the map, for drawing into its frame with
    /// depth. None for a demand that rendered nothing.
    #[ffi(bit = 1)]
    pub frame_projection: Option<FrameProjection>,
    pub mode: RenderMode,
}

impl RenderFrameResult {
    /// The result of `result`, whose view reports the scale factor that the
    /// map was created with, `initial_scale_factor`, as its caller gave it.
    #[must_use]
    pub fn new(result: &mln_runtime::FrameResult, initial_scale_factor: f64) -> Self {
        Self {
            disposition: result.disposition.into(),
            token: match result.origin {
                mln_runtime::DemandOrigin::Host(token) => token,
                mln_runtime::DemandOrigin::Paced => FRAME_DEMAND_TOKEN_PACED,
                mln_runtime::DemandOrigin::StillImage => FRAME_DEMAND_TOKEN_STILL_IMAGE,
            },
            map_update_generation: result.map_update_generation,
            generation: result.generation,
            frame_generation: result.frame_generation,
            needs_repaint: result.needs_repaint,
            view: result.view.as_ref().map(|view| {
                let mut view = MapView::from(view);
                view.extent.scale_factor =
                    crate::map::exact_scale_factor(initial_scale_factor, view.extent.scale_factor);
                view
            }),
            frame_projection: result.projection.as_ref().map(FrameProjection::from),
            mode: result.mode,
        }
    }
}

/// The state of a render session at one moment.
#[ffi::record(sized)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderSessionSnapshot {
    pub state: RenderSessionState,
    /// The target's logical size, and the map's scale factor.
    pub extent: LogicalExtent,
    pub generation: u64,
    pub frame_generation: u64,
    pub acquired_frame_count: u32,
    /// Why the session failed: a lost target, or a failure for another
    /// reason. None until it fails.
    pub failure: Option<ErrorKind>,
    /// Whether the session is attached and has a target to render to. It's
    /// false from when [`RenderSession::release_target`] completes until you
    /// give the session a new target.
    pub has_target: bool,
}

#[ffi::export]
impl RenderSession {
    /// Reads what the session supports.
    pub fn get_capabilities(&self) -> Result<RenderSessionCapabilities, Error> {
        let capabilities = self.inner().capabilities()?;
        let flag = |set: bool, flag| if set { flag } else { RenderSessionCapabilityFlags::NONE };
        Ok(RenderSessionCapabilities {
            driver: match capabilities.driver {
                mln_runtime::Driver::CoreWorker => RenderDriverKind::CoreWorker,
                mln_runtime::Driver::CallerThread => RenderDriverKind::CallerGraphicsThread,
            },
            texture_ring_depth: capabilities.texture_ring_depth,
            flags: flag(capabilities.frame_acquisition, RenderSessionCapabilityFlags::FRAME_ACQUISITION)
                .union(flag(capabilities.readback, RenderSessionCapabilityFlags::READBACK))
                .union(flag(capabilities.presentation, RenderSessionCapabilityFlags::PRESENTATION)),
            // A session whose frames don't leave it has nothing to wait on.
            producer_sync_kind: capabilities.producer_sync_kind.map_or(GpuSyncKind::CpuComplete, GpuSyncKind::from),
            consumer_sync_kinds: capabilities.consumer_sync_kinds.into(),
            export_kind: capabilities.export_kind.map_or(GpuExportKind::None, GpuExportKind::from),
        })
    }

    /// Reads the session's current state.
    pub fn get_snapshot(&self) -> Result<RenderSessionSnapshot, Error> {
        let snapshot = self.inner().snapshot()?;
        Ok(RenderSessionSnapshot {
            state: snapshot.state.into(),
            extent: LogicalExtent {
                width: snapshot.extent.size.width,
                height: snapshot.extent.size.height,
                scale_factor: crate::map::exact_scale_factor(
                    self.map().initial_scale_factor(),
                    snapshot.extent.scale_factor,
                ),
            },
            generation: snapshot.generation,
            frame_generation: snapshot.frame_generation,
            acquired_frame_count: snapshot.acquired_frames,
            failure: snapshot.failure.map(|error| match error.kind {
                ErrorKind::TargetLost => ErrorKind::TargetLost,
                _ => ErrorKind::Failed,
            }),
            has_target: snapshot.has_target,
        })
    }

    /// Reads the message of the error that made the session fail.
    ///
    /// [`RenderSessionSnapshot::failure`] reports the error's kind. The
    /// message is empty while the session hasn't failed, and doesn't change
    /// once it fails.
    pub fn get_failure(&self) -> Result<String, Error> {
        let snapshot = self.inner().snapshot()?;
        Ok(snapshot.failure.map(|error| error.message).unwrap_or_default())
    }

    /// Asks the session to render a frame.
    ///
    /// The frame shows the map commands that you sent before the call,
    /// except the changes that an open command group holds back, and the
    /// map's camera animations as they are at the time of the call. Demand
    /// each frame when the display is ready for it, so that animations move
    /// evenly. Frame pacing does that for you.
    ///
    /// You can call it once the attach call returns. While the attach runs,
    /// the demand waits for it to complete. Every demand finishes with one
    /// frame result that carries its token, which a drain of the session's
    /// frame results takes. A demand that doesn't force a frame replaces
    /// each pending demand with the same flags.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the token is
    ///   [`FRAME_DEMAND_TOKEN_STILL_IMAGE`] or [`FRAME_DEMAND_TOKEN_PACED`],
    ///   or the flags both force and wait for an update.
    /// - [`ErrorKind::TargetLost`] when the session failed because it lost
    ///   its target.
    /// - [`ErrorKind::Failed`] when the session failed for another reason.
    /// - [`ErrorKind::InvalidState`] when you detached, abandoned, released,
    ///   or disposed the session, or discarded a frame from every texture of
    ///   its ring.
    pub fn demand_frame(&self, demand: FrameDemand) -> Result<(), Error> {
        let demand = demand.try_into()?;
        self.0.wakes.redraw.answer(|| self.inner().demand_frame(demand))
    }

    /// Paces the session's frames to the display.
    ///
    /// At the first display refresh after the session has something new to
    /// draw (or immediately when an update lands just after an active
    /// follow-up refresh), the library demands a frame without flags and with
    /// [`FRAME_DEMAND_TOKEN_PACED`], unless you demanded one first. Each call
    /// replaces the session's pacing, which
    /// [`stop_frame_pacing`](Self::stop_frame_pacing) stops. You can call it
    /// once the attach call returns.
    ///
    /// On iOS, macOS, and tvOS, the library uses a `CADisplayLink` on a
    /// thread of its own. With a [view](FramePacingOptions::view), call it on
    /// the main thread. The library asks the system for the frame rate
    /// limit's refresh rate. On iPhone, a rate above 60 needs
    /// `CADisableMinimumFrameDurationOnPhone` in the app's `Info.plist`.
    ///
    /// On Android, the library uses `AChoreographer` on a thread of its own,
    /// from any thread. `AChoreographer` can stop while the phone's display
    /// is off, even while a Surface on another display, such as an Android
    /// Auto projection, still shows the map. The library then keeps demanding
    /// frames from a timer on that thread, within the frame rate limit, until
    /// vsyncs arrive again.
    ///
    /// On OpenHarmony, the library uses `OH_NativeVSync`, from any thread.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the
    ///   [frame rate limit](FramePacingOptions::maximum_frames_per_second)
    ///   is zero.
    /// - [`ErrorKind::Unsupported`] on the other platforms, such as visionOS,
    ///   Linux, and Windows, where the library has no source of display
    ///   refreshes, on macOS before 14, and for a
    ///   [view](FramePacingOptions::view) on a platform other than macOS,
    ///   iOS, and tvOS.
    /// - [`ErrorKind::TargetLost`] when the session failed because it lost
    ///   its target.
    /// - [`ErrorKind::Failed`] when the session failed for another reason, on
    ///   iOS, macOS, and tvOS when the system has no display to follow, and
    ///   on Android and OpenHarmony when the system can't report the
    ///   display's refreshes to the process.
    /// - [`ErrorKind::InvalidState`] when you attached the session with a
    ///   redraw wake, or detached, abandoned, released, or disposed it, and
    ///   for a [view](FramePacingOptions::view) off the main thread or, on iOS
    ///   and tvOS, in no window.
    pub fn set_frame_pacing(&self, options: FramePacingOptions) -> Result<(), Error> {
        let pacer = crate::render_session::frame_pacer(options)?;
        self.inner().set_frame_pacer(Some(pacer))
    }

    /// Stops the session's frame pacing, if it has one.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session failed because it lost
    ///   its target.
    /// - [`ErrorKind::Failed`] when the session failed for another reason.
    /// - [`ErrorKind::InvalidState`] when you attached the session with a
    ///   redraw wake, or detached, abandoned, released, or disposed it.
    pub fn stop_frame_pacing(&self) -> Result<(), Error> {
        self.inner().set_frame_pacer(None)
    }

    /// Takes the frame results that the session has queued, which are none
    /// when no result is queued.
    pub fn drain_frame_results(&self) -> Result<Vec<RenderFrameResult>, Error> {
        let initial_scale_factor = self.map().initial_scale_factor();
        let results = self.0.wakes.frame.answer(|| self.inner().drain_frame_results())?;
        Ok(results.iter().map(|result| RenderFrameResult::new(result, initial_scale_factor)).collect())
    }

    /// Resizes the session's target and its map, and sets the map's scale
    /// factor.
    ///
    /// Use it when the window changes size, or moves to a display with
    /// another scale factor. The map keeps its loaded tiles, and draws its
    /// next frame at the new size and scale factor. You can call it once the
    /// attach call returns. While the attach runs, the resize waits for it to
    /// complete.
    ///
    /// An exported ring gets textures of the new size. The frames that you
    /// hold keep their textures, of the old size, until you release or
    /// discard them.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when the extent has no size, its scale
    ///   factor isn't finite and positive, or its physical size is too large.
    /// - [`ErrorKind::Unsupported`] when the session renders into a borrowed
    ///   ring. Give it new textures of the new size instead.
    /// - [`ErrorKind::InvalidState`] when the session failed, or you detached,
    ///   abandoned, released, or disposed it.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the resize applies.
    #[ffi(execution = command)]
    pub fn resize(&self, extent: LogicalExtent) -> Result<Completion<MapUpdate>, Error> {
        let extent = mln_runtime::LogicalExtent::try_from(extent)?;
        if extent.physical_size().is_none() {
            return Err(Error::invalid_argument("scaled extent dimensions are too large"));
        }
        Ok(self.inner().resize(extent)?.map(MapUpdate::from))
    }

    /// Lets go of the session's surface or textures, and keeps the rest of
    /// the session.
    ///
    /// Use it when the platform takes a surface away, such as when your app
    /// goes to the background. Release every acquired frame first. Frame
    /// demands that are still pending, and later ones until you give the
    /// session a new target, finish as their target not being ready. Once the
    /// release of a window or surface completes, you can destroy it. An
    /// Android or OpenHarmony window can go away sooner, as its target says.
    ///
    /// For a borrowed ring, the release completes with a [`GpuSync`] of the
    /// session's producer sync kind, or [`GpuSyncKind::CpuComplete`] when the
    /// session has no textures since an earlier release. Wait for it before
    /// you reuse or destroy the textures, as you wait for an acquired frame's
    /// producer sync: for [`GpuSyncKind::QueueOrder`], destroy them once work
    /// that you submit to the queue after the completion has finished. The
    /// session's GPU work on the textures, and its waits for the consumer
    /// syncs that you released its frames with, end there, so keep those
    /// syncs until then too. The session keeps nothing of the released
    /// textures: a texture that a later target gives it again is a new one,
    /// even one that you discarded a frame of. For another target, the
    /// completion has no value.
    ///
    /// The object that the sync names belongs to the session. It stays valid
    /// until the session's next release or replacement of its target
    /// completes, until a detach or release of the session completes, or
    /// until an abandon of it returns.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the session renders offscreen.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the release runs.
    /// - [`ErrorKind::Failed`] when the session can't submit its work on a
    ///   borrowed ring's textures. It keeps them then.
    #[ffi(execution = operation)]
    pub fn release_target(&self) -> Result<Completion<Option<GpuSync>>, Error> {
        let completion = self.inner().release_target()?;
        Ok(completion.map(|sync| sync.map(GpuSync::from)))
    }

    /// Ends the session's pending frame demands and waits for its earlier
    /// work.
    ///
    /// Frame demands that haven't started, including those that wait for a
    /// map update, finish as having no update.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the barrier runs.
    #[ffi(execution = operation)]
    pub fn barrier(&self) -> Result<Completion<()>, Error> {
        self.inner().barrier()
    }

    /// Frees memory that the session's renderer can rebuild, such as caches.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the work runs.
    #[ffi(execution = operation)]
    pub fn reduce_memory_use(&self) -> Result<Completion<()>, Error> {
        self.inner().reduce_memory_use()
    }

    /// Clears the data that the session's renderer holds, such as loaded
    /// tiles, and draws the map again.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the work runs.
    #[ffi(execution = operation)]
    pub fn clear_data(&self) -> Result<Completion<()>, Error> {
        self.inner().clear_data()
    }

    /// Logs debugging information about the session's renderer.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session loses its target before
    ///   the work runs.
    #[ffi(execution = operation)]
    pub fn dump_debug_logs(&self) -> Result<Completion<()>, Error> {
        self.inner().dump_debug_logs()
    }
}

#[ffi::export]
impl RenderSession {
    /// Takes the newest rendered frame from the session's texture ring, if
    /// one is ready.
    ///
    /// Older frames that you haven't acquired are dropped, and the session
    /// can render over a frame before you acquire it. While you hold a frame
    /// in every texture of the ring, new frames wait until you release one.
    /// When no frame is ready, it succeeds with none.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`] when the session's capabilities lack
    ///   [`RenderSessionCapabilityFlags::FRAME_ACQUISITION`].
    /// - [`ErrorKind::TargetLost`] when the session failed because it lost
    ///   its target.
    /// - [`ErrorKind::Failed`] when the session failed for another reason.
    /// - [`ErrorKind::InvalidState`] when you detached, abandoned, released,
    ///   or disposed the session.
    pub fn acquire_frame(&self) -> Result<Option<AcquiredFrame>, Error> {
        let Some(frame) = self.inner().acquire_frame()? else {
            return Ok(None);
        };
        Ok(Some(AcquiredFrame::new(frame, self.map().initial_scale_factor())))
    }
}

/// A rendered frame that you hold to read or show.
///
/// The frame's texture stays the session's: the session renders into it
/// again once you give the frame back with [`release`](Self::release), or
/// never again until the ring's release with [`discard`](Self::discard).
/// Dropping a frame that you neither released nor discarded discards it.
#[ffi::object]
#[derive(Clone)]
pub struct AcquiredFrame(Arc<FrameInner>);

/// What an acquired frame and its views share.
struct FrameInner {
    held: Mutex<Held>,
    /// The scale factor that the session's map was created with, which the
    /// frame's view reports exactly.
    initial_scale_factor: f64,
    /// The web objects of a WebGL2 frame's color and depth textures, which
    /// live as long as the frame and its views.
    web_gl_textures: [Option<WebObject>; 2],
}

/// The frame of an acquired frame, and the views open on it.
struct Held {
    /// The frame, until you release or discard it.
    frame: Option<mln_runtime::AcquiredFrame>,
    /// A frame that you discarded while a view was open on it, which the
    /// session takes back once the last view ends.
    discarded: Option<mln_runtime::AcquiredFrame>,
    /// The views that keep the frame in place.
    views: u32,
}

impl Drop for FrameInner {
    fn drop(&mut self) {
        let held = self.held.get_mut();
        // The host may still read a frame that it never gave back.
        if let Some(frame) = held.frame.take().or_else(|| held.discarded.take()) {
            frame.discard();
        }
        #[cfg(all(target_family = "wasm", feature = "gl"))]
        for object in self.web_gl_textures.iter().flatten() {
            crate::web::release(object.get());
        }
    }
}

#[ffi::export]
impl AcquiredFrame {
    /// Reads the frame result of the frame.
    ///
    /// It succeeds whatever the session's state.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when you released or discarded the
    ///   frame.
    pub fn get_result(&self) -> Result<RenderFrameResult, Error> {
        self.with(|frame| Ok(RenderFrameResult::new(frame.result(), self.0.initial_scale_factor)))
    }

    /// Reads what to wait for before you read the frame's texture.
    ///
    /// The object that the sync names belongs to the session. It stays valid
    /// until you release or discard the frame, or the session is abandoned
    /// or disposed. A view from [`view_begin`](Self::view_begin) keeps it
    /// valid until the view ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    pub fn get_producer_sync(&self) -> Result<GpuSync, Error> {
        self.with_live(|frame| Ok(frame.producer_sync().into()))
    }

    /// Gives the frame back to the session once you're done reading it.
    ///
    /// `consumer_completion` says when your GPU work on the texture, and on
    /// its depth texture, finishes. Pass [`GpuSyncKind::CpuComplete`] when
    /// that work has already finished, or a [`GpuSyncKind::SyncFd`] of -1,
    /// which Vulkan exports for a semaphore that is already signaled. The
    /// session waits for that point before it renders into the textures
    /// again. If that wait fails, such as for an OpenGL fence outside the
    /// session's share group, the session fails.
    ///
    /// Once the release succeeds, the session owns the sync file descriptor
    /// or the OpenGL fence that `consumer_completion` names. After a failure,
    /// they stay yours.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `consumer_completion` names no
    ///   object of a kind that names one, or a sync file that is neither a
    ///   file descriptor nor -1.
    /// - [`ErrorKind::Busy`] while a view of the frame is open.
    /// - [`ErrorKind::Unsupported`] when
    ///   [`RenderSessionCapabilities::consumer_sync_kinds`] lacks the kind
    ///   of `consumer_completion`.
    #[ffi(retires)]
    pub fn release(&self, consumer_completion: GpuSync) -> Result<(), Error> {
        let sync = consumer_sync(consumer_completion)?;
        let frame = {
            let mut held = self.0.held.lock();
            if held.views != 0 {
                return Err(Error::new(ErrorKind::Busy, "acquired frame has active borrowed views"));
            }
            let frame = held.frame.as_ref().ok_or_else(released)?;
            if !frame.accepts(sync.kind) {
                return Err(Error::unsupported("render backend does not support this gpu sync kind"));
            }
            held.frame.take().ok_or_else(released)?
        };
        // The release takes the session's lock and may wake the host, so the
        // frame's lock isn't held through it.
        let Err((frame, consumer, error)) = frame.release(consumer(sync)) else {
            return Ok(());
        };
        // The host keeps the sync file of a release that fails.
        #[cfg(unix)]
        if let Some(file) = consumer.sync_file {
            let _ = std::os::fd::IntoRawFd::into_raw_fd(file);
        }
        #[cfg(not(unix))]
        let _ = consumer;
        self.0.held.lock().frame = Some(frame);
        Err(error)
    }

    /// Gives up the frame without saying when your GPU stops reading it.
    ///
    /// Because your GPU may still read the frame's texture, the session never
    /// renders into that texture again, even when
    /// [`RenderSession::set_target`] gives it the texture again, until
    /// [`RenderSession::release_target`] releases the ring. A view that is
    /// open on the frame keeps the frame's sync objects in place until it
    /// ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when you released or discarded the
    ///   frame.
    #[ffi(retires)]
    pub fn discard(&self) -> Result<(), Error> {
        let mut held = self.0.held.lock();
        let frame = held.frame.take().ok_or_else(released)?;
        // A view keeps the frame's sync objects in place until it ends.
        if held.views != 0 {
            held.discarded = Some(frame);
            return Ok(());
        }
        drop(held);
        frame.discard();
        Ok(())
    }

    /// Keeps the frame's texture and sync objects in place while you use
    /// them.
    ///
    /// Until the view ends, [`release`](Self::release) and
    /// [`RenderSession::abandon`] fail as busy, and a disposal of the session
    /// keeps the frame's objects.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::TargetLost`] when the session failed, or you detached,
    ///   abandoned, or disposed it.
    /// - [`ErrorKind::InvalidState`] when you released or discarded the
    ///   frame.
    pub fn view_begin(&self) -> Result<AcquiredFrameView, Error> {
        let mut held = self.0.held.lock();
        let frame = held.frame.as_ref().ok_or_else(released)?;
        // The session counts the view, and checks that it can still render,
        // in one step with an abandon's check of the count.
        let view = frame.view()?;
        held.views += 1;
        Ok(AcquiredFrameView(Arc::new(ViewInner { frame: Arc::clone(&self.0), view: Some(view) })))
    }
}

impl AcquiredFrame {
    /// The frame of `frame`, of a session whose map was created with
    /// `initial_scale_factor`.
    fn new(frame: mln_runtime::AcquiredFrame, initial_scale_factor: f64) -> Self {
        #[cfg_attr(
            not(all(target_family = "wasm", feature = "gl")),
            expect(unused_mut, reason = "only a WebGL2 frame has web objects")
        )]
        let mut web_gl_textures = [None, None];
        #[cfg(all(target_family = "wasm", feature = "gl"))]
        if let Some(mln_runtime::FrameTextureKind::WebGl { texture, depth, .. }) =
            frame.texture().map(|texture| &texture.kind)
        {
            let insert =
                |texture: &mln_gl::WebTexture| WebObject::new(crate::web::insert(texture.raw().clone().into()));
            web_gl_textures = [insert(texture), depth.as_ref().and_then(insert)];
        }
        let held = Held { frame: Some(frame), discarded: None, views: 0 };
        Self(Arc::new(FrameInner { held: Mutex::new(held), initial_scale_factor, web_gl_textures }))
    }

    /// Runs `read` on the frame, until you release or discard it.
    pub(crate) fn with<R>(
        &self,
        read: impl FnOnce(&mln_runtime::AcquiredFrame) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let held = self.0.held.lock();
        read(held.frame.as_ref().ok_or_else(released)?)
    }

    /// Runs `read` on the frame while its session can still render: the
    /// frame's objects are valid until then.
    pub(crate) fn with_live<R>(
        &self,
        read: impl FnOnce(&mln_runtime::AcquiredFrame) -> Result<R, Error>,
    ) -> Result<R, Error> {
        self.with(|frame| {
            if !frame.session_live() {
                return Err(Error::target_lost("the render session failed, or was detached, abandoned, or disposed"));
            }
            read(frame)
        })
    }

    /// The scale factor that the session's map was created with.
    pub(crate) fn initial_scale_factor(&self) -> f64 {
        self.0.initial_scale_factor
    }

    /// The web objects of a WebGL2 frame's color and depth textures.
    pub(crate) fn web_gl_textures(&self) -> [Option<WebObject>; 2] {
        self.0.web_gl_textures
    }
}

impl std::fmt::Debug for AcquiredFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("AcquiredFrame").field(&self.0.held.lock().frame).finish()
    }
}

/// A view that keeps an acquired frame's texture and sync objects in place
/// until it ends.
///
/// # Release
///
/// Once the frame's last view ends, [`AcquiredFrame::release`] and
/// [`RenderSession::abandon`] no longer fail as busy, and a frame that you
/// discarded while a view was open returns to its session.
#[ffi::object(c_release = "acquired_frame_view_end")]
#[derive(Clone)]
pub struct AcquiredFrameView(Arc<ViewInner>);

/// The frame that a view keeps in place, and the session's count of it.
struct ViewInner {
    frame: Arc<FrameInner>,
    view: Option<mln_runtime::FrameView>,
}

impl Drop for ViewInner {
    fn drop(&mut self) {
        let discarded = {
            let mut held = self.frame.held.lock();
            drop(self.view.take());
            held.views = held.views.saturating_sub(1);
            if held.views == 0 { held.discarded.take() } else { None }
        };
        if let Some(frame) = discarded {
            frame.discard();
        }
    }
}

impl std::fmt::Debug for AcquiredFrameView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcquiredFrameView").finish_non_exhaustive()
    }
}

fn released() -> Error {
    Error::invalid_state("acquired frame was already released")
}

/// The sync of the host's `sync`, a sync file of -1 as a finished read.
fn consumer_sync(sync: GpuSync) -> Result<mln_runtime::GpuSync, Error> {
    let kind = mln_runtime::SyncKind::from(sync.kind);
    if kind == mln_runtime::SyncKind::SyncFd {
        // A sync file of -1 is a finished read, which every session takes.
        return Ok(match sync_file_descriptor(sync.handle)? {
            Some(_) => mln_runtime::GpuSync { kind, handle: sync.handle, value: sync.value },
            None => mln_runtime::GpuSync::of(mln_runtime::SyncKind::CpuComplete),
        });
    }
    if kind.names_object() && sync.handle == 0 {
        return Err(Error::invalid_argument("consumer synchronization must have a nonzero handle"));
    }
    Ok(mln_runtime::GpuSync { kind, handle: sync.handle, value: sync.value })
}

/// The descriptor of a sync file that `handle` names, an `int` widened with
/// or without its sign: `None` for -1, as Vulkan exports for a semaphore
/// that is already signaled.
///
/// Fails with [`ErrorKind::InvalidArgument`] for another negative value, or
/// one that is no `int`.
fn sync_file_descriptor(handle: u64) -> Result<Option<i32>, Error> {
    let fd = i32::try_from(handle as i64).ok().or_else(|| (handle == u64::from(u32::MAX)).then_some(-1));
    match fd {
        Some(-1) => Ok(None),
        Some(fd) if fd >= 0 => Ok(Some(fd)),
        _ => Err(Error::invalid_argument("a sync file's handle must be a file descriptor, or -1")),
    }
}

/// The consumer sync of `sync`, which takes the sync file that it names.
fn consumer(sync: mln_runtime::GpuSync) -> mln_runtime::ConsumerSync {
    #[cfg(unix)]
    if let Ok(Some(fd)) = sync_file_descriptor(sync.handle)
        && sync.kind == mln_runtime::SyncKind::SyncFd
    {
        use std::os::fd::FromRawFd as _;
        // SAFETY: a release hands the session the sync file that its sync
        // names, which the host vouches is its own to hand over, and which
        // a release that fails hands back.
        #[expect(unsafe_code, reason = "a release takes the host's sync file")]
        let file = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
        return mln_runtime::ConsumerSync { sync, sync_file: Some(file) };
    }
    mln_runtime::ConsumerSync::of(sync)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::os::fd::{AsRawFd, IntoRawFd as _, OwnedFd};

    use super::*;

    fn sync_file(handle: u64) -> GpuSync {
        GpuSync { kind: GpuSyncKind::SyncFd, handle, value: 0 }
    }

    #[test]
    fn a_sync_file_of_minus_one_is_a_finished_read() {
        let finished = mln_runtime::GpuSync::of(mln_runtime::SyncKind::CpuComplete);
        // -1, widened with and without its sign.
        for handle in [u64::MAX, u64::from(u32::MAX)] {
            assert_eq!(finished, consumer_sync(sync_file(handle)).unwrap());
        }
        // Another negative value, or one that is no `int`.
        for handle in [(-2i64) as u64, 0x8000_0000, u64::from(u32::MAX) - 1, 1 << 40] {
            assert!(consumer_sync(sync_file(handle)).is_err(), "{handle:#x}");
        }
        let (reader, _writer) = std::io::pipe().unwrap();
        let fd = OwnedFd::from(reader).into_raw_fd();
        let sync = consumer_sync(sync_file(fd as u64)).unwrap();
        assert_eq!((mln_runtime::SyncKind::SyncFd, fd as u64), (sync.kind, sync.handle));
        let consumer = consumer(sync);
        assert_eq!(Some(fd), consumer.sync_file.as_ref().map(AsRawFd::as_raw_fd));
    }

    #[test]
    fn a_kind_that_names_an_object_needs_one() {
        let fence = GpuSync { kind: GpuSyncKind::OpenGlFence, handle: 0, value: 0 };
        assert_eq!(ErrorKind::InvalidArgument, consumer_sync(fence).unwrap_err().kind);
        let done = GpuSync { kind: GpuSyncKind::CpuComplete, handle: 0, value: 0 };
        assert_eq!(mln_runtime::GpuSync::of(mln_runtime::SyncKind::CpuComplete), consumer_sync(done).unwrap());
    }
}
