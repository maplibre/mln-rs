//! A runtime: the thread that its maps live on, and the file sources, cache
//! and offline regions that they share.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(not(panic = "abort"))]
use std::sync::OnceLock;
#[cfg(target_family = "wasm")]
use std::sync::Weak;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::AtomicBool;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
#[cfg(target_family = "wasm")]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_family = "wasm"))]
use std::thread::ThreadId;

use mln_engine::Registry;
use mln_engine::exec::pool::Pool;
#[cfg(not(target_family = "wasm"))]
use mln_engine::exec::queue::WeakQueue;
#[cfg(not(target_family = "wasm"))]
use mln_engine::exec::queue::{Queue, TimedTask};
use mln_engine::exec::sync::Mutex;
#[cfg(not(target_family = "wasm"))]
use mln_engine::exec::thread::Joined;
#[cfg(has_cache_database)]
use mln_engine::offline::RegionDatabase;
use mln_engine::storage::http_header_transform::{HttpHeaderTransform, HttpHeaders};
use mln_engine::storage::network_status::{NetworkController, NetworkGuard, NetworkStatus};
use mln_engine::storage::resource::Kind;
use mln_engine::storage::resource_transform::{FinishedCallback, ResourceTransform};
use mln_engine::storage::{FileSource, Loader, OnlineFileSource, ResourceOptions};
use mln_engine::text::GlyphCache;
use mln_engine::text::font_face_engine::FontFaceEngine;
use mln_style::collections::VecMap;
use mln_style::error::Error;
#[cfg(not(target_family = "wasm"))]
use mln_style::time::Instant;

#[cfg(not(target_family = "wasm"))]
use crate::completion::Home;
use crate::completion::{BoxedValue, Completion, Resolver, ResolverInner};
use crate::event::{EventHandler, RuntimeEvent};
#[cfg(not(panic = "abort"))]
use crate::log_target;
use crate::map::{Applied, Map, MapEntry, MapId, MapOptions, MapShared, Published};
use crate::offline::Offline;
use crate::resources::{CacheDatabaseOperation, ProviderFileSource, ResourceHooks, ResourceProvider};

/// Where a runtime keeps its assets and its cache, and the network status
/// its requests follow.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeOptions {
    /// The directory that `asset://` URLs load from. `None` uses the working
    /// directory, or on Android the app's assets, which
    /// `mln_engine::storage::android::init` gives the library.
    pub asset_path: Option<PathBuf>,
    /// The cache database file, which holds the ambient cache and the offline
    /// regions. Its directory must be writable. `None` keeps the cache in
    /// memory.
    pub cache_path: Option<PathBuf>,
    /// The network status that the runtime's network requests follow. `None`
    /// uses the process-wide [`NetworkController::global`] status (which
    /// follows OS network reachability by default while the runtime is alive).
    pub network_status: Option<Arc<NetworkStatus>>,
    /// The `User-Agent` header of the runtime's HTTP requests outside the
    /// browser, when a header transform doesn't set its own. `None` uses the
    /// library's default.
    pub user_agent: Option<String>,
    /// In the browser, where the browser's fetch looks for a response that
    /// the host fetched ahead before it fetches a whole resource:
    /// `take(url)` returns a promise of the `Response` fetched for exactly
    /// `url`, at most once for each, or undefined. A promise that rejects
    /// is fetched again. `None` fetches every resource.
    #[cfg(target_family = "wasm")]
    pub fetch_preloads: Option<js_sys::Function>,
}

/// A runtime: a thread of its own that holds maps, and the resource loading,
/// cache and offline regions that they share.
///
/// Every call returns at once. Commands run on the runtime's thread in the
/// order they were sent, across the runtime and all its maps, and report
/// through a [`Completion`]. `Clone` is another handle to the same runtime,
/// and any thread may use one.
///
/// The runtime lives until [`release`](Self::release) or
/// [`dispose`](Self::dispose), or until its last handle and its last map
/// are dropped. A handler or provider that holds a handle keeps it alive
/// until then.
#[derive(Clone)]
pub struct Runtime {
    pub(crate) shared: Arc<RuntimeShared>,
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = f.debug_struct("Runtime");
        #[cfg(not(target_family = "wasm"))]
        s.field("thread", &self.shared.thread);
        s.finish()
    }
}

struct Lifecycle {
    released: bool,
    live_maps: usize,
    shut_down: bool,
}

/// Core-worker session threads detached by [`RenderSession::release`], reaped
/// on the runtime's thread as they exit and joined before orderly
/// [`Runtime::release`] completes.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone)]
pub(crate) struct DetachedSessions(Arc<DetachedSessionsInner>);

#[cfg(not(target_family = "wasm"))]
struct DetachedSessionsInner {
    queue: WeakQueue<Option<RuntimeCore>>,
    list: Mutex<DetachedSessionList>,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Default)]
struct DetachedSessionList {
    handles: Vec<std::thread::JoinHandle<()>>,
    frozen: bool,
}

#[cfg(not(target_family = "wasm"))]
impl DetachedSessions {
    fn new(queue: WeakQueue<Option<RuntimeCore>>) -> Self {
        Self(Arc::new(DetachedSessionsInner { queue, list: Mutex::default() }))
    }

    pub(crate) fn track(&self, handle: std::thread::JoinHandle<()>, exited: &AtomicBool) {
        let id = handle.thread().id();
        let reap_now = {
            let mut list = self.0.list.lock();
            if list.frozen {
                return;
            }
            list.handles.push(handle);
            exited.load(Ordering::Relaxed)
        };
        if reap_now {
            self.post_join(id);
        }
    }

    /// Called by a core-worker session thread once its queue is closed and its
    /// [`Worker`](crate::render::worker::Worker) has dropped, so only OS thread
    /// exit remains. If `RenderSession::release` has already tracked this
    /// thread, schedules it to be joined on the runtime's thread.
    pub(crate) fn on_thread_exit(&self, exited: &AtomicBool, id: ThreadId) {
        let reap_now = {
            let list = self.0.list.lock();
            exited.store(true, Ordering::Relaxed);
            list.handles.iter().any(|handle| handle.thread().id() == id)
        };
        if reap_now {
            self.post_join(id);
        }
    }

    fn post_join(&self, id: ThreadId) {
        if let Some(queue) = self.0.queue.upgrade() {
            let sessions = self.clone();
            queue.post(move |_| sessions.join_one(id));
        }
    }

    fn join_one(&self, id: ThreadId) {
        let handle = {
            let mut list = self.0.list.lock();
            let index = list.handles.iter().position(|handle| handle.thread().id() == id);
            index.map(|index| list.handles.swap_remove(index))
        };
        if let Some(handle) = handle
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
    }

    /// Freezes tracking and returns the fixed set of session threads that
    /// [`Runtime::release`] will join, together with their thread IDs for its
    /// completion's deadlock guard.
    fn take_for_release(&self) -> (Vec<std::thread::JoinHandle<()>>, Arc<[ThreadId]>) {
        let mut list = self.0.list.lock();
        list.frozen = true;
        let handles = std::mem::take(&mut list.handles);
        let ids: Arc<[ThreadId]> = handles.iter().map(|handle| handle.thread().id()).collect();
        (handles, ids)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.list.lock().handles.len()
    }
}

/// What an orderly [`Runtime::release`] hands its shutdown: the release's
/// completion, and the released sessions' threads to join before it.
#[cfg(not(target_family = "wasm"))]
struct OrderlyRelease {
    done: Resolver<()>,
    session_threads: Vec<std::thread::JoinHandle<()>>,
}

