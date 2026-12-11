//! The map side of tile workers in other Web Workers: `mln_engine`'s
//! `WorkerInstances` over a `MessagePort` to each, whose other end a Web
//! Worker serves with [`tile_worker::serve`](super::tile_worker::serve).
//!
//! A request goes as its frame, and a batch of replies comes back as an
//! array of them (`frames`). A request's payloads are the tiles' encoded
//! data; a reply's are pixels, vertices and indices as `Uint8Array`s, and
//! raster tiles' images as the `ImageBitmap`s the browser decoded them into.
//! A Web Worker whose instance panicked sends `{fatal: message}` instead:
//! its jobs are lost, and a new Web Worker takes its place if the map side
//! can start one. So are they when a batch is malformed, or when a request
//! can't be posted.

use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use mln_style::hash::HashMap;
use parking_lot::Mutex;
use wasm_bindgen::prelude::*;

use crate::Registry;
use crate::worker::worker_codec::{Encoded, RemoteWorkers, ReplySink, WorkerInstances};

/// A standalone WebAssembly plugin to instantiate in each tile worker Web
/// Worker connected by a runtime.
#[derive(Clone, Debug, PartialEq)]
pub struct WebWorkerPlugin {
    /// The compiled `WebAssembly.Module` of the plugin.
    pub module: JsValue,
    /// The configuration bytes passed to the plugin's entry point.
    pub config: Vec<u8>,
}

/// One step of rebuilding a custom registry inside each tile worker Web Worker
/// in the same order the host builder executed.
#[derive(Clone, Debug, PartialEq)]
pub enum WebWorkerRegistryStep {
    /// Register the MapLibre Style Spec built-ins.
    Builtins,
    /// Load a standalone WebAssembly plugin module.
    Plugin(WebWorkerPlugin),
}

/// How tile workers reproduce a runtime's registry in the browser.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum WebWorkerRegistryPlan {
    /// Use the worker's default built-in registry.
    #[default]
    DefaultBuiltins,
    /// Replay the exact ordered built-in and standalone WebAssembly plugin steps.
    ReplaySteps(Vec<WebWorkerRegistryStep>),
    /// The registry contains in-process registrations (such as `ENTRY_POINT`
    /// plugins) that stock tile workers cannot replay; lay out tiles locally
    /// on this thread.
    LocalOnly,
}

#[derive(Clone)]
pub(super) enum StoredWebRegistryPlan {
    DefaultBuiltins,
    ReplaySteps(Rc<[WebWorkerRegistryStep]>),
    LocalOnly,
}

/// The tile-worker registry replay plans of live runtimes on this thread, by handle ID.
#[derive(Default)]
struct WebPluginsTable {
    next_id: u64,
    entries: HashMap<u64, StoredWebRegistryPlan>,
}

thread_local! {
    #[expect(clippy::disallowed_types, reason = "thread-local !Send Web Worker plugin table on single-threaded wasm32")]
    static WEB_PLUGINS: std::cell::RefCell<WebPluginsTable> = std::cell::RefCell::default();
}

/// Runs `f` with the plugin table, unless this thread is ending.
fn with_web_plugins<R>(f: impl FnOnce(&mut WebPluginsTable) -> R) -> Option<R> {
    WEB_PLUGINS.try_with(|table| f(&mut table.borrow_mut())).ok()
}

struct WebPluginsEntry {
    id: u64,
}

impl Drop for WebPluginsEntry {
    fn drop(&mut self) {
        let _ = with_web_plugins(|table| table.entries.remove(&self.id));
    }
}

/// A `Send + Sync` handle to a runtime's [`WebWorkerRegistryPlan`] stored on
/// this single-threaded wasm32 instance. `entry == None` represents
/// [`WebWorkerRegistryPlan::DefaultBuiltins`]. Dropping the last clone removes
/// its entry.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct WebPluginsHandle {
    entry: Option<Arc<WebPluginsEntry>>,
}

impl WebPluginsHandle {
    #[doc(hidden)]
    #[must_use]
    pub fn from_plan(plan: WebWorkerRegistryPlan) -> Self {
        let stored = match plan {
            WebWorkerRegistryPlan::DefaultBuiltins => return Self::default(),
            WebWorkerRegistryPlan::ReplaySteps(steps) => {
                if matches!(steps.as_slice(), [WebWorkerRegistryStep::Builtins]) {
                    return Self::default();
                }
                StoredWebRegistryPlan::ReplaySteps(steps.into())
            }
            WebWorkerRegistryPlan::LocalOnly => StoredWebRegistryPlan::LocalOnly,
        };
        let entry = with_web_plugins(|table| {
            let id = table.next_id;
            table.next_id += 1;
            table.entries.insert(id, stored);
            Arc::new(WebPluginsEntry { id })
        });
        Self { entry }
    }

