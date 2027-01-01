use core::ffi::c_void;
use std::sync::mpsc;

use mln_rpc::api::Service;
use parking_lot::Condvar;

use super::*;
use crate::host::completion::tests::discard_warnings;
use crate::host::map::tests::{create_map, load_style, options, release_map};
use crate::host::rpc::Application;
use crate::host::runtime::tests::{create, release};
use crate::host::types::{
    MLN_RENDER_TARGET_KIND_OFFSCREEN, MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_INVALID_STATE, mln_logical_size,
    mln_offscreen_target, mln_render_target, mln_render_target_data, mln_runtime, mln_wake,
};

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

pub(crate) fn snapshot(map: mln_map) -> Result<RenderSnapshot, mln_status> {
    Application::render_snapshot(map, ()).map_err(|error| error.status())
}

/// Wait for a frame wake between drains until a result arrives.
pub(crate) fn wait_for_result(map: mln_map) -> render::FrameResult {
    loop {
        let seen = frame_wakes();
        let mut results = Application::drain_frame_results(map, ()).unwrap();
        if let Some(result) = results.pop() {
            assert_eq!(results, []);
            return result;
        }
        wait_for_frame_wake(seen);
    }
}

pub(crate) type Pixel = (mln_status, Option<(u32, u32, [u8; 4])>);

pub(crate) fn read_pixels(map: mln_map) -> Result<mln_style::bitmap::PremultipliedImage, mln_status> {
    let (tx, rx) = mpsc::channel();
    let reply = crate::Reply::callback(move |result| {
        let _ = tx.send(result);
    });
    map::resolve(map).unwrap().map.read_texture(reply).unwrap();
    rx.recv().unwrap().map_err(|error| Error::from(error).status())
}

/// The status of a readback, and the size and first pixel that it read.
pub(crate) fn read_pixel(map: mln_map) -> Pixel {
    match read_pixels(map) {
        Ok(image) => (MLN_STATUS_OK, Some((image.size.width, image.size.height, image.data[..4].try_into().unwrap()))),
        Err(status) => (status, None),
    }
}

pub(crate) fn demand(map: mln_map, mode: render::DemandMode, token: u64) -> mln_status {
    Application::demand_frame(map, render::FrameDemand { mode, token })
        .map_or_else(|error| error.status(), |()| MLN_STATUS_OK)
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
    let attached = crate::host::mailbox::client::Client::new();
    // SAFETY: local arguments.
    let status = unsafe {
        let options = attach_options();
        attached.attach(map, &raw const target, 0, &raw const options)
    };
    assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
    assert_eq!(demand(map, render::DemandMode::Force, 1), MLN_STATUS_OK);
    assert_eq!(wait_for_result(map).disposition, render::FrameDisposition::Rendered);
    (runtime, map)
}

fn begin_detach(map: mln_map) -> mpsc::Receiver<Result<(), mln_style::error::Error>> {
    let (tx, rx) = mpsc::channel();
    let reply = crate::Reply::callback(move |result| {
        let _ = tx.send(result);
    });
    map::resolve(map).unwrap().map.detach_target(reply).unwrap();
    rx
}

pub(crate) fn detach_target(map: mln_map) {
    begin_detach(map).recv().unwrap().unwrap();
}

