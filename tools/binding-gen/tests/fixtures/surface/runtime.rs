//! Runtimes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

use crate::api::values::{Map, Surface};
use crate::vocab::{Completion, Error, ErrorKind, Json, Started, Wake};
use crate::{ffi, upstream};

mod detail;

pub use detail::*;
pub use options::*;

/// A maintenance action on a runtime's cache database.
#[ffi::remote(upstream::CacheDatabaseOperation)]
#[repr(u32)]
pub enum CacheDatabaseOperation {
    /// Deletes the ambient cache.
    Clear = 1,
    Reset = 4,
}

/// A registry of plugins.
#[ffi::object(c_receiver = "plugins")]
#[derive(Clone)]
pub struct Registry(Arc<RegistryState>);

/// What a [`Registry`] holds.
#[derive(Debug, Default)]
pub struct RegistryState {
    path: String,
}

/// A view of a runtime's cache database, which stays open while the view
/// lives.
///
/// # Release
///
/// Once the runtime's last view ends, the runtime can close its cache
/// database.
#[ffi::object(c_release = "runtime_cache_view_end")]
#[derive(Clone)]
pub struct CacheView(Arc<Runtime>);

/// A runtime, which owns maps and their resources.
#[ffi::object]
#[derive(Clone)]
pub struct Runtime(Arc<RuntimeState>);

#[path = "runtime_options.rs"]
mod options;

#[ffi::export]
impl Runtime {
    /// Creates a runtime.
    pub fn new(options: RuntimeOptions) -> Result<Self, Error> {
        let state = RuntimeState { cache_path: options.cache_path, ..RuntimeState::default() };
        Ok(Self(Arc::new(state)))
    }

    /// Releases the runtime once its maps are gone.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime still has maps.
    pub fn release(&self) -> Result<Completion<()>, Error> {
        if self.0.released.swap(true, Ordering::SeqCst) {
            return Err(Error::new(ErrorKind::InvalidState, "the runtime was released"));
        }
        Ok(Completion::ready(Ok(())))
    }

