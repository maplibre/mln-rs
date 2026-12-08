use std::any::Any;
use std::sync::Arc;

use mln_engine::exec::event_queue::Waker;
use mln_engine::target::{RendererFactory, TargetAttachment, TargetPlan, physical_size};
use mln_engine::{RendererEvent, RendererEvents};
use mln_style::error::Error;

use super::{CoreSession, RendererReporting, Worker};
use crate::render::session::SessionShared;
#[cfg(has_wasm_webgpu)]
use crate::render::target::Device;
use crate::render::target::SentSurface;
use crate::runtime::{Outbox, RuntimeCore};

/// What a session's thread needs to build its [`TargetAttachment`].
pub(crate) struct Init {
    pub(crate) plan: TargetPlan<SentSurface>,
    pub(crate) scale_factor: f64,
    pub(crate) factory: RendererFactory,
    pub(crate) tile_cache_enabled: bool,
    /// Why the session's device couldn't be made before the build: in the
    /// browser, whose WebGPU makes devices asynchronously.
    pub(crate) failure: Option<Error>,
}

impl Init {
    /// Builds the thread-local [`TargetAttachment`] on the rendering thread.
    pub(super) fn build(self, reporting: &RendererReporting) -> Result<TargetAttachment, Error> {
        let Init { plan, scale_factor, factory, tile_cache_enabled, failure } = self;
        if let Some(failure) = failure {
            return Err(failure);
        }
        let physical = physical_size(plan.size(), scale_factor)?;
        let local = plan.try_map_surface(SentSurface::receive)?.build(physical, None)?;
        let (waker, event_queue) = reporting.waker_and_queue();
        Ok(TargetAttachment::new(local, factory, scale_factor as f32, tile_cache_enabled, &waker, event_queue))
    }
}

/// In the browser, whether `shared`'s pending [`Init`] needs an async WebGPU
/// device before building.
#[cfg(target_family = "wasm")]
pub(crate) fn needs_web_gpu_device(shared: &Arc<SessionShared>) -> bool {
    shared
        .state
        .lock()
        .init
        .as_ref()
        .and_then(|init| init.downcast_ref::<Init>())
        .is_some_and(|init| init.plan.needs_web_gpu_device(SentSurface::presents_with_web_gpu))
}

/// In the browser, makes the device that the session's build needs, if
/// any: the browser's WebGPU makes one asynchronously. The future resolves
/// once it is in the session's [`Init`], or its failure is.
#[cfg(target_family = "wasm")]
pub(crate) fn prepare(shared: &Arc<SessionShared>) -> impl Future<Output = ()> + 'static {
    let needs_device = needs_web_gpu_device(shared);
    let shared = Arc::clone(shared);
    async move {
        if !needs_device {
            return;
        }
        #[cfg(feature = "webgpu")]
        let made = Device::request_web_gpu().await;
        #[cfg(not(feature = "webgpu"))]
        let made: Result<mln_engine::target::Device, Error> = Err(Error::unsupported("this build has no WebGPU"));
        let mut state = shared.state.lock();
        if let Some(init) = state.init.as_mut().and_then(|init| init.downcast_mut::<Init>()) {
            match made {
                #[cfg(feature = "webgpu")]
                Ok(device) => init.plan.set_web_gpu_device(device),
                #[cfg(not(feature = "webgpu"))]
                Ok(_) => {}
                Err(error) => init.failure = Some(error),
            }
        }
    }
}

/// Builds a caller-driven session's renderer into `slot`, on the host's
/// graphics thread, before any other work.
pub(crate) fn build_caller(shared: &Arc<SessionShared>, slot: &mut Option<Worker>) {
    let Some(Ok(init)) = shared.state.lock().init.take().map(<Box<dyn Any + Send>>::downcast::<Init>) else {
        return;
    };
    let _call = shared.enter_call();
    let mut outbox = Outbox::default();
    let gate = shared.gate.lock();
    let worker = Worker::new(Arc::clone(shared), *init, &mut outbox);
    *slot = Some(worker);
    drop(gate);
    shared.wait_for_senders();
    outbox.deliver();
}

/// Builds a core-worker session's renderer directly into `core.core_sessions`
/// on the runtime's thread, pushing any build-failure delivery onto
/// `runtime_outbox` so it runs with the session's `in_call` flag and after
/// senders release `sending`.
pub(crate) fn build_core(core: &mut RuntimeCore, shared: &Arc<SessionShared>, runtime_outbox: &mut Outbox) {
    let Some(Ok(init)) = shared.state.lock().init.take().map(<Box<dyn Any + Send>>::downcast::<Init>) else {
        return;
    };
    let mut session_outbox = Outbox::default();
    let worker = {
        let _gate = shared.gate.lock();
        Worker::new(Arc::clone(shared), *init, &mut session_outbox)
    };
    core.core_sessions.insert(shared.id, CoreSession::Active(Box::new(worker)));
    let shared = Arc::clone(shared);
    runtime_outbox.push(move || {
        let _call = shared.enter_call();
        shared.wait_for_senders();
        session_outbox.deliver();
    });
}

/// The renderer's waker for queued reporting: it asks the map for an update
/// through `events`, the queue the renderer reports to.
pub(super) fn invalidate(events: &RendererEvents) -> Waker {
    let events = events.clone();
    Arc::new(move || events.push(RendererEvent::Invalidate))
}
