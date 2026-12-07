//! `render_target.h`: the life of a map's attached render target, its frame
//! demands and results, and the work it runs on its driver.

use core::ffi::c_char;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::thread::ThreadId;

use ::mln_runtime::frame_pacer::{FramePacer, Limit};
use ::mln_runtime::{
    AttachOptions, ClipDepthRange, DemandMode, DemandOrigin, Driver, DriverWork, FrameDemand, FrameDisposition,
    FrameProjection, FrameResult, Map, RenderSessionState, RenderTarget, ServiceOutcome,
};
use mln_style::error::ErrorKind;
use mln_style::hash::HashMap;
use parking_lot::Mutex;

use crate::abi::{self, Fields};
use crate::callback::Wake;
use crate::completion::{self, CompletionValue, Generations, PendingCompletion, Plain};
use crate::error::Error;
use crate::generated::abi::{KNOWN_FRAME_DEMAND_FLAGS, KNOWN_FRAME_PACING_OPTION_FIELDS, KNOWN_GPU_SYNC_KIND_FLAGS};
use crate::generated::types::{
    MLN_CLIP_DEPTH_RANGE_NEGATIVE_ONE_TO_ONE, MLN_CLIP_DEPTH_RANGE_ZERO_TO_ONE, MLN_FRAME_DEMAND_FORCE,
    MLN_FRAME_DEMAND_WAIT_FOR_UPDATE, MLN_FRAME_PACING_OPTION_MAXIMUM_FRAMES_PER_SECOND, MLN_FRAME_PACING_OPTION_VIEW,
    MLN_GPU_SYNC_CPU_COMPLETE, MLN_RENDER_ABANDON_DISPOSITION_CLEAN, MLN_RENDER_ABANDON_DISPOSITION_QUARANTINED,
    MLN_RENDER_CAPABILITY_FRAME_ACQUISITION, MLN_RENDER_CAPABILITY_PRESENTATION, MLN_RENDER_CAPABILITY_READBACK,
    MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD, MLN_RENDER_DRIVER_CORE_WORKER, MLN_RENDER_RESULT_FAILED,
    MLN_RENDER_RESULT_NO_UPDATE, MLN_RENDER_RESULT_RENDERED, MLN_RENDER_RESULT_SUPERSEDED,
    MLN_RENDER_RESULT_TARGET_NOT_READY, MLN_RENDER_STATE_ABANDONED, MLN_RENDER_STATE_ATTACHED,
    MLN_RENDER_STATE_ATTACHING, MLN_RENDER_STATE_DETACHED, MLN_RENDER_STATE_DETACHING, MLN_RENDER_STATE_FAILED,
    MLN_STATUS_NATIVE_ERROR, MLN_STATUS_OK, MLN_STATUS_TARGET_LOST, mln_completion, mln_diagnostic, mln_frame_demand,
    mln_frame_pacing_options, mln_frame_projection, mln_logical_extent, mln_map, mln_map_view, mln_mat4,
    mln_render_abandon_result, mln_render_attach_options, mln_render_capabilities, mln_render_frame_batch,
    mln_render_frame_batch_view, mln_render_frame_result, mln_render_snapshot, mln_status, mln_vec4,
};
use crate::handles::{self, HandleKind, HandleTable};
use crate::map::{self, MapObject};
use crate::{acquired_frame, buffer, events, projection, render_target};

/// The queued wakes of the render target attached to a [`MapObject`].
#[derive(Clone)]
pub(crate) struct TargetWakes {
    /// Attachment identifier reported by `mln_runtime::Map::attach_target_then`
    /// to key thread-local driver state independently of re-attachments on the
    /// same `mln_map`.
    pub(crate) id: u64,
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

/// The results of one drain, which their batch handle owns.
struct FrameBatch(Box<[mln_render_frame_result]>);

// SAFETY: the results are plain values; their views point nowhere.
unsafe impl Send for FrameBatch {}
// SAFETY: as for `Send`.
unsafe impl Sync for FrameBatch {}

static BATCHES: HandleTable<FrameBatch> = HandleTable::new(HandleKind::RenderFrameBatch);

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
    producer_sync_kinds: ::mln_runtime::SyncKinds,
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
        producer_sync_kinds: crate::gpu_device::sync_kinds(options.producer_sync_kinds),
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
    #[cfg(backend_d3d12)]
    pub(crate) fn require_caller_thread(&self, message: &'static str) -> Result<(), Error> {
        if self.driver == Driver::CallerThread { Ok(()) } else { Err(Error::new(ErrorKind::Unsupported, message)) }
    }

    fn wakes(&self) -> [&Wake; 3] {
        [&self.frame_wake, &self.redraw_wake, &self.driver_work_wake]
    }
}

/// The runtime's form of a caller's wake.
fn runtime_wake(wake: &Arc<Wake>) -> ::mln_runtime::Wake {
    let wake = Arc::clone(wake);
    Arc::new(move || wake.notify())
}

/// Attaches a target to `map`, stores it on `map`, and calls `attached` with
/// the attach's completion before the session's thread may deliver that, so
/// that a callback attached there runs inside the session's driver call. The
/// request's references to the wakes go before `attached` runs, which leaves
/// the session's as the last ones.
pub(crate) fn attach(
    map_handle: mln_map,
    map: &MapObject,
    target: RenderTarget,
    request: AttachRequest,
    attached: impl FnOnce(::mln_runtime::Completion<()>),
) -> Result<(), Error> {
    let options = AttachOptions {
        driver: request.driver,
        frame_wake: Some(runtime_wake(&request.frame_wake)),
        redraw_wake: request.has_redraw_wake.then(|| runtime_wake(&request.redraw_wake)),
        driver_work_wake: Some(runtime_wake(&request.driver_work_wake)),
        producer_sync_kinds: request.producer_sync_kinds,
    };
    // Accepted first, so that a wake that the session runs as it starts
    // reaches the caller.
    request.wakes().iter().for_each(|wake| wake.accept());
    let revoke = |request: &Option<AttachRequest>| {
        request.iter().flat_map(AttachRequest::wakes).for_each(Wake::revoke);
    };
    let queued_wakes = [&request.frame_wake, &request.redraw_wake, &request.driver_work_wake].map(QueuedWake::new);
    let mut request = Some(request);
    let sent = map.map.attach_target_then(target, options, |id, completion| {
        let [frame_wake, redraw_wake, queued_driver_work_wake] = queued_wakes;
        let previous = map.wakes.lock().replace(TargetWakes {
            id,
            frame_wake,
            redraw_wake,
            driver_work_wake: queued_driver_work_wake,
            driver_work_ended: Arc::new(AtomicBool::new(false)),
        });
        // Preserve service access to a previous caller-driven attachment that
        // was abandoned on its servicing thread and not yet drained before
        // reattaching.
        if let Some(previous) = previous {
            mark_retiring_if_servicing(map_handle, previous.id);
        }
        request = None;
        attached(completion);
        Ok(())
    });
    sent.unwrap_or_else(|error| {
        revoke(&request);
        Err(error.into())
    })
}