    /// Releases the runtime in the background.
    pub fn dispose(&self) -> Result<(), Error> {
        self.0.released.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Runs a [`CacheDatabaseOperation`] on the runtime's database.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::Unsupported`] when the runtime has no
    ///   [`RuntimeOptions::cache_path`].
    #[ffi(execution = operation)]
    pub fn run_cache_database_operation(&self, operation: CacheDatabaseOperation) -> Result<Completion<()>, Error> {
        if matches!(operation, CacheDatabaseOperation::Reset) {
            self.0.snapshot.lock().clear();
        }
        Ok(Completion::ready(Ok(())))
    }

    /// Measures the runtime's cache database, in bytes.
    #[ffi(execution = query)]
    pub fn get_cache_size(&self) -> Result<Completion<u64>, Error> {
        Ok(Completion::ready(Ok(self.0.snapshot.lock().len() as u64)))
    }

    /// Reads the runtime's [info](RuntimeInfo); see [`Self::dispose`].
    pub fn get_info(&self) -> RuntimeInfo {
        RuntimeInfo { map_count: 0, cache_path: self.0.cache_path.clone(), snapshot: self.0.snapshot.lock().clone() }
    }

    /// Reads the runtime's info once its pending commands have run.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::Cancelled`] when the runtime is released first.
    #[ffi(execution = query)]
    pub fn read_info(&self) -> Result<Completion<RuntimeInfo>, Error> {
        Ok(Completion::ready(Ok(self.get_info())))
    }

    /// Replaces the runtime's cache database with a
    /// [`RuntimeInfo::snapshot`].
    pub fn restore(&self, snapshot: &[u8]) -> Result<(), Error> {
        snapshot.clone_into(&mut self.0.snapshot.lock());
        self.0.wake.lock().notify();
        Ok(())
    }

    /// Names the runtime in its log messages, and shares `registry`'s
    /// plugins.
    pub fn set_label(&self, label: &str, registry: &Registry) -> Result<(), Error> {
        *self.0.label.lock() = format!("{label} ({})", registry.0.path);
        Ok(())
    }

    /// Hands the runtime's maps to `other` and releases the runtime.
    pub fn merge_into(self, other: Runtime) -> Result<(), Error> {
        let regions = core::mem::take(&mut *self.0.regions.lock());
        other.0.regions.lock().extend(regions);
        self.dispose()
    }

    /// Opens a [view](CacheView) of the runtime's cache database.
    pub fn begin_cache_view(&self) -> Result<CacheView, Error> {
        Ok(CacheView(Arc::new(self.clone())))
    }

    /// Takes over `registry`'s plugins, if there is one.
    pub fn take(&self, registry: Option<Registry>) -> Result<(), Error> {
        if let Some(registry) = registry {
            self.0.label.lock().clone_from(&registry.0.path);
        }
        Ok(())
    }

    /// Creates a map on `surface`, a union of another module.
    pub fn create_map(&self, surface: Surface) -> Result<Map, Error> {
        Map::new(surface)
    }
}

impl Runtime {
    fn internal(&self) {}
}

/// Resets every runtime, unlike [`logging::reset`]; see [`reset`].
#[ffi::export]
pub fn reset() {}

/// Decides whether a request may go to the network.
#[ffi::callback(synchronous, rules = RequestRules)]
pub trait RequestFilter: Send + Sync {
    /// A request's URL; the result is whether the request may go.
    fn allows(&self, url: &str) -> bool;
}

/// The hosts that requests may go to, which decide for a [`RequestFilter`]
/// where a host's own code can't.
#[ffi::record]
pub struct RequestRules {
    pub allowed_hosts: Vec<String>,
}

impl RequestFilter for RequestRules {
    fn allows(&self, url: &str) -> bool {
        self.allowed_hosts.iter().any(|host| url.contains(host.as_str()))
    }
}

/// A request filter, for [`Runtime::set_request_filter`].
#[ffi::registration]
pub struct RequestHandler {
    pub callback: Box<dyn RequestFilter>,
}

#[ffi::export]
impl Runtime {
    /// Filters the runtime's requests.
    pub fn set_request_filter(&self, handler: RequestHandler) -> Result<(), Error> {
        *self.0.filter.lock() = Some(Arc::from(handler.callback));
        Ok(())
    }

    /// Creates work as [`HostWork::new`] does, whose requests a filter checks
    /// until the work ends.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when `services` is the largest
    ///   count, which no service can count past.
    pub fn create_work(&self, services: u32, handler: RequestHandler) -> Result<HostWork, Error> {
        if services == u32::MAX {
            return Err(Error::new(ErrorKind::InvalidArgument, "no service can count past u32::MAX"));
        }
        let work = HostWork::new(services)?;
        *work.0.filter.lock() = Some(handler.callback);
        Ok(work)
    }

    /// Adds headers to the runtime's requests.
    pub fn set_header_source(&self, source: HeaderSourcing) -> Result<(), Error> {
        *self.0.headers.lock() = Some(Arc::from(source.callback));
        Ok(())
    }
}

/// Picks a tile's priority, which only a host that can run its code on a
/// library thread gives.
#[ffi::callback(synchronous)]
pub trait PriorityPicker: Send + Sync {
    /// A tile's URL; the result is its priority.
    fn priority(&self, url: &str) -> u32;
}

/// A priority picker, for [`PrefetchOptions::picker`].
#[ffi::registration]
pub struct PriorityPicking {
    pub callback: Box<dyn PriorityPicker>,
}

/// How a runtime prefetches tiles.
#[ffi::options]
#[derive(Default)]
pub struct PrefetchOptions {
    /// What picks each tile's priority, or none for the order of requests.
    pub picker: Option<PriorityPicking>,
    /// The most tiles to prefetch.
    #[ffi(bit = 0)]
    pub limit: Option<u32>,
}

#[ffi::export]
impl Runtime {
    /// Prefetches tiles as [`PrefetchOptions`] say.
    pub fn prefetch(&self, options: PrefetchOptions) -> Result<(), Error> {
        let limit = options.limit.unwrap_or(u32::MAX);
        if let Some(picking) = options.picker {
            let regions = self.0.regions.lock().clone();
            for region in regions.iter().take(limit as usize) {
                picking.callback.priority(&region.name);
            }
        }
        Ok(())
    }
}

/// How a runtime tells its host that its cache changed.
#[ffi::options]
#[derive(Default)]
pub struct WatchOptions {
    /// What the runtime calls once the cache changes.
    pub wake: Wake,
    /// The least time between two calls, in milliseconds.
    #[ffi(bit = 0)]
    pub interval: Option<u32>,
}

#[ffi::export]
impl Runtime {
    /// Watches the runtime's cache as [`WatchOptions`] say.
    pub fn watch(&self, options: WatchOptions) -> Result<(), Error> {
        *self.0.wake.lock() = options.wake;
        Ok(())
    }
}

/// Adds headers to a request before it goes out.
#[ffi::callback(synchronous, rules = HeaderRules)]
pub trait HeaderSource: Send + Sync {
    /// A request's URL; the result is the headers to add.
    fn headers(&self, url: &str) -> Vec<RequestHeader>;
}

/// A header of a request.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestHeader {
    pub name: String,
    pub value: String,
}