    pub(super) fn get(&self) -> StoredWebRegistryPlan {
        let Some(entry) = self.entry.as_ref() else {
            return StoredWebRegistryPlan::DefaultBuiltins;
        };
        with_web_plugins(|table| table.entries.get(&entry.id).cloned())
            .flatten()
            .unwrap_or(StoredWebRegistryPlan::DefaultBuiltins)
    }
}

use super::frames;
use crate::log_target;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = setTimeout)]
    fn set_timeout(handler: &js_sys::Function, delay: i32) -> JsValue;

    #[wasm_bindgen(js_name = clearTimeout)]
    fn clear_timeout(id: &JsValue);
}

const DEFAULT_PING_TIMEOUT_MS: u32 = 500;

type PortWithHandle = (web_sys::MessagePort, Option<Rc<WorkerHandle>>);
type RespawnFn = Box<dyn Fn(usize, Option<&Rc<WorkerHandle>>) -> Option<PortWithHandle>>;

/// Tile workers in the Web Workers at the other end of `ports` (at least
/// one), which listen to their ports once a renderer takes the workers.
/// Their jobs name `registry`'s registrations, so each Web Worker must serve
/// with a registry filled by the same calls. `on_fatal(instance, message)`
/// is called when an instance panicked. `respawn(instance)` gives a port to
/// a new Web Worker in place of a lost one, if it can.
pub fn workers(
    ports: Vec<web_sys::MessagePort>,
    registry: Arc<Registry>,
    on_fatal: impl Fn(usize, JsValue) + 'static,
    respawn: impl Fn(usize) -> Option<web_sys::MessagePort> + 'static,
) -> RemoteWorkers {
    workers_with_handles(
        ports.into_iter().map(|port| (port, None)).collect(),
        None,
        registry,
        on_fatal,
        move |instance, _| respawn(instance).map(|port| (port, None)),
    )
}

fn workers_with_handles(
    ports: Vec<PortWithHandle>,
    group: Option<Rc<WorkerGroup>>,
    registry: Arc<Registry>,
    on_fatal: impl Fn(usize, JsValue) + 'static,
    respawn: impl Fn(usize, Option<&Rc<WorkerHandle>>) -> Option<PortWithHandle> + 'static,
) -> RemoteWorkers {
    RemoteWorkers::new(registry, move |sink| {
        let handlers = Rc::new(Handlers { sink, on_fatal: Box::new(on_fatal) });
        Box::new(PortInstances::new(ports, group, handlers, Box::new(respawn)))
    })
}

/// What a map side sends a port to disconnect it: the Web Worker drops the
/// port's tile workers.
const DISCONNECT: JsValue = JsValue::NULL;

/// What the ports' messages go to.
struct Handlers {
    sink: ReplySink,
    on_fatal: Box<dyn Fn(usize, JsValue)>,
}

impl Handlers {
    /// Reports instance `instance`, behind the port whose loss `lost` says,
    /// lost, unless that port did already: its replacement, which takes the
    /// instance's place, mustn't be lost too.
    fn lose(&self, instance: usize, lost: &Cell<bool>) {
        if !lost.replace(true) {
            self.sink.lost(instance);
        }
    }
}

type LaneRef = (Rc<Cell<bool>>, Weak<WorkerHandle>);

/// Connected map registration so [`WorkerGroup`] can notify each map when a
/// silent worker is replaced.
struct LossTarget {
    handlers: Rc<Handlers>,
    lanes: Mutex<Vec<LaneRef>>,
}

/// Tile worker instances behind `MessagePort`s, instance `i` behind port `i`.
/// Dropping it disconnects them.
struct PortInstances {
    ports: Vec<Port>,
    handlers: Rc<Handlers>,
    target: Rc<LossTarget>,
    respawn: RespawnFn,
}

