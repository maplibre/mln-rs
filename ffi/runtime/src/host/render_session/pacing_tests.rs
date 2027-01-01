//! The pacing command follows display refreshes and stops on request.

use core::ffi::c_void;
use std::sync::{OnceLock, mpsc};
use std::time::Duration;

use mln_rpc::api::render::FramePacing;

use super::tests::{attach_options, demand, frame_wakes, offscreen_target, rendered_map, wait_for_frame_wake};
use super::*;
use crate::frame_pacer::{VsyncSource, Vsyncs};
use crate::host::map::tests::{create_map, load_style, options, release_map};
use crate::host::runtime::tests::{create as create_runtime, release as release_runtime};
use crate::host::types::{MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_INVALID_STATE, MLN_STATUS_UNSUPPORTED, mln_runtime};

const NO_DIAGNOSTIC: *mut mln_diagnostic = core::ptr::null_mut();

fn pace(map: mln_map, pacing: FramePacing) -> mln_status {
    set_pacing(map, pacing).map_or_else(|error| error.status(), |()| MLN_STATUS_OK)
}

fn barrier(map: mln_map) {
    let (tx, rx) = mpsc::channel();
    let reply = crate::Reply::callback(move |result| {
        let _ = tx.send(result);
    });
    map::resolve(map).unwrap().map.render_barrier(reply).unwrap();
    rx.recv().unwrap().unwrap();
}

/// The frame results that wait.
fn drain(map: mln_map) -> Vec<render::FrameResult> {
    drain_frame_results(map).unwrap()
}

/// A map that rendered, with what it had to draw answered, and no frame result
/// waiting.
fn settled_map() -> (mln_runtime, mln_map) {
    let (runtime, map) = rendered_map();
    // The redraw that the new target asks for comes before the barrier, so the
    // demand after answers it.
    barrier(map);
    assert_eq!(demand(map, render::DemandMode::IfChanged, 9), MLN_STATUS_OK);
    barrier(map);
    assert_eq!(drain(map).iter().map(|result| result.token).collect::<Vec<_>>(), [9]);
    (runtime, map)
}

fn end(runtime: mln_runtime, map: mln_map) {
    release_map(map);
    release_runtime(runtime);
}

#[test]
fn an_invalid_limit_or_pacer_is_rejected_before_looking_for_a_display() {
    let (runtime, map) = settled_map();
    assert_eq!(pace(map, FramePacing::Display(Some(0))), MLN_STATUS_INVALID_ARGUMENT);
    assert_eq!(pace(map, FramePacing::Pacer(mln_rpc::api::FramePacerHandle(map))), MLN_STATUS_INVALID_ARGUMENT);
    let expected = if cfg!(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "android",
        target_env = "ohos"
    )) {
        MLN_STATUS_OK
    } else {
        MLN_STATUS_UNSUPPORTED
    };
    assert_eq!(pace(map, FramePacing::Display(None)), expected);
    end(runtime, map);
}

/// Only macOS, iOS and tvOS take a view, and only on the main thread, which
/// the tests don't run on.
#[test]
fn a_view_needs_an_apple_platform_and_its_main_thread() {
    let mut view = 0_u8;
    let mut pacer = 0;
    let apple = cfg!(any(target_os = "macos", target_os = "ios", target_os = "tvos"));
    let expected = if apple { MLN_STATUS_INVALID_STATE } else { MLN_STATUS_UNSUPPORTED };
    // SAFETY: off the main thread the library must reject the view before dereferencing it.
    let status = unsafe { mln_apple_frame_pacer_create((&raw mut view).cast(), 0, &raw mut pacer, NO_DIAGNOSTIC) };
    assert_eq!(status, expected);
    assert_eq!(pacer, 0);
}

unsafe extern "C" fn ignore_redraw(_user_data: *mut c_void) {}

#[test]
fn set_frame_pacing_checks_its_map() {
    let (runtime, map) = settled_map();
    // Off stops pacing, which a map that isn't paced takes too.
    assert_eq!(pace(map, FramePacing::Off), MLN_STATUS_OK);
    assert_eq!(pace(crate::host::handles::NULL, FramePacing::Off), MLN_STATUS_INVALID_ARGUMENT);
    end(runtime, map);
    assert_eq!(pace(map, FramePacing::Off), MLN_STATUS_INVALID_STATE);

    let runtime = create_runtime();
    let map = create_map(runtime, &options(1.0));
    let target = offscreen_target(16, 16);
    let mut options = attach_options();
    options.redraw_wake.callback = Some(ignore_redraw);
    let attached = crate::host::mailbox::client::Client::new();
    // SAFETY: local arguments.
    let status = unsafe { attached.attach(map, &raw const target, 0, &raw const options) };
    assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
    // A target with a redraw wake takes no pacing, nor its removal.
    assert_eq!(pace(map, FramePacing::Off), MLN_STATUS_INVALID_STATE);
    end(runtime, map);
}

// MARK: - Paced frames

/// Gives `map` a background of `color`, and returns the map update
/// generation of the frames that show it.
fn paint(map: mln_map, color: &str) -> u64 {
    let style = format!(
        r#"{{"version":8,"sources":{{}},"layers":[{{"id":"bg","type":"background","paint":{{"background-color":"{color}"}}}}]}}"#
    );
    load_style(map, &style).render_update_generation
}

