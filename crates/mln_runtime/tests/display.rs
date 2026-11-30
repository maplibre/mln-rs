//! A continuous map that a test draws as a display does: a frame each time
//! the map has something new to draw, on a frame clock that the test holds
//! from the map's first frame on.
//! The clock moves on by one frame's time after each frame that animates,
//! so fades and transitions take as many frames on every machine, and the
//! test waits only on the map's wakes and events.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Duration;

use mln_engine::camera::{CameraOptions, CameraUpdate, CameraUpdateMode, FrameClock};
use mln_engine::map::{MapEvent, MapMode, RenderFrameStatus};
use mln_runtime::{
    AttachOptions, DemandMode, FrameDemand, FrameDisposition, FrameResult, Map, RenderSession, RenderTarget, Runtime,
    RuntimeEvent, RuntimeEventKind, Wake,
};
use mln_style::bitmap::PremultipliedImage;
use mln_style::time::Instant;
use parking_lot::{Condvar, Mutex};

use crate::support::still::{StillOptions, test_device};
use crate::support::{EventLog, TestRuntime, result_of, wait};

/// How far the clock moves on after a frame that animates.
const FRAME: Duration = Duration::from_millis(16);

/// What a wake told the test that it can't read elsewhere.
#[derive(Default)]
struct Woken {
    /// The map has had something new to draw since the test last looked.
    redraw: bool,
}

/// Wakes the test when a session's wakes run or events come.
#[derive(Default)]
struct Signal {
    woken: Mutex<Woken>,
    changed: Condvar,
}

impl Signal {
    fn notify(&self, wake: impl FnOnce(&mut Woken)) {
        wake(&mut self.woken.lock());
        self.changed.notify_all();
    }

    /// Waits until `ready` gives a value. It runs with the signal locked,
    /// so a wake that comes while it runs wakes the wait after it.
    fn wait_until<T>(&self, mut ready: impl FnMut(&mut Woken) -> Option<T>) -> T {
        let mut woken = self.woken.lock();
        loop {
            if let Some(value) = ready(&mut woken) {
                return value;
            }
            self.changed.wait(&mut woken);
        }
    }
}

/// The wakes of a render session that a test attaches: they tell it when
/// frame results wait, and when the map has something new to draw.
#[derive(Clone, Default)]
pub(crate) struct Wakes(Arc<Signal>);

impl Wakes {
    /// Options that attach a session with these wakes.
    pub(crate) fn options(&self) -> AttachOptions {
        let wake = |wake: fn(&mut Woken)| -> Wake {
            let signal = Arc::clone(&self.0);
            Arc::new(move || signal.notify(wake))
        };
        AttachOptions {
            frame_wake: Some(wake(|_| {})),
            redraw_wake: Some(wake(|woken| woken.redraw = true)),
            ..AttachOptions::default()
        }
    }

    /// Waits until frame results of `session` wait, and takes them.
    pub(crate) fn results(&self, session: &RenderSession) -> Vec<FrameResult> {
        self.0.wait_until(|_| {
            let results = session.drain_frame_results().expect("the frame results");
            (!results.is_empty()).then_some(results)
        })
    }

    /// Demands a frame of `session` in `mode`, and waits for its result,
    /// with no other demand on its way.
    pub(crate) fn frame(&self, session: &RenderSession, mode: DemandMode) -> FrameResult {
        session.demand_frame(FrameDemand::new(mode, 0)).expect("a frame demand");
        self.results(session).swap_remove(0)
    }

    /// Waits until the map has had something new to draw since the last
    /// wait.
    pub(crate) fn redraw(&self) {
        self.0.wait_until(|woken| std::mem::take(&mut woken.redraw).then_some(()));
    }
}

/// Whether `event` reports that the map went idle.
pub(crate) fn is_idle(event: &RuntimeEvent) -> bool {
    matches!(event.kind, RuntimeEventKind::Map(MapEvent::Idle))
}