pub(crate) struct RuntimeShared {
    #[cfg(not(target_family = "wasm"))]
    queue: CoreQueue,
    /// The tasks that [`post`](Self::post) sent and the thread hasn't run.
    #[cfg(not(target_family = "wasm"))]
    queued: Arc<AtomicUsize>,
    #[cfg(not(target_family = "wasm"))]
    thread: ThreadId,
    /// Single-threaded runtime state owned directly on `wasm32`.
    #[cfg(target_family = "wasm")]
    core: crate::web::WasmRefCell<Option<RuntimeCore>>,
    /// Deliveries deferred from calls where the C layer holds a lock (e.g. `create_map`).
    #[cfg(target_family = "wasm")]
    deferred_deliveries: Mutex<Vec<Delivery>>,
    lifecycle: Mutex<Lifecycle>,
    /// Why the runtime stopped, once a panic in its work stopped it.
    #[cfg(not(panic = "abort"))]
    failure: Arc<OnceLock<Error>>,
    next_map_id: AtomicU64,
    /// The glyphs that the renderers of the runtime's maps parse, which they
    /// share.
    pub(crate) glyph_cache: Arc<GlyphCache>,
    /// What the renderers of the runtime's maps load font faces with: in
    /// the browser, the shaper module, which loads the first time a style
    /// declares font faces.
    pub(crate) font_face_engine: Arc<dyn FontFaceEngine>,
    pub(crate) registry: Arc<Registry>,
    /// Where the runtime's background work runs: its maps', and their
    /// render sessions'.
    pub(crate) pool: Pool,
    /// Core-worker session threads detached by orderly `RenderSession::release`,
    /// joined before orderly `Runtime::release` completes.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) detached_sessions: DetachedSessions,
    /// How many worker instances behind the worker codec the tile workers
    /// of the renderers that sessions make from now on run in, or 0 for
    /// none: they run on `pool` (`testing::set_tile_worker_codec`).
    #[cfg(not(target_family = "wasm"))]
    pub(crate) tile_worker_instances: AtomicUsize,
    /// The runtime's thread, which the drop waits for after the shutdown
    /// unless a release or disposal detached it, except in the browser,
    /// where the thread is the host's.
    #[cfg(not(target_family = "wasm"))]
    thread_end: Option<Joined>,
}

#[cfg(not(target_family = "wasm"))]
impl RuntimeShared {
    /// Runs `task` on the runtime's thread, after everything sent before it,
    /// in the burst of the tasks queued with it.
    pub(crate) fn post_task(&self, task: RuntimeTask) {
        self.queued.fetch_add(1, Ordering::SeqCst);
        post_core(&self.queue, task, true);
    }

    /// Runs `task` on the runtime's thread, after everything sent before it,
    /// outside the bursts of the tasks that [`post_task`](Self::post_task)
    /// sends: it neither starts one nor counts in one.
    pub(crate) fn post_task_apart(&self, task: RuntimeTask) {
        post_core(&self.queue, task, false);
    }

    /// Runs `task` on the runtime's thread, after everything sent before it,
    /// or drops `task` on this thread (after releasing the lifecycle lock)
    /// when the runtime has shut down.
    pub(crate) fn post_task_if_live(&self, task: RuntimeTask) {
        // Posting with the lock held orders the task before a shutdown.
        let lifecycle = self.lifecycle.lock();
        if lifecycle.shut_down {
            drop(lifecycle);
            drop(task);
        } else {
            self.post_task(task);
        }
    }

    pub(crate) fn thread(&self) -> ThreadId {
        self.thread
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn detached_sessions(&self) -> DetachedSessions {
        self.detached_sessions.clone()
    }

    /// A completion that the runtime's thread resolves.
    pub(crate) fn completion<T: Send + 'static>(&self) -> (Completion<T>, Resolver<T>) {
        Completion::new(Some(self.thread))
    }

    /// Leaves the runtime's thread to end alone, for a release or disposal,
    /// which don't wait for it.
    fn detach_thread(&self) {
        if let Some(thread) = &self.thread_end {
            thread.detach();
        }
    }

    fn check_live(&self) -> Result<(), Error> {
        if self.lifecycle.lock().released {
            return Err(released());
        }
        self.check_running()
    }

    /// Fails once a panic in the runtime's work stopped it.
    pub(crate) fn check_running(&self) -> Result<(), Error> {
        #[cfg(not(panic = "abort"))]
        {
            self.failure.get().map_or(Ok(()), |failure| Err(failure.clone()))
        }
        #[cfg(panic = "abort")]
        {
            Ok(())
        }
    }

    /// A map of the runtime was released or dropped. A disposed runtime shuts
    /// down with its last map.
    pub(crate) fn map_released(&self) {
        let shut_down = {
            let mut lifecycle = self.lifecycle.lock();
            lifecycle.live_maps -= 1;
            let shut_down = lifecycle.released && lifecycle.live_maps == 0 && !lifecycle.shut_down;
            lifecycle.shut_down |= shut_down;
            shut_down
        };
        if shut_down {
            self.shut_down(None);
        }
    }

    /// Tears the runtime down on its thread, after the commands sent before.
    fn shut_down(&self, release: Option<OrderlyRelease>) {
        let queue = self.queue.clone();
        let pool = self.pool.clone();
        self.queue.post(move |core| {
            // Dropping the database waits for its work, whose results queue
            // up behind this task, so they resolve before `done`.
            drop(core.take());
            if let Some(release) = release {
                // Join released session threads while the pool is still active
                // (in case a session is finishing renderer teardown), then stop
                // and join the pool's workers before completing the release.
                let current = std::thread::current().id();
                for handle in release.session_threads {
                    if handle.thread().id() != current {
                        let _ = handle.join();
                    }
                }
                pool.shut_down_and_wait();
                let done = release.done;
                queue.post(move |_| done.resolve(Ok(())));
            }
            queue.stop();
        });
    }
}

#[cfg(target_family = "wasm")]
impl RuntimeShared {
    fn check_live(&self) -> Result<(), Error> {
        if self.lifecycle.lock().released {
            return Err(released());
        }
        self.check_running()
    }

    #[expect(clippy::unused_self, clippy::unnecessary_wraps, reason = "checks the core thread's failure on native")]
    pub(crate) fn check_running(&self) -> Result<(), Error> {
        Ok(())
    }

    #[inline(never)]
    fn with_core_inner(&self, defer: bool, f: &mut dyn FnMut(&mut RuntimeCore, &mut Outbox)) -> bool {
        let outbox = {
            let mut slot = self.core.borrow_mut();
            let Some(core) = slot.as_mut() else { return false };
            let mut outbox = Outbox { deliveries: std::mem::take(&mut core.spare_deliveries) };
            f(core, &mut outbox);
            outbox
        };
        if defer {
            if !outbox.deliveries.is_empty() {
                self.deferred_deliveries.lock().extend(outbox.deliveries);
                crate::web::pump::wake();
            }
        } else {
            let spare = outbox.deliver();
            if let Ok(mut slot) = self.core.try_borrow_mut()
                && let Some(core) = slot.as_mut()
            {
                core.spare_deliveries = spare;
            }
        }
        true
    }

    pub(crate) fn with_core_dyn(&self, f: &mut dyn FnMut(&mut RuntimeCore, &mut Outbox)) -> bool {
        self.with_core_inner(false, f)
    }

    fn with_core_deferred_dyn(&self, f: &mut dyn FnMut(&mut RuntimeCore, &mut Outbox)) -> bool {
        self.with_core_inner(true, f)
    }