/// A port, the listener that takes its messages, and an optional handle to the
/// pool worker serving it so retired workers terminate once their ports drop.
struct Port {
    port: web_sys::MessagePort,
    /// Whether the port's instance was reported lost.
    lost: Rc<Cell<bool>>,
    _listener: Closure<dyn FnMut(web_sys::MessageEvent)>,
    worker: Option<Rc<WorkerHandle>>,
    /// Cleared on a per-connection `{setupError}` so a failing registry replay
    /// does not respawn replacement Web Workers in a loop.
    allow_respawn: Rc<Cell<bool>>,
}

impl Port {
    /// Listens to `port`, as instance `instance`.
    fn new(
        instance: usize,
        port: web_sys::MessagePort,
        worker: Option<Rc<WorkerHandle>>,
        handlers: &Rc<Handlers>,
    ) -> Port {
        let handlers = Rc::clone(handlers);
        let allow_respawn = Rc::new(Cell::new(true));
        let allow_respawn_cb = Rc::clone(&allow_respawn);
        let lost = Rc::new(Cell::new(false));
        let port_lost = Rc::clone(&lost);
        let listener = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            let data = event.data();
            if !js_sys::Array::is_array(&data) {
                // Read for its bitmaps, which it closes.
                let _ = frames::read(&data, true);
                let setup_error = js_sys::Reflect::get(&data, &JsValue::from_str("setupError"))
                    .ok()
                    .filter(|value| !value.is_undefined() && !value.is_null());
                if let Some(message) = setup_error {
                    allow_respawn_cb.set(false);
                    (handlers.on_fatal)(instance, message);
                } else {
                    let message = js_sys::Reflect::get(&data, &JsValue::from_str("fatal")).unwrap_or(data);
                    (handlers.on_fatal)(instance, message);
                }
                handlers.lose(instance, &lost);
                return;
            }
            let Some(replies) = frames::read(&data, true) else {
                tracing::error!(target: log_target::GENERAL, instance, "A tile worker sent a malformed batch of replies");
                handlers.lose(instance, &lost);
                return;
            };
            for reply in replies {
                handlers.sink.send(instance, reply);
            }
        });
        port.set_onmessage(Some(listener.as_ref().unchecked_ref()));
        Port { port, lost: port_lost, _listener: listener, worker, allow_respawn }
    }

    fn lane_ref(&self) -> (Rc<Cell<bool>>, Weak<WorkerHandle>) {
        (Rc::clone(&self.lost), self.worker.as_ref().map_or_else(Weak::new, Rc::downgrade))
    }

    fn disconnect(&self) {
        self.port.set_onmessage(None);
        let _ = self.port.post_message(&DISCONNECT);
        self.port.close();
    }
}

impl PortInstances {
    fn new(
        ports: Vec<PortWithHandle>,
        group: Option<Rc<WorkerGroup>>,
        handlers: Rc<Handlers>,
        respawn: RespawnFn,
    ) -> PortInstances {
        let ports: Vec<Port> = ports
            .into_iter()
            .enumerate()
            .map(|(instance, (port, worker))| Port::new(instance, port, worker, &handlers))
            .collect();
        let lanes = ports.iter().map(Port::lane_ref).collect();
        let target = Rc::new(LossTarget { handlers: Rc::clone(&handlers), lanes: Mutex::new(lanes) });
        if let Some(group) = group {
            let mut targets = group.targets.lock();
            targets.retain(|existing| existing.strong_count() > 0);
            targets.push(Rc::downgrade(&target));
        }
        PortInstances { ports, handlers, target, respawn }
    }
}

impl WorkerInstances for PortInstances {
    fn count(&self) -> usize {
        self.ports.len()
    }

    fn post(&mut self, instance: usize, request: Encoded) {
        let transfer = js_sys::Array::new();
        let request = frames::write(request, &transfer);
        let Some(port) = self.ports.get(instance) else {
            return;
        };
        if let Err(error) = frames::post(&port.port, &request, &transfer) {
            tracing::error!(target: log_target::GENERAL, instance, error = ?error, "Posting to a tile worker failed");
            // Its jobs, which it never gets, go to another.
            self.handlers.lose(instance, &port.lost);
        }
    }

    fn replace(&mut self, instance: usize) -> bool {
        let Some(current) = self.ports.get(instance) else {
            return false;
        };
        if !current.allow_respawn.get() {
            current.disconnect();
            return false;
        }
        let expected = current.worker.clone();
        let Some((port, worker)) = (self.respawn)(instance, expected.as_ref()) else {
            return false;
        };
        if let Some(slot) = self.ports.get_mut(instance) {
            slot.disconnect();
            *slot = Port::new(instance, port, worker, &self.handlers);
            if let Some(lane) = self.target.lanes.lock().get_mut(instance) {
                *lane = slot.lane_ref();
            }
            true
        } else {
            false
        }
    }
}