/// The headers that every request gets, which decide for a
/// [`HeaderSource`] where a host's own code can't.
#[ffi::record]
pub struct HeaderRules {
    /// The headers, in order.
    pub headers: Vec<RequestHeader>,
}

impl HeaderSource for HeaderRules {
    fn headers(&self, _url: &str) -> Vec<RequestHeader> {
        self.headers.clone()
    }
}

/// A header source, for [`Runtime::set_header_source`].
#[ffi::registration]
pub struct HeaderSourcing {
    pub callback: Box<dyn HeaderSource>,
}

/// Rewrites a request's URL before it goes out.
#[ffi::callback(synchronous, rules = RewriteRules)]
pub trait UrlRewriter: Send + Sync {
    /// A request's URL; the result is the URL to load instead, or none to
    /// keep it.
    fn rewrite(&self, url: &str) -> Option<String>;
}

/// A query parameter that a [`RewriteRule`] adds to a URL.
#[ffi::record]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryParameter {
    pub name: String,
    pub value: String,
}

/// Query parameters to add to the URLs that start with a prefix.
#[ffi::record(sized)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewriteRule {
    /// The start of the URLs to rewrite, as `https://example.com/` covers
    /// `https://example.com/*`.
    pub prefix: String,
    /// The parameters, in order.
    pub parameters: Vec<QueryParameter>,
}

/// The rules that rewrite URLs, which decide for a [`UrlRewriter`] where a
/// host's own code can't: the first rule whose prefix a URL starts with
/// adds its parameters, and a URL that no rule matches keeps its URL.
#[ffi::record]
pub struct RewriteRules {
    pub rules: Vec<RewriteRule>,
}

impl UrlRewriter for RewriteRules {
    fn rewrite(&self, url: &str) -> Option<String> {
        let rule = self.rules.iter().find(|rule| url.starts_with(rule.prefix.as_str()))?;
        let query: Vec<String> =
            rule.parameters.iter().map(|parameter| format!("{}={}", parameter.name, parameter.value)).collect();
        Some(format!("{url}?{}", query.join("&")))
    }
}

/// A URL rewriter, for [`Runtime::set_url_rewriter`].
#[ffi::registration]
pub struct UrlRewriting {
    pub callback: Box<dyn UrlRewriter>,
}

#[ffi::export]
impl Runtime {
    /// Rewrites the URLs of the runtime's requests.
    pub fn set_url_rewriter(&self, rewriting: UrlRewriting) -> Result<(), Error> {
        *self.0.rewriter.lock() = Some(Arc::from(rewriting.callback));
        Ok(())
    }
}

/// A question about a request, which its host answers, or drops for the
/// default answer: the request goes ahead.
#[ffi::object]
#[derive(Clone)]
pub struct RequestQuestion(Arc<QuestionState>);

