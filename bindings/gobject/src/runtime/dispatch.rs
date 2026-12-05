//! Work that a library thread hands back to a host: a closure that runs on
//! the `GMainContext` that was thread-default where the host made its call,
//! as `GIO` delivers a `GTask`'s result.
//!
//! A library thread never runs the closure itself, nor waits for it: it
//! attaches an idle source to the context, whose thread runs the closure on
//! its next iteration, in the order that the closures were posted.

use glib::{ControlFlow, MainContext, Priority};

/// The main context that a host's call delivers to: the one that was
/// thread-default on the calling thread, or the global default.
#[derive(Clone, Debug)]
pub(crate) struct Context(MainContext);

impl Context {
    /// The calling thread's thread-default context.
    pub(crate) fn current() -> Self {
        Self(MainContext::ref_thread_default())
    }

    /// Runs `job` on the context's thread, on one of its next iterations,
    /// after the jobs posted before it. Any thread may call it, and it never
    /// waits.
    pub(crate) fn post(&self, job: impl FnOnce() + Send + 'static) {
        let mut job = Some(job);
        let source = glib::idle_source_new(Some("mln-gobject-dispatch"), Priority::DEFAULT, move || {
            if let Some(job) = job.take() {
                // A job is the binding's own code; one that panics loses its
                // result, not the context.
                let _ = mln_engine::exec::panic::catch(job);
            }
            ControlFlow::Break
        });
        source.attach(Some(&self.0));
    }

    /// The context's `GMainContext`.
    pub(crate) fn main_context(&self) -> &MainContext {
        &self.0
    }
}
