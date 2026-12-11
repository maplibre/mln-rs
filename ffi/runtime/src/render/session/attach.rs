use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use mln_engine::target::RingState;
use mln_style::error::Error;
use parking_lot::Mutex;

use super::shared::{SessionId, SessionShared, SessionState, wake_unlocked, with_unlocked_wakes};
use super::{RenderSessionCapabilities, RenderSessionState};
use crate::completion::Completion;
use crate::map::Map;
use crate::render::target::{AttachOptions, Driver, RenderTarget, SentSurface, SyncKinds};
use crate::render::worker::{Init, SessionQueue, SessionSink};

/// Attaches a render target to `map`, and runs `then` with the attachment ID
/// and the attach's completion before the target's thread may deliver that or
/// a caller-driven target's driver-work wake may run.
pub(crate) fn attach<R>(
    map: &Map,
    target: RenderTarget,
    options: AttachOptions,
    then: impl FnOnce(u64, Completion<()>) -> R,
) -> Result<R, Error> {
    // The wakes that the attach runs, such as a caller-driven target's
    // driver-work wake, wait for the release of the target's sending lock,
    // so a host's wake that services the target can't wait for it.
    with_unlocked_wakes(|| attach_unlocked(map, target, options, then))
}

fn attach_unlocked<R>(
    map: &Map,
    target: RenderTarget,
    options: AttachOptions,
    then: impl FnOnce(u64, Completion<()>) -> R,
) -> Result<R, Error> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = SessionId(NEXT_ID.fetch_add(1, Ordering::Relaxed));
    let plan = target.plan(options.producer_sync_kinds)?;
    let size = plan.size();
    let presentation = plan.is_presenting();
    let ring = plan.ring().copied();
    let (plan, lease) = plan.map_surface(SentSurface::new).lease_devices();
    let driver_armed = Arc::new(AtomicBool::new(true));
    let (sink, driver_work_wake, caller_driver_work_wake) = match options.driver {
        Driver::CoreWorker => (SessionSink::Core { queue: map.core_queue(), id }, options.driver_work_wake, None),
        Driver::CallerThread => (SessionSink::Caller(SessionQueue::default()), None, options.driver_work_wake),
    };
    let scale_factor = map.scale_factor();
    let thread = Arc::new(std::sync::OnceLock::new());
    if options.driver == Driver::CoreWorker {
        let _ = thread.set(map.runtime_thread());
    }
    let shared = Arc::new(SessionShared {
        id,
        driver: options.driver,
        sink,
        thread,
        runtime_thread: map.runtime_thread(),
        state: Mutex::new(SessionState {
            lifecycle: RenderSessionState::Attaching,
            released: false,
            size,
            scale_factor,
            sent_scale_factor: scale_factor,
            generation: map.shared().next_target_generation(),
            frame_generation: 0,
            failure: None,
            has_target: true,
            results: Vec::new(),
            frame_woken: false,
            redraw_armed: true,
            pending_demands: 0,
            pacing: None,
            attach: None,
            detach_waiters: Vec::new(),
            release_waiters: Vec::new(),
            pending: BTreeMap::new(),
            next_work: 0,
            map: Some(Arc::clone(map.shared())),
            init: Some(Box::new(Init {
                plan,
                scale_factor,
                factory: map.renderer_factory(),
                tile_cache_enabled: map.tile_cache_enabled(),
                failure: None,
            })),
            resizes_sent: 0,
            graphics_objects: 0,
            keep_graphics: false,
            abandon_keeps_graphics: false,
            ring: RingState::new(ring.map_or(0, |ring| ring.depth)),
            acquired_frames: 0,
            pending_retargets: 0,
            views: 0,
            viewed_teardown: false,
            frame_wake: options.frame_wake,
            redraw_wake: options.redraw_wake,
            driver_work_wake,
        }),
        gate: Mutex::new(()),
        lease,
        capabilities: RenderSessionCapabilities {
            driver: options.driver,
            texture_ring_depth: ring.map_or(1, |ring| ring.depth as u32),
            frame_acquisition: ring.is_some(),
            readback: !presentation && ring.is_none(),
            presentation,
            producer_sync_kind: ring.map(|ring| ring.producer),
            consumer_sync_kinds: ring.map_or(SyncKinds::NONE, |ring| ring.consumer),
            export_kind: ring.and_then(|ring| ring.export_kind),
        },
        driver_work_taken: AtomicBool::new(false),
        driver_armed,
        awaited_command: Arc::new(AtomicU64::new(u64::MAX)),
        preparing: AtomicBool::new(false),
        in_call: AtomicBool::new(false),
        sending: Mutex::new(()),
    });
    let (completion, resolver) = shared.completion();
    shared.state.lock().attach = Some(resolver);
    // Held until `then` returns: the target's thread delivers the attach's
    // result after, inside its driver call.
    let held = shared.hold_sending();
    map.shared().claim_target(Arc::clone(&shared))?;
    let bound = match options.driver {
        Driver::CoreWorker => bind_core(map, &shared, size),
        Driver::CallerThread => {
            if let Some(queue) = shared.caller_queue() {
                map.bind_caller_session(id, queue.clone(), Arc::clone(&shared.awaited_command), size)
            } else {
                Err(Error::invalid_state("caller session has no queue"))
            }
        }
    };
    if let Err(error) = bound {
        // The map was released meanwhile: revert the claim and tear down.
        drop(held);
        map.shared().clear_target_on_error(id);
        let _ = shared.dispose(None);
        return Err(error);
    }
    let attached = then(id.0, completion);
    drop(held);
    if options.driver == Driver::CallerThread {
        // Install the caller queue's waker only after `then` has published the
        // attachment (such as the C layer's target wakes), so neither the
        // runtime's initial bind reply nor the initial wake below can run the
        // host's driver-work wake before the host can service the target.
        let active = {
            let state = shared.state.lock();
            let active = !matches!(state.lifecycle, RenderSessionState::Detached | RenderSessionState::Abandoned);
            if active
                && let Some(wake) = caller_driver_work_wake
                && let Some(queue) = shared.caller_queue()
            {
                let armed = Arc::clone(&shared.driver_armed);
                queue.set_waker(Some(Arc::new(move || {
                    if armed.swap(false, Ordering::SeqCst) {
                        wake_unlocked(&wake);
                    }
                })));
            }
            active
        };
        if active {
            #[cfg(target_family = "wasm")]
            prepare_caller_driven(&shared);
            // The first service builds the renderer, which is work that is
            // ready now: this wakes the host, unless a task posted from the
            // runtime's thread woke it already once the waker was installed
            // above.
            shared.sink.wake();
        }
    }
    Ok(attached)
}

