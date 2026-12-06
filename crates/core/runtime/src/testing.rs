//! Settings for the test tools (`tools/render-test`) and tests that no host
//! has a use for. Built only with the `testing` feature, and hidden from the
//! documentation: they aren't API.

use std::sync::atomic::Ordering;

use crate::Runtime;

/// Puts the tile workers of the renderers that `runtime`'s render sessions
/// make from now on in `instances` worker instances, which the renderer
/// reaches only through the worker codec, as the browser build's Web
/// Workers are: every job, bucket and tile crosses as bytes. 0 runs them on
/// the runtime's pool again. A session that is attached keeps its workers.
pub fn set_tile_worker_codec(runtime: &Runtime, instances: usize) {
    runtime.shared.tile_worker_instances.store(instances, Ordering::SeqCst);
}

/// Holds `map`'s frame clock at `time`, once the map exists: the map takes
/// it for the time now, and frames sample its animations and fades at it,
/// until the next hold moves it. A frame demanded next shows the map's
/// last update, which a camera animation's sample or a requested repaint
/// (`Map::request_repaint`) makes at the new time.
pub fn hold_frame_clock(map: &crate::Map, time: mln_style::time::Instant) {
    map.hold_frame_clock(time);
}

/// Starts a runtime as [`Runtime::with_registry`] does, whose maps load
/// through `file_source` instead of the runtime's own loader, and whose
/// background work, its maps' and their render sessions', runs on `pool`,
/// such as a pool without threads that a test runs between frames.
pub fn runtime(
    registry: std::sync::Arc<mln_engine::Registry>,
    pool: mln_engine::exec::pool::Pool,
    file_source: std::sync::Arc<dyn mln_engine::storage::FileSource>,
) -> Result<Runtime, mln_style::error::Error> {
    Runtime::with_parts(&crate::RuntimeOptions::default(), registry, pool, Some(file_source))
}

/// A completion that stays pending until the returned function resolves it,
/// for tests of what bindings do while a completion is pending.
pub fn pending<T: Send + 'static>() -> (crate::Completion<T>, impl FnOnce(Result<T, mln_style::error::Error>) + Send) {
    let (completion, resolver) = crate::Completion::new(None);
    (completion, move |result| resolver.resolve(result))
}

/// The display refreshes that a test gives the frame pacers of the
/// platform's display ([`FramePacer::new`](crate::frame_pacer::FramePacer::new)
/// and `for_view`) that its thread makes, in place of the display, which
/// calls back at no refresh while it sleeps. A refresh of the display that
/// comes first calls the waiters back as the test's would, so a test that
/// waits for its waiters' calls passes whether the display sleeps or not.
/// Tests that run at once on threads of one process refresh only their own
/// pacers.
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos"))]
pub struct DisplayRefreshes(crate::frame_pacer::apple::display_link::Refreshes);

#[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos"))]
impl DisplayRefreshes {
    /// Refreshes that answer the pacers that this thread makes, when they
    /// schedule a refresh from now on.
    #[must_use]
    #[expect(clippy::new_without_default, reason = "it counts the schedules from its making")]
    pub fn new() -> Self {
        DisplayRefreshes(crate::frame_pacer::apple::display_link::Refreshes::new())
    }

    /// Waits until one of this thread's pacers schedules a refresh since the
    /// last one, then refreshes each of their display links that waits for
    /// one at `time` on its thread, as the display would.
    ///
    /// # Errors
    ///
    /// When the display links' thread can't start, or the refresh panicked.
    pub fn refresh_when_scheduled(&mut self, time: std::time::Duration) -> Result<(), mln_style::error::Error> {
        self.0.refresh_when_scheduled(time)
    }
}
