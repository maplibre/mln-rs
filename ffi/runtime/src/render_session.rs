//! Render sessions ([`crate::api::render_session`]): their attaches and
//! replacement targets, the pacer of the display that a session's options
//! name, and the driver work that a host's thread services.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use mln_runtime::frame_pacer::{FramePacer, Limit};
use mln_runtime::{AttachOptions, BackendType, Device, Driver, DriverWork, RenderSessionState, ServiceOutcome};
use mln_style::error::{Error, ErrorKind};
use mln_style::hash::HashMap;

use crate::api::gpu_device::GpuDevice;
use crate::api::map::{LogicalExtent, Map};
use crate::api::render_session::{FramePacingOptions, RenderSession, RenderSessionAttachOptions, SessionWakes};
use crate::api::render_target::{D3d12CompositionKind, GpuSync, RenderDriverKind, RenderTarget};
use crate::render_target::{Realized, realize, window_kind};
use crate::vocab::{Completion, Started};

/// A pacer of the display that `options` names, at its frame rate limit.
pub(crate) fn frame_pacer(options: FramePacingOptions) -> Result<Arc<FramePacer>, Error> {
    let limit = match options.maximum_frames_per_second {
        Some(frames_per_second) => Some(Limit::new(frames_per_second).ok_or_else(|| {
            Error::invalid_argument("the frame pacing's maximum_frames_per_second must be greater than zero")
        })?),
        None => None,
    };
    let Some(view) = options.view else {
        return FramePacer::new(limit);
    };
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos"))]
    {
        // SAFETY: the adapter vouches that the pointer is the host's NSView
        // or UIView, as the option's docs say.
        unsafe { FramePacer::for_view(view.as_non_null(), limit) }
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "tvos")))]
    {
        let _ = view;
        Err(Error::unsupported("the frame pacing's view needs macOS, iOS or tvOS"))
    }
}

// MARK: - Attach

/// Attaches a session that renders `map` into `target` on `device`, as
/// [`Map::attach`] says.
pub(crate) fn attach(
    map: &Map,
    target: RenderTarget,
    device: Option<&GpuDevice>,
    options: RenderSessionAttachOptions,
) -> Result<Started<RenderSession>, Error> {
    let RenderSessionAttachOptions {
        driver,
        producer_sync_kinds,
        frame_wake,
        redraw_wake,
        driver_work_wake,
        keep_depth,
    } = options;
    target.validate()?;
    let size = target.logical_size();
    let scale_factor = map.inner().scale_factor();
    crate::render_target::physical_size(LogicalExtent { width: size.width, height: size.height, scale_factor })?;
    if keep_depth && !matches!(target, RenderTarget::ExportedRing(_)) {
        return Err(Error::unsupported("only an exported ring keeps depth for the host"));
    }
    check_driver(&target, driver)?;
    let device = device.map(|device| device.inner().clone());
    check_device(&target, device.as_ref())?;
    let target = match realize(target)? {
        Realized::Offscreen => mln_runtime::RenderTarget::Offscreen { size, device },
        Realized::Window(surface)
        | Realized::HostSurface(surface)
        | Realized::Canvas(surface)
        | Realized::Composition(surface) => mln_runtime::RenderTarget::Surface { size, surface, device },
        Realized::Borrowed(ring) => {
            let Some(device) = device else {
                return Err(no_ring_device());
            };
            if !ring.takes_depth_on(&device) {
                return Err(Error::unsupported("the device draws no depth into textures of the ring's depth format"));
            }
            mln_runtime::RenderTarget::Borrowed { size, ring, device }
        }
        Realized::Exported(mut ring) => {
            ring.keep_depth = keep_depth;
            mln_runtime::RenderTarget::Exported { size, ring, device }
        }
    };
    let attach = AttachOptions {
        driver: match driver {
            RenderDriverKind::CoreWorker => Driver::CoreWorker,
            RenderDriverKind::CallerGraphicsThread => Driver::CallerThread,
        },
        frame_wake: frame_wake.runtime(),
        redraw_wake: redraw_wake.runtime(),
        driver_work_wake: driver_work_wake.runtime(),
        producer_sync_kinds: producer_sync_kinds.into(),
    };
    let (session, ready) = map.inner().attach(target, attach)?;
    // The runtime keeps the wakes until the session's teardown retires them,
    // before the release completes, so the session holds them weakly.
    let wakes = SessionWakes {
        frame: frame_wake.downgrade(),
        redraw: redraw_wake.downgrade(),
        driver_work: driver_work_wake.downgrade(),
    };
    Ok(Started { object: RenderSession::new(session, map.clone(), wakes), ready })
}