    /// One slice of this runtime's pump step: delivers deferred outbox items,
    /// flushes any maps that reported updates or reached `repaint_at`, and
    /// re-arms the earliest remaining `repaint_at` timer.
    fn pump_step(weak: &Weak<Self>) -> bool {
        let Some(shared) = weak.upgrade() else { return false };
        let deferred = std::mem::take(&mut *shared.deferred_deliveries.lock());
        if !deferred.is_empty() {
            Outbox { deliveries: deferred }.deliver();
        }
        let (alive, next_repaint, outbox) = {
            let Ok(mut slot) = shared.core.try_borrow_mut() else { return true };
            let Some(core) = slot.as_mut() else { return false };
            let mut outbox = Outbox { deliveries: std::mem::take(&mut core.spare_deliveries) };
            let now = mln_style::time::Instant::now();
            let mut ids = Vec::with_capacity(core.maps.len());
            for (&id, _) in &core.maps {
                ids.push(id);
            }
            let mut earliest: Option<mln_style::time::Instant> = None;
            for id in ids {
                let (needs_flush, due_repaint) = match core.maps.get(&id) {
                    Some(entry) => (
                        entry.flush_pending.is_set() || entry.core.has_reports(),
                        entry.repaint_at.is_some_and(|at| at <= now),
                    ),
                    None => continue,
                };
                if due_repaint {
                    if let Some(entry) = core.maps.get_mut(&id) {
                        entry.repaint_at = None;
                        if entry.core.repaint_at().is_some() && entry.core.frame_clock().held().is_none() {
                            entry.core.trigger_repaint();
                        }
                    }
                    crate::map::flush(core, id, &mut outbox);
                } else if needs_flush {
                    crate::map::flush(core, id, &mut outbox);
                }
                if let Some(at) = core.maps.get(&id).and_then(|entry| entry.repaint_at) {
                    earliest = Some(earliest.map_or(at, |prev| prev.min(at)));
                }
            }
            (true, earliest, outbox)
        };
        if let Some(at) = next_repaint {
            crate::web::pump::wake_at(at);
        }
        let spare = outbox.deliver();
        if let Ok(mut slot) = shared.core.try_borrow_mut()
            && let Some(core) = slot.as_mut()
        {
            core.spare_deliveries = spare;
        }
        alive
    }

    pub(crate) fn map_released(&self) {
        let shut_down = {
            let mut lifecycle = self.lifecycle.lock();
            lifecycle.live_maps -= 1;
            let shut_down = lifecycle.released && lifecycle.live_maps == 0 && !lifecycle.shut_down;
            lifecycle.shut_down |= shut_down;
            shut_down
        };
        if shut_down {
            self.shut_down();
        }
    }

    fn shut_down(&self) {
        if let Ok(mut slot) = self.core.try_borrow_mut() {
            let core = slot.take();
            drop(slot);
            drop(core);
        }
        let deferred = std::mem::take(&mut *self.deferred_deliveries.lock());
        if !deferred.is_empty() {
            Outbox { deliveries: deferred }.deliver();
        }
    }
}

impl Drop for RuntimeShared {
    /// Shuts the runtime down unless it has, then waits for its thread as
    /// `thread_end` drops.
    fn drop(&mut self) {
        if !self.lifecycle.get_mut().shut_down {
            #[cfg(not(target_family = "wasm"))]
            self.shut_down(None);
            #[cfg(target_family = "wasm")]
            self.shut_down();
        }
    }
}

/// The error of a call that needs the cache database, on a runtime without one.
#[cfg(not(has_cache_database))]
pub(crate) fn no_database() -> Error {
    crate::rt_err!(Unsupported, "mln-rs was built without its `sqlite-cache` feature, so it has no cache database")
}

#[cfg(not(target_family = "wasm"))]
fn font_face_engine() -> Arc<dyn FontFaceEngine> {
    mln_engine::text::font_face_engine::default_engine()
}

#[cfg(target_family = "wasm")]
fn font_face_engine() -> Arc<dyn FontFaceEngine> {
    Arc::new(crate::web::shaper::ShaperModuleEngine)
}

/// The most worker threads of a runtime's pool.
#[cfg(not(target_family = "wasm"))]
const POOL_THREADS: usize = 4;

/// The pool of a new runtime.
#[cfg(not(target_family = "wasm"))]
fn runtime_pool() -> Pool {
    Pool::new(POOL_THREADS)
}

/// The pool of a new runtime: in the browser, one without threads, which
/// the instance's pump runs.
#[cfg(target_family = "wasm")]
fn runtime_pool() -> Pool {
    Pool::local()
}

fn released() -> Error {
    crate::rt_err!(InvalidState, "the runtime was released")
}

/// The work of a runtime's thread, which owns the runtime's state: `None`
/// once the runtime shut down.
#[cfg(not(target_family = "wasm"))]
pub(crate) type CoreQueue = Queue<Option<RuntimeCore>>;

/// Where a runtime's background work runs, and where its results come back.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone)]
pub(crate) struct Background {
    pub(crate) pool: Pool,
    pub(crate) queue: CoreQueue,
}

/// All work dispatched to the runtime's thread through a single concrete enum.
#[cfg(has_cache_database)]
pub(crate) type OfflineCommandFn = Box<dyn FnOnce(&RegionDatabase, &RuntimeCore) + Send>;

#[cfg(not(target_family = "wasm"))]
pub(crate) enum RuntimeTask {
    CreateMap {
        id: MapId,
        options: Box<MapOptions>,
        published: Arc<Published>,
        resolver: Resolver<Applied>,
    },
    SetEventHandler {
        handler: Option<EventHandler>,
        resolver: Resolver<()>,
    },
    ReplaceProvider {
        provider: Option<Box<dyn ResourceProvider>>,
        resolver: Resolver<()>,
    },
    SetResourceTransform {
        transform: Option<ResourceTransform>,
        resolver: Resolver<()>,
    },
    SetHttpHeaderTransform {
        transform: HttpHeaderTransform,
        resolver: Resolver<()>,
    },
    #[cfg(any(has_cache_database, has_memory_cache))]
    CacheDatabaseOp {
        operation: CacheDatabaseOperation,
        resolver: Resolver<()>,
    },
    #[cfg(any(has_cache_database, has_memory_cache))]
    SetMaxAmbientCacheSize {
        size: u64,
        resolver: Resolver<()>,
    },
    #[cfg(has_cache_database)]
    OfflineCommand(OfflineCommandFn),
    #[cfg(has_cache_database)]
    SendEvent(RuntimeEvent),
    MapOp {
        id: MapId,
        sequence: u64,
        op: Box<crate::map::MapOp>,
        resolver: ResolverInner,
    },
    MapRemove {
        id: MapId,
        done: Option<Resolver<()>>,
    },
    MapBindSession(crate::map::BindSessionTask),
    MapUnbindSession {
        map_id: MapId,
        id: crate::render::SessionId,
        finish: Option<crate::map::FinishGuard>,
    },
    MapResizeForSession(crate::map::ResizeForSessionTask),
    MapSampleFrame(MapId),
    MapFlushIfPending {
        id: MapId,
        flag: crate::map::FlushFlag,
    },
    MapRepaint(MapId),
    MapInstallGeoJson(Box<crate::style::InstallGeoJson>),
}

/// Posts `task` to the runtime thread that runs `queue`.
#[cfg(not(target_family = "wasm"))]
fn post_core(queue: &CoreQueue, task: RuntimeTask, in_burst: bool) {
    queue.post(move |core| run_task(core, task, in_burst));
}

/// Posts `task` to the runtime thread that runs `queue`, outside bursts.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn post_task(queue: &CoreQueue, task: RuntimeTask) {
    post_core(queue, task, false);
}

/// Posts `task` to the runtime thread that runs `queue`, to run once
/// `deadline` passed.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn post_task_at(queue: &CoreQueue, deadline: Instant, task: RuntimeTask) -> TimedTask {
    queue.post_at(deadline, move |core| run_task(core, task, false))
}

/// Runs `task` on the runtime's state, then delivers what it sends to the
/// host. A task that comes after the runtime shut down drops (which cancels
/// its completions), except `MapRemove`, whose completion resolves with `Ok`.
/// A task that [`RuntimeShared::post_task`] sent runs in its burst.
#[cfg(not(target_family = "wasm"))]
fn run_task(core: &mut Option<RuntimeCore>, task: RuntimeTask, in_burst: bool) {
    let Some(state) = core.as_mut() else {
        if let RuntimeTask::MapRemove { done: Some(done), .. } = task {
            done.resolve(Ok(()));
        }
        return;
    };
    let mut outbox = Outbox { deliveries: std::mem::take(&mut state.spare_deliveries) };
    let ran = mln_engine::exec::panic::catch(|| {
        if in_burst {
            state.begin_burst_task();
        }
        dispatch_task(state, task, &mut outbox);
        if in_burst {
            state.end_burst_task(&mut outbox);
        }
    });
    match ran {
        Ok(()) => state.spare_deliveries = outbox.deliver(),
        #[cfg(not(panic = "abort"))]
        Err(message) => {
            fail(core, &message);
            outbox.deliver();
        }
        #[cfg(panic = "abort")]
        Err(_) => {}
    }
}

