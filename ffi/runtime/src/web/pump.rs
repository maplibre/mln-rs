//! The instance's work, run on the browser's event loop of its thread.
//!
//! An instance has one thread, which the browser's event loop runs, so
//! nothing of the instance may block it. The instance's queues and pools
//! call [`waker`] when they get work, which posts one message to a
//! `MessageChannel` of the pump's own. Its task runs a slice: each [`Step`],
//! then the pools' tasks until the slice's time is spent, then each step
//! again for what those tasks delivered. Work that
//! remains, or that arrives meanwhile, posts the next slice. A message
//! rather than `setTimeout`, whose delay grows once timeouts nest, so that
//! the next slice comes as soon as the event loop has run what waits ahead
//! of it: input, worker replies, animation frames. Work that waits for a
//! time, such as a request's retry, asks for a slice then with [`wake_at`],
//! which arms one timeout, for the earliest such time.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use mln_engine::exec::pool::Pool;
use mln_engine::exec::queue::Queue;
use mln_style::time::Instant;
use wasm_bindgen::prelude::*;

use super::rt_pump;

const SLICE: Duration = Duration::from_millis(8);
const POOL_SLICE: Duration = Duration::from_millis(4);

/// What a step runs in each slice. It returns `false` once it is done, which
/// removes it.
type StepFn = Box<dyn FnMut(Instant) -> bool>;

struct Entry {
    #[expect(clippy::disallowed_types, reason = "single-threaded wasm32 pump step closure")]
    run: std::cell::RefCell<StepFn>,
    live: Cell<bool>,
}

struct Pump {
    /// Whether the browser gave us a `MessageChannel`.
    has_channel: bool,
    /// A slice's message is on its way.
    scheduled: Cell<bool>,
    running: Cell<bool>,
    stopped: Cell<bool>,
    /// The time the slices spent on the pools' tasks since
    /// [`take_pool_time`] last took it.
    pool_time: Cell<Duration>,
    #[expect(clippy::disallowed_types, reason = "single-threaded wasm32 pump step list")]
    steps: std::cell::RefCell<Vec<Rc<Entry>>>,
    #[expect(clippy::disallowed_types, reason = "single-threaded wasm32 pump pool list")]
    pools: std::cell::RefCell<Vec<Rc<Pool>>>,
    /// The deadline of the armed timeout, if any.
    timeout: Cell<Option<Instant>>,
    _on_event: Closure<dyn FnMut(u8)>,
}

static PUMP: super::WasmOnceCell<Pump> = super::WasmOnceCell::new();

#[inline(never)]
fn pump() -> &'static Pump {
    PUMP.get_or_init(Pump::new)
}

impl Pump {
    fn new() -> Pump {
        let on_event = Closure::<dyn FnMut(u8)>::new(|kind: u8| {
            if let Some(pump) = PUMP.get() {
                if kind == 0 {
                    pump.run_slice();
                } else {
                    pump.timeout.set(None);
                    pump.wake();
                }
            }
        });
        let has_channel = rt_pump(0, 0, on_event.as_ref()) != 0;
        Pump {
            has_channel,
            scheduled: Cell::new(false),
            running: Cell::new(false),
            stopped: Cell::new(false),
            pool_time: Cell::new(Duration::ZERO),
            #[expect(clippy::disallowed_types, reason = "single-threaded wasm32 pump step list")]
            steps: std::cell::RefCell::new(Vec::new()),
            #[expect(clippy::disallowed_types, reason = "single-threaded wasm32 pump pool list")]
            pools: std::cell::RefCell::new(Vec::new()),
            timeout: Cell::new(None),
            _on_event: on_event,
        }
    }

    fn wake(&self) {
        if self.has_channel && !self.stopped.get() && !self.scheduled.replace(true) {
            let _ = rt_pump(1, 0, &JsValue::UNDEFINED);
        }
    }

    /// Arms the timeout for `deadline`, unless one is armed for that time
    /// or sooner.
    fn wake_at(&self, deadline: Instant) {
        if self.stopped.get() {
            return;
        }
        if let Some(armed) = self.timeout.get()
            && armed <= deadline
        {
            return;
        }
        // Rounded up, so that the slice comes once the time has passed.
        let delay = deadline.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000);
        let delay = i32::try_from(delay).unwrap_or(i32::MAX);
        self.timeout.set(Some(deadline));
        let _ = rt_pump(2, delay, &JsValue::UNDEFINED);
    }

    fn run_slice(&self) {
        self.scheduled.set(false);
        if self.stopped.get() || self.running.replace(true) {
            return;
        }
        let start = Instant::now();
        let deadline = start + SLICE;
        self.run_steps(deadline);
        let tasks = Instant::now();
        let more = self.run_tasks(start + POOL_SLICE);
        self.pool_time.set(self.pool_time.get() + tasks.elapsed());
        self.run_steps(deadline);
        self.running.set(false);
        if more {
            self.wake();
        }
    }

    /// Runs the pools' tasks until `deadline`. Returns whether work remains.
    fn run_tasks(&self, deadline: Instant) -> bool {
        // Not borrowed while the tasks run, which may add or drop pools.
        let pools: Vec<Rc<Pool>> = self.pools.try_borrow().map(|pools| pools.clone()).unwrap_or_default();
        let mut more = false;
        for pool in pools {
            more |= pool.run_until(|| Instant::now() >= deadline);
        }
        more
    }

    fn run_steps(&self, deadline: Instant) {
        let steps: Vec<Rc<Entry>> = self.steps.borrow().clone();
        for entry in steps {
            // A step that runs already, from a step that runs the pump's
            // work itself, runs once.
            let Ok(mut run) = entry.run.try_borrow_mut() else { continue };
            if entry.live.get() && !run(deadline) {
                entry.live.set(false);
            }
        }
        let mut live = self.steps.borrow_mut();
        let mut i = 0;
        while i < live.len() {
            if live[i].live.get() {
                i += 1;
            } else {
                live.remove(i);
            }
        }
    }
}