#[test]
fn an_offscreen_target_renders_reads_back_and_detaches() {
    let runtime = create();
    let map = create_map(runtime, &options(1.0));
    let style =
        r#"{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}"#;
    load_style(map, style);

    // Before attaching, the render snapshot is detached with no target.
    let before = snapshot(map).unwrap();
    assert_eq!(before.state, RenderState::Detached);
    assert!(!before.has_target);

    let target = offscreen_target(64, 32);
    let attached = crate::host::mailbox::client::Client::new();
    // SAFETY: local arguments.
    let status = unsafe {
        let options = attach_options();
        attached.attach(map, &raw const target, 0, &raw const options)
    };
    assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
    let attached = snapshot(map).unwrap();
    assert_eq!(attached.state, RenderState::Attached);
    assert_eq!((attached.extent.width, attached.extent.height, attached.failure_status), (64, 32, MLN_STATUS_OK));
    assert!(attached.has_target);
    let capabilities = capabilities(map).unwrap();
    assert!(capabilities.readback);
    assert!(!capabilities.frame_acquisition && !capabilities.presentation);

    assert_eq!(read_pixel(map).0, MLN_STATUS_INVALID_STATE);
    assert_eq!(demand(map, render::DemandMode::IfChanged, STILL_IMAGE_TOKEN), MLN_STATUS_INVALID_ARGUMENT);
    assert_eq!(demand(map, render::DemandMode::IfChanged, PACED_TOKEN), MLN_STATUS_INVALID_ARGUMENT);
    assert_eq!(demand(map, render::DemandMode::Force, 7), MLN_STATUS_OK);
    let result = wait_for_result(map);
    assert_eq!((result.token, result.disposition), (7, render::FrameDisposition::Rendered));
    assert_eq!(
        (result.view.as_ref().unwrap().extent.width, result.view.as_ref().unwrap().extent.scale_factor),
        (64, 1.0)
    );
    let expected_pixel = if cfg!(feature = "layer-background") { [255, 0, 0, 255] } else { [0, 0, 0, 0] };
    assert_eq!(read_pixel(map), (MLN_STATUS_OK, Some((64, 32, expected_pixel))));
    let error = Application::service_driver_work(map, ()).unwrap_err();
    assert_eq!(error.status(), MLN_STATUS_INVALID_STATE);
    assert!(error.message().contains("core worker"));

    detach_target(map);
    assert_eq!(snapshot(map).unwrap().state, RenderState::Detached);
    release_map(map);
    assert_eq!(snapshot(map).unwrap_err(), MLN_STATUS_INVALID_STATE);
    release(runtime);
}

#[test]
fn a_render_command_without_a_completion_logs_its_failure_as_a_warning() {
    let runtime = create();
    let map = create_map(runtime, &options(1.0));
    let host = driver_tests::attach_caller_driven(map);
    host.service_until_attached(map);
    let map_obj = map::resolve(map).unwrap();
    let extent = crate::LogicalExtent::new(mln_style::size::Size::new(48, 48), 1.0);
    // Queue a discarded resize on the caller-driven session, then abandon on
    // this thread so the failure resolves here where `discard_warnings` listens.
    let warnings = discard_warnings(|| {
        map_obj.map.resize(extent, crate::host::completion::discard_reply()).unwrap();
        assert!(map_obj.map.abandon_target().is_ok());
    });
    assert_eq!(
        [format!("discarded command failed status={MLN_STATUS_TARGET_LOST} error=the render session was abandoned")],
        warnings.as_slice()
    );
    drop(map_obj);
    release_map(map);
    release(runtime);
}

#[test]
fn releasing_or_disposing_a_map_detaches_its_attached_target() {
    struct Released(mpsc::Sender<()>);
    impl Drop for Released {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    // Orderly release with an attached target detaches the target cleanly.
    let (runtime, map) = rendered_map();
    release_map(map);
    release(runtime);

    // Disposing a map with an attached target detaches the target in the
    // background and lets its runtime dispose cleanly.
    let (runtime, map) = rendered_map();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let released = Released(done_tx);
    let (tx, rx) = mpsc::channel();
    crate::host::runtime::resolve(runtime)
        .unwrap()
        .runtime
        .set_event_handler(
            move |_| {
                let _keep_alive = &released;
            },
            crate::Reply::callback(move |result| {
                let _ = tx.send(result);
            }),
        )
        .unwrap();
    rx.recv().unwrap().unwrap();
    Application::map_snapshot(map, ()).unwrap();
    crate::host::base::tests::dispose(map);
    assert_eq!(Application::map_snapshot(map, ()).unwrap_err().status(), MLN_STATUS_INVALID_STATE);
    crate::host::base::tests::dispose(runtime);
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
    assert_eq!(kinds.err().unwrap().kind(), ErrorKind::InvalidArgument);
    let queued = mln_wake { callback: None, user_data: core::ptr::null_mut(), release_user_data: None, queue: 5 };
    let wake = check(mln_render_attach_options { frame_wake: queued, ..attach_options() });
    assert_eq!(wake.err().unwrap().kind(), ErrorKind::InvalidArgument);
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
        transform: None,
    };
    let converted = frame_result(&result);
    let fields = (converted.disposition, converted.token, converted.map_update_generation);
    assert_eq!(fields, (render::FrameDisposition::Superseded, 3, 4));
    assert!(converted.view.is_none());
    assert!(converted.transform.is_none());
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
            transform: None,
        };
        assert_eq!(frame_result(&result).token, token, "{origin:?}");
    }
}