/// Waits for a frame that the pacing demanded and that shows the map update
/// `generation`, skipping the frames before it.
fn wait_for_paced_frame(map: mln_map, generation: u64) {
    loop {
        let seen = frame_wakes();
        for result in drain(map) {
            assert_eq!(result.token, PACED_TOKEN, "only the pacing demands frames");
            if result.disposition == render::FrameDisposition::Rendered && result.map_update_generation >= generation {
                return;
            }
        }
        wait_for_frame_wake(seen);
    }
}

/// A display that the test refreshes: each refresh that its pacer schedules
/// arrives on `scheduled`, and `refresh` sends one.
struct FakeDisplay {
    vsyncs: Arc<OnceLock<Vsyncs>>,
    scheduled: mpsc::Receiver<()>,
    refreshes: u32,
}

struct FakeSource(mpsc::Sender<()>);

impl VsyncSource for FakeSource {
    fn schedule(&self) {
        let _ = self.0.send(());
    }
}

impl FakeDisplay {
    fn pacer() -> (Self, Arc<FramePacer>) {
        let (schedule, scheduled) = mpsc::channel();
        let vsyncs = Arc::new(OnceLock::new());
        let pacer = FramePacer::with_source(None, |sent, _| {
            let _ = vsyncs.set(sent);
            Ok::<_, Error>(FakeSource(schedule))
        })
        .unwrap();
        (Self { vsyncs, scheduled, refreshes: 0 }, pacer)
    }

    /// Reports a refresh, whether or not the pacer scheduled one.
    fn refresh(&mut self) {
        self.refreshes += 1;
        self.vsyncs.get().unwrap().vsync(Duration::from_millis(16) * self.refreshes);
    }
}

/// Off stops a map's pacing: a refresh of the pacer it had demands
/// nothing.
#[test]
fn stopping_pacing_ignores_later_refreshes() {
    let (runtime, map) = settled_map();
    let (mut display, pacer) = FakeDisplay::pacer();
    let handle = PACERS.insert(Arc::clone(&pacer)).unwrap();
    assert_eq!(pace(map, FramePacing::Pacer(mln_rpc::api::FramePacerHandle(handle))), MLN_STATUS_OK);
    crate::host::base::tests::dispose(handle);
    assert_eq!(pace(map, FramePacing::Pacer(mln_rpc::api::FramePacerHandle(handle))), MLN_STATUS_INVALID_STATE);
    let generation = paint(map, "red");
    display.scheduled.recv().unwrap();
    display.refresh();
    wait_for_paced_frame(map, generation);

    assert_eq!(pace(map, FramePacing::Off), MLN_STATUS_OK);
    barrier(map);
    drain(map);
    // The map's redraw has reached the renderer by the barrier, so a pacer
    // that the map still followed would answer this refresh with a frame.
    // The test holds the pacer, so the refresh reaches it.
    paint(map, "green");
    barrier(map);
    display.refresh();
    barrier(map);
    assert_eq!(drain(map), []);
    end(runtime, map);
}

// MARK: - The display's frames

/// The platforms with a display to follow from any thread.
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos", target_os = "android", target_env = "ohos"))]
mod display {
    use super::*;

    /// The display paces a map, and a call that fails leaves its pacing.
    /// On Apple's platforms the test refreshes the display link in place of
    /// the display, which may sleep.
    #[test]
    fn the_display_paces_a_map() {
        for limit in [None, Some(30)] {
            let (runtime, map) = settled_map();
            assert_eq!(pace(map, FramePacing::Display(limit)), MLN_STATUS_OK);
            // The map had nothing new to draw, so the refreshes answer
            // the paints' schedules.
            barrier(map);
            let mut refreshes = Refreshes::new();
            refreshes.refresh_after(map, "red", Duration::from_secs(1));
            assert_eq!(pace(map, FramePacing::Display(Some(0))), MLN_STATUS_INVALID_ARGUMENT);
            refreshes.refresh_after(map, "blue", Duration::from_secs(2));
            end(runtime, map);
        }
    }

    /// The display's refreshes: on Apple's platforms the test's, in place
    /// of the display, which may sleep; elsewhere the display's own.
    struct Refreshes {
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos"))]
        display: crate::testing::DisplayRefreshes,
    }

    impl Refreshes {
        fn new() -> Self {
            Refreshes {
                #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos"))]
                display: crate::testing::DisplayRefreshes::new(),
            }
        }

        /// Paints the map `color`, and waits for the paced frame that shows
        /// it, refreshing the display at `time` once the map schedules a
        /// refresh.
        #[cfg_attr(
            not(any(target_os = "macos", target_os = "ios", target_os = "tvos")),
            expect(clippy::unused_self, reason = "only Apple's platforms refresh the display through the test")
        )]
        fn refresh_after(&mut self, map: mln_map, color: &str, time: Duration) {
            let generation = paint(map, color);
            #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos"))]
            self.display.refresh_when_scheduled(time).unwrap();
            #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "tvos")))]
            let _ = time;
            wait_for_paced_frame(map, generation);
        }
    }
}