#[cfg(not(target_family = "wasm"))]
fn dispatch_task(core: &mut RuntimeCore, task: RuntimeTask, outbox: &mut Outbox) {
    match task {
        RuntimeTask::CreateMap { id, options, published, resolver } => {
            crate::map::create(core, id, &options, published, resolver, outbox);
        }
        RuntimeTask::SetEventHandler { handler, resolver } => {
            let previous = match handler {
                Some(handler) => core.event_handler.replace(handler),
                None => core.event_handler.take(),
            };
            outbox.drop_event_handler(previous);
            outbox.resolve(resolver, Ok(()));
        }
        RuntimeTask::ReplaceProvider { provider, resolver } => {
            let previous = core.hooks.set_provider(provider);
            outbox.drop_provider(previous);
            outbox.resolve(resolver, Ok(()));
        }
        RuntimeTask::SetResourceTransform { transform, resolver } => {
            let is_set = transform.is_some();
            core.online().set_resource_transform(transform);
            core.hooks.set_transform_set(is_set);
            outbox.resolve(resolver, Ok(()));
        }
        RuntimeTask::SetHttpHeaderTransform { transform, resolver } => {
            core.online().set_http_header_transform(transform);
            outbox.resolve(resolver, Ok(()));
        }
        #[cfg(has_memory_cache)]
        RuntimeTask::CacheDatabaseOp { operation, resolver } => {
            let cache = core.memory_cache();
            match operation {
                CacheDatabaseOperation::Clear | CacheDatabaseOperation::Reset => cache.clear_ambient_cache(),
                CacheDatabaseOperation::Invalidate => cache.invalidate_ambient_cache(),
                CacheDatabaseOperation::Pack => {}
            }
            outbox.resolve(resolver, Ok(()));
        }
        #[cfg(has_cache_database)]
        RuntimeTask::CacheDatabaseOp { operation, resolver } => {
            let database = core.database();
            let reply = reply_on(core.queue.clone(), resolver);
            match operation {
                CacheDatabaseOperation::Clear => database.clear_ambient_cache(reply),
                CacheDatabaseOperation::Invalidate => database.invalidate_ambient_cache(reply),
                CacheDatabaseOperation::Pack => database.pack_database(reply),
                CacheDatabaseOperation::Reset => database.reset_database(reply),
            }
        }
        #[cfg(has_memory_cache)]
        RuntimeTask::SetMaxAmbientCacheSize { size, resolver } => {
            core.memory_cache().set_maximum_ambient_cache_size(size);
            outbox.resolve(resolver, Ok(()));
        }
        #[cfg(has_cache_database)]
        RuntimeTask::SetMaxAmbientCacheSize { size, resolver } => {
            core.database().set_maximum_ambient_cache_size(size, reply_on(core.queue.clone(), resolver));
        }
        #[cfg(has_cache_database)]
        RuntimeTask::OfflineCommand(command) => {
            command(core.database(), core);
        }
        #[cfg(has_cache_database)]
        RuntimeTask::SendEvent(event) => {
            core.send_events(vec![event], outbox);
        }
        RuntimeTask::MapOp { id, sequence, op, resolver } => {
            crate::map::execute_op(core, id, sequence, *op, resolver, outbox);
        }
        RuntimeTask::MapRemove { id, done } => {
            crate::map::remove(core, id, done, outbox);
        }
        RuntimeTask::MapBindSession(task) => {
            crate::map::execute_bind_session(core, task, outbox);
        }
        RuntimeTask::MapUnbindSession { map_id, id, finish } => {
            crate::map::unbind(core, map_id, id);
            drop(finish);
        }
        RuntimeTask::MapResizeForSession(task) => {
            crate::map::execute_resize_for_session(core, task, outbox);
        }
        RuntimeTask::MapSampleFrame(id) => {
            crate::map::sample_frame(core, id, outbox);
        }
        RuntimeTask::MapFlushIfPending { id, flag } => {
            if flag.is_set() {
                crate::map::flush(core, id, outbox);
            }
        }
        RuntimeTask::MapRepaint(id) => {
            crate::map::repaint(core, id, outbox);
        }
        RuntimeTask::MapInstallGeoJson(install) => {
            crate::style::install_geojson(core, *install, outbox);
        }
    }
}

/// Stops the runtime after a panic in its work, a bug in the library: its
/// state drops, as at a shutdown, which cancels the completions of the
/// commands that it held, and the commands sent from now on fail.
#[cfg(all(not(panic = "abort"), not(target_family = "wasm")))]
fn fail(core: &mut Option<RuntimeCore>, message: &str) {
    let Some(state) = core.take() else { return };
    let error = Error::failed(format!("the runtime stopped after a panic in the library: {message}"));
    tracing::error!(target: log_target::CRASH, error = message, "The runtime stopped after a panic in the library");
    let _ = state.failure.set(error);
    // The panic may have left the state half-changed, so its drop may panic
    // too.
    let _ = mln_engine::exec::panic::catch(move || drop(state));
}

/// An item queued in an [`Outbox`], delivered once the runtime or session lock
/// is released.
pub(crate) enum Delivery {
    Resolve(ResolverInner, Result<BoxedValue, Error>),
    Events(EventHandler, Vec<RuntimeEvent>),
    DropEventHandler(EventHandler),
    DropProvider(Box<dyn ResourceProvider>),
    Custom(Box<dyn FnOnce() + Send>),
}

/// What a task sends to the host: event batches and results, in order. They
/// go out once the task is done with the runtime's state, so host code that
/// runs never finds it borrowed.
#[derive(Default)]
pub(crate) struct Outbox {
    pub(crate) deliveries: Vec<Delivery>,
}

impl Outbox {
    #[inline]
    pub(crate) fn push(&mut self, delivery: impl FnOnce() + Send + 'static) {
        self.push_boxed(Box::new(delivery));
    }

    #[inline(never)]
    fn push_boxed(&mut self, delivery: Box<dyn FnOnce() + Send>) {
        self.deliveries.push(Delivery::Custom(delivery));
    }

    pub(crate) fn resolve<T: Send + 'static>(&mut self, resolver: Resolver<T>, result: Result<T, Error>) {
        self.resolve_inner(resolver.into_inner(), crate::completion::box_result(result));
    }

    #[inline(never)]
    pub(crate) fn resolve_inner(&mut self, resolver: ResolverInner, result: Result<BoxedValue, Error>) {
        // A success whose result is discarded runs nothing.
        if resolver.discards() && result.is_ok() {
            return resolver.resolve(result);
        }
        self.deliveries.push(Delivery::Resolve(resolver, result));
    }

    fn drop_event_handler(&mut self, handler: Option<EventHandler>) {
        if let Some(handler) = handler {
            self.deliveries.push(Delivery::DropEventHandler(handler));
        }
    }

    fn drop_provider(&mut self, provider: Option<Box<dyn ResourceProvider>>) {
        if let Some(provider) = provider {
            self.deliveries.push(Delivery::DropProvider(provider));
        }
    }

    /// Delivers what the outbox holds, and returns its emptied buffer.
    pub(crate) fn deliver(mut self) -> Vec<Delivery> {
        for delivery in self.deliveries.drain(..) {
            match delivery {
                Delivery::Resolve(resolver, result) => resolver.resolve(result),
                Delivery::Events(handler, events) => handler(&events),
                Delivery::DropEventHandler(handler) => drop(handler),
                Delivery::DropProvider(provider) => drop(provider),
                Delivery::Custom(delivery) => delivery(),
            }
        }
        self.deliveries
    }
}