#[test]
fn an_abandon_that_keeps_graphics_keeps_a_rendered_maps_graphics() {
    let (runtime, map) = rendered_map();
    let mode = render::AbandonMode::KeepGraphics;
    assert_eq!(Application::abandon_target(map, mode).unwrap(), 2);
    assert_eq!(Application::abandon_target(map, mode).unwrap_err().status(), MLN_STATUS_INVALID_STATE);
    release_map(map);
    release(runtime);
}

mod driver_tests {
    use core::ffi::c_void;

    use mln_style::size::Size;
    use parking_lot::Condvar;

    use super::super::*;
    use super::{
        attach_options, begin_detach, demand, detach_target, offscreen_target, sized, snapshot, wait_for_result,
    };
    use crate::host::map::tests::{create_map, options, release_map};
    use crate::host::runtime::tests::{create, release};
    use crate::host::types::{MLN_STATUS_INVALID_STATE, MLN_STATUS_UNSUPPORTED, MLN_STATUS_WRONG_THREAD, mln_wake};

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
    pub(super) struct Host {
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
        pub(super) fn service_until_attached(&self, map: mln_map) {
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
        service_driver_work(map).map_or_else(|error| error.status(), |()| MLN_STATUS_OK)
    }

    /// The status and message of a service of `map` on another thread.
    fn service_elsewhere(map: mln_map) -> (mln_status, String) {
        std::thread::spawn(move || {
            service_driver_work(map)
                .map_or_else(|error| (error.status(), error.message().to_owned()), |()| (MLN_STATUS_OK, String::new()))
        })
        .join()
        .unwrap()
    }

    /// Attaches a caller-driven offscreen target to `map`, and returns its
    /// host, which hears its driver-work wake and its attach's completion. The
    /// C API drives an offscreen target on a core worker only, so this
    /// attaches it as `attach_target` does past that check.
    pub(super) fn attach_caller_driven(map: mln_map) -> &'static Host {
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
        let request = unsafe { super::super::attach_options(&raw const options) }.unwrap();
        let target = RenderTarget::Offscreen { size: Size::new(16, 16), device: None };
        attach(
            map,
            &map::resolve(map).unwrap(),
            target,
            request,
            crate::Reply::callback(move |_| host.tell(|told| told.attached = true)),
        )
        .unwrap();
        host
    }

    #[test]
    fn a_caller_driven_target_runs_on_the_thread_that_services_it() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let host = attach_caller_driven(map);
        assert_eq!(snapshot(map).unwrap().state, RenderState::Attaching);
        host.wait_until(|told| told.wakes > 0);
        assert_eq!(host.wakes(), 1);
        host.service_until_attached(map);
        assert_eq!(snapshot(map).unwrap().state, RenderState::Attached);
        let capabilities = capabilities(map).unwrap();
        assert_eq!(capabilities.driver, render::GraphicsDriver::CallerThread);

        assert_eq!(demand(map, render::DemandMode::Force, 1), MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_OK);
        assert_eq!(wait_for_result(map).disposition, render::FrameDisposition::Rendered);

        // Another thread can't take the work over, before or after a release.
        let (status, text) = service_elsewhere(map);
        assert_eq!(status, MLN_STATUS_WRONG_THREAD);
        assert!(text.contains("first serviced"), "{text}");