impl Drop for PortInstances {
    fn drop(&mut self) {
        for port in &self.ports {
            port.disconnect();
        }
    }
}

/// A Web Worker (or message target) owned by a pool generation. Calls
/// `terminate()` when the last pool and map port referencing it drop.
struct WorkerHandle(JsValue);

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        if let Ok(terminate) = js_sys::Reflect::get(&self.0, &JsValue::from_str("terminate"))
            && let Ok(terminate) = terminate.dyn_into::<js_sys::Function>()
        {
            let _ = terminate.call0(&self.0);
        }
    }
}

/// One generation of the pool's Web Workers, with the `spawn` function that
/// started them. Connected maps keep the group alive until they disconnect,
/// then its workers terminate.
struct WorkerGroup {
    spawn: js_sys::Function,
    workers: Mutex<Vec<Rc<WorkerHandle>>>,
    targets: Mutex<Vec<Weak<LossTarget>>>,
    ensure_in_flight: Mutex<Option<js_sys::Promise>>,
    data_cache_bytes: u32,
}

impl WorkerGroup {
    fn is_current(&self, instance: usize, expected: &Rc<WorkerHandle>) -> bool {
        self.workers.lock().get(instance).is_some_and(|current| Rc::ptr_eq(current, expected))
    }

    /// Replaces `workers[instance]` if it is still `expected`, returning the
    /// shared replacement worker.
    fn replace_if_current(&self, instance: usize, expected: &Rc<WorkerHandle>) -> Result<Rc<WorkerHandle>, String> {
        if let Some(current) = self.workers.lock().get(instance)
            && !Rc::ptr_eq(current, expected)
        {
            return Ok(Rc::clone(current));
        }
        let fresh = Rc::new(WorkerHandle(start_one(&self.spawn, instance)?));
        let (result, old) = {
            let mut workers = self.workers.lock();
            match workers.get_mut(instance) {
                Some(slot) if Rc::ptr_eq(slot, expected) => {
                    let old = std::mem::replace(slot, Rc::clone(&fresh));
                    (Rc::clone(&fresh), Some(old))
                }
                Some(slot) => (Rc::clone(slot), Some(fresh)),
                None => (fresh, None),
            }
        };
        drop(old);
        Ok(result)
    }

    fn respawn_for(
        &self,
        instance: usize,
        expected: Option<&Rc<WorkerHandle>>,
        registry_steps: Option<&[WebWorkerRegistryStep]>,
    ) -> Result<(web_sys::MessagePort, Rc<WorkerHandle>), String> {
        let worker = if let Some(dead) = expected {
            self.replace_if_current(instance, dead)?
        } else {
            let fresh = Rc::new(WorkerHandle(start_one(&self.spawn, instance)?));
            let old = self.workers.lock().get_mut(instance).map(|slot| std::mem::replace(slot, Rc::clone(&fresh)));
            drop(old);
            fresh
        };
        let port = port_to(&worker.0, registry_steps, self.data_cache_bytes)?;
        Ok((port, worker))
    }

    /// Connected maps still attached to `expected` at `instance`, pruning dead ones.
    fn live_targets_for(&self, instance: usize, expected: &Rc<WorkerHandle>) -> Vec<(Rc<Handlers>, Rc<Cell<bool>>)> {
        let mut live = Vec::new();
        self.targets.lock().retain(|weak| match weak.upgrade() {
            Some(target) => {
                live.push(target);
                true
            }
            None => false,
        });
        live.into_iter()
            .filter_map(|target| {
                let lost = target.lanes.lock().get(instance).and_then(|(lost, worker)| {
                    worker.upgrade().is_some_and(|w| Rc::ptr_eq(&w, expected)).then(|| Rc::clone(lost))
                })?;
                Some((Rc::clone(&target.handlers), lost))
            })
            .collect()
    }
}

