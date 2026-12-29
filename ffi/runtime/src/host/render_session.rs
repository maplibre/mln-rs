//! `render_target.h`: the life of a map's attached render target, its frame
//! demands and results, and the work it runs on its driver.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::thread::ThreadId;

use mln_rpc::api::LogicalExtent;
use mln_rpc::api::render::{self, RenderSnapshot, RenderState};
use mln_style::error::ErrorKind;
use mln_style::hash::HashMap;
use parking_lot::Mutex;

use crate::frame_pacer::{FramePacer, Limit};
use crate::host::callback::Wake;
use crate::host::error::Error;
use crate::host::generated::abi::KNOWN_GPU_SYNC_KIND_FLAGS;
use crate::host::handles::{HandleKind, HandleTable};
use crate::host::map::{self, MapObject};
use crate::host::types::{
    MLN_GPU_SYNC_CPU_COMPLETE, MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD, MLN_RENDER_DRIVER_CORE_WORKER,
    MLN_STATUS_NATIVE_ERROR, MLN_STATUS_OK, MLN_STATUS_TARGET_LOST, mln_diagnostic, mln_frame_pacer, mln_map,
    mln_render_attach_options, mln_status,
};
use crate::host::{abi, events, render_target, view};
use crate::{
    AttachOptions, ClipDepthRange, DemandMode, DemandOrigin, Driver, DriverWork, FrameDemand, FrameDisposition,
    FrameResult, FrameTransform, RenderSessionState, RenderTarget, ServiceOutcome,
};

/// The queued wakes of the render target attached to a [`MapObject`].
#[derive(Clone)]
pub(crate) struct TargetWakes {
    /// Attachment identifier reported by `crate::Map::attach_target_with`
    /// to key thread-local driver state independently of re-attachments on the
    /// same `mln_map`.
    pub(crate) id: u64,
    /// Attachment IDs are allocated before competing targets claim the map.
    claim_order: u64,
    /// The wakes that a drain, a demand and a service answer.
    frame_wake: QueuedWake,
    redraw_wake: QueuedWake,
    driver_work_wake: QueuedWake,
    /// Whether the target's driver work finished, so that a service has none to
    /// take.
    driver_work_ended: Arc<AtomicBool>,
}

/// A caller's wake that names a delivery queue, which the call that takes the
/// work it announces answers. Weak, so that the wake's user data goes when
/// the session lets go of the wake, as it would without this.
#[derive(Clone)]
struct QueuedWake(Option<Weak<Wake>>);

impl QueuedWake {
    fn new(wake: &Arc<Wake>) -> Self {
        Self(wake.is_queued().then(|| Arc::downgrade(wake)))
    }

    /// Runs `take`, which takes the work that the wake announces, with the
    /// wake's queued call withdrawn first, so that the call doesn't wake the
    /// caller for work it already took: work that comes after the withdraw
    /// queues it again. A `take` that fails leaves the call as it was.
    fn answer<T>(&self, take: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let withdrawn = self.0.as_ref().and_then(Weak::upgrade).is_some_and(|wake| wake.withdraw());
        let taken = take();
        if taken.is_err()
            && withdrawn
            && let Some(wake) = self.0.as_ref().and_then(Weak::upgrade)
        {
            wake.notify();
        }
        taken
    }
}

/// `MLN_FRAME_DEMAND_TOKEN_STILL_IMAGE`: the token of a still image's frame
/// results, which a host's demand can't use.
const STILL_IMAGE_TOKEN: u64 = u64::MAX;

/// `MLN_FRAME_DEMAND_TOKEN_PACED`: the token of the frame results of a frame
/// pacer's demands, which a host's demand can't use.
const PACED_TOKEN: u64 = u64::MAX - 1;

// MARK: - Attach

/// A caller's checked `mln_render_attach_options`.
pub(crate) struct AttachRequest {
    driver: Driver,
    frame_wake: Arc<Wake>,
    redraw_wake: Arc<Wake>,
    has_redraw_wake: bool,
    driver_work_wake: Arc<Wake>,
    pub(crate) producer_sync_kinds: crate::SyncKinds,
    pub(crate) keep_depth: bool,
}