#[ffi::export]
impl RequestQuestion {
    /// Stops the request.
    pub fn block(&self) -> Result<(), Error> {
        self.0.blocked.store(true, Ordering::SeqCst);
        Ok(())
    }
}

/// What a [`RequestCallback`] learns of a request.
#[ffi::record(sized)]
#[derive(Clone, Debug, PartialEq)]
pub struct RequestInfo {
    pub url: String,
    /// The zoom levels that the runtime downloads.
    pub levels: ZoomLevels,
}

/// Asks about each request before it goes out.
#[ffi::callback(stream(capacity = 16, overflow = drop_newest, item = RequestAsked))]
pub trait RequestCallback: Send + Sync {
    fn ask(&self, info: RequestInfo, question: RequestQuestion, source: &Runtime);
}

/// A request that a [`RequestCallback`] asks about.
#[ffi::record]
pub struct RequestAsked {
    pub info: RequestInfo,
    /// The question, which dropping answers.
    pub question: RequestQuestion,
    /// The runtime that makes the request.
    pub source: Runtime,
}

/// A runtime's request questioner, for [`Runtime::set_request_callback`],
/// whose callback is none to stop asking.
#[ffi::registration]
pub struct RequestQuestioner {
    pub callback: Option<Box<dyn RequestCallback>>,
}

#[ffi::export]
impl Runtime {
    /// Asks about each of the runtime's requests.
    #[ffi(stream = "requests")]
    pub fn set_request_callback(&self, questioner: RequestQuestioner) -> Result<(), Error> {
        *self.0.questioner.lock() = questioner.callback.map(Arc::from);
        Ok(())
    }
}

/// Something that happened to a runtime.
#[ffi::record]
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeEvent {
    /// The id of the region that the event concerns.
    pub region: i64,
    pub message: String,
    /// The zoom levels that the region downloads.
    pub levels: ZoomLevels,
}

/// Receives a runtime's [events](RuntimeEvent), each batch in the order they
/// happened.
#[ffi::callback(stream(capacity = 64, overflow = fail, item = RuntimeEvent, batch))]
pub trait RuntimeEventCallback: Send + Sync {
    fn events(&self, events: &[RuntimeEvent]);
}

/// A runtime's event handler, for [`Runtime::set_event_handler`].
#[ffi::registration(revoke = Runtime::clear_event_handler)]
pub struct RuntimeEventHandler {
    pub callback: Box<dyn RuntimeEventCallback>,
}

#[ffi::export]
impl Runtime {
    /// Sends the runtime's events to a handler.
    #[ffi(stream = "events", execution = command)]
    pub fn set_event_handler(&self, handler: RuntimeEventHandler) -> Result<Completion<()>, Error> {
        *self.0.events.lock() = Some(Arc::from(handler.callback));
        Ok(Completion::ready(Ok(())))
    }

    /// Stops sending the runtime's events.
    #[ffi(execution = command)]
    pub fn clear_event_handler(&self) -> Result<Completion<()>, Error> {
        let handler = self.0.events.lock().take();
        drop(handler);
        Ok(Completion::ready(Ok(())))
    }

    /// Limits the runtime's cache database to `bytes`.
    #[ffi(execution = command)]
    pub fn set_cache_limit(&self, bytes: u64) -> Result<Completion<()>, Error> {
        self.0.snapshot.lock().truncate(usize::try_from(bytes).unwrap_or(usize::MAX));
        Ok(Completion::ready(Ok(())))
    }

    /// Finds the [region](Region) named `name`, if there is one.
    #[ffi(execution = query)]
    pub fn find_region(&self, name: &str) -> Result<Completion<Option<Region>>, Error> {
        let found = self.0.regions.lock().iter().find(|region| region.name == name).cloned();
        Ok(Completion::ready(Ok(found)))
    }

    /// Lists the runtime's regions once its pending commands have run.
    #[ffi(execution = query)]
    pub fn list_regions(&self) -> Result<Completion<Vec<Region>>, Error> {
        Ok(Completion::ready(Ok(self.regions())))
    }

