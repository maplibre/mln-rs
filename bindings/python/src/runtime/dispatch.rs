//! The module's dispatcher: the one thread that takes the GIL for what the
//! library's threads hand back to Python.
//!
//! A library thread never takes the GIL itself: it [`post`]s a job, which
//! returns at once, and the dispatcher runs the jobs that wait, in order,
//! each batch with the GIL taken once. So a library thread never waits for
//! Python code, and none takes the GIL while the interpreter finalizes: at
//! exit, [`stop`] ends the dispatcher before finalization begins, and later
//! jobs are dropped unrun. The thread starts with the first job.

use std::collections::VecDeque;
use std::thread::JoinHandle;

use parking_lot::{Condvar, Mutex};
use pyo3::prelude::*;

/// Work that runs with the GIL on the dispatcher thread.
type Job = Box<dyn FnOnce(Python<'_>) + Send>;

struct State {
    jobs: VecDeque<Job>,
    /// Set by [`stop`], after which jobs are dropped.
    stopped: bool,
    thread: Option<JoinHandle<()>>,
}

static STATE: Mutex<State> = Mutex::new(State { jobs: VecDeque::new(), stopped: false, thread: None });
static WAITING: Condvar = Condvar::new();

/// Queues `job` for the dispatcher, which runs it with the GIL. It never
/// waits for the GIL, so any thread may call it. A job posted once the
/// interpreter exits is dropped unrun, on this thread.
pub(crate) fn post(job: impl FnOnce(Python<'_>) + Send + 'static) {
    let mut state = STATE.lock();
    if state.stopped {
        return;
    }
    if state.thread.is_none() {
        // If the thread can't start, the job is dropped and the next post
        // tries again.
        let Ok(thread) = std::thread::Builder::new().name("mln-python-dispatch".to_owned()).spawn(serve) else {
            return;
        };
        state.thread = Some(thread);
    }
    state.jobs.push_back(Box::new(job));
    drop(state);
    WAITING.notify_one();
}

/// Runs the jobs as they come, until [`stop`].
fn serve() {
    loop {
        let jobs = {
            let mut state = STATE.lock();
            while state.jobs.is_empty() && !state.stopped {
                WAITING.wait(&mut state);
            }
            if state.stopped {
                return;
            }
            core::mem::take(&mut state.jobs)
        };
        Python::attach(|py| {
            for job in jobs {
                // A job is the module's own code; one that panics loses its
                // result, not the dispatcher.
                let _ = mln_engine::exec::panic::catch(|| job(py));
            }
        });
    }
}

/// Stops the dispatcher once the batch it runs ends, and drops the jobs that
/// wait. `atexit` calls it as the interpreter exits, before it finalizes.
#[pyfunction]
#[pyo3(name = "_stop_dispatcher")]
pub(crate) fn stop(py: Python<'_>) {
    let (jobs, thread) = {
        let mut state = STATE.lock();
        state.stopped = true;
        (core::mem::take(&mut state.jobs), state.thread.take())
    };
    WAITING.notify_all();
    drop(jobs);
    if let Some(thread) = thread {
        // The batch that runs needs the GIL to finish.
        let _ = py.detach(|| thread.join());
    }
}