/// Checks a caller's attach options.
///
/// # Safety
///
/// `options` is null or points to a readable struct of the size it declares.
pub(crate) unsafe fn attach_options(options: *const mln_render_attach_options) -> Result<AttachRequest, Error> {
    // SAFETY: the caller's contract.
    let options = unsafe { abi::read_sized(options) }?;
    let driver = match options.driver {
        MLN_RENDER_DRIVER_CORE_WORKER => Driver::CoreWorker,
        MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD => Driver::CallerThread,
        _ => return Err(Error::invalid_argument("render driver kind is invalid")),
    };
    if options.producer_sync_kinds & !KNOWN_GPU_SYNC_KIND_FLAGS != 0 {
        return Err(Error::invalid_argument("producer synchronization kinds are invalid"));
    }
    Ok(AttachRequest {
        driver,
        frame_wake: Arc::new(Wake::new(&options.frame_wake)?),
        redraw_wake: Arc::new(Wake::new(&options.redraw_wake)?),
        has_redraw_wake: options.redraw_wake.callback.is_some(),
        driver_work_wake: Arc::new(Wake::new(&options.driver_work_wake)?),
        producer_sync_kinds: crate::host::gpu_device::sync_kinds(options.producer_sync_kinds),
        keep_depth: options.keep_depth,
    })
}

impl AttachRequest {
    /// Fails with `MLN_STATUS_UNSUPPORTED` unless the caller asked for a core
    /// worker.
    pub(crate) fn require_core_worker(&self, message: &'static str) -> Result<(), Error> {
        if self.driver == Driver::CoreWorker { Ok(()) } else { Err(Error::new(ErrorKind::Unsupported, message)) }
    }

    /// Fails with `MLN_STATUS_UNSUPPORTED` unless the caller asked to drive
    /// the target on its own graphics thread.
    #[cfg(has_d3d12)]
    pub(crate) fn require_caller_thread(&self, message: &'static str) -> Result<(), Error> {
        if self.driver == Driver::CallerThread { Ok(()) } else { Err(Error::new(ErrorKind::Unsupported, message)) }
    }

    fn wakes(&self) -> [&Arc<Wake>; 3] {
        [&self.frame_wake, &self.redraw_wake, &self.driver_work_wake]
    }
}

/// The runtime's form of a caller's wake.
fn runtime_wake(wake: &Arc<Wake>) -> crate::Wake {
    let wake = Arc::clone(wake);
    Arc::new(move || wake.notify())
}

/// Attaches a target to `map`, stores its wakes on `map`, and completes
/// `reply` with the attach outcome inside the session's driver call. The
/// request's references to the wakes go before the bind task posts, which
/// leaves the session's as the last ones.
pub(crate) fn attach(
    map_handle: mln_map,
    map: &MapObject,
    target: RenderTarget,
    request: AttachRequest,
    reply: crate::Reply<()>,
) -> Result<(), Error> {
    let options = AttachOptions {
        driver: request.driver,
        frame_wake: Some(runtime_wake(&request.frame_wake)),
        redraw_wake: request.has_redraw_wake.then(|| runtime_wake(&request.redraw_wake)),
        driver_work_wake: Some(runtime_wake(&request.driver_work_wake)),
    };
    // Accepted first, so that a wake that the session runs as it starts
    // reaches the caller.
    let mut claims = Some(request.wakes().map(Wake::claim_shared));
    let queued_wakes = [&request.frame_wake, &request.redraw_wake, &request.driver_work_wake].map(QueuedWake::new);
    let mut request = Some(request);
    let sent = map.map.attach_target_with(
        target,
        options,
        |id, claim_order| {
            let [frame_wake, redraw_wake, queued_driver_work_wake] = queued_wakes;
            let retiring_id = {
                let mut slot = map.wakes.lock();
                if slot.as_ref().is_none_or(|current| current.claim_order < claim_order) {
                    slot.replace(TargetWakes {
                        id,
                        claim_order,
                        frame_wake,
                        redraw_wake,
                        driver_work_wake: queued_driver_work_wake,
                        driver_work_ended: Arc::new(AtomicBool::new(false)),
                    })
                    .map(|previous| previous.id)
                } else {
                    Some(id)
                }
            };
            // Preserve service access to a previous caller-driven attachment that
            // was abandoned on its servicing thread and not yet drained before
            // reattaching.
            if let Some(id) = retiring_id {
                mark_retiring_if_servicing(map_handle, id);
            }
            if let Some(claims) = claims.take() {
                for claim in claims {
                    claim.commit();
                }
            }
            request = None;
        },
        reply,
    );
    match sent {
        Ok(()) => Ok(()),
        Err(error) => {
            drop(claims);
            Err(error.into())
        }
    }
}