// MARK: - State

fn state(state: RenderSessionState) -> u32 {
    match state {
        RenderSessionState::Attaching => MLN_RENDER_STATE_ATTACHING,
        RenderSessionState::Attached => MLN_RENDER_STATE_ATTACHED,
        RenderSessionState::Detaching => MLN_RENDER_STATE_DETACHING,
        RenderSessionState::Detached => MLN_RENDER_STATE_DETACHED,
        RenderSessionState::Failed => MLN_RENDER_STATE_FAILED,
        RenderSessionState::Abandoned => MLN_RENDER_STATE_ABANDONED,
    }
}

/// The status that a session's failure reports.
fn failure_status(failure: Option<&mln_style::error::Error>) -> mln_status {
    match failure {
        None => MLN_STATUS_OK,
        Some(error) if error.kind == ErrorKind::TargetLost => MLN_STATUS_TARGET_LOST,
        Some(_) => MLN_STATUS_NATIVE_ERROR,
    }
}

/// `mln_map_get_render_capabilities()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_get_render_capabilities(
    map: mln_map,
    out_capabilities: *mut mln_render_capabilities,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, non_null(out_capabilities), {
        let capabilities = map::resolve(map)?.map.render_capabilities()?;
        let flag = |set: bool, bit: u32| if set { bit } else { 0 };
        let capabilities = mln_render_capabilities {
            size: size_of::<mln_render_capabilities>() as u32,
            driver: match capabilities.driver {
                Driver::CoreWorker => MLN_RENDER_DRIVER_CORE_WORKER,
                Driver::CallerThread => MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD,
            },
            texture_ring_depth: capabilities.texture_ring_depth,
            flags: flag(capabilities.frame_acquisition, MLN_RENDER_CAPABILITY_FRAME_ACQUISITION)
                | flag(capabilities.readback, MLN_RENDER_CAPABILITY_READBACK)
                | flag(capabilities.presentation, MLN_RENDER_CAPABILITY_PRESENTATION),
            // A target whose frames don't leave it has nothing to wait on.
            producer_sync_kind: capabilities
                .producer_sync_kind
                .map_or(MLN_GPU_SYNC_CPU_COMPLETE, crate::gpu_device::sync_kind_value),
            consumer_sync_kinds: crate::gpu_device::sync_flags(capabilities.consumer_sync_kinds),
            export_kind: capabilities
                .export_kind
                .map_or(crate::generated::types::MLN_GPU_EXPORT_KIND_NONE, render_target::export_kind_value),
        };
        // SAFETY: the caller's contract.
        unsafe { abi::write_sized(out_capabilities, &capabilities) }
    })
}

/// `mln_map_get_render_snapshot()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_get_render_snapshot(
    map: mln_map,
    out_snapshot: *mut mln_render_snapshot,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, non_null(out_snapshot), {
        let map_obj = map::resolve(map)?;
        let snapshot = if let Some(snapshot) = map_obj.map.render_snapshot()? {
            mln_render_snapshot {
                size: size_of::<mln_render_snapshot>() as u32,
                state: state(snapshot.state),
                extent: mln_logical_extent {
                    width: snapshot.extent.size.width,
                    height: snapshot.extent.size.height,
                    scale_factor: map::exact_scale_factor(map_obj.scale_factor, snapshot.extent.scale_factor),
                },
                generation: snapshot.generation,
                frame_generation: snapshot.frame_generation,
                acquired_frame_count: snapshot.acquired_frames,
                failure_status: failure_status(snapshot.failure.as_ref()),
                has_target: snapshot.has_target,
            }
        } else {
            let extent = map_obj.map.snapshot().map_or(
                mln_logical_extent { width: 0, height: 0, scale_factor: map_obj.scale_factor },
                |snap| mln_logical_extent {
                    width: snap.view.extent.size.width,
                    height: snap.view.extent.size.height,
                    scale_factor: map::exact_scale_factor(map_obj.scale_factor, map_obj.map.scale_factor()),
                },
            );
            mln_render_snapshot {
                size: size_of::<mln_render_snapshot>() as u32,
                state: MLN_RENDER_STATE_DETACHED,
                extent,
                generation: 0,
                frame_generation: 0,
                acquired_frame_count: 0,
                failure_status: MLN_STATUS_OK,
                has_target: false,
            }
        };
        // SAFETY: the caller's contract.
        unsafe { abi::write_sized(out_snapshot, &snapshot) }
    })
}

/// `mln_map_get_render_failure()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_get_render_failure(
    map: mln_map,
    out_message: *mut c_char,
    message_capacity: usize,
    out_message_length: *mut usize,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let map_obj = map::resolve(map)?;
        let failure = map_obj.map.render_snapshot()?.and_then(|snapshot| snapshot.failure);
        let message = failure.as_ref().map_or("", |error| error.message.as_str());
        let names = ("out_message", "out_message_length");
        // SAFETY: the caller's contract.
        unsafe { buffer::write_text(message, out_message, message_capacity, out_message_length, names) }
    })
}

// MARK: - Frames

/// `mln_map_demand_frame()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_demand_frame(
    map: mln_map,
    demand: *const mln_frame_demand,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        let demand = unsafe { abi::read_sized(demand) }?;
        let flags = Fields::new(demand.flags, KNOWN_FRAME_DEMAND_FLAGS, "mln_frame_demand.flags")?;
        let mode = match (flags.get(MLN_FRAME_DEMAND_FORCE, ()), flags.get(MLN_FRAME_DEMAND_WAIT_FOR_UPDATE, ())) {
            (None, None) => DemandMode::IfChanged,
            (Some(()), None) => DemandMode::Force,
            (None, Some(())) => DemandMode::WaitForUpdate,
            (Some(()), Some(())) => {
                return Err(Error::invalid_argument("a frame demand that waits for a map update cannot force"));
            }
        };
        match demand.token {
            STILL_IMAGE_TOKEN => return Err(Error::invalid_argument("the token is reserved for still images")),
            PACED_TOKEN => return Err(Error::invalid_argument("the token is reserved for paced frames")),
            _ => {}
        }
        let map_obj = map::resolve(map)?;
        let wakes = map_obj.wakes()?;
        wakes.redraw_wake.answer(|| Ok(map_obj.map.demand_frame(FrameDemand::new(mode, demand.token))?))
    })
}

/// `mln_map_set_frame_pacing()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_set_frame_pacing(
    map: mln_map,
    options: *const mln_frame_pacing_options,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let map_obj = map::resolve(map)?;
        let pacer = if options.is_null() {
            None
        } else {
            // SAFETY: the caller's contract.
            let options = unsafe { abi::read_sized(options) }?;
            Some(frame_pacer(&options)?)
        };
        map_obj.map.set_frame_pacer(pacer)?;
        Ok(())
    })
}

