//! Where the renderer runs the compiles its backend starts ahead of the
//! draws: a style's shaders on the renderer's pool (`Gpu::prepare_shader`),
//! and a frame's new pipelines at once, before its passes
//! (`Gpu::prepare_pipeline`, [`run_now`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mln_gfx::gpu::CompileJob;

use crate::exec::pool::{Pool, TaskGroup};

/// Runs a renderer's shader compiles on its pool, in a lane of their own,
/// which shares the workers with the tiles' work, until the renderer goes:
/// a compile that hasn't started by then doesn't run, and leaves its shader
/// to the draw that makes it, if any.
pub(crate) struct ShaderCompiles {
    lane: TaskGroup,
    live: Arc<AtomicBool>,
}

impl ShaderCompiles {
    pub(crate) fn new(pool: &Pool) -> ShaderCompiles {
        ShaderCompiles { lane: TaskGroup::new(pool), live: Arc::new(AtomicBool::new(true)) }
    }

    /// Keeps the compiles that haven't started from running, as when the
    /// renderer goes: for a renderer whose GPU context went.
    pub(crate) fn cancel_queued(&mut self) {
        self.live.store(false, Ordering::Release);
        self.live = Arc::new(AtomicBool::new(true));
    }

    /// Runs `job` on the pool.
    pub(crate) fn spawn(&self, job: CompileJob) {
        let live = Arc::clone(&self.live);
        self.lane.spawn(move || {
            if live.load(Ordering::Acquire) {
                job();
            }
        });
    }
}

impl Drop for ShaderCompiles {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}

/// The most threads, besides the calling one, that [`run_now`] runs compiles
/// on: more only add contention once the driver's cache is warm.
#[cfg(not(target_family = "wasm"))]
const MAX_HELPERS: usize = 2;

/// Runs `job`, catching and logging any panic so its draw falls back to
/// compiling inline.
fn run_job(job: CompileJob) {
    if let Err(message) = crate::exec::panic::catch(job) {
        tracing::error!(
            target: crate::log_target::RENDER,
            %message,
            "A prepared compile job panicked; its draw compiles inline"
        );
    }
}

/// Runs `jobs` and returns once they're done: compiles that a frame needs
/// before its passes, such as its new pipelines'. Rather than queue them
/// behind the pool's tile work, they run at once on threads of their own,
/// one fewer than the machine runs at once, up to [`MAX_HELPERS`], and on
/// the calling thread, which the threads end with. Where a thread doesn't
/// start, the others run its share. Without threads, as in the browser,
/// they run on the calling thread.
pub(crate) fn run_now(jobs: Vec<CompileJob>) {
    #[cfg(not(target_family = "wasm"))]
    if jobs.len() > 1 {
        let parallel = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let helpers = parallel.saturating_sub(1).min(MAX_HELPERS).min(jobs.len() - 1);
        if helpers > 0 {
            let queue = parking_lot::Mutex::new(jobs);
            let run = || {
                loop {
                    let next = queue.lock().pop();
                    let Some(job) = next else { break };
                    run_job(job);
                }
            };
            std::thread::scope(|scope| {
                for _ in 0..helpers {
                    let _ = crate::exec::thread::builder("mln-compile").spawn_scoped(scope, || {
                        // The render thread waits on these helpers before the
                        // frame's passes, so they share its display priority.
                        crate::exec::thread::set_current_priority(crate::exec::thread::Priority::Display);
                        run();
                    });
                }
                run();
            });
            return;
        }
    }
    for job in jobs {
        run_job(job);
    }
}