// MARK: - State

fn state(state: RenderSessionState) -> RenderState {
    match state {
        RenderSessionState::Attaching => RenderState::Attaching,
        RenderSessionState::Attached => RenderState::Attached,
        RenderSessionState::Detaching => RenderState::Detaching,
        RenderSessionState::Detached => RenderState::Detached,
        RenderSessionState::Failed => RenderState::Failed,
        RenderSessionState::Abandoned => RenderState::Abandoned,
    }
}

/// The status that a session's failure reports.
fn failure_status(failure: Option<&mln_style::error::Error>) -> mln_status {
    match failure {
        None => MLN_STATUS_OK,
        Some(error) if error.kind() == ErrorKind::TargetLost => MLN_STATUS_TARGET_LOST,
        Some(_) => MLN_STATUS_NATIVE_ERROR,
    }
}

pub(crate) fn capabilities(map: mln_map) -> Result<render::RenderCapabilities, Error> {
    let capabilities = map::resolve(map)?.map.render_capabilities()?;
    Ok(render::RenderCapabilities {
        driver: match capabilities.driver {
            Driver::CoreWorker => render::GraphicsDriver::CoreWorker,
            Driver::CallerThread => render::GraphicsDriver::CallerThread,
        },
        texture_ring_depth: capabilities.texture_ring_depth,
        frame_acquisition: capabilities.frame_acquisition,
        readback: capabilities.readback,
        presentation: capabilities.presentation,
        producer_sync_kind: capabilities
            .producer_sync_kind
            .map_or(MLN_GPU_SYNC_CPU_COMPLETE, crate::host::gpu_device::sync_kind_value),
        consumer_sync_kinds: crate::host::gpu_device::sync_flags(capabilities.consumer_sync_kinds),
        export_kind: capabilities
            .export_kind
            .map_or(crate::host::types::MLN_GPU_EXPORT_KIND_NONE, render_target::export_kind_value),
    })
}

pub(crate) fn snapshot(map: mln_map) -> Result<RenderSnapshot, Error> {
    let object = map::resolve(map)?;
    if let Some(snapshot) = object.map.render_snapshot()? {
        return Ok(RenderSnapshot {
            state: state(snapshot.state),
            extent: LogicalExtent {
                width: snapshot.extent.size.width,
                height: snapshot.extent.size.height,
                scale_factor: snapshot.extent.scale_factor,
            },
            generation: snapshot.generation,
            frame_generation: snapshot.frame_generation,
            acquired_frame_count: snapshot.acquired_frames,
            failure_status: failure_status(snapshot.failure.as_ref()),
            failure_message: snapshot.failure.map_or_else(String::new, mln_style::error::Error::into_message),
            has_target: snapshot.has_target,
        });
    }
    let extent = object.map.snapshot().map_or_else(
        |_| LogicalExtent { scale_factor: object.map.scale_factor(), ..LogicalExtent::default() },
        |snap| LogicalExtent {
            width: snap.view.extent.size.width,
            height: snap.view.extent.size.height,
            scale_factor: snap.view.extent.scale_factor,
        },
    );
    Ok(RenderSnapshot {
        state: RenderState::Detached,
        extent,
        generation: 0,
        frame_generation: 0,
        acquired_frame_count: 0,
        failure_status: MLN_STATUS_OK,
        failure_message: String::new(),
        has_target: false,
    })
}

// MARK: - Frames

pub(crate) fn demand_frame(map: mln_map, demand: render::FrameDemand) -> Result<(), Error> {
    let mode = match demand.mode {
        render::DemandMode::IfChanged => DemandMode::IfChanged,
        render::DemandMode::Force => DemandMode::Force,
        render::DemandMode::WaitForUpdate => DemandMode::WaitForUpdate,
    };
    match demand.token {
        STILL_IMAGE_TOKEN => return Err(Error::invalid_argument("the token is reserved for still images")),
        PACED_TOKEN => return Err(Error::invalid_argument("the token is reserved for paced frames")),
        _ => {}
    }
    let map_obj = map::resolve(map)?;
    let wakes = map_obj.wakes()?;
    wakes.redraw_wake.answer(|| Ok(map_obj.map.demand_frame(FrameDemand::new(mode, demand.token))?))
}