/// A pacer of the display that `options` names, at its frame rate limit.
fn frame_pacer(options: &mln_frame_pacing_options) -> Result<Arc<FramePacer>, Error> {
    let fields = Fields::new(options.fields, KNOWN_FRAME_PACING_OPTION_FIELDS, "mln_frame_pacing_options.fields")?;
    let limit = match fields.get(MLN_FRAME_PACING_OPTION_MAXIMUM_FRAMES_PER_SECOND, options.maximum_frames_per_second) {
        Some(frames_per_second) => Some(Limit::new(frames_per_second).ok_or_else(|| {
            Error::invalid_argument("mln_frame_pacing_options.maximum_frames_per_second must be greater than zero")
        })?),
        None => None,
    };
    let Some(view) = fields.get(MLN_FRAME_PACING_OPTION_VIEW, options.view) else {
        return Ok(FramePacer::new(limit)?);
    };
    let view = core::ptr::NonNull::new(view)
        .ok_or_else(|| Error::invalid_argument("mln_frame_pacing_options.view must not be null"))?;
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos"))]
    {
        // SAFETY: the header's contract makes the view an NSView or a UIView.
        Ok(unsafe { FramePacer::for_view(view, limit) }?)
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "tvos")))]
    {
        let _ = view;
        Err(Error::new(ErrorKind::Unsupported, "mln_frame_pacing_options.view needs macOS, iOS or tvOS"))
    }
}

fn disposition(disposition: FrameDisposition) -> u32 {
    match disposition {
        FrameDisposition::Rendered => MLN_RENDER_RESULT_RENDERED,
        FrameDisposition::NoUpdate => MLN_RENDER_RESULT_NO_UPDATE,
        FrameDisposition::TargetNotReady => MLN_RENDER_RESULT_TARGET_NOT_READY,
        FrameDisposition::Superseded => MLN_RENDER_RESULT_SUPERSEDED,
        FrameDisposition::Failed => MLN_RENDER_RESULT_FAILED,
    }
}

/// The `mln_render_frame_result.token` of a demand of `origin`.
fn demand_token(origin: DemandOrigin) -> u64 {
    match origin {
        DemandOrigin::Host(token) => token,
        DemandOrigin::Paced => PACED_TOKEN,
        DemandOrigin::StillImage => STILL_IMAGE_TOKEN,
    }
}

pub(crate) fn frame_result(result: &FrameResult, initial_scale_factor: f64) -> mln_render_frame_result {
    let view = match &result.view {
        Some(view) => {
            let mut view = projection::from_map_view(view);
            view.extent.scale_factor = map::exact_scale_factor(initial_scale_factor, view.extent.scale_factor);
            view
        }
        // SAFETY: zeros are a valid `mln_map_view`, of no size, as a result
        // that rendered nothing has.
        None => unsafe { core::mem::zeroed::<mln_map_view>() },
    };
    mln_render_frame_result {
        size: size_of::<mln_render_frame_result>() as u32,
        disposition: disposition(result.disposition),
        token: demand_token(result.origin),
        map_update_generation: result.map_update_generation,
        generation: result.generation,
        frame_generation: result.frame_generation,
        needs_repaint: result.needs_repaint,
        view,
        mode: events::render_mode(result.mode),
        frame_projection: result.projection.as_ref().map_or_else(
            // SAFETY: zeros are a valid `mln_frame_projection`, as a result
            // that rendered nothing has.
            || unsafe { core::mem::zeroed::<mln_frame_projection>() },
            frame_projection,
        ),
    }
}

/// The `mln_frame_projection` of where a frame drew the map, which frame
/// results and custom layers report.
pub(crate) fn frame_projection(projection: &FrameProjection) -> mln_frame_projection {
    let column = |index: usize| {
        let [x, y, z, w] = projection.matrix.col(index).to_array();
        mln_vec4 { x, y, z, w }
    };
    mln_frame_projection {
        matrix: mln_mat4 { x: column(0), y: column(1), z: column(2), w: column(3) },
        clip_depth_range: match projection.clip_depth_range {
            ClipDepthRange::ZeroToOne => MLN_CLIP_DEPTH_RANGE_ZERO_TO_ONE,
            ClipDepthRange::NegativeOneToOne => MLN_CLIP_DEPTH_RANGE_NEGATIVE_ONE_TO_ONE,
        },
        near_distance: projection.near_distance,
        far_distance: projection.far_distance,
        far_depth: projection.far_depth,
        globe: projection.globe,
    }
}

/// `mln_map_drain_frame_results()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_drain_frame_results(
    map: mln_map,
    out_batch: *mut mln_render_frame_batch,
    out_view: *mut mln_render_frame_batch_view,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, non_null(out_view), {
        // SAFETY: the caller's contract.
        let out_batch = unsafe { handles::out_handle(out_batch, "out_batch") }?;
        let map_obj = map::resolve(map)?;
        let mut view = mln_render_frame_batch_view {
            size: size_of::<mln_render_frame_batch_view>() as u32,
            result_size: size_of::<mln_render_frame_result>() as u32,
            results: core::ptr::null(),
            result_count: 0,
        };
        // A view too small fails before the drain takes the results.
        // SAFETY: the caller's contract.
        unsafe { abi::write_sized(out_view, &view) }?;
        let Some(wakes) = map_obj.wakes.lock().clone() else {
            return Ok(());
        };
        let results = wakes.frame_wake.answer(|| Ok(map_obj.map.drain_frame_results()?))?;
        if results.is_empty() {
            return Ok(());
        }
        let results: Box<[_]> = results.iter().map(|result| frame_result(result, map_obj.scale_factor)).collect();
        let batch = Arc::new(FrameBatch(results));
        view.results = batch.0.as_ptr();
        view.result_count = batch.0.len();
        *out_batch = BATCHES.insert(batch)?;
        // SAFETY: the caller's contract.
        unsafe { abi::write_sized(out_view, &view) }
    })
}

/// `mln_render_frame_batch_release()`.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn mln_render_frame_batch_release(batch: mln_render_frame_batch) {
    if batch != handles::NULL {
        crate::export::catch_and_log(|| drop(release_batch(batch)));
    }
}

/// Releases `batch`, as `mln_render_frame_batch_release()` does.
pub(crate) fn release_batch(batch: mln_render_frame_batch) -> Result<(), Error> {
    BATCHES.remove(batch).map(drop)
}

// MARK: - Work

/// Sends a render operation on `map`'s attached target, whose completion
/// `value` gives the result of, with the generations of the map's latest
/// snapshot. The session's driver delivers the completion inside its driver
/// call, even when the operation runs before this returns.
///
/// # Safety
///
/// `completion` is null or valid for the header's use of it.
pub(crate) unsafe fn operation<T: Send + 'static, V: CompletionValue>(
    map: mln_map,
    completion: *const mln_completion,
    send: impl FnOnce(&Map) -> Result<::mln_runtime::Completion<T>, mln_style::error::Error>,
    value: impl FnOnce(T) -> V + Send + 'static,
) -> Result<(), Error> {
    let map_obj = map::resolve(map)?;
    // SAFETY: the caller's contract.
    let pending = unsafe { PendingCompletion::new(completion) }?;
    let runtime_map = map_obj.map.clone();
    send_then(&map_obj.map, send, Some(pending), move |result| {
        let generations = runtime_map.snapshot().map_or(Generations::default(), |snapshot| Generations {
            snapshot: snapshot.generation,
            render_update: snapshot.update_generation,
        });
        (result.map(value).map_err(Error::from), generations)
    })
}