/// The runtime's state, on its thread.
pub(crate) struct RuntimeCore {
    /// Declared first, so the maps go before the file sources they use.
    pub(crate) maps: VecMap<MapId, MapEntry>,
    pub(crate) event_handler: Option<EventHandler>,
    hooks: Arc<ResourceHooks>,
    resource_options: ResourceOptions,
    /// The runtime's file sources, made at their first use and held for the
    /// runtime's life, so that each map, and each transform, finds the same
    /// ones. A runtime that never loads a resource starts none of their
    /// threads.
    loader: OnceCell<Arc<dyn FileSource>>,
    #[cfg(has_cache_database)]
    database: OnceCell<Arc<RegionDatabase>>,
    /// The in-memory ambient cache, used instead of the cache database.
    #[cfg(has_memory_cache)]
    memory_cache: OnceCell<Arc<mln_engine::storage::MemoryCache>>,
    /// The library's own network loading, behind the host's provider.
    online: OnceCell<Arc<OnlineFileSource>>,
    /// What the library's own network loading follows and, in the browser,
    /// looks in first.
    network_options: NetworkOptions,
    network: OnceCell<Arc<dyn FileSource>>,
    /// The runtime's thread's work.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) queue: CoreQueue,
    pub(crate) registry: Arc<Registry>,
    /// [`RuntimeShared::pool`].
    pub(crate) pool: Pool,
    /// [`RuntimeShared::queued`].
    #[cfg(not(target_family = "wasm"))]
    queued: Arc<AtomicUsize>,
    /// [`RuntimeShared::failure`].
    #[cfg(all(not(panic = "abort"), not(target_family = "wasm")))]
    failure: Arc<OnceLock<Error>>,
    /// The tasks of the burst in progress that haven't finished.
    #[cfg(not(target_family = "wasm"))]
    burst_left: usize,
    /// Whether the maps hold their updates back for the burst.
    #[cfg(not(target_family = "wasm"))]
    holding: bool,
    /// The buffer of the outbox that the next task takes, so that each task
    /// reuses the last one's.
    pub(crate) spare_deliveries: Vec<Delivery>,
    /// Keeps the runtime's pool and flush/timer step registered on `web::pump`
    /// until the runtime shuts down.
    #[cfg(target_family = "wasm")]
    pump_pool: Option<crate::web::pump::PoolGuard>,
    #[cfg(target_family = "wasm")]
    pump_step: Option<crate::web::pump::Step>,
}

impl Drop for RuntimeCore {
    /// Stops the file sources' threads, and waits for them, after the maps
    /// have gone.
    fn drop(&mut self) {
        self.maps.clear();
        #[cfg(has_cache_database)]
        if let Some(database) = self.database.get() {
            database.shut_down();
        }
        if let Some(online) = self.online.get() {
            online.shut_down();
        }
    }
}

/// What the library's own network loading of a runtime follows.
struct NetworkOptions {
    status: Arc<NetworkStatus>,
    /// Keeps the process-global OS network monitor running while this runtime
    /// uses [`NetworkController::global`].
    _guard: Option<NetworkGuard>,
    #[cfg(not(target_family = "wasm"))]
    user_agent: Option<String>,
    /// [`RuntimeOptions::fetch_preloads`].
    #[cfg(target_family = "wasm")]
    fetch_preloads: Option<js_sys::Function>,
}

impl RuntimeCore {
    fn new(
        (resource_options, loader): (ResourceOptions, Option<Arc<dyn FileSource>>),
        network_options: NetworkOptions,
        #[cfg(not(target_family = "wasm"))] queue: CoreQueue,
        #[cfg(not(target_family = "wasm"))] queued: Arc<AtomicUsize>,
        #[cfg(all(not(panic = "abort"), not(target_family = "wasm")))] failure: Arc<OnceLock<Error>>,
        registry: Arc<Registry>,
        pool: Pool,
    ) -> Self {
        RuntimeCore {
            maps: VecMap::new(),
            event_handler: None,
            hooks: Arc::new(ResourceHooks::default()),
            resource_options,
            loader: loader.map_or_else(OnceCell::new, OnceCell::from),
            #[cfg(has_cache_database)]
            database: OnceCell::new(),
            #[cfg(has_memory_cache)]
            memory_cache: OnceCell::new(),
            online: OnceCell::new(),
            network_options,
            network: OnceCell::new(),
            #[cfg(not(target_family = "wasm"))]
            queue,
            registry,
            pool,
            #[cfg(not(target_family = "wasm"))]
            queued,
            #[cfg(all(not(panic = "abort"), not(target_family = "wasm")))]
            failure,
            #[cfg(not(target_family = "wasm"))]
            burst_left: 0,
            #[cfg(not(target_family = "wasm"))]
            holding: false,
            spare_deliveries: Vec::new(),
            #[cfg(target_family = "wasm")]
            pump_pool: None,
            #[cfg(target_family = "wasm")]
            pump_step: None,
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn begin_burst_task(&mut self) {
        let queued = self.queued.fetch_sub(1, Ordering::SeqCst);
        if self.burst_left == 0 {
            self.burst_left = queued;
            self.holding = queued > 1;
            if self.holding {
                self.maps.values_mut().for_each(|entry| entry.core.hold_updates());
            }
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn end_burst_task(&mut self, outbox: &mut Outbox) {
        self.burst_left = self.burst_left.saturating_sub(1);
        if self.burst_left > 0 || !std::mem::take(&mut self.holding) {
            return;
        }
        let mut ids = Vec::with_capacity(self.maps.len());
        for (&id, _) in &self.maps {
            ids.push(id);
        }
        for id in ids {
            if let Some(entry) = self.maps.get_mut(&id) {
                entry.core.release_updates();
            }
            crate::map::flush(self, id, outbox);
            if let Some(entry) = self.maps.get_mut(&id) {
                crate::map::report_held(entry);
            }
        }
    }

    /// Whether the maps hold their updates back for a burst.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn holding_updates(&self) -> bool {
        self.holding
    }

    /// The loader that the runtime's maps share.
    pub(crate) fn loader(&self) -> &Arc<dyn FileSource> {
        self.loader.get_or_init(|| {
            let builder = Loader::builder(&self.pool)
                .asset_path(&self.resource_options.asset_path)
                .network(Arc::clone(self.network()));
            #[cfg(has_cache_database)]
            let builder = builder.database(Arc::<RegionDatabase>::clone(self.database()));
            #[cfg(has_memory_cache)]
            let builder = builder.database(Arc::<mln_engine::storage::MemoryCache>::clone(self.memory_cache()));
            Arc::new(builder.build())
        })
    }

    /// The library's own network loading.
    fn online(&self) -> &Arc<OnlineFileSource> {
        self.online.get_or_init(|| {
            #[cfg(not(target_family = "wasm"))]
            let online = match &self.network_options.user_agent {
                Some(user_agent) => {
                    // Validated in `Runtime::with_parts`.
                    OnlineFileSource::with_user_agent(Arc::clone(&self.network_options.status), user_agent)
                        .unwrap_or_else(|_| OnlineFileSource::new(Arc::clone(&self.network_options.status)))
                }
                None => OnlineFileSource::new(Arc::clone(&self.network_options.status)),
            };
            #[cfg(target_family = "wasm")]
            let online = crate::web::online(
                Arc::clone(&self.network_options.status),
                self.network_options.fetch_preloads.clone(),
            );
            Arc::new(online)
        })
    }

    /// The runtime's network: the host's resource provider, in front of the
    /// library's own loading.
    fn network(&self) -> &Arc<dyn FileSource> {
        self.network
            .get_or_init(|| Arc::new(ProviderFileSource::new(Arc::clone(self.online()), Arc::clone(&self.hooks))))
    }

    /// Where the runtime's background work runs, and its results come back.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn background(&self) -> Background {
        Background { pool: self.pool.clone(), queue: self.queue.clone() }
    }

    /// Sends `events` to the event handler.
    pub(crate) fn send_events(&self, events: Vec<RuntimeEvent>, outbox: &mut Outbox) {
        if events.is_empty() {
            return;
        }
        if let Some(handler) = self.event_handler.clone() {
            outbox.deliveries.push(Delivery::Events(handler, events));
        }
    }

    /// The in-memory ambient cache (`memory-cache` without `sqlite-cache`),
    /// created on first use.
    #[cfg(has_memory_cache)]
    pub(crate) fn memory_cache(&self) -> &Arc<mln_engine::storage::MemoryCache> {
        self.memory_cache.get_or_init(|| Arc::new(mln_engine::storage::MemoryCache::new(&self.pool)))
    }

    /// The cache database, which a runtime has with the `sqlite-cache` feature,
    /// outside the browser.
    #[cfg(has_cache_database)]
    pub(crate) fn database(&self) -> &Arc<RegionDatabase> {
        self.database.get_or_init(|| {
            Arc::new(mln_engine::offline::region_database(
                &self.resource_options.cache_path,
                Some(Arc::clone(self.network())),
                Arc::clone(&self.registry),
            ))
        })
    }
}

/// Delivers a database result on the runtime's thread, so it keeps its
/// place among the runtime's other results and events.
#[cfg(has_cache_database)]
pub(crate) fn reply_on<T: Send + 'static, E: Into<Error>>(
    queue: CoreQueue,
    resolver: Resolver<T>,
) -> impl FnOnce(Result<T, E>) + Send + 'static {
    move |result| {
        let result = result.map_err(Into::into);
        queue.post(move |_| resolver.resolve(result));
    }
}