static PACERS: HandleTable<FramePacer> = HandleTable::new(HandleKind::FramePacer);

pub(crate) fn dispose_pacer(handle: u64) -> Result<(), Error> {
    PACERS.retire(handle).map(drop)
}

fn frame_limit(fps: u32) -> Result<Limit, Error> {
    Limit::new(fps).ok_or_else(|| Error::invalid_argument("maximum frames per second must be positive"))
}

pub(crate) fn set_pacing(map: mln_map, pacing: render::FramePacing) -> Result<(), Error> {
    let map = map::resolve(map)?;
    let pacer = match pacing {
        render::FramePacing::Off => None,
        render::FramePacing::Display(limit) => Some(FramePacer::new(limit.map(frame_limit).transpose()?)?),
        render::FramePacing::Pacer(handle) => Some(PACERS.get(handle.0)?),
    };
    map.map.set_frame_pacer(pacer)?;
    Ok(())
}

/// # Safety
/// The host lends a live Apple view and writable outputs for the call.
pub unsafe fn mln_apple_frame_pacer_create(
    view: *mut core::ffi::c_void,
    maximum_frames_per_second: u32,
    out_pacer: *mut mln_frame_pacer,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller lends the output for this call.
        let output = unsafe { crate::host::handles::out_handle(out_pacer, "out_pacer") }?;
        let view = core::ptr::NonNull::new(view).ok_or_else(|| Error::invalid_argument("view must not be null"))?;
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos"))]
        {
            let limit = (maximum_frames_per_second != 0).then(|| frame_limit(maximum_frames_per_second)).transpose()?;
            // SAFETY: the host supplies an NSView or UIView.
            let pacer = unsafe { FramePacer::for_view(view, limit) }?;
            *output = PACERS.insert(pacer)?;
            Ok(())
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "tvos")))]
        {
            let _ = (view, output, maximum_frames_per_second);
            Err(Error::new(ErrorKind::Unsupported, "view pacing needs macOS, iOS or tvOS"))
        }
    })
}

fn demand_token(origin: DemandOrigin) -> u64 {
    match origin {
        DemandOrigin::Host(token) => token,
        DemandOrigin::Paced => PACED_TOKEN,
        DemandOrigin::StillImage => STILL_IMAGE_TOKEN,
    }
}

pub(crate) fn frame_result(result: &FrameResult) -> render::FrameResult {
    render::FrameResult {
        disposition: match result.disposition {
            FrameDisposition::Rendered => render::FrameDisposition::Rendered,
            FrameDisposition::NoUpdate => render::FrameDisposition::NoUpdate,
            FrameDisposition::TargetNotReady => render::FrameDisposition::TargetNotReady,
            FrameDisposition::Superseded => render::FrameDisposition::Superseded,
            FrameDisposition::Failed => render::FrameDisposition::Failed,
        },
        token: demand_token(result.origin),
        map_update_generation: result.map_update_generation,
        generation: result.generation,
        frame_generation: result.frame_generation,
        needs_repaint: result.needs_repaint,
        view: result.view.as_ref().map(view::wire_view),
        mode: events::frame_mode(result.mode),
        transform: result.transform.as_ref().map(frame_transform),
    }
}

fn frame_transform(transform: &FrameTransform) -> render::FrameTransform {
    let column = |index: usize| {
        let [x, y, z, w] = transform.matrix.col(index).to_array();
        render::Vector4 { x, y, z, w }
    };
    render::FrameTransform {
        matrix: render::Matrix4 { x: column(0), y: column(1), z: column(2), w: column(3) },
        clip_depth_range: match transform.clip_depth_range {
            ClipDepthRange::ZeroToOne => render::ClipDepthRange::ZeroToOne,
            ClipDepthRange::NegativeOneToOne => render::ClipDepthRange::NegativeOneToOne,
        },
        near_distance: transform.near_distance,
        far_distance: transform.far_distance,
        far_depth: transform.far_depth,
        globe: transform.globe,
    }
}

pub(crate) fn drain_frame_results(handle: mln_map) -> Result<Vec<render::FrameResult>, Error> {
    let map = map::resolve(handle)?;
    let Some(wakes) = map.wakes.lock().clone() else {
        return Ok(Vec::new());
    };
    let results = wakes.frame_wake.answer(|| Ok(map.map.drain_frame_results()?))?;
    Ok(results.iter().map(frame_result).collect())
}