/// Sends a target command to `map` with `send`, and completes `pending` with
/// its result, which `finish` turns into the completion's result and
/// generations.
pub(crate) fn send_then<T: Send + 'static, V: CompletionValue>(
    map: &Map,
    send: impl FnOnce(&Map) -> Result<::mln_runtime::Completion<T>, mln_style::error::Error>,
    pending: Option<PendingCompletion>,
    finish: impl FnOnce(Result<T, mln_style::error::Error>) -> (Result<V, Error>, Generations) + Send + 'static,
) -> Result<(), Error> {
    // The callback runs once when the send succeeds, and is dropped unrun,
    // with the completion unaccepted, when it fails.
    map.send_target_then(send, move |result| {
        let (result, generations) = finish(result);
        completion::complete_or_log(pending.map(PendingCompletion::accept), result, generations);
    })?;
    Ok(())
}

/// `mln_map_release_target()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_release_target(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe {
            operation(map, completion, Map::release_target, |sync| sync.map(|sync| Plain(acquired_frame::c_sync(sync))))
        }
    })
}

/// `mln_map_render_barrier()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_render_barrier(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe { operation(map, completion, Map::render_barrier, |()| ()) }
    })
}

/// `mln_map_reduce_memory_use()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_reduce_memory_use(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe { operation(map, completion, Map::reduce_memory_use, |()| ()) }
    })
}

/// `mln_map_clear_data()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_clear_data(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe { operation(map, completion, Map::clear_data, |()| ()) }
    })
}

/// `mln_map_dump_render_debug_logs()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_dump_render_debug_logs(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the caller's contract.
        unsafe { operation(map, completion, Map::dump_render_debug_logs, |()| ()) }
    })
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
/// `mln_map_release()`, `mln_map_dispose()`, or an abandon followed by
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
    let driving = Driving { work: Rc::new(map_obj.map.take_driver_work()?), wake: wakes.driver_work_wake.clone() };
    servicing.insert(attachment_id, std::thread::current().id());
    drop(servicing);
    DRIVERS.with(|drivers| drivers.0.borrow_mut().insert(attachment_id, driving.clone()));
    Ok(Some(driving))
}

/// `mln_map_service_driver_work()`: the first service on a thread takes the
/// attachment's driver work, and the thread keeps it until it finishes,
/// through a release of the map handle.
///
/// # Safety
///
/// `out_diagnostic` is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_service_driver_work(
    map: mln_map,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        match service(map)? {
            ServiceOutcome::Ran => Ok(()),
            ServiceOutcome::Ended => ended_service(map),
        }
    })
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

// MARK: - Lifecycle

/// `mln_map_detach_target()`.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_detach_target(
    map: mln_map,
    completion: *const mln_completion,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let map_obj = map::resolve(map)?;
        // SAFETY: the caller's contract.
        let pending = unsafe { PendingCompletion::new(completion) }?;
        send_then(&map_obj.map, Map::detach_target, Some(pending), |result| {
            (result.map_err(Error::from), Generations::default())
        })
    })
}

/// `mln_map_abandon_target()`: a target keeps its graphics objects only when
/// it is driven by the caller's thread and abandoned on another.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_map_abandon_target(
    map: mln_map,
    out_result: *mut mln_render_abandon_result,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, non_null(out_result), {
        // Checked before the abandon, which can't be undone.
        // SAFETY: the caller's contract.
        unsafe { abi::write_sized(out_result, &abandon_result(0)) }?;
        let kept = map::resolve(map)?.map.abandon_target()?;
        // SAFETY: the caller's contract, checked above.
        unsafe { abi::write_sized(out_result, &abandon_result(kept)) }
    })
}

/// What an abandon reports when it kept `kept` graphics objects until the
/// process exits.
pub(crate) fn abandon_result(kept: u32) -> mln_render_abandon_result {
    mln_render_abandon_result {
        size: size_of::<mln_render_abandon_result>() as u32,
        disposition: if kept == 0 {
            MLN_RENDER_ABANDON_DISPOSITION_CLEAN
        } else {
            MLN_RENDER_ABANDON_DISPOSITION_QUARANTINED
        },
        quarantined_resource_count: kept,
        reserved: 0,
    }
}

/// Abandons `map`'s attached target without graphics calls, keeping its
/// graphics objects until the process exits, and returns how many it keeps.
pub(crate) fn abandon_keeping_graphics(map: mln_map) -> Result<u32, Error> {
    Ok(map::resolve(map)?.map.abandon_target_keeping_graphics()?)
}

#[cfg(test)]
mod pacing_tests;

#[cfg(test)]
pub(crate) mod tests {
    use core::ffi::c_void;
    use std::sync::mpsc;

    use parking_lot::Condvar;

    use super::*;
    use crate::completion::tests::discard_warnings;
    use crate::diagnostic::tests::{diagnostic, message};
    use crate::generated::types::{
        MLN_RENDER_TARGET_KIND_OFFSCREEN, MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_INVALID_STATE, mln_completion_result,
        mln_logical_size, mln_map_snapshot, mln_offscreen_target, mln_render_target, mln_render_target_data,
        mln_runtime, mln_texture_readback_result, mln_wake,
    };
    use crate::map::tests::{create_map, options, release_map, view};
    use crate::map::{mln_map_dispose, mln_map_get_snapshot, mln_map_set_style_json};
    use crate::render_target::mln_map_attach_target;
    use crate::runtime::tests::{Waiter, channel_completion, create, release};
    use crate::texture::mln_map_read_texture;

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    /// A header struct of zeros but its `size`.
    pub(crate) fn sized<T: abi::Versioned>() -> T {
        // SAFETY: zeros are a valid `T` (the trait's contract).
        let mut value: T = unsafe { core::mem::zeroed() };
        // SAFETY: `size` is the first field (the trait's contract).
        unsafe { (&raw mut value).cast::<u32>().write(size_of::<T>() as u32) };
        value
    }

    /// How many times the frame wakes of the targets that `attach_options`
    /// made have run.
    static FRAME_WAKES: Mutex<u64> = Mutex::new(0);
    static FRAME_WOKEN: Condvar = Condvar::new();

    unsafe extern "C" fn count_frame_wake(_user_data: *mut c_void) {
        *FRAME_WAKES.lock() += 1;
        FRAME_WOKEN.notify_all();
    }

    /// The frame wakes so far, for [`wait_for_frame_wake`].
    pub(crate) fn frame_wakes() -> u64 {
        *FRAME_WAKES.lock()
    }

