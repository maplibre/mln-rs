//! The instance's dispatcher: the jobs that the library hands back, such as
//! a completion's settlement or a stream's delivery, which run in a
//! microtask once the JavaScript or the library's task that runs now
//! returns, as each settles a promise or wakes a consumer.
//!
//! The library runs on the instance's one thread, so a job comes from it,
//! during a call from JavaScript or a task of the library's own, and never
//! runs inside the code that posted it. The browser's event loop never ends
//! while the page or worker lives, so nothing holds it.

#![expect(
    clippy::disallowed_types,
    reason = "the queue lives on the instance's one thread, and no borrow of it spans a job"
)]
#![expect(clippy::unused_self, reason = "a poster is a value, as Node-API's backend's is its environment's")]

use core::cell::{Cell, RefCell};
use std::collections::VecDeque;

use wasm_bindgen::prelude::*;

use super::Cx;

/// A job for the instance's thread.
type Job = Box<dyn FnOnce(&mut Cx)>;

#[wasm_bindgen]
extern "C" {
    /// The global `queueMicrotask`, of a window or a worker.
    #[wasm_bindgen(js_name = queueMicrotask)]
    fn queue_microtask(callback: &js_sys::Function);
}

/// The jobs that wait for the next microtask, and the microtask's function.
struct Queue {
    jobs: RefCell<VecDeque<Job>>,
    /// The microtask is queued.
    scheduled: Cell<bool>,
    run: js_sys::Function,
}

thread_local! {
    static QUEUE: Queue = Queue {
        jobs: RefCell::new(VecDeque::new()),
        scheduled: Cell::new(false),
        run: Closure::<dyn Fn()>::new(run).into_js_value().unchecked_into(),
    };
}

/// Runs the jobs that wait, and those that they post in turn.
fn run() {
    let _ = QUEUE.try_with(|queue| queue.scheduled.set(false));
    loop {
        let Some(job) = QUEUE.try_with(|queue| queue.jobs.borrow_mut().pop_front()).ok().flatten() else { break };
        // A job is the module's own code; one that panics loses its result.
        let _ = mln_engine::exec::panic::catch(move || job(&mut Cx::new()));
    }
}

/// What posts jobs to the instance's thread. Every poster is the same one.
#[derive(Clone)]
pub(crate) struct Poster;

impl Poster {
    /// Runs `job` on the instance's thread in a microtask.
    pub(crate) fn post(&self, job: impl FnOnce(&mut Cx) + Send + 'static) {
        let _ = QUEUE.try_with(|queue| {
            queue.jobs.borrow_mut().push_back(Box::new(job));
            if !queue.scheduled.replace(true) {
                queue_microtask(&queue.run);
            }
        });
    }

    /// Holds the event loop for a pending promise: the browser's needs none.
    pub(crate) fn hold(&self, _: &mut Cx) {}

    /// Ends a [`Poster::hold`].
    pub(crate) fn release(&self, _: &mut Cx) {}
}