/// The runtime's resource options, with the cache file created when there
/// is one, so that a path the runtime can't use fails here.
fn resource_options(options: &RuntimeOptions) -> Result<ResourceOptions, Error> {
    let mut resource_options = ResourceOptions::default();
    if let Some(asset_path) = &options.asset_path {
        resource_options.asset_path = utf8(asset_path, "asset path")?.to_owned();
    }
    #[cfg(target_os = "android")]
    if options.asset_path.is_none() {
        resource_options.asset_path = mln_engine::storage::android::APP_ASSETS.to_owned();
    }
    #[cfg(not(has_cache_database))]
    if options.cache_path.is_some() {
        return Err(no_database());
    }
    #[cfg(has_cache_database)]
    if let Some(cache_path) = &options.cache_path {
        let path = utf8(cache_path, "cache path")?;
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(cache_path)
            .map_err(|error| Error::invalid_argument(format!("can't open the cache database {path}: {error}")))?;
        #[cfg(not(target_family = "wasm"))]
        if let Some(parent) = cache_path
            .canonicalize()
            .ok()
            .and_then(|resolved| resolved.parent().map(Path::to_path_buf))
            .or_else(|| cache_path.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf))
        {
            mln_gfx::disk_cache::set_fallback_directory(Some(parent.join("mln-rs-gpu")));
        }
        resource_options.cache_path = path.to_owned();
    }
    Ok(resource_options)
}

fn utf8<'a>(path: &'a Path, what: &str) -> Result<&'a str, Error> {
    #[cfg(target_family = "wasm")]
    let _ = what;
    path.to_str().ok_or_else(|| crate::rt_err!(InvalidArgument, "the {what} {} isn't UTF-8", path.display()))
}

impl Runtime {
    /// Starts a runtime and its thread, with the built-in registrations.
    pub fn new(options: &RuntimeOptions) -> Result<Runtime, Error> {
        Self::with_registry(options, mln_builtins::registry())
    }

    /// Starts a runtime and its thread, whose maps parse their styles
    /// against `registry`, and whose renderers and tile workers use it.
    pub fn with_registry(options: &RuntimeOptions, registry: Arc<Registry>) -> Result<Runtime, Error> {
        Self::with_parts(options, registry, runtime_pool(), None)
    }

    /// Starts a runtime as [`with_registry`](Self::with_registry) does.
    ///
    /// Tiles lay out directly in-process on `Pool::local()`, so `plan` is a
    /// compatibility parameter and is ignored.
    #[cfg(target_family = "wasm")]
    pub fn with_registry_and_web_worker_plan(
        options: &RuntimeOptions,
        registry: Arc<Registry>,
        _plan: crate::web::WebWorkerRegistryPlan,
    ) -> Result<Runtime, Error> {
        Self::with_registry(options, registry)
    }

    /// Starts a runtime as [`with_registry`](Self::with_registry) does,
    /// whose background work runs on `pool`, and whose maps load through
    /// `loader` when it is set.
    pub(crate) fn with_parts(
        options: &RuntimeOptions,
        registry: Arc<Registry>,
        pool: Pool,
        loader: Option<Arc<dyn FileSource>>,
    ) -> Result<Runtime, Error> {
        let resource_options = resource_options(options)?;
        if let Some(user_agent) = &options.user_agent {
            OnlineFileSource::validate_user_agent(user_agent)?;
        }
        let (status, guard) = if let Some(status) = &options.network_status {
            (Arc::clone(status), None)
        } else {
            let controller = NetworkController::global();
            (Arc::clone(controller.status()), Some(controller.acquire()))
        };
        let network_options = NetworkOptions {
            status,
            _guard: guard,
            #[cfg(not(target_family = "wasm"))]
            user_agent: options.user_agent.clone(),
            #[cfg(target_family = "wasm")]
            fetch_preloads: options.fetch_preloads.clone(),
        };

        #[cfg(not(target_family = "wasm"))]
        {
            let queued = Arc::new(AtomicUsize::new(0));
            #[cfg(not(panic = "abort"))]
            let failure = Arc::new(OnceLock::new());
            let queue = CoreQueue::default();
            #[cfg(not(panic = "abort"))]
            {
                let failing = queue.downgrade();
                pool.set_panic_handler(Some(Arc::new(move |message| {
                    if let Some(queue) = failing.upgrade() {
                        queue.post(move |core| fail(core, &message));
                    }
                })));
            }
            let (thread, thread_end) = Self::start(
                (resource_options, loader),
                network_options,
                queue.clone(),
                Arc::clone(&queued),
                #[cfg(not(panic = "abort"))]
                Arc::clone(&failure),
                Arc::clone(&registry),
                pool.clone(),
            )?;
            let detached_sessions = DetachedSessions::new(queue.downgrade());
            Ok(Runtime {
                shared: Arc::new(RuntimeShared {
                    queue,
                    queued,
                    thread,
                    lifecycle: Mutex::new(Lifecycle { released: false, live_maps: 0, shut_down: false }),
                    #[cfg(not(panic = "abort"))]
                    failure,
                    next_map_id: AtomicU64::new(1),
                    glyph_cache: Arc::default(),
                    font_face_engine: font_face_engine(),
                    registry,
                    pool,
                    detached_sessions,
                    tile_worker_instances: AtomicUsize::new(0),
                    thread_end,
                }),
            })
        }

        #[cfg(target_family = "wasm")]
        {
            pool.set_waker(Some(crate::web::pump::waker()));
            let pump_pool = crate::web::pump::add_pool(pool.clone());
            let mut core =
                RuntimeCore::new((resource_options, loader), network_options, Arc::clone(&registry), pool.clone());
            core.pump_pool = Some(pump_pool);
            let shared = Arc::new(RuntimeShared {
                core: crate::web::WasmRefCell::new(Some(core)),
                deferred_deliveries: Mutex::new(Vec::new()),
                lifecycle: Mutex::new(Lifecycle { released: false, live_maps: 0, shut_down: false }),
                next_map_id: AtomicU64::new(1),
                glyph_cache: Arc::default(),
                font_face_engine: font_face_engine(),
                registry,
                pool,
            });
            let weak = Arc::downgrade(&shared);
            let step = crate::web::pump::add(move || RuntimeShared::pump_step(&weak));
            if let Some(core) = shared.core.borrow_mut().as_mut() {
                core.pump_step = Some(step);
            }
            Ok(Runtime { shared })
        }
    }