/// How this instance starts its tile workers' Web Workers.
#[derive(Default)]
struct Pool {
    /// How many to start; by default one fewer than the browser's logical
    /// processors, from one to four.
    count: Option<usize>,
    /// `spawn(instance)` returns a new Web Worker (or what posts to one).
    spawn: Option<js_sys::Function>,
    /// Overrides the per-worker data cache budget, in bytes.
    data_cache_bytes: Option<u32>,
    /// Active generation of Web Workers, held weakly so workers terminate once
    /// the last connected map drops.
    workers: Option<Weak<WorkerGroup>>,
    /// Keeps the `document` `visibilitychange` listener alive on window scopes.
    visibility_listener: Option<(web_sys::EventTarget, Closure<dyn FnMut()>)>,
}

thread_local! {
    #[expect(clippy::disallowed_types, reason = "thread-local !Send Web Worker pool on single-threaded wasm32")]
    static POOL: std::cell::RefCell<Pool> = std::cell::RefCell::new(Pool::default());
}

/// Sets up the tile workers with the default cache budget.
pub fn configure(count: Option<u32>, spawn: Option<js_sys::Function>) {
    configure_with_cache_bytes(count, spawn, None);
}

/// Sets how this instance starts its tile workers' Web Workers: `count` of
/// them (by default one fewer than the browser's logical processors, from one
/// to four), each from `spawn(instance)`, which returns a Web Worker. Without a
/// `spawn`, none start, and each map side loads its tiles on the instance's
/// thread. Workers terminate once the last connected map disconnects;
/// reconfiguring retires any active pool so already-connected maps finish on
/// the old generation. Each Web Worker gets `{module, port, dataCacheBytes}`
/// per map (with optional `registrySteps`) and `{ping: port}` for liveness
/// checks. Unless overridden, each map's data caches divide 32 MiB across its
/// workers, with a 4 MiB floor per worker.
#[wasm_bindgen::prelude::wasm_bindgen(js_name = mlnWebConfigureTileWorkers)]
pub fn configure_with_cache_bytes(count: Option<u32>, spawn: Option<js_sys::Function>, data_cache_bytes: Option<u32>) {
    with_pool(|pool| {
        pool.count = count.map(|count| count as usize);
        pool.spawn = spawn;
        pool.data_cache_bytes = data_cache_bytes;
        pool.workers = None;
    });
}

/// Pings active tile workers and restarts any that do not answer within
/// `timeout_ms` (default 500 ms), recovering from silent browser preemption.
/// Concurrent calls share the in-flight check. Window scopes run this
/// automatically on `document` `visibilitychange` returning to `visible`;
/// worker-hosted maps and `WebView` hosts can call it directly on resume.
#[wasm_bindgen::prelude::wasm_bindgen(js_name = mlnWebEnsureTileWorkers)]
pub fn ensure_workers(timeout_ms: Option<u32>) -> js_sys::Promise {
    let Some(group) = with_pool(|pool| pool.workers.as_ref().and_then(Weak::upgrade)) else {
        return js_sys::Promise::resolve(&JsValue::UNDEFINED);
    };
    let in_flight = group.ensure_in_flight.lock().clone();
    if let Some(in_flight) = in_flight {
        return in_flight;
    }
    let timeout_ms = i32::try_from(timeout_ms.unwrap_or(DEFAULT_PING_TIMEOUT_MS)).unwrap_or(i32::MAX).max(1);
    let weak_group = Rc::downgrade(&group);
    let checks: js_sys::Array = group
        .workers
        .lock()
        .iter()
        .enumerate()
        .map(|(instance, worker)| {
            let weak_group = Weak::clone(&weak_group);
            let weak_worker = Rc::downgrade(worker);
            let ping = start_ping(&worker.0, timeout_ms);
            JsValue::from(wasm_bindgen_futures::future_to_promise(async move {
                if !await_ping(ping).await
                    && let Some(group) = weak_group.upgrade()
                    && let Some(worker) = weak_worker.upgrade()
                    && group.is_current(instance, &worker)
                {
                    let targets = group.live_targets_for(instance, &worker);
                    if !targets.is_empty() {
                        tracing::warn!(
                            target: log_target::GENERAL,
                            instance,
                            timeout_ms,
                            "A tile worker did not answer a liveness ping; restarting it"
                        );
                        if let Err(error) = group.replace_if_current(instance, &worker) {
                            tracing::error!(
                                target: log_target::GENERAL,
                                instance,
                                error = %error,
                                "No tile worker took a lost one's place"
                            );
                        }
                        for (handlers, lost) in targets {
                            handlers.lose(instance, &lost);
                        }
                    }
                }
                Ok(JsValue::UNDEFINED)
            }))
        })
        .collect();
    let promise = wasm_bindgen_futures::future_to_promise(async move {
        let _ = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::all(&checks)).await;
        if let Some(group) = weak_group.upgrade() {
            *group.ensure_in_flight.lock() = None;
        }
        Ok(JsValue::UNDEFINED)
    });
    *group.ensure_in_flight.lock() = Some(promise.clone());
    promise
}

