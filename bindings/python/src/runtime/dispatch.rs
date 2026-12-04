//! The module's dispatcher: the one thread that takes the GIL for what the
//! library's threads hand back to Python.
//!
//! A library thread never takes the GIL itself: it [`post`]s a job, which
//! returns at once, and the dispatcher runs the jobs that wait, in order,
//! each batch with the GIL taken once. So a library thread never waits for
//! Python code, and none takes the GIL while the interpreter finalizes: at
//! exit, [`stop`] ends the dispatcher before finalization begins, and later
//! jobs are dropped unrun. The thread starts with the first job, and again
//! in a child that `os.fork()` makes, which has no thread of its parent's.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use parking_lot::Mutex;
use pyo3::prelude::*;

/// Work that runs with the GIL on the dispatcher thread.
type Job = Box<dyn FnOnce(Python<'_>) + Send>;

struct State {
    /// Set by [`stop`], after which jobs are dropped.
    stopped: bool,
    /// The dispatcher's queue and thread, once it started.
    dispatcher: Option<(mpsc::Sender<Job>, JoinHandle<()>)>,
}

static STATE: Mutex<State> = Mutex::new(State { stopped: false, dispatcher: None });

/// Set with `stopped`, for the dispatcher, which never takes the state's
/// lock.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// Queues `job` for the dispatcher, which runs it with the GIL. It never
/// waits for the GIL, so any thread may call it. A job posted once the
/// interpreter exits is dropped unrun, on this thread.
pub(crate) fn post(job: impl FnOnce(Python<'_>) + Send + 'static) {
    let mut state = STATE.lock();
    if state.stopped {
        return;
    }
    if state.dispatcher.is_none() {
        let (sender, jobs) = mpsc::channel();
        // If the thread can't start, the job is dropped and the next post
        // tries again.
        let Ok(thread) = std::thread::Builder::new().name("mln-python-dispatch".to_owned()).spawn(move || serve(&jobs))
        else {
            return;
        };
        state.dispatcher = Some((sender, thread));
    }
    if let Some((sender, _)) = &state.dispatcher {
        // The dispatcher only ends at `stop`, which `stopped` reports.
        let _ = sender.send(Box::new(job));
    }
}

/// Runs the jobs as they come, until [`stop`].
fn serve(jobs: &mpsc::Receiver<Job>) {
    while let Ok(first) = jobs.recv() {
        let batch: Vec<Job> = core::iter::once(first).chain(jobs.try_iter()).collect();
        if STOPPED.load(Ordering::Acquire) {
            return;
        }
        Python::attach(|py| {
            for job in batch {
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
    let dispatcher = {
        let mut state = STATE.lock();
        state.stopped = true;
        STOPPED.store(true, Ordering::Release);
        state.dispatcher.take()
    };
    if let Some((sender, thread)) = dispatcher {
        // The dispatcher ends as its queue disconnects, dropping what waits.
        drop(sender);
        // The batch that runs needs the GIL to finish.
        let _ = py.detach(|| thread.join());
    }
}

/// Forgets the parent's dispatcher in a child that `os.fork()` made, where
/// its thread doesn't run, so that the next post starts one.
#[pyfunction]
#[pyo3(name = "_forget_dispatcher")]
pub(crate) fn forget() {
    // A lock that a thread of the parent's held as it forked stays locked in
    // the child, which can't post at all then.
    let Some(mut state) = STATE.try_lock() else { return };
    // The parent's queue and thread handle belong to a thread that the
    // child lacks: neither is dropped, which would act on it.
    core::mem::forget(state.dispatcher.take());
}