    /// Builds the runtime's state on a thread of its own, which owns it and
    /// runs `queue` until the runtime shuts down.
    #[cfg(not(target_family = "wasm"))]
    fn start(
        (resource_options, loader): (ResourceOptions, Option<Arc<dyn FileSource>>),
        network_options: NetworkOptions,
        queue: CoreQueue,
        queued: Arc<AtomicUsize>,
        #[cfg(not(panic = "abort"))] failure: Arc<OnceLock<Error>>,
        registry: Arc<Registry>,
        pool: Pool,
    ) -> Result<(ThreadId, Option<Joined>), Error> {
        let thread = mln_engine::exec::thread::spawn("Runtime", move || {
            let own_pool = pool.clone();
            let mut core = Some(RuntimeCore::new(
                (resource_options, loader),
                network_options,
                queue.clone(),
                queued,
                #[cfg(not(panic = "abort"))]
                failure,
                registry,
                pool,
            ));
            queue.run(&mut core);
            queue.close();
            drop(core);
            own_pool.shut_down();
        })
        .map_err(|error| Error::failed(format!("can't start the runtime's thread: {error}")))?;
        let thread_id = thread.thread().id();
        Ok((thread_id, Some(Joined::new(thread))))
    }

    /// What the runtime's maps parse against, their renderers draw and
    /// their tile workers lay out.
    #[must_use]
    pub fn registry(&self) -> &Arc<Registry> {
        &self.shared.registry
    }

    /// Checks that the runtime is live and creates a unit completion.
    #[cfg(not(target_family = "wasm"))]
    fn prepare_unit(&self) -> Result<(Completion<()>, Resolver<()>), Error> {
        self.shared.check_live()?;
        Ok(self.shared.completion())
    }

    /// Creates a map on the runtime.
    #[cfg_attr(
        target_family = "wasm",
        expect(clippy::needless_pass_by_value, reason = "public API takes MapOptions by value")
    )]
    pub fn create_map(&self, options: MapOptions) -> Result<(Map, Completion<Applied>), Error> {
        let size = options.map.size;
        let pixel_ratio = options.map.pixel_ratio;
        if size.is_empty() {
            return Err(crate::rt_err!(InvalidArgument, "the map's size must not be empty"));
        }
        if !pixel_ratio.is_finite() || pixel_ratio <= 0.0 {
            return Err(crate::rt_err!(InvalidArgument, "the map's pixel ratio must be finite and positive"));
        }
        self.shared.check_running()?;
        {
            let mut lifecycle = self.shared.lifecycle.lock();
            if lifecycle.released {
                return Err(released());
            }
            lifecycle.live_maps += 1;
        }
        if options.system_fonts {
            mln_engine::text::system_fonts::prefetch();
        }
        let id = MapId(self.shared.next_map_id.fetch_add(1, Ordering::Relaxed));
        let published = Arc::new(Published::new(options.event_mask));
        let map = Map::new(MapShared::new(id, Arc::clone(&self.shared), &options, Arc::clone(&published)));
        #[cfg(not(target_family = "wasm"))]
        {
            let (completion, resolver) = self.shared.completion();
            self.shared.post_task(RuntimeTask::CreateMap { id, options: Box::new(options), published, resolver });
            Ok((map, completion))
        }
        #[cfg(target_family = "wasm")]
        {
            let mut published = Some(published);
            let mut result = None;
            self.shared.with_core_deferred_dyn(&mut |core, outbox| {
                if let Some(published) = published.take() {
                    result = Some(crate::map::create_direct(core, id, &options, published, outbox));
                }
            });
            let result = result.unwrap_or_else(|| Err(crate::map::missing_map()));
            Ok((map, Completion::ready(result)))
        }
    }

    #[cfg(target_family = "wasm")]
    #[inline(never)]
    fn run_unit_cmd(&self, f: &mut dyn FnMut(&mut RuntimeCore, &mut Outbox)) -> Result<Completion<()>, Error> {
        self.shared.check_live()?;
        self.shared.with_core_dyn(f);
        Ok(Completion::ready(Ok(())))
    }

    /// Sends the events of the runtime and its maps to `handler`, in batches
    /// on the runtime's thread. It replaces the handler before.
    pub fn set_event_handler(
        &self,
        handler: impl Fn(&[RuntimeEvent]) + Send + Sync + 'static,
    ) -> Result<Completion<()>, Error> {
        self.replace_event_handler(Some(Arc::new(handler)))
    }

    /// Stops sending events to a handler.
    pub fn clear_event_handler(&self) -> Result<Completion<()>, Error> {
        self.replace_event_handler(None)
    }

    fn replace_event_handler(&self, handler: Option<EventHandler>) -> Result<Completion<()>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            let (completion, resolver) = self.prepare_unit()?;
            self.shared.post_task(RuntimeTask::SetEventHandler { handler, resolver });
            Ok(completion)
        }
        #[cfg(target_family = "wasm")]
        {
            let mut handler = handler;
            self.run_unit_cmd(&mut |core, outbox| {
                let previous = match handler.take() {
                    Some(handler) => core.event_handler.replace(handler),
                    None => core.event_handler.take(),
                };
                outbox.drop_event_handler(previous);
            })
        }
    }

    /// Serves the runtime's network requests that `provider` serves through
    /// it, and the rest as usual. It replaces the provider before.
    pub fn set_resource_provider(&self, provider: impl ResourceProvider) -> Result<Completion<()>, Error> {
        self.replace_provider(Some(Box::new(provider)))
    }

    /// Removes the resource provider, so the library loads every request
    /// itself.
    pub fn clear_resource_provider(&self) -> Result<Completion<()>, Error> {
        self.replace_provider(None)
    }

    fn replace_provider(&self, provider: Option<Box<dyn ResourceProvider>>) -> Result<Completion<()>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            let (completion, resolver) = self.prepare_unit()?;
            self.shared.post_task(RuntimeTask::ReplaceProvider { provider, resolver });
            Ok(completion)
        }
        #[cfg(target_family = "wasm")]
        {
            let mut provider = provider;
            self.run_unit_cmd(&mut |core, outbox| {
                let previous = core.hooks.set_provider(provider.take());
                outbox.drop_provider(previous);
            })
        }
    }

    /// Rewrites the URLs of the runtime's network requests before they go out.
    pub fn set_resource_transform(
        &self,
        transform: impl Fn(Kind, &str, FinishedCallback) + Send + Sync + 'static,
    ) -> Result<Completion<()>, Error> {
        self.replace_resource_transform(Some(Arc::new(transform)))
    }

    /// Stops rewriting request URLs.
    pub fn clear_resource_transform(&self) -> Result<Completion<()>, Error> {
        self.replace_resource_transform(None)
    }

    #[inline(never)]
    fn replace_resource_transform(&self, transform: Option<ResourceTransform>) -> Result<Completion<()>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            let (completion, resolver) = self.prepare_unit()?;
            self.shared.post_task(RuntimeTask::SetResourceTransform { transform, resolver });
            Ok(completion)
        }
        #[cfg(target_family = "wasm")]
        {
            let mut transform = transform;
            self.run_unit_cmd(&mut |core, _outbox| {
                let transform = transform.take();
                let is_set = transform.is_some();
                core.online().set_resource_transform(transform);
                core.hooks.set_transform_set(is_set);
            })
        }
    }

    /// Adds the headers that `transform` returns to the runtime's HTTP requests.
    pub fn set_http_header_transform(
        &self,
        transform: impl Fn(Kind, &str) -> HttpHeaders + Send + Sync + 'static,
    ) -> Result<Completion<()>, Error> {
        let transform = HttpHeaderTransform::new(Some(Arc::new(move |kind: Kind, url: &str| {
            crate::resources::sanitize_headers(transform(kind, url))
        })));
        self.replace_http_header_transform(transform)
    }

    /// Stops adding headers to HTTP requests.
    pub fn clear_http_header_transform(&self) -> Result<Completion<()>, Error> {
        self.replace_http_header_transform(HttpHeaderTransform::default())
    }

    #[inline(never)]
    fn replace_http_header_transform(&self, transform: HttpHeaderTransform) -> Result<Completion<()>, Error> {
        #[cfg(not(target_family = "wasm"))]
        {
            let (completion, resolver) = self.prepare_unit()?;
            self.shared.post_task(RuntimeTask::SetHttpHeaderTransform { transform, resolver });
            Ok(completion)
        }
        #[cfg(target_family = "wasm")]
        {
            let mut transform = Some(transform);
            self.run_unit_cmd(&mut |core, _outbox| {
                if let Some(transform) = transform.take() {
                    core.online().set_http_header_transform(transform);
                }
            })
        }
    }

    /// Runs a maintenance action on the cache database.
    #[cfg(not(any(has_cache_database, has_memory_cache)))]
    #[expect(clippy::unused_self, reason = "the call of a runtime with a cache")]
    pub fn run_cache_database_operation(&self, operation: CacheDatabaseOperation) -> Result<Completion<()>, Error> {
        let _ = operation;
        Err(no_database())
    }

    /// Runs a maintenance action on the cache database or in-memory ambient cache.
    #[cfg(any(has_cache_database, has_memory_cache))]
    pub fn run_cache_database_operation(&self, operation: CacheDatabaseOperation) -> Result<Completion<()>, Error> {
        let (completion, resolver) = self.prepare_unit()?;
        self.shared.post_task(RuntimeTask::CacheDatabaseOp { operation, resolver });
        Ok(completion)
    }

    /// Limits the ambient cache to `size` bytes.
    #[cfg(not(any(has_cache_database, has_memory_cache)))]
    #[expect(clippy::unused_self, reason = "the call of a runtime with a cache")]
    pub fn set_maximum_ambient_cache_size(&self, size: u64) -> Result<Completion<()>, Error> {
        let _ = size;
        Err(no_database())
    }

    /// Limits the ambient cache to `size` bytes. Offline regions don't count
    /// toward it.
    #[cfg(any(has_cache_database, has_memory_cache))]
    pub fn set_maximum_ambient_cache_size(&self, size: u64) -> Result<Completion<()>, Error> {
        let (completion, resolver) = self.prepare_unit()?;
        self.shared.post_task(RuntimeTask::SetMaxAmbientCacheSize { size, resolver });
        Ok(completion)
    }

    /// The offline regions in the runtime's cache database.
    #[must_use]
    pub fn offline(&self) -> Offline<'_> {
        Offline::new(self)
    }

    /// Shuts the runtime down. The completion reports when its thread has
    /// let go of its maps' resources, its file sources, its worker pool, and
    /// any released core-worker render sessions' threads (joining those
    /// threads, subject to the 1-second cap on stuck HTTP lookups/connects).
    /// Only the runtime's own thread still returns after delivering the
    /// completion.
    ///
    /// Fails with [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) while the
    /// runtime has maps that aren't released, or when the runtime was
    /// released already. Every call on the runtime fails the same way after.
    pub fn release(&self) -> Result<Completion<()>, Error> {
        {
            let mut lifecycle = self.shared.lifecycle.lock();
            if lifecycle.released {
                return Err(released());
            }
            if lifecycle.live_maps > 0 {
                return Err(crate::rt_err!(InvalidState, "release the runtime's maps first"));
            }
            lifecycle.released = true;
            lifecycle.shut_down = true;
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.shared.detach_thread();
            let (session_threads, detached_session_ids) = self.shared.detached_sessions.take_for_release();
            let (completion, resolver) = Completion::at(Home::RuntimeRelease {
                thread: self.shared.thread,
                pool: self.shared.pool.clone(),
                detached_session_ids,
            });
            self.shared.shut_down(Some(OrderlyRelease { done: resolver, session_threads }));
            Ok(completion)
        }
        #[cfg(target_family = "wasm")]
        {
            self.shared.shut_down();
            Ok(Completion::ready(Ok(())))
        }
    }

    /// Releases the runtime whatever its state, without waiting.
    pub fn dispose(&self) -> Result<(), Error> {
        let shut_down = {
            let mut lifecycle = self.shared.lifecycle.lock();
            if lifecycle.released {
                return Err(released());
            }
            lifecycle.released = true;
            let shut_down = lifecycle.live_maps == 0;
            lifecycle.shut_down |= shut_down;
            shut_down
        };
        #[cfg(not(target_family = "wasm"))]
        {
            self.shared.detach_thread();
            if shut_down {
                self.shared.shut_down(None);
            }
        }
        #[cfg(target_family = "wasm")]
        if shut_down {
            self.shared.shut_down();
        }
        Ok(())
    }

    /// Sends a command for the offline API.
    #[cfg(has_cache_database)]
    pub(crate) fn offline_command<T: Send + 'static>(
        &self,
        command: impl FnOnce(&RegionDatabase, &RuntimeCore, Resolver<T>) + Send + 'static,
    ) -> Result<Completion<T>, Error> {
        self.shared.check_live()?;
        let (completion, resolver) = self.shared.completion();
        self.shared.post_task(RuntimeTask::OfflineCommand(Box::new(move |database, core| {
            command(database, core, resolver);
        })));
        Ok(completion)
    }
}