    /// Waits until a frame wake runs after the `seen`th.
    pub(crate) fn wait_for_frame_wake(seen: u64) {
        let mut wakes = FRAME_WAKES.lock();
        while *wakes == seen {
            FRAME_WOKEN.wait(&mut wakes);
        }
    }

    /// The options of a target on a core worker, whose frame wake
    /// [`wait_for_frame_wake`] waits for.
    pub(crate) fn attach_options() -> mln_render_attach_options {
        let frame_wake = mln_wake {
            callback: Some(count_frame_wake),
            user_data: core::ptr::null_mut(),
            release_user_data: None,
            queue: 0,
        };
        mln_render_attach_options { driver: MLN_RENDER_DRIVER_CORE_WORKER, frame_wake, ..sized() }
    }

    pub(crate) fn snapshot(map: mln_map) -> Result<mln_render_snapshot, mln_status> {
        let mut snapshot = sized::<mln_render_snapshot>();
        // SAFETY: a local snapshot.
        match unsafe { mln_map_get_render_snapshot(map, &raw mut snapshot, NO_DIAGNOSTIC) } {
            MLN_STATUS_OK => Ok(snapshot),
            status => Err(status),
        }
    }

    /// Drains until a result arrives, waiting for the frame wake between
    /// drains.
    pub(crate) fn wait_for_result(map: mln_map) -> mln_render_frame_result {
        loop {
            let seen = frame_wakes();
            let mut batch = 0;
            let mut view = sized::<mln_render_frame_batch_view>();
            // SAFETY: local outputs.
            let status = unsafe { mln_map_drain_frame_results(map, &raw mut batch, &raw mut view, NO_DIAGNOSTIC) };
            assert_eq!(status, MLN_STATUS_OK);
            if batch != handles::NULL {
                assert_eq!((view.result_count, view.result_size as usize), (1, size_of::<mln_render_frame_result>()));
                // SAFETY: the batch's one result, live until its release.
                let result = unsafe { *view.results };
                mln_render_frame_batch_release(batch);
                return result;
            }
            assert!(view.results.is_null());
            wait_for_frame_wake(seen);
        }
    }

    pub(crate) type Pixel = (mln_status, Option<(u32, u32, [u8; 4])>);

    unsafe extern "C" fn send_pixel(user_data: *mut c_void, result: *const mln_completion_result) {
        // SAFETY: the sender that `channel_completion` boxed, and the
        // library's result, with one readback when it succeeded.
        unsafe {
            let sender = &*user_data.cast::<mpsc::Sender<Pixel>>();
            let result = &*result;
            let pixel = (result.status == MLN_STATUS_OK).then(|| {
                let readback = *result.value.cast::<mln_texture_readback_result>();
                let data = core::slice::from_raw_parts(readback.data.data.cast::<u8>(), 4);
                (readback.info.width, readback.info.height, [data[0], data[1], data[2], data[3]])
            });
            let _ = sender.send((result.status, pixel));
        }
    }