/// Checks that `driver` runs a session of `target`'s kind.
fn check_driver(target: &RenderTarget, driver: RenderDriverKind) -> Result<(), Error> {
    let core_worker = |message: &'static str| {
        if driver == RenderDriverKind::CoreWorker { Ok(()) } else { Err(Error::unsupported(message)) }
    };
    match target {
        RenderTarget::Offscreen(_) => core_worker("an offscreen session renders on a core worker"),
        // A layer is the host's to present to from its own thread, and a
        // window the library's.
        RenderTarget::Win32Window(_)
        | RenderTarget::XlibWindow(_)
        | RenderTarget::WaylandSurface(_)
        | RenderTarget::AndroidWindow(_)
        | RenderTarget::OhosWindow(_) => core_worker("a window session renders on a core worker"),
        RenderTarget::ExportedRing(_) => {
            core_worker("an exported ring renders on a library thread, which owns its images")
        }
        RenderTarget::D3d12Composition(target) if target.kind == D3d12CompositionKind::SwapChainPanel => {
            if driver == RenderDriverKind::CallerGraphicsThread {
                Ok(())
            } else {
                Err(Error::unsupported(
                    "a SwapChainPanel takes its swap chain on its UI thread, which drives the session",
                ))
            }
        }
        RenderTarget::D3d12Composition(_) => {
            core_worker("a DirectComposition visual's session renders on a core worker")
        }
        _ => Ok(()),
    }
}

/// Checks that `device`, or the device that a session makes without one,
/// presents to `target`.
fn check_device(target: &RenderTarget, device: Option<&Device>) -> Result<(), Error> {
    if let Some(kind) = window_kind(target) {
        let presents = device.map_or(kind.presents_without_device(), |device| device.presents_to(kind));
        if !presents {
            return Err(Error::unsupported(format!("the device presents to no {kind:?} surface")));
        }
    }
    let host_backend = match target {
        RenderTarget::VulkanSurface(_) => Some(BackendType::Vulkan),
        RenderTarget::OpenGlSurface(_) => Some(BackendType::OpenGL),
        _ => None,
    };
    if let Some(backend) = host_backend
        && !device.is_some_and(|device| device.presents_to_host_surfaces() && device.backend() == backend)
    {
        return Err(Error::unsupported("only a device of the surface's instance or share group presents to it"));
    }
    if let RenderTarget::D3d12Composition(_) = target
        && device.is_some_and(|device| device.backend() != BackendType::D3D12)
    {
        return Err(Error::unsupported("a composition swap chain presents on a D3D12 device"));
    }
    // The ring takes its textures only once a device can render to them.
    let borrowed = matches!(
        target,
        RenderTarget::MetalBorrowedTextures(_)
            | RenderTarget::VulkanBorrowedTextures(_)
            | RenderTarget::OpenGlBorrowedTextures(_)
            | RenderTarget::WebGpuBorrowedTextures(_)
            | RenderTarget::D3d12BorrowedTextures(_)
            | RenderTarget::WebGlBorrowedTextures(_)
    );
    if borrowed && device.is_none() {
        return Err(no_ring_device());
    }
    Ok(())
}

fn no_ring_device() -> Error {
    Error::unsupported("a borrowed ring renders on the device of its textures")
}