/// Binds a core-worker session directly onto the runtime's [`CoreQueue`].
/// On `wasm32`, when the session needs an async browser WebGPU device, or
/// waits for the browser to restore its canvas's WebGL2 context, it
/// registers a `Preparing` slot on `CoreQueue` and spawns the wait.
fn bind_core(map: &Map, shared: &Arc<SessionShared>, size: mln_style::size::Size) -> Result<(), Error> {
    #[cfg(target_family = "wasm")]
    if let Some(prepared) = crate::render::worker::prepare(shared) {
        map.bind_core_session_preparing(Arc::clone(shared), size)?;
        let shared = Arc::clone(shared);
        let queue = map.core_queue();
        wasm_bindgen_futures::spawn_local(async move {
            prepared.await;
            queue.post(move |core| crate::render::worker::finish_preparing_core(core, &shared));
        });
        return Ok(());
    }
    map.bind_core_session(Arc::clone(shared), size)
}

/// In the browser, asks for the device that a caller-driven session's build
/// needs, or waits for its canvas's WebGL2 context, as a core worker does
/// before it builds, and wakes the host to service the session once it is
/// there.
#[cfg(target_family = "wasm")]
fn prepare_caller_driven(shared: &Arc<SessionShared>) {
    let Some(prepared) = crate::render::worker::prepare(shared) else { return };
    shared.preparing.store(true, Ordering::SeqCst);
    let shared = Arc::downgrade(shared);
    wasm_bindgen_futures::spawn_local(async move {
        prepared.await;
        if let Some(shared) = shared.upgrade() {
            shared.preparing.store(false, Ordering::SeqCst);
            shared.sink.wake();
        }
    });
}