enum Ping {
    Immediate(bool),
    Pending { port: web_sys::MessagePort, race: js_sys::Promise, timer_id: JsValue },
}

fn start_ping(worker: &JsValue, timeout_ms: i32) -> Ping {
    let Ok(channel) = web_sys::MessageChannel::new() else {
        return Ping::Immediate(true);
    };
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &JsValue::from_str("ping"), &channel.port2());
    let Ok(post) =
        js_sys::Reflect::get(worker, &JsValue::from_str("postMessage")).and_then(JsCast::dyn_into::<js_sys::Function>)
    else {
        return Ping::Immediate(false);
    };
    if post.call2(worker, &message, &js_sys::Array::of1(&channel.port2())).is_err() {
        return Ping::Immediate(false);
    }
    let port = channel.port1();
    let pong = js_sys::Promise::new(&mut |resolve, _| {
        port.set_onmessage(Some(&resolve));
    });
    let mut timer_id = JsValue::UNDEFINED;
    let timeout = js_sys::Promise::new(&mut |resolve, _| {
        timer_id = set_timeout(&resolve, timeout_ms);
    });
    let race = js_sys::Promise::race(&js_sys::Array::of2(&pong, &timeout));
    Ping::Pending { port, race, timer_id }
}

async fn await_ping(ping: Ping) -> bool {
    match ping {
        Ping::Immediate(alive) => alive,
        Ping::Pending { port, race, timer_id } => {
            let alive = wasm_bindgen_futures::JsFuture::from(race).await.is_ok_and(|value| value.is_truthy());
            clear_timeout(&timer_id);
            port.set_onmessage(None);
            port.close();
            alive
        }
    }
}

fn watch_visibility() {
    if with_pool(|pool| pool.visibility_listener.is_some()) {
        return;
    }
    let Ok(target) = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("document"))
        .and_then(JsCast::dyn_into::<web_sys::EventTarget>)
    else {
        return;
    };
    let doc = target.clone();
    let listener = Closure::<dyn FnMut()>::new(move || {
        if js_sys::Reflect::get(&doc, &JsValue::from_str("visibilityState")).ok().and_then(|s| s.as_string()).as_deref()
            == Some("visible")
        {
            let _ = ensure_workers(None);
        }
    });
    if target.add_event_listener_with_callback("visibilitychange", listener.as_ref().unchecked_ref()).is_ok() {
        with_pool(|pool| pool.visibility_listener = Some((target, listener)));
    }
}

fn with_pool<R>(f: impl FnOnce(&mut Pool) -> R) -> R {
    POOL.with(|pool| f(&mut pool.borrow_mut()))
}

fn default_count() -> usize {
    let navigator = js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("navigator")).ok();
    let processors = navigator
        .and_then(|navigator| js_sys::Reflect::get(&navigator, &JsValue::from_str("hardwareConcurrency")).ok())
        .and_then(|count| count.as_f64())
        .unwrap_or(2.0) as usize;
    processors.saturating_sub(1).clamp(1, 4)
}

fn start(
    count: Option<usize>,
    spawn: Option<js_sys::Function>,
    data_cache_bytes: Option<u32>,
) -> Result<WorkerGroup, String> {
    let count = count.unwrap_or_else(default_count);
    if count == 0 {
        return Err("the instance was configured with no tile workers".to_owned());
    }
    let Some(spawn) = spawn else {
        return Err("no tile worker spawn was set (`mlnWebConfigureTileWorkers`)".to_owned());
    };
    let workers = (0..count)
        .map(|instance| Ok(Rc::new(WorkerHandle(start_one(&spawn, instance)?))))
        .collect::<Result<Vec<_>, String>>()?;
    let data_cache_bytes = data_cache_bytes.unwrap_or_else(|| ((32 << 20) / count).max(4 << 20) as u32);
    Ok(WorkerGroup {
        spawn,
        workers: Mutex::new(workers),
        targets: Mutex::new(Vec::new()),
        ensure_in_flight: Mutex::new(None),
        data_cache_bytes,
    })
}