/// A runtime, a continuous map on it whose frame clock is held, and an
/// offscreen render session that draws the map, with the runtime's events
/// recorded.
pub(crate) struct Display {
    // The session before the map, and the map before the runtime.
    pub(crate) session: RenderSession,
    pub(crate) map: Map,
    pub(crate) events: EventLog,
    pub(crate) runtime: TestRuntime,
    clock: FrameClock,
    /// The time the clock is held at, from the first frame's demand on.
    time: Cell<Option<Instant>>,
    wakes: Wakes,
    /// The frame results drained that no demand of the test took yet.
    results: RefCell<Vec<FrameResult>>,
    next_token: Cell<u64>,
}

impl Display {
    /// A continuous map as `options` say, whatever their mode, drawn on the
    /// tests' device.
    pub(crate) fn new(options: StillOptions) -> Display {
        let runtime = TestRuntime(
            match &options.registry {
                Some(registry) => Runtime::with_registry(&options.runtime_options, Arc::clone(registry)),
                None => Runtime::new(&options.runtime_options),
            }
            .expect("a runtime"),
        );
        let mut map_options = options.map;
        map_options.map.size = options.size;
        map_options.map.pixel_ratio = options.pixel_ratio;
        map_options.map.map_mode = MapMode::Continuous;
        let (map, created) = runtime.create_map(map_options).expect("a map");
        result_of(created).expect("the map");
        let target = RenderTarget::Offscreen { size: options.size, device: test_device() };
        Display::of(runtime, map, target)
    }

    /// `map`, a continuous map of `runtime`, drawn into `target`, with the
    /// runtime's events from now on recorded.
    pub(crate) fn of(runtime: TestRuntime, map: Map, target: RenderTarget) -> Display {
        let wakes = Wakes::default();
        let events = EventLog::default();
        {
            let (events, signal) = (events.clone(), Arc::clone(&wakes.0));
            wait(runtime.set_event_handler(move |batch| {
                events.push(batch);
                signal.notify(|_| {});
            }));
        }
        let clock = wait(map.with_core(|core| core.frame_clock()));
        let (session, attached) = map.attach(target, wakes.options()).expect("a render session");
        result_of(attached).expect("the session attaches");
        let display = Display {
            session,
            map,
            events,
            runtime,
            clock,
            time: Cell::new(None),
            wakes,
            results: RefCell::default(),
            next_token: Cell::new(1),
        };
        // The demand of the first frame sets the map's clock, which holds
        // there from then on.
        display.frame(DemandMode::Force);
        display
    }

    /// Loads the style from JSON text, and waits until it has parsed.
    #[track_caller]
    pub(crate) fn load_json(&self, json: &str) {
        wait(self.map.set_style_json(json));
    }

    /// Jumps the camera to `camera`.
    #[track_caller]
    pub(crate) fn jump(&self, camera: CameraOptions) {
        let update = CameraUpdate { mode: CameraUpdateMode::Jump, camera, ..CameraUpdate::default() };
        wait(self.map.update_camera(update));
    }

    /// The pixels of the frame the session rendered last.
    #[track_caller]
    pub(crate) fn image(&self) -> PremultipliedImage {
        wait(self.session.read_texture())
    }