/// Runs a step in every slice of the pump, until it returns `false` or the
/// guard drops, unless [`detach`](Self::detach)ed.
#[must_use = "the step stops when its guard drops"]
pub struct Step {
    entry: Option<Rc<Entry>>,
}

impl Step {
    /// Leaves the step running until it returns `false`.
    pub fn detach(mut self) {
        self.entry = None;
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        if let Some(entry) = self.entry.take() {
            entry.live.set(false);
            // Not inside a slice, which retains the live steps after.
            if let Some(pump) = PUMP.get()
                && let Ok(mut steps) = pump.steps.try_borrow_mut()
                && let Some(idx) = steps.iter().position(|other| Rc::ptr_eq(other, &entry))
            {
                steps.remove(idx);
            }
        }
    }
}

/// Runs `step` in each slice from the next one on, and posts one. `step`
/// returns whether it should keep running. It runs on this thread and may
/// add or drop steps, but must not run a slice itself.
pub fn add(mut step: impl FnMut() -> bool + 'static) -> Step {
    add_boxed(Box::new(move |_| step()))
}

/// A step that shares its slice's deadline with the other steps.
pub(crate) fn add_timed(step: impl FnMut(Instant) -> bool + 'static) -> Step {
    add_boxed(Box::new(step))
}

#[inline(never)]
fn add_boxed(step: StepFn) -> Step {
    #[expect(clippy::disallowed_types, reason = "single-threaded wasm32 pump step closure")]
    let entry = Rc::new(Entry { run: std::cell::RefCell::new(step), live: Cell::new(true) });
    let pump = pump();
    pump.steps.borrow_mut().push(Rc::clone(&entry));
    pump.wake();
    Step { entry: Some(entry) }
}

pub(crate) fn run_queue<S>(queue: &Queue<S>, state: &mut S, deadline: Instant) {
    queue.run_for(state, deadline.saturating_duration_since(Instant::now()));
}

/// Runs `pool`'s tasks in each slice, until the guard drops. Its waker
/// should be [`waker`].
#[must_use = "the pool stops running when its guard drops"]
pub fn add_pool(pool: Pool) -> PoolGuard {
    let pool = Rc::new(pool);
    let pump = pump();
    // Never borrowed across a call out of the pump.
    if let Ok(mut pools) = pump.pools.try_borrow_mut() {
        pools.push(Rc::clone(&pool));
    }
    pump.wake();
    PoolGuard { pool }
}

/// Runs a pool in the pump's slices until it drops.
pub struct PoolGuard {
    pool: Rc<Pool>,
}

impl Drop for PoolGuard {
    fn drop(&mut self) {
        if let Some(pump) = PUMP.get()
            && let Ok(mut pools) = pump.pools.try_borrow_mut()
            && let Some(idx) = pools.iter().position(|other| Rc::ptr_eq(other, &self.pool))
        {
            pools.swap_remove(idx);
        }
    }
}

/// Posts a slice, unless one is on its way.
pub fn wake() {
    pump().wake();
}

/// Posts a slice once `deadline` has passed, for work that waits for a
/// time, such as a queue's timed task or a request's retry. A step that
/// has such work asks again in each slice for the earliest time it waits
/// for, as long as it waits.
pub fn wake_at(deadline: Instant) {
    pump().wake_at(deadline);
}

/// [`wake`], for `Queue::set_waker` and `Pool::set_waker`.
/// The instance has one thread, so it runs on the pump's.
#[must_use]
pub fn waker() -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(wake)
}

/// The time the slices spent on the pools' tasks since the last call, for
/// a host that reports the instance's work between its frames.
#[must_use]
pub fn take_pool_time() -> Duration {
    pump().pool_time.take()
}

/// Stops running slices, for good: for the JavaScript that runs an instance
/// and gives up on it, such as once another instance it works with panicked.
#[wasm_bindgen(js_name = mlnWebStopPump)]
pub fn stop() {
    let pump = pump();
    pump.stopped.set(true);
    if pump.timeout.take().is_some() {
        let _ = rt_pump(3, 0, &JsValue::UNDEFINED);
    }
}
