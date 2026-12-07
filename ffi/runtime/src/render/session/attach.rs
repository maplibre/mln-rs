use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use mln_style::error::Error;
use parking_lot::Mutex;

use super::shared::{RingSlot, SessionId, SessionShared, SessionState, wake_unlocked, with_unlocked_wakes};
use super::{RenderSession, RenderSessionCapabilities, RenderSessionState, SessionHandle};
use crate::completion::Completion;
use crate::map::Map;
use crate::render::target::{AttachOptions, Driver, RenderTarget, SentSurface, SyncKinds};
use crate::render::worker::{Init, SessionQueue, SessionSink};

/// Attaches a session to `map`, as [`Map::attach`] documents, and runs `then`
/// with the session and the attach's completion before the session's thread
/// may deliver that, as [`Map::attach_then`] documents.
pub(crate) fn attach<R>(
    map: &Map,
    target: RenderTarget,
    options: AttachOptions,
    then: impl FnOnce(&RenderSession, Completion<()>) -> R,
) -> Result<R, Error> {
    // The wakes that the attach runs, such as a caller-driven session's
    // driver-work wake, wait for the release of the session's sending lock,
    // so a host's wake that services the session can't wait for it.
    with_unlocked_wakes(|| attach_unlocked(map, target, options, then))
}

fn attach_unlocked<R>(
    map: &Map,
    target: RenderTarget,
    options: AttachOptions,
    then: impl FnOnce(&RenderSession, Completion<()>) -> R,
) -> Result<R, Error> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = SessionId(NEXT_ID.fetch_add(1, Ordering::Relaxed));
    let plan = target.plan(options.producer_sync_kinds)?;
    let size = plan.size();
    let presentation = plan.is_presenting();
    let ring = plan.ring().copied();
    let (plan, lease) = plan.map_surface(SentSurface::new).lease_devices();
    let driver_armed = Arc::new(AtomicBool::new(true));
    let (sink, driver_work_wake) = match options.driver {
        Driver::CoreWorker => (SessionSink::Core { queue: map.core_queue(), id }, options.driver_work_wake),
        Driver::CallerThread => {
            let queue = SessionQueue::default();
            if let Some(wake) = options.driver_work_wake {
                let armed = Arc::clone(&driver_armed);
                queue.set_waker(Some(Arc::new(move || {
                    if armed.swap(false, Ordering::SeqCst) {
                        wake_unlocked(&wake);
                    }
                })));
            }
            (SessionSink::Caller(queue), None)
        }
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
            generation: 1,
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
            map: Some(map.clone()),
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
            ring: vec![RingSlot::default(); ring.map_or(0, |ring| ring.depth)],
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
    // Held until `then` returns: the session's thread delivers the attach's
    // result after, inside its driver call.
    let sending = Arc::clone(&shared);
    let held = sending.hold_sending();
    map.claim_session(id, Arc::downgrade(&shared))?;
    let session = RenderSession { handle: Arc::new(SessionHandle { shared }) };
    let bound = match options.driver {
        Driver::CoreWorker => bind_core(map, session.shared(), size),
        Driver::CallerThread => {
            if let Some(queue) = session.shared().caller_queue() {
                map.bind_caller_session(id, queue.clone(), Arc::clone(&session.shared().awaited_command), size)
            } else {
                Err(Error::invalid_state("caller session has no queue"))
            }
        }
    };
    if let Err(error) = bound {
        // The map was released meanwhile: the session lets go of it.
        drop(held);
        drop(session);
        return Err(error);
    }
    if options.driver == Driver::CallerThread {
        #[cfg(target_family = "wasm")]
        prepare_caller_driven(session.shared());
        // The first service builds the renderer, which is work that is ready
        // now: this wakes the host, unless the map's first update, posted
        // from the runtime's thread, woke it already.
        session.shared().sink.wake();
    }
    let attached = then(&session, completion);
    // Before the session, whose drop may wait for its detach, which waits
    // for the sending lock.
    drop(held);
    Ok(attached)
}

/// Binds a core-worker session directly onto the runtime's [`CoreQueue`].
/// On `wasm32`, when the session needs an async browser WebGPU device, it
/// registers a `Preparing` slot on `CoreQueue` and spawns the device request.
fn bind_core(map: &Map, shared: &Arc<SessionShared>, size: mln_style::size::Size) -> Result<(), Error> {
    #[cfg(target_family = "wasm")]
    if crate::render::worker::needs_web_gpu_device(shared) {
        map.bind_core_session_preparing(Arc::clone(shared), size)?;
        let prepared = crate::render::worker::prepare(shared);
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
/// needs, as a core worker does before it builds, and wakes the host to
/// service the session once the device is there.
#[cfg(target_family = "wasm")]
fn prepare_caller_driven(shared: &Arc<SessionShared>) {
    shared.preparing.store(true, Ordering::SeqCst);
    let prepared = crate::render::worker::prepare(shared);
    let shared = Arc::downgrade(shared);
    wasm_bindgen_futures::spawn_local(async move {
        prepared.await;
        if let Some(shared) = shared.upgrade() {
            shared.preparing.store(false, Ordering::SeqCst);
            shared.sink.wake();
        }
    });
}