fn start_one(spawn: &js_sys::Function, instance: usize) -> Result<JsValue, String> {
    spawn.call1(&JsValue::NULL, &JsValue::from(instance as u32)).map_err(|error| format!("spawn() threw {error:?}"))
}

/// Converts `steps` into the JS array of `{kind: "builtins"}` /
/// `{kind: "plugin", module, config}` descriptors sent to a tile worker.
fn registry_steps_array(steps: &[WebWorkerRegistryStep]) -> js_sys::Array {
    steps
        .iter()
        .map(|step| {
            let entry = js_sys::Object::new();
            match step {
                WebWorkerRegistryStep::Builtins => {
                    let _ = js_sys::Reflect::set(&entry, &JsValue::from_str("kind"), &JsValue::from_str("builtins"));
                }
                WebWorkerRegistryStep::Plugin(plugin) => {
                    let _ = js_sys::Reflect::set(&entry, &JsValue::from_str("kind"), &JsValue::from_str("plugin"));
                    let _ = js_sys::Reflect::set(&entry, &JsValue::from_str("module"), &plugin.module);
                    let config = js_sys::Uint8Array::from(plugin.config.as_slice());
                    let _ = js_sys::Reflect::set(&entry, &JsValue::from_str("config"), &config);
                }
            }
            JsValue::from(entry)
        })
        .collect()
}

/// A port to `worker` for a new map side.
fn port_to(
    worker: &JsValue,
    registry_steps: Option<&[WebWorkerRegistryStep]>,
    data_cache_bytes: u32,
) -> Result<web_sys::MessagePort, String> {
    let channel = web_sys::MessageChannel::new().map_err(|error| format!("{error:?}"))?;
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &JsValue::from_str("module"), &wasm_bindgen::module());
    let _ = js_sys::Reflect::set(&message, &JsValue::from_str("port"), &channel.port2());
    let _ = js_sys::Reflect::set(&message, &JsValue::from_str("dataCacheBytes"), &JsValue::from(data_cache_bytes));
    if let Some(steps) = registry_steps {
        let _ = js_sys::Reflect::set(&message, &JsValue::from_str("registrySteps"), &registry_steps_array(steps));
    }
    let post: js_sys::Function = js_sys::Reflect::get(worker, &JsValue::from_str("postMessage"))
        .map_err(|error| format!("{error:?}"))?
        .unchecked_into();
    post.call2(worker, &message, &js_sys::Array::of1(&channel.port2()))
        .map_err(|error| format!("posting to a tile worker failed: {error:?}"))?;
    Ok(channel.port1())
}

/// Connects a new map side to the configured Web Worker pool, starting a pool
/// generation on the first connection after [`configure`].
pub(super) fn connect_workers(
    registry: Arc<Registry>,
    registry_steps: Option<Rc<[WebWorkerRegistryStep]>>,
    on_fatal: impl Fn(usize, JsValue) + 'static,
    on_respawn_error: impl Fn(usize, String) + 'static,
) -> Result<RemoteWorkers, String> {
    let (existing, count, spawn, data_cache_bytes) = with_pool(|pool| {
        (pool.workers.as_ref().and_then(Weak::upgrade), pool.count, pool.spawn.clone(), pool.data_cache_bytes)
    });
    let (group, created) = match existing {
        Some(group) => (group, false),
        None => (Rc::new(start(count, spawn, data_cache_bytes)?), true),
    };
    let workers = group.workers.lock().clone();
    let steps_slice = registry_steps.as_deref();
    let ports = workers
        .into_iter()
        .map(|worker| Ok((port_to(&worker.0, steps_slice, group.data_cache_bytes)?, Some(worker))))
        .collect::<Result<Vec<_>, String>>()?;
    if created {
        with_pool(|pool| pool.workers = Some(Rc::downgrade(&group)));
    }
    watch_visibility();
    let group_for_respawn = Rc::clone(&group);
    let respawn = move |instance: usize, expected: Option<&Rc<WorkerHandle>>| match group_for_respawn.respawn_for(
        instance,
        expected,
        registry_steps.as_deref(),
    ) {
        Ok((port, worker)) => Some((port, Some(worker))),
        Err(error) => {
            on_respawn_error(instance, error);
            None
        }
    };
    Ok(workers_with_handles(ports, Some(group), registry, on_fatal, respawn))
}