// MARK: - Driver work

thread_local! {
    /// The driver work of the caller-driven attachments that this thread
    /// services, from its first service of each until the work finishes.
    static DRIVERS: Drivers = Drivers::default();
}

/// A thread's driver work, which stays on the thread: the renderers and
/// graphics objects live there. A thread that ends with work it didn't finish
/// leaks it, with the graphics objects, since freeing them needs the thread's
/// other locals, which may be gone by then.
#[derive(Default)]
#[expect(clippy::disallowed_types, reason = "thread-local !Send driver work map")]
struct Drivers(std::cell::RefCell<HashMap<u64, Driving>>);

impl Drop for Drivers {
    fn drop(&mut self) {
        for (_, driving) in self.0.get_mut().drain() {
            std::mem::forget(driving.work);
        }
    }
}

/// An attachment's driver work on this thread, and the wake that its services
/// answer.
#[derive(Clone)]
struct Driving {
    work: Rc<DriverWork>,
    wake: QueuedWake,
}

/// The thread that services each caller-driven attachment, from its first
/// service until its driver work finishes, which outlasts a release of the
/// map handle.
static SERVICING: Mutex<BTreeMap<u64, ThreadId>> = Mutex::new(BTreeMap::new());

/// Caller-driven attachments whose teardown is still being serviced after
/// `release_map`, `mln_handle_dispose()`, or an abandon followed by
/// reattaching a replacement target.
static RETIRING_MAPS: Mutex<BTreeMap<mln_map, Vec<u64>>> = Mutex::new(BTreeMap::new());

pub(crate) fn mark_retiring(map: mln_map, attachment_id: u64) {
    let mut retiring = RETIRING_MAPS.lock();
    let ids = retiring.entry(map).or_default();
    if !ids.contains(&attachment_id) {
        ids.push(attachment_id);
    }
}

pub(crate) fn mark_retiring_if_servicing(map: mln_map, attachment_id: u64) {
    if SERVICING.lock().contains_key(&attachment_id) {
        mark_retiring(map, attachment_id);
    }
}

pub(crate) fn clear_retiring(map: mln_map, attachment_id: u64) {
    // Keep the retired entry serviceable while `DriverWork` is still active on
    // its servicing thread (for example, when an open `FrameView` waits for one
    // more service after map removal); `service()` removes both entries once
    // `work.is_finished()`.
    if SERVICING.lock().contains_key(&attachment_id) {
        return;
    }
    let mut retiring = RETIRING_MAPS.lock();
    if let Some(ids) = retiring.get_mut(&map) {
        ids.retain(|&id| id != attachment_id);
        if ids.is_empty() {
            retiring.remove(&map);
        }
    }
}

/// Services any retiring attachments for `map` owned by this thread, skipping
/// `skip` when the caller will service that attachment itself.
fn service_retiring_on_this_thread(map: mln_map, skip: Option<u64>) {
    let ids = RETIRING_MAPS.lock().get(&map).cloned().unwrap_or_default();
    for id in ids {
        if skip == Some(id) {
            continue;
        }
        let Some(Driving { work, wake }) = DRIVERS.with(|drivers| drivers.0.borrow().get(&id).cloned()) else {
            continue;
        };
        let _ = wake.answer(|| Ok(work.service()?));
        if work.is_finished() {
            DRIVERS.with(|drivers| drivers.0.borrow_mut().remove(&id));
            SERVICING.lock().remove(&id);
            clear_retiring(map, id);
        }
    }
}

/// Fails unless `attachment_id`'s driver work is this thread's, or no thread's
/// yet.
fn check_servicing_thread(servicing: &BTreeMap<u64, ThreadId>, attachment_id: u64) -> Result<(), Error> {
    match servicing.get(&attachment_id) {
        Some(thread) if *thread != std::thread::current().id() => {
            Err(Error::wrong_thread("render driver work belongs to the thread that first serviced it"))
        }
        _ => Ok(()),
    }
}