// Handles cross threads; the core never leaves its own.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Runtime>();
    assert_send_sync::<Map>();
};

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;

    use mln_style::error::ErrorKind;

    use super::{Runtime, RuntimeOptions};

    #[test]
    fn releasing_a_runtime_joins_its_worker_pool_threads() {
        struct SetOnDrop(Arc<AtomicBool>);
        impl Drop for SetOnDrop {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        thread_local! {
            static ENDED: Cell<Option<SetOnDrop>> = const { Cell::new(None) };
        }

        let runtime = Runtime::new(&RuntimeOptions::default()).unwrap();
        let ended = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ended);
        let (started, worker_started) = channel();
        runtime.shared.pool.spawn(move || {
            ENDED.with(|slot| slot.set(Some(SetOnDrop(flag))));
            started.send(()).unwrap();
        });
        worker_started.recv().unwrap();
        runtime.release().unwrap().wait().unwrap();
        assert!(ended.load(Ordering::SeqCst), "the runtime's worker pool thread still ran after release completed");
    }

    #[test]
    fn waiting_on_runtime_release_from_a_pool_worker_fails_instead_of_deadlocking() {
        let runtime = Runtime::new(&RuntimeOptions::default()).unwrap();
        let clone = runtime.clone();
        let (result, outcome) = channel();
        runtime.shared.pool.spawn(move || {
            let released = clone.release().unwrap();
            let err = released.wait().unwrap_err();
            result.send(err.kind).unwrap();
        });
        assert_eq!(outcome.recv().unwrap(), ErrorKind::InvalidState);
    }

    #[test]
    fn releasing_sessions_reaps_their_threads_before_runtime_release() {
        use std::sync::mpsc::Sender;

        use mln_style::size::Size;

        use crate::map::MapOptions;
        use crate::render::{AttachOptions, RenderSession, RenderTarget};

        struct SignalOnDrop(Sender<()>);
        impl Drop for SignalOnDrop {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        thread_local! {
            static SESSION_ENDED: Cell<Option<SignalOnDrop>> = const { Cell::new(None) };
        }

        let runtime = Runtime::new(&RuntimeOptions::default()).unwrap();
        let (map, created) = runtime.create_map(MapOptions::default()).unwrap();
        created.wait().unwrap();

        for detach_first in [false, true] {
            let target = RenderTarget::Offscreen { size: Size::new(16, 16), device: None };
            let (session, attached) = map.attach(target, AttachOptions::default()).unwrap();
            attached.wait().unwrap();

            let (tx, rx) = channel();
            let (installed_tx, installed_rx) = channel();
            session
                .send_then(RenderSession::barrier, move |_| {
                    SESSION_ENDED.with(|slot| slot.set(Some(SignalOnDrop(tx))));
                    installed_tx.send(()).unwrap();
                })
                .unwrap();
            installed_rx.recv().unwrap();

            if detach_first {
                session.detach().unwrap().wait().unwrap();
                rx.recv().unwrap();
                session.release().unwrap().wait().unwrap();
            } else {
                session.release().unwrap().wait().unwrap();
                rx.recv().unwrap();
            }
            // A command posted after `on_thread_exit` / `track` runs after `join_one`
            // on the FIFO runtime queue, so the handle must already be reaped.
            runtime.clear_event_handler().unwrap().wait().unwrap();
            assert_eq!(
                runtime.shared.detached_sessions.len(),
                0,
                "detached session handle was not reaped while runtime stayed alive (detach_first={detach_first})"
            );
        }

        map.release().unwrap().wait().unwrap();
        runtime.release().unwrap().wait().unwrap();
    }
}