    /// The status of a readback, and the size and first pixel that it read.
    pub(crate) fn read_pixel(map: mln_map) -> Pixel {
        let (completion, receiver) = channel_completion::<Pixel>(send_pixel);
        // SAFETY: local arguments, and a completion whose sender the library
        // releases after its call.
        assert_eq!(unsafe { mln_map_read_texture(map, &raw const completion, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        receiver.recv().unwrap()
    }

    pub(crate) fn demand(map: mln_map, flags: u32, token: u64) -> mln_status {
        let demand = mln_frame_demand { flags, token, ..sized() };
        // SAFETY: a local demand.
        unsafe { mln_map_demand_frame(map, &raw const demand, NO_DIAGNOSTIC) }
    }

    /// An offscreen target of `width` by `height` logical pixels.
    pub(crate) fn offscreen_target(width: u32, height: u32) -> mln_render_target {
        mln_render_target {
            kind: MLN_RENDER_TARGET_KIND_OFFSCREEN,
            data: mln_render_target_data {
                offscreen: mln_offscreen_target { logical_size: mln_logical_size { width, height } },
            },
            ..sized()
        }
    }

    /// A runtime and a map with an offscreen target that rendered a frame.
    pub(crate) fn rendered_map() -> (mln_runtime, mln_map) {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let target = offscreen_target(16, 16);
        let attached = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe {
            let options = attach_options();
            mln_map_attach_target(
                map,
                &raw const target,
                0,
                &raw const options,
                &raw const attached.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
        assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 1), MLN_STATUS_OK);
        assert_eq!(wait_for_result(map).disposition, MLN_RENDER_RESULT_RENDERED);
        (runtime, map)
    }

    /// Detaches `map`'s target, and waits until it finishes.
    #[cfg(any(target_os = "linux", target_os = "android", target_env = "ohos", windows))]
    pub(crate) fn detach_target(map: mln_map) {
        let detached = Waiter::new();
        // SAFETY: a local completion.
        assert_eq!(unsafe { mln_map_detach_target(map, &raw const detached.descriptor, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(detached.status(), MLN_STATUS_OK);
    }

    #[test]
    fn an_offscreen_target_renders_reads_back_and_detaches() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let styled = Waiter::new();
        let style = r#"{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}"#;
        // SAFETY: local arguments.
        let status = unsafe { mln_map_set_style_json(map, view(style), &raw const styled.descriptor, NO_DIAGNOSTIC) };
        assert_eq!((status, styled.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        // Before attaching, the render snapshot is detached with no target.
        let before = snapshot(map).unwrap();
        assert_eq!(before.state, MLN_RENDER_STATE_DETACHED);
        assert!(!before.has_target);

        let target = offscreen_target(64, 32);
        let attached = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe {
            let options = attach_options();
            mln_map_attach_target(
                map,
                &raw const target,
                0,
                &raw const options,
                &raw const attached.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
        let attached = snapshot(map).unwrap();
        assert_eq!(attached.state, MLN_RENDER_STATE_ATTACHED);
        assert_eq!((attached.extent.width, attached.extent.height, attached.failure_status), (64, 32, MLN_STATUS_OK));
        assert!(attached.has_target);
        let mut capabilities = sized::<mln_render_capabilities>();
        // SAFETY: local capabilities.
        let status = unsafe { mln_map_get_render_capabilities(map, &raw mut capabilities, NO_DIAGNOSTIC) };
        assert_eq!((status, capabilities.flags), (MLN_STATUS_OK, MLN_RENDER_CAPABILITY_READBACK));

        assert_eq!(read_pixel(map).0, MLN_STATUS_INVALID_STATE);
        let both = MLN_FRAME_DEMAND_FORCE | MLN_FRAME_DEMAND_WAIT_FOR_UPDATE;
        assert_eq!(demand(map, both, 1), MLN_STATUS_INVALID_ARGUMENT);
        assert_eq!(demand(map, 0, STILL_IMAGE_TOKEN), MLN_STATUS_INVALID_ARGUMENT);
        assert_eq!(demand(map, 0, PACED_TOKEN), MLN_STATUS_INVALID_ARGUMENT);
        assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 7), MLN_STATUS_OK);
        let result = wait_for_result(map);
        assert_eq!((result.token, result.disposition), (7, MLN_RENDER_RESULT_RENDERED));
        assert_eq!((result.view.extent.width, result.view.extent.scale_factor), (64, 1.0));
        assert_eq!(read_pixel(map), (MLN_STATUS_OK, Some((64, 32, [255, 0, 0, 255]))));
        let mut out = diagnostic();
        // SAFETY: a local diagnostic.
        let serviced = unsafe { mln_map_service_driver_work(map, &raw mut *out) };
        assert_eq!(serviced, MLN_STATUS_INVALID_STATE);
        assert!(message(&out).contains("core worker"), "{}", message(&out));

        let detached = Waiter::new();
        // SAFETY: a local completion.
        assert_eq!(unsafe { mln_map_detach_target(map, &raw const detached.descriptor, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(detached.status(), MLN_STATUS_OK);
        assert_eq!(snapshot(map).unwrap().state, MLN_RENDER_STATE_DETACHED);
        release_map(map);
        assert_eq!(snapshot(map).unwrap_err(), MLN_STATUS_INVALID_STATE);
        release(runtime);
    }

    #[test]
    fn a_render_command_without_a_completion_logs_its_failure_as_a_warning() {
        let (runtime, map) = rendered_map();
        let map_obj = map::resolve(map).unwrap();
        let finish =
            |result: Result<(), mln_style::error::Error>| (result.map_err(Error::from), Generations::default());
        // A command that fails without the session's thread completes on
        // this one, whose warnings the test reads.
        let fail = |_: &Map| {
            let lost = mln_style::error::Error::new(ErrorKind::TargetLost, "the target is gone");
            Ok(::mln_runtime::Completion::ready(Err(lost)))
        };
        let warnings = discard_warnings(|| assert!(send_then(&map_obj.map, fail, None, finish).is_ok()));
        assert_eq!(
            [format!("discarded command failed status={MLN_STATUS_TARGET_LOST} error=the target is gone")],
            warnings.as_slice()
        );
        drop(map_obj);
        release_map(map);
        release(runtime);
    }

    #[test]
    fn releasing_or_disposing_a_map_detaches_its_attached_target() {
        unsafe extern "C" fn ignore_events(_: *mut c_void, _: *const crate::generated::types::mln_event_batch_view) {}
        unsafe extern "C" fn signal_released(user_data: *mut c_void) {
            // SAFETY: boxed sender handed to the event handler below.
            let sender = unsafe { Box::from_raw(user_data.cast::<mpsc::Sender<()>>()) };
            let _ = sender.send(());
        }

        // Orderly release with an attached target detaches the target cleanly.
        let (runtime, map) = rendered_map();
        release_map(map);
        release(runtime);

        // Disposing a map with an attached target detaches the target in the
        // background and lets its runtime dispose cleanly.
        let (runtime, map) = rendered_map();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let handler = crate::generated::types::mln_runtime_event_handler {
            size: size_of::<crate::generated::types::mln_runtime_event_handler>() as u32,
            callback: Some(ignore_events),
            user_data: Box::into_raw(Box::new(done_tx)).cast(),
            release_user_data: Some(signal_released),
            queue: 0,
        };
        let registered = Waiter::new();
        // SAFETY: local handler and waiter.
        assert_eq!(
            unsafe {
                crate::runtime::mln_runtime_set_event_handler(
                    runtime,
                    &raw const handler,
                    &raw const registered.descriptor,
                    NO_DIAGNOSTIC,
                )
            },
            MLN_STATUS_OK
        );
        assert_eq!(registered.status(), MLN_STATUS_OK);
        let map_snapshot = |map| {
            // SAFETY: zeros are a valid snapshot to overwrite.
            let mut snapshot: mln_map_snapshot = unsafe { core::mem::zeroed() };
            snapshot.size = size_of::<mln_map_snapshot>() as u32;
            // SAFETY: a local snapshot.
            unsafe { mln_map_get_snapshot(map, &raw mut snapshot, NO_DIAGNOSTIC) }
        };
        assert_eq!(map_snapshot(map), MLN_STATUS_OK);
        // SAFETY: a null diagnostic.
        assert_eq!(unsafe { mln_map_dispose(map, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(map_snapshot(map), MLN_STATUS_INVALID_STATE);
        // SAFETY: a null diagnostic.
        assert_eq!(unsafe { crate::runtime::mln_runtime_dispose(runtime, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        // Wait for the disposed runtime to finish tearing down its attached
        // target before the test process exits.
        done_rx.recv().unwrap();
    }

    #[test]
    fn attach_options_check_their_driver_and_sync_kinds() {
        // SAFETY: each pointer is to a local.
        let check = |options: mln_render_attach_options| unsafe { super::attach_options(&raw const options) };
        assert!(check(attach_options()).is_ok());
        let driver = check(mln_render_attach_options { driver: 9, ..attach_options() });
        assert!(driver.err().unwrap().message().contains("driver"));
        let kinds = check(mln_render_attach_options { producer_sync_kinds: 1 << 20, ..attach_options() });
        assert_eq!(kinds.err().unwrap().status(), MLN_STATUS_INVALID_ARGUMENT);
        let queued = mln_wake { callback: None, user_data: core::ptr::null_mut(), release_user_data: None, queue: 5 };
        let wake = check(mln_render_attach_options { frame_wake: queued, ..attach_options() });
        assert_eq!(wake.err().unwrap().status(), MLN_STATUS_INVALID_ARGUMENT);
        // SAFETY: null.
        assert!(unsafe { super::attach_options(core::ptr::null()) }.is_err());
    }

    #[test]
    fn a_result_that_rendered_nothing_has_no_view() {
        let result = FrameResult {
            disposition: FrameDisposition::Superseded,
            origin: DemandOrigin::Host(3),
            map_update_generation: 4,
            generation: 0,
            frame_generation: 0,
            needs_repaint: false,
            view: None,
            mode: ::mln_engine::RenderMode::Partial,
            projection: None,
        };
        let converted = frame_result(&result, 2.0);
        let fields = (converted.disposition, converted.token, converted.map_update_generation);
        assert_eq!(fields, (MLN_RENDER_RESULT_SUPERSEDED, 3, 4));
        assert_eq!(converted.view.size, 0);
        assert_eq!(converted.frame_projection.clip_depth_range, 0);
    }

    #[test]
    fn a_results_token_tells_who_demanded_it() {
        let cases = [
            (DemandOrigin::Host(0), 0),
            (DemandOrigin::Host(7), 7),
            (DemandOrigin::Paced, PACED_TOKEN),
            (DemandOrigin::StillImage, STILL_IMAGE_TOKEN),
        ];
        for (origin, token) in cases {
            let result = FrameResult {
                disposition: FrameDisposition::NoUpdate,
                origin,
                map_update_generation: 0,
                generation: 0,
                frame_generation: 0,
                needs_repaint: false,
                view: None,
                mode: ::mln_engine::RenderMode::Partial,
                projection: None,
            };
            assert_eq!(frame_result(&result, 1.0).token, token, "{origin:?}");
        }
    }
}

#[cfg(test)]
mod driver_tests {
    use core::ffi::c_void;

    use mln_style::size::Size;
    use parking_lot::Condvar;

    use super::tests::{attach_options, demand, offscreen_target, sized, snapshot, wait_for_result};
    use super::*;
    use crate::diagnostic::tests::{diagnostic, message};
    use crate::generated::types::{
        MLN_STATUS_INVALID_STATE, MLN_STATUS_UNSUPPORTED, MLN_STATUS_WRONG_THREAD, mln_wake,
    };
    use crate::map::tests::{create_map, options, release_map};
    use crate::map::{mln_map_dispose, mln_map_release};
    use crate::render_target::mln_map_attach_target;
    use crate::runtime::tests::{Waiter, create, release};

    const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

    /// What a caller-driven target told its host: how many times its
    /// driver-work wake ran, and whether its attach completed.
    #[derive(Default)]
    struct Told {
        wakes: usize,
        attached: bool,
    }

    /// The host of a caller-driven target, which hears what it's told.
    #[derive(Default)]
    struct Host {
        told: Mutex<Told>,
        changed: Condvar,
    }

    impl Host {
        fn tell(&self, change: impl FnOnce(&mut Told)) {
            change(&mut self.told.lock());
            self.changed.notify_all();
        }

        fn wakes(&self) -> usize {
            self.told.lock().wakes
        }

        /// Waits until `done` holds of what the target told.
        fn wait_until(&self, done: impl Fn(&Told) -> bool) {
            let mut told = self.told.lock();
            while !done(&told) {
                self.changed.wait(&mut told);
            }
        }

        /// Services `map` whenever its wake asks to, until its attach
        /// completes.
        fn service_until_attached(&self, map: mln_map) {
            loop {
                let seen = self.wakes();
                if self.told.lock().attached {
                    return;
                }
                assert_eq!(service(map), MLN_STATUS_OK);
                self.wait_until(|told| told.wakes > seen || told.attached);
            }
        }
    }

    unsafe extern "C" fn count(user_data: *mut c_void) {
        // SAFETY: the test's host, which `attach_caller_driven` leaked.
        unsafe { &*user_data.cast::<Host>() }.tell(|told| told.wakes += 1);
    }

    fn service(map: mln_map) -> mln_status {
        // SAFETY: a null diagnostic.
        unsafe { mln_map_service_driver_work(map, NO_DIAGNOSTIC) }
    }

    /// The status and message of a service of `map` on another thread.
    fn service_elsewhere(map: mln_map) -> (mln_status, String) {
        std::thread::spawn(move || {
            let mut out = diagnostic();
            // SAFETY: a local diagnostic.
            let status = unsafe { mln_map_service_driver_work(map, &raw mut *out) };
            (status, message(&out).to_owned())
        })
        .join()
        .unwrap()
    }

    /// Attaches a caller-driven offscreen target to `map`, and returns its
    /// host, which hears its driver-work wake and its attach's completion. The
    /// C API drives an offscreen target on a core worker only, so this
    /// attaches it as `mln_map_attach_target()` does past that check.
    fn attach_caller_driven(map: mln_map) -> &'static Host {
        let host: &'static Host = Box::leak(Box::default());
        let wake = mln_wake {
            callback: Some(count),
            user_data: core::ptr::from_ref(host).cast_mut().cast(),
            release_user_data: None,
            queue: 0,
        };
        let options = mln_render_attach_options {
            driver: MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD,
            driver_work_wake: wake,
            ..attach_options()
        };
        // SAFETY: local options.
        let request = unsafe { super::attach_options(&raw const options) }.unwrap();
        let target = RenderTarget::Offscreen { size: Size::new(16, 16), device: None };
        attach(map, &map::resolve(map).unwrap(), target, request, |completion| {
            completion.on_complete(|_| host.tell(|told| told.attached = true));
        })
        .unwrap();
        host
    }

    #[test]
    fn a_caller_driven_target_runs_on_the_thread_that_services_it() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let host = attach_caller_driven(map);
        assert_eq!(snapshot(map).unwrap().state, MLN_RENDER_STATE_ATTACHING);
        host.wait_until(|told| told.wakes > 0);
        assert_eq!(host.wakes(), 1);
        host.service_until_attached(map);
        assert_eq!(snapshot(map).unwrap().state, MLN_RENDER_STATE_ATTACHED);
        let mut capabilities = sized::<mln_render_capabilities>();
        // SAFETY: local capabilities.
        unsafe { mln_map_get_render_capabilities(map, &raw mut capabilities, NO_DIAGNOSTIC) };
        assert_eq!(capabilities.driver, MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD);

        assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 1), MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_OK);
        assert_eq!(wait_for_result(map).disposition, MLN_RENDER_RESULT_RENDERED);

        // Another thread can't take the work over, before or after a release.
        let (status, text) = service_elsewhere(map);
        assert_eq!(status, MLN_STATUS_WRONG_THREAD);
        assert!(text.contains("first serviced"), "{text}");

        // The release detaches the target at its next service, which still
        // takes the released map handle, until the release completes.
        let released = Waiter::new();
        // SAFETY: a local completion.
        let status = unsafe { mln_map_release(map, &raw const released.descriptor, NO_DIAGNOSTIC) };
        assert_eq!(status, MLN_STATUS_OK);
        assert_eq!(service_elsewhere(map).0, MLN_STATUS_WRONG_THREAD);
        assert_eq!(service(map), MLN_STATUS_OK);
        assert_eq!(released.status(), MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_INVALID_STATE);
        assert_eq!(service_elsewhere(map).0, MLN_STATUS_INVALID_STATE);
        release(runtime);
    }

    #[test]
    fn a_detached_caller_driven_target_has_no_work_until_the_map_is_released() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let host = attach_caller_driven(map);
        host.service_until_attached(map);

        // The detach runs at the next service, and the services after find
        // nothing to do.
        let detached = Waiter::new();
        // SAFETY: a local completion.
        let status = unsafe { mln_map_detach_target(map, &raw const detached.descriptor, NO_DIAGNOSTIC) };
        assert_eq!(status, MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_OK);
        assert_eq!(detached.status(), MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_OK);
        // SAFETY: a null diagnostic.
        assert_eq!(unsafe { mln_map_dispose(map, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_INVALID_STATE);
        release(runtime);
    }

    #[test]
    fn an_abandon_reports_the_graphics_objects_that_a_caller_driven_target_keeps() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let host = attach_caller_driven(map);
        host.service_until_attached(map);
        assert_eq!(demand(map, MLN_FRAME_DEMAND_FORCE, 1), MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_OK);
        wait_for_result(map);

        // Off the servicing thread, the target keeps its renderer and its
        // target until the process exits.
        let abandoned = std::thread::spawn(move || {
            let mut result = sized::<mln_render_abandon_result>();
            // SAFETY: a local result.
            let status = unsafe { mln_map_abandon_target(map, &raw mut result, NO_DIAGNOSTIC) };
            (status, result.disposition, result.quarantined_resource_count)
        })
        .join()
        .unwrap();
        assert_eq!(abandoned, (MLN_STATUS_OK, MLN_RENDER_ABANDON_DISPOSITION_QUARANTINED, 2));
        // The next service lets go of the target, and each reports the lost
        // target until the map is released or re-attached.
        assert_eq!(service(map), MLN_STATUS_TARGET_LOST);
        assert_eq!(service(map), MLN_STATUS_TARGET_LOST);
        // SAFETY: a null diagnostic.
        assert_eq!(unsafe { mln_map_dispose(map, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        release(runtime);
    }

    #[test]
    fn an_offscreen_target_refuses_the_callers_thread() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let target = offscreen_target(16, 16);
        let options =
            mln_render_attach_options { driver: MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD, ..attach_options() };
        let attached = Waiter::new();
        // SAFETY: local arguments.
        let status = unsafe {
            mln_map_attach_target(
                map,
                &raw const target,
                0,
                &raw const options,
                &raw const attached.descriptor,
                NO_DIAGNOSTIC,
            )
        };
        assert_eq!(status, MLN_STATUS_UNSUPPORTED);
        attached.unused();
        release_map(map);
        release(runtime);
    }

    #[test]
    fn releasing_a_map_retires_its_wakes_before_the_release_callback_runs() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc;

        use crate::generated::types::mln_completion_result;

        struct Probe {
            released_wakes: AtomicUsize,
            observed: mpsc::Sender<usize>,
        }

        unsafe extern "C" fn wake_nop(_: *mut c_void) {}
        unsafe extern "C" fn release_wake(user_data: *mut c_void) {
            // SAFETY: pointer to `Probe` alive until after completion.
            let probe = unsafe { &*user_data.cast::<Probe>() };
            probe.released_wakes.fetch_add(1, Ordering::SeqCst);
        }
        unsafe extern "C" fn on_release(user_data: *mut c_void, result: *const mln_completion_result) {
            // SAFETY: pointer to `Probe` alive until after completion.
            let probe = unsafe { &*user_data.cast::<Probe>() };
            // SAFETY: result is valid for the callback.
            assert_eq!(unsafe { (*result).status }, MLN_STATUS_OK);
            probe.observed.send(probe.released_wakes.load(Ordering::SeqCst)).unwrap();
        }

        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let (tx, rx) = mpsc::channel();
        let probe = Box::new(Probe { released_wakes: AtomicUsize::new(0), observed: tx });
        let probe_ptr = core::ptr::from_ref(&*probe).cast_mut().cast::<c_void>();
        let wake = mln_wake {
            callback: Some(wake_nop),
            user_data: probe_ptr,
            release_user_data: Some(release_wake),
            queue: 0,
        };
        let opts = mln_render_attach_options {
            frame_wake: wake,
            redraw_wake: wake,
            driver_work_wake: wake,
            ..attach_options()
        };
        let target = offscreen_target(16, 16);
        let attached = Waiter::new();
        // SAFETY: local arguments.
        assert_eq!(
            unsafe {
                mln_map_attach_target(
                    map,
                    &raw const target,
                    0,
                    &raw const opts,
                    &raw const attached.descriptor,
                    NO_DIAGNOSTIC,
                )
            },
            MLN_STATUS_OK
        );
        assert_eq!(attached.status(), MLN_STATUS_OK);

        let completion = mln_completion {
            size: size_of::<mln_completion>() as u32,
            callback: Some(on_release),
            user_data: probe_ptr,
            release_user_data: None,
            queue: 0,
        };
        // SAFETY: local arguments.
        assert_eq!(unsafe { mln_map_release(map, &raw const completion, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(rx.recv().unwrap(), 3, "all three wakes must release before the release callback runs");
        drop(probe);
        release(runtime);
    }

    #[test]
    fn releasing_a_caller_driven_map_retires_its_wakes_before_the_release_callback_runs() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc;

        use crate::generated::types::mln_completion_result;

        struct Probe {
            host: Host,
            released_wakes: AtomicUsize,
            observed: mpsc::Sender<usize>,
        }

        unsafe extern "C" fn wake_nop(_: *mut c_void) {}
        unsafe extern "C" fn wake_driver(user_data: *mut c_void) {
            // SAFETY: pointer to `Probe` alive until after completion.
            let probe = unsafe { &*user_data.cast::<Probe>() };
            probe.host.tell(|told| told.wakes += 1);
        }
        unsafe extern "C" fn release_wake(user_data: *mut c_void) {
            // SAFETY: pointer to `Probe` alive until after completion.
            let probe = unsafe { &*user_data.cast::<Probe>() };
            probe.released_wakes.fetch_add(1, Ordering::SeqCst);
        }
        unsafe extern "C" fn on_release(user_data: *mut c_void, result: *const mln_completion_result) {
            // SAFETY: pointer to `Probe` alive until after completion.
            let probe = unsafe { &*user_data.cast::<Probe>() };
            // SAFETY: result is valid for the callback.
            assert_eq!(unsafe { (*result).status }, MLN_STATUS_OK);
            probe.observed.send(probe.released_wakes.load(Ordering::SeqCst)).unwrap();
        }

        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let (tx, rx) = mpsc::channel();
        let probe: &'static Probe =
            Box::leak(Box::new(Probe { host: Host::default(), released_wakes: AtomicUsize::new(0), observed: tx }));
        let probe_ptr = core::ptr::from_ref(probe).cast_mut().cast::<c_void>();
        let wake = mln_wake {
            callback: Some(wake_nop),
            user_data: probe_ptr,
            release_user_data: Some(release_wake),
            queue: 0,
        };
        let driver_wake = mln_wake { callback: Some(wake_driver), ..wake };
        let opts = mln_render_attach_options {
            driver: MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD,
            frame_wake: wake,
            redraw_wake: wake,
            driver_work_wake: driver_wake,
            ..attach_options()
        };
        // SAFETY: local options.
        let request = unsafe { super::attach_options(&raw const opts) }.unwrap();
        let target = RenderTarget::Offscreen { size: Size::new(16, 16), device: None };
        attach(map, &map::resolve(map).unwrap(), target, request, |completion| {
            completion.on_complete(|_| probe.host.tell(|told| told.attached = true));
        })
        .unwrap();
        probe.host.service_until_attached(map);

        let completion = mln_completion {
            size: size_of::<mln_completion>() as u32,
            callback: Some(on_release),
            user_data: probe_ptr,
            release_user_data: None,
            queue: 0,
        };
        // SAFETY: local arguments.
        assert_eq!(unsafe { mln_map_release(map, &raw const completion, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_OK);
        assert_eq!(rx.recv().unwrap(), 3, "all three wakes must release before the release callback runs");
        release(runtime);
    }
}