    /// Reads the runtime's settings, as JSON.
    #[ffi(execution = query)]
    pub fn read_settings(&self) -> Result<Completion<Json>, Error> {
        let label = self.0.label.lock().clone();
        Ok(Completion::ready(Ok(Json(format!("{{\"label\":{label:?}}}")))))
    }

    /// The regions that the runtime knows of now.
    pub fn regions(&self) -> Vec<Region> {
        self.0.regions.lock().clone()
    }

    /// The regions that the runtime's last download fetched.
    pub fn get_last_batch(&self) -> RegionBatch {
        RegionBatch { regions: self.regions() }
    }

    /// The zoom levels that the runtime downloads.
    pub fn get_zoom_levels(&self) -> ZoomLevels {
        self.0.zoom_levels.lock().clone()
    }

    /// Downloads `levels` from now on.
    pub fn download_zoom_levels(&self, levels: ZoomLevels) -> Result<(), Error> {
        *self.0.zoom_levels.lock() = levels;
        Ok(())
    }

    /// The size of each region of `ids` in the cache database, in bytes.
    #[ffi(result_len = ids, c_result = "sizes")]
    pub fn measure_regions(&self, ids: &[i64]) -> Result<Vec<u64>, Error> {
        Ok(ids.iter().map(|id| id.unsigned_abs() * 10).collect())
    }
}

#[ffi::export]
impl Runtime {
    /// Makes a request of `url`, which the runtime's [`UrlRewriter`]
    /// rewrites, its [`RequestFilter`] allows or not, with the headers of its
    /// [`HeaderSource`], and which its [`RequestCallback`] asks about.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`] when the filter doesn't allow the request.
    pub fn request(&self, url: &str) -> Result<(), Error> {
        let rewriter = self.0.rewriter.lock().clone();
        let rewritten = rewriter.and_then(|rewriter| rewriter.rewrite(url));
        let url = rewritten.as_deref().unwrap_or(url);
        url.clone_into(&mut self.0.last_url.lock());
        let filter = self.0.filter.lock().clone();
        if filter.is_some_and(|filter| !filter.allows(url)) {
            return Err(Error::new(ErrorKind::NotFound, "the request filter refused the request"));
        }
        let headers = self.0.headers.lock().clone();
        *self.0.sent_headers.lock() = headers.map(|source| source.headers(url)).unwrap_or_default();
        let questioner = self.0.questioner.lock().clone();
        if let Some(questioner) = questioner {
            let question = QuestionState {
                url: url.to_owned(),
                blocked: AtomicBool::new(false),
                answers: Arc::clone(&self.0.answers),
            };
            let info = RequestInfo { url: url.to_owned(), levels: self.0.zoom_levels.lock().clone() };
            questioner.ask(info, RequestQuestion(Arc::new(question)), self);
        }
        Ok(())
    }
}

#[ffi::export]
impl Registry {
    /// Loads the plugins at `path`, which the registry holds once it's
    /// ready.
    #[ffi(execution = operation)]
    pub fn load(path: &str) -> Result<Started<Self>, Error> {
        let registry = Self(Arc::new(RegistryState { path: path.to_owned() }));
        Ok(Started { object: registry, ready: Completion::ready(Ok(())) })
    }
}

/// Work that a host runs on a thread of its own, which only its
/// [service](Self::service) finishes.
#[ffi::object]
#[derive(Clone)]
pub struct HostWork(Arc<HostWorkState>);

/// What a [`HostWork`] holds.
pub struct HostWorkState {
    services: Mutex<u32>,
    /// What completes the pending release or dispose, which the next service
    /// ends.
    release: Mutex<Vec<Resolve>>,
    /// What filters the work's requests.
    filter: Mutex<Option<Box<dyn RequestFilter>>>,
}

/// What completes a pending release or dispose.
type Resolve = Box<dyn FnOnce(Result<(), Error>) + Send>;

#[ffi::export]
impl HostWork {
    /// Creates work that no thread has serviced yet, whose count of
    /// services starts at `services`.
    pub fn new(services: u32) -> Result<Self, Error> {
        Ok(Self(Arc::new(HostWorkState {
            services: Mutex::new(services),
            release: Mutex::new(Vec::new()),
            filter: Mutex::new(None),
        })))
    }