/// Gives `session` the window, surface, or ring `target`, as
/// [`RenderSession::set_target`] says.
pub(crate) fn set_target(session: &RenderSession, target: RenderTarget) -> Result<Completion<Option<GpuSync>>, Error> {
    target.validate()?;
    let size = target.logical_size();
    if let RenderTarget::Offscreen(_) = target {
        return Err(Error::unsupported("an offscreen target replaces no window"));
    }
    let scale_factor = session.inner().snapshot()?.extent.scale_factor;
    crate::render_target::physical_size(LogicalExtent { width: size.width, height: size.height, scale_factor })?;
    if let Some(kind) = window_kind(&target).filter(|kind| !kind.presents_with_any()) {
        return Err(Error::unsupported(format!("this build presents to no {kind:?} surface")));
    }
    let surface = match realize(target)? {
        Realized::Borrowed(ring) => {
            let replaced = session.inner().set_ring(size, ring)?;
            return Ok(replaced.map(|(_, sync)| Some(GpuSync::from(sync))));
        }
        Realized::Window(surface)
        | Realized::HostSurface(surface)
        | Realized::Canvas(surface)
        | Realized::Composition(surface) => surface,
        Realized::Exported(ring) => return Ok(session.inner().set_exported(size, &ring)?.map(|_| None)),
        Realized::Offscreen => return Err(Error::unsupported("an offscreen target replaces no window")),
    };
    Ok(session.inner().set_surface(size, surface)?.map(|_| None))
}

// MARK: - Driver work

thread_local! {
    /// The driver work of the caller-driven sessions that this thread
    /// services, by session, from its first service of each until the work
    /// finishes.
    static DRIVERS: Drivers = Drivers::default();
}

/// A thread's driver work, which stays on the thread: the sessions'
/// renderers and graphics objects live there. A thread that ends with work
/// it didn't finish leaks it, with the graphics objects, since freeing them
/// needs the thread's other locals, which may be gone by then.
#[derive(Default)]
#[expect(clippy::disallowed_types, reason = "thread-local !Send driver work map")]
struct Drivers(std::cell::RefCell<HashMap<u64, Rc<DriverWork>>>);

impl Drop for Drivers {
    fn drop(&mut self) {
        for (_, work) in self.0.get_mut().drain() {
            std::mem::forget(work);
        }
    }
}

/// Runs `session`'s ready driver work on this thread, as
/// [`RenderSession::service_driver_work`] says: the first service takes the
/// session's driver work, and the thread keeps it until it finishes.
pub(crate) fn service(session: &RenderSession) -> Result<(), Error> {
    match serviced(session)? {
        ServiceOutcome::Ran => Ok(()),
        ServiceOutcome::Ended => ended_service(session),
    }
}

fn serviced(session: &RenderSession) -> Result<ServiceOutcome, Error> {
    let id = session.id();
    let taken = DRIVERS.with(|drivers| drivers.0.borrow().get(&id).cloned());
    let work = if let Some(work) = taken {
        work
    } else {
        if session.inner().capabilities()?.driver == Driver::CoreWorker {
            return Err(Error::invalid_state("render session is driven by its own core worker"));
        }
        if session.driver_work_ended().load(Ordering::Acquire) {
            return Ok(ServiceOutcome::Ended);
        }
        let work = Rc::new(session.inner().take_driver_work()?);
        DRIVERS.with(|drivers| drivers.0.borrow_mut().insert(id, Rc::clone(&work)));
        work
    };
    // The service may run the host's callbacks, which may service sessions
    // of this thread: nothing here is borrowed meanwhile.
    let serviced = session.wakes().driver_work.answer(|| work.service());
    if work.is_finished() {
        session.driver_work_ended().store(true, Ordering::Release);
        DRIVERS.with(|drivers| drivers.0.borrow_mut().remove(&id));
    }
    serviced
}

/// What a service of `session` reports once its driver work ended: nothing
/// to do for a detached session, and a lost target for an abandoned one.
fn ended_service(session: &RenderSession) -> Result<(), Error> {
    match session.inner().snapshot().map(|snapshot| snapshot.state) {
        Ok(RenderSessionState::Detached) => Ok(()),
        Ok(RenderSessionState::Abandoned) => Err(Error::new(ErrorKind::TargetLost, "the render session was abandoned")),
        _ => Err(Error::invalid_state("the render session ended")),
    }
}

#[cfg(test)]
mod tests {
    use mln_runtime::{DemandMode, FrameDemand, FrameDisposition};
    use mln_style::size::Size;
    use parking_lot::{Condvar, Mutex};

    use super::*;
    use crate::api::map::MapOptions;
    use crate::api::runtime::{Runtime, RuntimeOptions};
    use crate::vocab::Wake;