        // The release detaches the target at its next service, which still
        // takes the released map handle, until the release completes.
        let (tx, released) = std::sync::mpsc::channel();
        map::release(map, move |result| {
            let _ = tx.send(result);
        })
        .unwrap();
        assert_eq!(service_elsewhere(map).0, MLN_STATUS_WRONG_THREAD);
        assert_eq!(service(map), MLN_STATUS_OK);
        released.recv().unwrap().unwrap();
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
        let detached = begin_detach(map);
        assert_eq!(service(map), MLN_STATUS_OK);
        detached.recv().unwrap().unwrap();
        assert_eq!(service(map), MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_OK);
        crate::host::base::tests::dispose(map);
        assert_eq!(service(map), MLN_STATUS_INVALID_STATE);
        release(runtime);
    }

    #[test]
    fn a_caller_driven_target_ended_before_its_first_service_reports_ended_state() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let _host = attach_caller_driven(map);
        detach_target(map);
        assert_eq!(service(map), MLN_STATUS_OK);

        let _host = attach_caller_driven(map);
        map::resolve(map).unwrap().map.abandon_target().unwrap();
        assert_eq!(service(map), MLN_STATUS_TARGET_LOST);

        release_map(map);
        release(runtime);
    }

    #[test]
    fn an_abandon_reports_the_graphics_objects_that_a_caller_driven_target_keeps() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let host = attach_caller_driven(map);
        host.service_until_attached(map);
        assert_eq!(demand(map, render::DemandMode::Force, 1), MLN_STATUS_OK);
        assert_eq!(service(map), MLN_STATUS_OK);
        wait_for_result(map);

        // Off the servicing thread, the target keeps its renderer and its
        // target until the process exits.
        let kept = std::thread::spawn(move || map::resolve(map).unwrap().map.abandon_target().unwrap()).join().unwrap();
        assert_eq!(kept, 2);
        // The next service lets go of the target, and each reports the lost
        // target until the map is released or re-attached.
        assert_eq!(service(map), MLN_STATUS_TARGET_LOST);
        assert_eq!(service(map), MLN_STATUS_TARGET_LOST);
        crate::host::base::tests::dispose(map);
        release(runtime);
    }

    #[test]
    fn an_offscreen_target_refuses_the_callers_thread() {
        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let target = offscreen_target(16, 16);
        let options =
            mln_render_attach_options { driver: MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD, ..attach_options() };
        let attached = crate::host::mailbox::client::Client::new();
        // SAFETY: local arguments.
        let status = unsafe { attached.attach(map, &raw const target, 0, &raw const options) };
        assert_eq!(status, MLN_STATUS_UNSUPPORTED);
        attached.unused();
        release_map(map);
        release(runtime);
    }

    #[test]
    fn releasing_a_map_retires_its_wakes_before_the_release_callback_runs() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc;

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

        let runtime = create();
        let map = create_map(runtime, &options(1.0));
        let (tx, rx) = mpsc::channel();
        let probe = Arc::new(Probe { released_wakes: AtomicUsize::new(0), observed: tx });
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
        let attached = crate::host::mailbox::client::Client::new();
        // SAFETY: local arguments.
        assert_eq!(unsafe { attached.attach(map, &raw const target, 0, &raw const opts) }, MLN_STATUS_OK);
        assert_eq!(attached.status(), MLN_STATUS_OK);

        let observed = Arc::clone(&probe);
        map::release(map, move |result| {
            let _ = observed.observed.send(result.map_or(0, |()| observed.released_wakes.load(Ordering::SeqCst)));
        })
        .unwrap();
        assert_eq!(rx.recv().unwrap(), 3, "all three wakes must release before the release callback runs");
        drop(probe);
        release(runtime);
    }

    #[test]
    fn releasing_a_caller_driven_map_retires_its_wakes_before_the_release_callback_runs() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc;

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
        let request = unsafe { super::super::attach_options(&raw const opts) }.unwrap();
        let target = RenderTarget::Offscreen { size: Size::new(16, 16), device: None };
        attach(
            map,
            &map::resolve(map).unwrap(),
            target,
            request,
            crate::Reply::callback(move |_| probe.host.tell(|told| told.attached = true)),
        )
        .unwrap();
        probe.host.service_until_attached(map);

        let observed = probe;
        map::release(map, move |result| {
            let _ = observed.observed.send(result.map_or(0, |()| observed.released_wakes.load(Ordering::SeqCst)));
        })
        .unwrap();
        assert_eq!(service(map), MLN_STATUS_OK);
        assert_eq!(rx.recv().unwrap(), 3, "all three wakes must release before the release callback runs");
        release(runtime);
    }

    #[test]
    fn non_binary_scale_factor_preserves_f64_precision_across_snapshots_and_frames() {
        use mln_rpc::api::Service;

        use crate::host::gpu_device::mln_gpu_device_create;
        use crate::host::rpc::Application;
        use crate::host::types::{
            MLN_RENDER_TARGET_KIND_EXPORTED_RING, mln_dma_buf_format, mln_exported_ring_target, mln_gpu_device_options,
            mln_logical_size, mln_render_target, mln_render_target_data,
        };

        let scale = 1.1_f64;
        assert_ne!(scale, f64::from(scale as f32));

        let runtime = create();
        let map = create_map(runtime, &options(scale));

        let map_snap = Application::map_snapshot(map, ()).unwrap().decode().unwrap();
        assert_eq!(map_snap.view.extent.scale_factor, scale);

        // Attach an exported ring when the default GPU supports one (covers
        // `acquired_frame_info` too), falling back to offscreen.
        let device_options = sized::<mln_gpu_device_options>();
        let mut device = 0;
        let mut exported = false;
        let mut export_kinds = 0;
        // SAFETY: local arguments.
        if unsafe { mln_gpu_device_create(&raw const device_options, &raw mut device, NO_DIAGNOSTIC) } == MLN_STATUS_OK
        {
            let caps = crate::host::gpu_device::capabilities(device).unwrap();
            if caps.export_kinds != 0 {
                exported = true;
                export_kinds = caps.export_kinds;
            } else {
                crate::host::base::tests::dispose(device);
                device = 0;
            }
        }
        let dma_buf_formats = [mln_dma_buf_format { fourcc: u32::from_le_bytes(*b"AB24"), modifier: 0 }];
        let target = if exported {
            mln_render_target {
                kind: MLN_RENDER_TARGET_KIND_EXPORTED_RING,
                data: mln_render_target_data {
                    exported_ring: mln_exported_ring_target {
                        logical_size: mln_logical_size { width: 16, height: 16 },
                        texture_count: 2,
                        export_kinds,
                        dma_buf_formats: dma_buf_formats.as_ptr(),
                        dma_buf_format_count: dma_buf_formats.len(),
                        android_hardware_buffer_usage: 0,
                    },
                },
                ..sized()
            }
        } else {
            offscreen_target(16, 16)
        };
        let (attached, attach_opts) = (crate::host::mailbox::client::Client::new(), attach_options());
        // SAFETY: local arguments.
        let status = unsafe { attached.attach(map, &raw const target, device, &raw const attach_opts) };
        if device != 0 {
            crate::host::base::tests::dispose(device);
        }
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));

        let render_snap = snapshot(map).unwrap();
        assert_eq!(render_snap.extent.scale_factor, scale);

        assert_eq!(demand(map, render::DemandMode::Force, 1), MLN_STATUS_OK);
        let result = wait_for_result(map);
        assert_eq!(result.disposition, render::FrameDisposition::Rendered);
        assert_eq!(result.view.as_ref().unwrap().extent.scale_factor, scale);

        if exported {
            let lease = Application::acquire_frame(map, ()).unwrap().unwrap();
            let frame = lease.handle.0;
            assert_ne!(frame, crate::host::handles::NULL);
            assert_eq!(lease.frame_generation, result.frame_generation);
            let info = Application::acquired_frame_info(frame, ()).unwrap();
            assert_eq!(lease.info, Some(info));
            assert_eq!(info.scale_factor, scale);
            let frame_res = Application::acquired_frame_result(frame, ()).unwrap();
            assert_eq!(frame_res, result);
            crate::host::base::tests::dispose(frame);
        }
        release_map(map);
        release(runtime);
    }
}