/// Takes `map_obj`'s driver work for this thread, at its first service, or none
/// once the work finished.
fn take_driver_work(map_obj: &MapObject, wakes: &TargetWakes) -> Result<Option<Driving>, Error> {
    let attachment_id = wakes.id;
    check_servicing_thread(&SERVICING.lock(), attachment_id)?;
    if map_obj.map.render_capabilities()?.driver == Driver::CoreWorker {
        return Err(Error::invalid_state("render target is driven by its own core worker"));
    }
    let mut servicing = SERVICING.lock();
    // Another thread may have taken it meanwhile.
    check_servicing_thread(&servicing, attachment_id)?;
    if wakes.driver_work_ended.load(Ordering::Acquire) {
        return Ok(None);
    }
    let work = match map_obj.map.take_driver_work() {
        Ok(work) => work,
        Err(_)
            if matches!(
                map_obj.map.render_snapshot().ok().flatten().map(|snapshot| snapshot.state),
                Some(RenderSessionState::Detached | RenderSessionState::Abandoned)
            ) =>
        {
            wakes.driver_work_ended.store(true, Ordering::Release);
            return Ok(None);
        }
        Err(err) => return Err(err.into()),
    };
    let driving = Driving { work: Rc::new(work), wake: wakes.driver_work_wake.clone() };
    servicing.insert(attachment_id, std::thread::current().id());
    drop(servicing);
    DRIVERS.with(|drivers| drivers.0.borrow_mut().insert(attachment_id, driving.clone()));
    Ok(Some(driving))
}

/// The first service on a thread takes the attachment's driver work. The
/// thread keeps it until it finishes, even after the map handle is released.
pub(crate) fn service_driver_work(map: mln_map) -> Result<(), Error> {
    match service(map)? {
        ServiceOutcome::Ran => Ok(()),
        ServiceOutcome::Ended => ended_service(map),
    }
}

fn service(map: mln_map) -> Result<ServiceOutcome, Error> {
    let (attachment_id, live) = if let Some(object) = map::find(map)? {
        let wakes = object.wakes()?;
        service_retiring_on_this_thread(map, Some(wakes.id));
        (wakes.id, Some((object, wakes)))
    } else {
        let retiring_ids = RETIRING_MAPS.lock().get(&map).cloned().unwrap_or_default();
        let id = retiring_ids
            .iter()
            .copied()
            .find(|id| DRIVERS.with(|drivers| drivers.0.borrow().contains_key(id)))
            .or_else(|| retiring_ids.first().copied());
        let Some(id) = id else {
            return Err(map::resolve(map).err().unwrap_or_else(|| {
                Error::invalid_state("mln_map handle is stale; the object it named has been released")
            }));
        };
        service_retiring_on_this_thread(map, Some(id));
        (id, None)
    };
    let Driving { work, wake } =
        if let Some(driving) = DRIVERS.with(|drivers| drivers.0.borrow().get(&attachment_id).cloned()) {
            driving
        } else {
            check_servicing_thread(&SERVICING.lock(), attachment_id)?;
            let Some((object, wakes)) = live.as_ref() else {
                return Err(Error::invalid_state("mln_map handle is stale; the object it named has been released"));
            };
            match take_driver_work(object, wakes)? {
                Some(driving) => driving,
                None => return Ok(ServiceOutcome::Ended),
            }
        };
    // The service may run the host's callbacks, which may service maps on
    // this thread: nothing here is borrowed meanwhile.
    let serviced = wake.answer(|| Ok(work.service()?));
    if work.is_finished() {
        if let Some((_, wakes)) = &live {
            wakes.driver_work_ended.store(true, Ordering::Release);
        }
        DRIVERS.with(|drivers| drivers.0.borrow_mut().remove(&attachment_id));
        SERVICING.lock().remove(&attachment_id);
        clear_retiring(map, attachment_id);
    }
    serviced
}

/// What a service of `map` reports once its driver work ended: nothing to do
/// for a detached target, and a lost target for an abandoned one.
fn ended_service(map: mln_map) -> Result<(), Error> {
    match map::resolve(map)?.map.render_snapshot().ok().flatten().map(|snapshot| snapshot.state) {
        Some(RenderSessionState::Detached) => Ok(()),
        Some(RenderSessionState::Abandoned) => {
            Err(Error::new(ErrorKind::TargetLost, "the render target was abandoned"))
        }
        _ => Err(Error::invalid_state("the render target ended")),
    }
}

#[cfg(test)]
mod pacing_tests;

#[cfg(test)]
#[path = "render_session_tests.rs"]
pub(crate) mod tests;