    /// Ends the work once a service runs what it left.
    pub fn release(&self) -> Result<Completion<()>, Error> {
        Ok(self.end())
    }

    /// Ends the work in the background, once a service runs what it left.
    pub fn dispose(&self) -> Result<Completion<()>, Error> {
        Ok(self.end())
    }

    /// Runs the work that's ready, and finishes a pending release or
    /// dispose; the result is how many services ran.
    #[ffi(thread_bound, after_release, c_result = "count")]
    pub fn service(&self) -> Result<u32, Error> {
        let count = {
            let mut services = self.0.services.lock();
            *services += 1;
            *services
        };
        let ended = core::mem::take(&mut *self.0.release.lock());
        for end in ended {
            end(Ok(()));
        }
        Ok(count)
    }

    /// How many services ran.
    #[ffi(thread_bound, c_result = "count")]
    pub fn get_service_count(&self) -> Result<u32, Error> {
        Ok(*self.0.services.lock())
    }
}

impl HostWork {
    /// A completion that the next service resolves, as the end of the work.
    fn end(&self) -> Completion<()> {
        let (completion, resolve) = mln_runtime::testing::pending();
        self.0.release.lock().push(Box::new(resolve));
        completion
    }
}

/// What a [`Runtime`] holds.
#[derive(Default)]
pub struct RuntimeState {
    cache_path: Option<String>,
    label: Mutex<String>,
    snapshot: Mutex<Vec<u8>>,
    regions: Mutex<Vec<Region>>,
    zoom_levels: Mutex<ZoomLevels>,
    released: AtomicBool,
    wake: Mutex<Wake>,
    filter: Mutex<Option<Arc<dyn RequestFilter>>>,
    rewriter: Mutex<Option<Arc<dyn UrlRewriter>>>,
    last_url: Mutex<String>,
    headers: Mutex<Option<Arc<dyn HeaderSource>>>,
    questioner: Mutex<Option<Arc<dyn RequestCallback>>>,
    events: Mutex<Option<Arc<dyn RuntimeEventCallback>>>,
    sent_headers: Mutex<Vec<RequestHeader>>,
    answers: Arc<Mutex<Vec<(String, bool)>>>,
}

/// What a [`RequestQuestion`] holds: its request, and where its answer goes
/// once the question drops.
pub struct QuestionState {
    url: String,
    blocked: AtomicBool,
    answers: Arc<Mutex<Vec<(String, bool)>>>,
}

impl Drop for QuestionState {
    fn drop(&mut self) {
        self.answers.lock().push((core::mem::take(&mut self.url), self.blocked.load(Ordering::SeqCst)));
    }
}

/// What tests of the bindings set and read beside the surface.
impl Runtime {
    /// Replaces the runtime's regions.
    pub fn set_regions(&self, regions: Vec<Region>) {
        *self.0.regions.lock() = regions;
    }

    /// Replaces the zoom levels that the runtime downloads.
    pub fn set_zoom_levels(&self, levels: Vec<u16>) {
        *self.0.zoom_levels.lock() = ZoomLevels { levels };
    }

    /// The URL of the last request, as its rewriter left it.
    pub fn last_url(&self) -> String {
        self.0.last_url.lock().clone()
    }

    /// The headers of the last request.
    pub fn sent_headers(&self) -> Vec<RequestHeader> {
        self.0.sent_headers.lock().clone()
    }

    /// Each answered request's URL, and whether it was blocked, in the order
    /// that their questions dropped.
    pub fn answers(&self) -> Vec<(String, bool)> {
        self.0.answers.lock().clone()
    }

    /// Sends `events` to the runtime's event handler.
    pub fn send_events(&self, events: &[RuntimeEvent]) {
        let handler = self.0.events.lock().clone();
        if let Some(handler) = handler {
            handler.events(events);
        }
    }

    /// Whether the runtime was released or disposed.
    pub fn is_released(&self) -> bool {
        self.0.released.load(Ordering::SeqCst)
    }
}