    /// What a caller-driven session told its host: how many times its
    /// driver-work wake ran, and which of its completions completed.
    #[derive(Default)]
    struct Told {
        wakes: usize,
        completed: Vec<&'static str>,
    }

    /// The host of a caller-driven session, which hears what it's told.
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

        fn completed(&self, what: &str) -> bool {
            self.told.lock().completed.contains(&what)
        }

        /// Hears when `completion` completes, as `what`.
        fn hear(self: &Arc<Self>, what: &'static str, completion: Completion<()>) {
            let host = Arc::clone(self);
            completion.on_complete(move |_| host.tell(|told| told.completed.push(what)));
        }

        /// Services `session` whenever its wake asks to, until `done` holds.
        fn service_until(&self, session: &RenderSession, mut done: impl FnMut(&Self) -> bool) {
            loop {
                let seen = self.told.lock().wakes;
                service(session).unwrap();
                if done(self) {
                    return;
                }
                let mut told = self.told.lock();
                while told.wakes == seen {
                    self.changed.wait(&mut told);
                }
            }
        }
    }

    /// A map, and a caller-driven offscreen session of it and its host.
    /// The surface drives an offscreen session on a core worker only, so
    /// this attaches it through the runtime.
    fn caller_driven() -> (Runtime, Map, RenderSession, Arc<Host>) {
        let runtime = Runtime::create(RuntimeOptions::default()).unwrap();
        let extent = LogicalExtent { width: 16, height: 16, scale_factor: 1.0 };
        let created = runtime.create_map(MapOptions { initial_extent: extent, ..Default::default() }).unwrap();
        created.ready.wait().unwrap();
        let map = created.object;
        let host = Arc::new(Host::default());
        let woken = Arc::clone(&host);
        let options = AttachOptions {
            driver: Driver::CallerThread,
            driver_work_wake: Some(Arc::new(move || woken.tell(|told| told.wakes += 1))),
            ..AttachOptions::default()
        };
        let target = mln_runtime::RenderTarget::Offscreen { size: Size::new(16, 16), device: None };
        let (session, attached) = map.inner().attach(target, options).unwrap();
        let session = RenderSession::new(session, map.clone(), SessionWakes::default());
        host.hear("attach", attached);
        host.service_until(&session, |host| host.completed("attach"));
        (runtime, map, session, host)
    }

    fn end(runtime: &Runtime, map: &Map) {
        map.release().unwrap().wait().unwrap();
        runtime.release().unwrap().wait().unwrap();
    }

    /// Renders a forced frame of `session`, serviced on this thread.
    fn render(session: &RenderSession, host: &Host) -> FrameDisposition {
        session.inner().demand_frame(FrameDemand::new(DemandMode::Force, 1)).unwrap();
        let mut results = Vec::new();
        host.service_until(session, |_| {
            results = session.inner().drain_frame_results().unwrap();
            !results.is_empty()
        });
        results[0].disposition
    }

    /// The kind of error of a service of `session` on another thread.
    fn service_elsewhere(session: &RenderSession) -> Option<ErrorKind> {
        let session = session.clone();
        std::thread::spawn(move || service(&session).err().map(|error| error.kind)).join().unwrap()
    }

    #[test]
    fn a_caller_driven_session_renders_on_the_thread_that_services_it_until_its_release_completes() {
        let (runtime, map, session, host) = caller_driven();
        assert_eq!(session.inner().capabilities().unwrap().driver, Driver::CallerThread);
        assert_eq!(render(&session, &host), FrameDisposition::Rendered);
        // Another thread can't take the work over.
        assert_eq!(service_elsewhere(&session), Some(ErrorKind::InvalidState));

        // The release detaches the session at its next service, after which
        // the session has no work.
        host.hear("release", session.release().unwrap());
        host.service_until(&session, |host| host.completed("release"));
        assert_eq!(service(&session).unwrap_err().kind, ErrorKind::InvalidState);
        drop(session);
        end(&runtime, &map);
    }

    /// The release of a caller-driven session lets go of its host's wakes
    /// before it completes.
    #[test]
    fn a_caller_driven_sessions_release_retires_its_wakes_before_it_completes() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        /// Counts its drops, as a host counts its released wakes.
        struct Counted(Arc<AtomicUsize>);
        impl Drop for Counted {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }

        let runtime = Runtime::create(RuntimeOptions::default()).unwrap();
        let extent = LogicalExtent { width: 16, height: 16, scale_factor: 1.0 };
        let created = runtime.create_map(MapOptions { initial_extent: extent, ..Default::default() }).unwrap();
        created.ready.wait().unwrap();
        let map = created.object;
        let host = Arc::new(Host::default());
        let released = Arc::new(AtomicUsize::new(0));
        let counted = || Counted(Arc::clone(&released));
        let (frame_held, redraw_held, driver_held) = (counted(), counted(), counted());
        let frame = Wake::new(move || {
            let _ = &frame_held;
        });
        let redraw = Wake::new(move || {
            let _ = &redraw_held;
        });
        let woken = Arc::clone(&host);
        let driver_work = Wake::new(move || {
            let _ = &driver_held;
            woken.tell(|told| told.wakes += 1);
        });
        let options = AttachOptions {
            driver: Driver::CallerThread,
            frame_wake: frame.runtime(),
            redraw_wake: redraw.runtime(),
            driver_work_wake: driver_work.runtime(),
            ..AttachOptions::default()
        };
        let wakes =
            SessionWakes { frame: frame.downgrade(), redraw: redraw.downgrade(), driver_work: driver_work.downgrade() };
        // Only the runtime holds the wakes now.
        drop((frame, redraw, driver_work));
        let target = mln_runtime::RenderTarget::Offscreen { size: Size::new(16, 16), device: None };
        let (session, attached) = map.inner().attach(target, options).unwrap();
        let session = RenderSession::new(session, map.clone(), wakes);
        host.hear("attach", attached);
        host.service_until(&session, |host| host.completed("attach"));

        let at_release = Arc::new(Mutex::new(None));
        let (seen, counter, told) = (Arc::clone(&at_release), Arc::clone(&released), Arc::clone(&host));
        session.release().unwrap().on_complete(move |_| {
            *seen.lock() = Some(counter.load(Ordering::SeqCst));
            told.tell(|told| told.completed.push("release"));
        });
        host.service_until(&session, |host| host.completed("release"));
        assert_eq!(*at_release.lock(), Some(3), "every wake goes before the release completes");
        drop(session);
        end(&runtime, &map);
    }

    #[test]
    fn a_disposed_caller_driven_session_ends_in_the_service_that_detaches_it() {
        let (runtime, map, session, host) = caller_driven();
        host.hear("dispose", session.dispose().unwrap());
        assert!(!host.completed("dispose"));
        host.service_until(&session, |host| host.completed("dispose"));
        // A second dispose has the teardown's end at once.
        host.hear("again", session.dispose().unwrap());
        assert!(host.completed("again"));
        drop(session);
        end(&runtime, &map);
    }

    #[test]
    fn a_detached_caller_driven_session_has_no_work_to_service() {
        let (runtime, map, session, host) = caller_driven();
        host.hear("detach", session.detach().unwrap());
        host.service_until(&session, |host| host.completed("detach"));
        service(&session).unwrap();
        service(&session).unwrap();
        session.dispose().unwrap().wait().unwrap();
        drop(session);
        end(&runtime, &map);
    }

    #[test]
    fn an_abandoned_caller_driven_session_keeps_its_graphics_objects_and_reports_its_lost_target() {
        let (runtime, map, session, host) = caller_driven();
        assert_eq!(render(&session, &host), FrameDisposition::Rendered);
        // Off the servicing thread, the session keeps its renderer and its
        // target until the process exits.
        let abandoning = session.clone();
        let abandoned = std::thread::spawn(move || abandoning.abandon()).join().unwrap().unwrap();
        assert_eq!(abandoned, crate::api::render_session::RenderAbandonResult::kept(2));
        // The next service lets go of the session, and each reports the lost
        // target.
        assert_eq!(service(&session).unwrap_err().kind, ErrorKind::TargetLost);
        assert_eq!(service(&session).unwrap_err().kind, ErrorKind::TargetLost);
        session.dispose().unwrap().wait().unwrap();
        drop(session);
        end(&runtime, &map);
    }
}
