//! Where the renderer runs the shader compiles its backend starts ahead of
//! the draws (`Gpu::prepare_shader`).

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