    /// Demands a frame in `mode`, and waits for its result. For a frame
    /// that rendered, also waits for the status that the map reported for
    /// it: the renderer counts the session's frames as the session does.
    pub(crate) fn frame(&self, mode: DemandMode) -> (FrameResult, Option<RenderFrameStatus>) {
        let token = self.next_token.get();
        self.next_token.set(token + 1);
        let since = self.events.events().len();
        self.session.demand_frame(FrameDemand::new(mode, token)).expect("a frame demand");
        if self.time.get().is_none() {
            let time = self.clock.get().expect("the demand sets the map's clock");
            self.clock.hold(Some(time));
            self.time.set(Some(time));
        }
        let result = self.wakes.0.wait_until(|_| {
            let mut results = self.results.borrow_mut();
            results.extend(self.session.drain_frame_results().expect("the frame results"));
            let index = results.iter().position(|result| result.token == Some(token))?;
            Some(results.remove(index))
        });
        if result.disposition != FrameDisposition::Rendered {
            return (result, None);
        }
        let frame = result.frame_generation;
        let status = self.wait_for_event(since, |event| match &event.kind {
            RuntimeEventKind::Map(MapEvent::RenderFrameFinished(status))
                if u64::try_from(status.rendering_stats.num_frames) == Ok(frame) =>
            {
                Some(status.clone())
            }
            _ => None,
        });
        (result, Some(status))
    }

    /// Waits for an event from the `since`th on that `wanted` takes.
    pub(crate) fn wait_for_event<T>(&self, since: usize, mut wanted: impl FnMut(&RuntimeEvent) -> Option<T>) -> T {
        self.wakes.0.wait_until(|_| self.events.events().get(since..)?.iter().find_map(&mut wanted))
    }

    /// Moves the clock on by `duration`, and has the map show itself at the
    /// new time.
    pub(crate) fn advance(&self, duration: Duration) {
        let time = self.time.get().expect("a held clock") + duration;
        self.time.set(Some(time));
        self.clock.hold(Some(time));
        wait(self.map.request_repaint());
    }

    /// Lets go of the clock: frame demands set it from then on, and the
    /// runtime schedules what the last frame waits for, such as a placement
    /// or a retry, on the system's clock. [`advance`](Self::advance) and
    /// [`frames_until`](Self::frames_until) need the clock held.
    pub(crate) fn release_clock(&self) {
        // A command, so that the runtime schedules the map's repaint then.
        wait(self.map.with_core(|core| core.frame_clock().hold(None)));
    }

    /// Draws each frame that the map asks for, as a display does, until
    /// `done` accepts the status of one, or `stop` accepts the events from
    /// the `since`th on while the map asks for no frame. Returns the statuses
    /// of the frames that rendered.
    #[track_caller]
    pub(crate) fn frames_until(
        &self,
        since: usize,
        mut stop: impl FnMut(&[RuntimeEvent]) -> bool,
        mut done: impl FnMut(&RenderFrameStatus) -> bool,
    ) -> Vec<RenderFrameStatus> {
        let mut statuses = Vec::new();
        loop {
            let redraw = self.wakes.0.wait_until(|woken| {
                if std::mem::take(&mut woken.redraw) {
                    Some(true)
                } else {
                    stop(&self.events.events()[since..]).then_some(false)
                }
            });
            if !redraw {
                return statuses;
            }
            let Some(status) = self.frame(DemandMode::IfChanged).1 else { continue };
            let (finished, animating) = (done(&status), status.needs_repaint);
            statuses.push(status);
            if finished {
                return statuses;
            }
            if animating {
                self.advance(FRAME);
            }
        }
    }

    /// Draws the frames that the map asks for until it goes idle. Returns
    /// the statuses of the frames that rendered.
    ///
    /// A frame can show everything loaded with nothing left to animate
    /// while the map still works on a change in the background, such as
    /// new GeoJSON data: only the map's `Idle` says that no frame follows.
    #[track_caller]
    pub(crate) fn settle(&self) -> Vec<RenderFrameStatus> {
        self.settle_since(self.events.events().len())
    }

    /// [`settle`](Self::settle), once the map went idle after its `since`th
    /// event.
    #[track_caller]
    pub(crate) fn settle_since(&self, since: usize) -> Vec<RenderFrameStatus> {
        self.frames_until(since, |events| events.iter().any(is_idle), |_| false)
    }

    /// The number of events so far.
    pub(crate) fn event_count(&self) -> usize {
        self.events.events().len()
    }
}
