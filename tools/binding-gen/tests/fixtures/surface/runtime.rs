//! Runtimes.

use crate::ffi;

mod detail;

/// A maintenance action on a runtime's cache database.
#[ffi::remote(mln_runtime::CacheDatabaseOperation)]
#[repr(u32)]
pub enum CacheDatabaseOperation {
    /// Deletes the ambient cache.
    Clear = 1,
    Reset = 4,
}

/// A registry of plugins.
#[ffi::object(c_receiver = "plugins")]
#[derive(Clone)]
pub struct Registry(Arc<Inner>);

/// A view of a runtime's cache database, which stays open while the view
/// lives.
#[ffi::object(c_release = "runtime_cache_view_end")]
#[derive(Clone)]
pub struct CacheView(Arc<Inner>);

/// A runtime, which owns maps and their resources.
#[ffi::object]
#[derive(Clone)]
pub struct Runtime(Arc<Inner>);

#[path = "runtime_options.rs"]
mod options;

#[ffi::export]
impl Runtime {
    /// Creates a runtime.
    pub fn new(options: RuntimeOptions) -> Result<Self, Error> {}

    /// Releases the runtime once its maps are gone.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime still has maps.
    pub fn release(&self) -> Result<Completion<()>, Error> {}

    /// Releases the runtime in the background.
    pub fn dispose(&self) -> Result<(), Error> {}

    /// Runs a [`CacheDatabaseOperation`] on the runtime's database.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::Unsupported`] when the runtime has no
    ///   [`RuntimeOptions::cache_path`].
    #[ffi(execution = operation)]
    pub fn run_cache_database_operation(&self, operation: CacheDatabaseOperation) -> Result<Completion<()>, Error> {}

    /// Measures the runtime's cache database, in bytes.
    #[ffi(execution = query)]
    pub fn get_cache_size(&self) -> Result<Completion<u64>, Error> {}

    /// Reads the runtime's [info](RuntimeInfo); see [`Self::dispose`].
    pub fn get_info(&self) -> RuntimeInfo {}

    /// Reads the runtime's info once its pending commands have run.
    ///
    /// # Completion errors
    ///
    /// - [`ErrorKind::Cancelled`] when the runtime is released first.
    #[ffi(execution = query)]
    pub fn read_info(&self) -> Result<Completion<RuntimeInfo>, Error> {}

    /// Replaces the runtime's cache database with a
    /// [`RuntimeInfo::snapshot`].
    pub fn restore(&self, snapshot: &[u8]) -> Result<(), Error> {}

    /// Names the runtime in its log messages, and shares `registry`'s
    /// plugins.
    pub fn set_label(&self, label: &str, registry: &Registry) -> Result<(), Error> {}

    /// Hands the runtime's maps to `other` and releases the runtime.
    pub fn merge_into(self, other: Runtime) -> Result<(), Error> {}

    /// Opens a [view](CacheView) of the runtime's cache database.
    pub fn begin_cache_view(&self) -> Result<CacheView, Error> {}

    /// Takes over `registry`'s plugins, if there is one.
    pub fn take(&self, registry: Option<Registry>) -> Result<(), Error> {}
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

/// A request filter, for [`Runtime::set_request_filter`].
#[ffi::registration]
pub struct RequestHandler {
    pub callback: Box<dyn RequestFilter>,
}

#[ffi::export]
impl Runtime {
    /// Filters the runtime's requests.
    pub fn set_request_filter(&self, handler: RequestHandler) -> Result<(), Error> {}

    /// Adds headers to the runtime's requests.
    pub fn set_header_source(&self, source: HeaderSourcing) -> Result<(), Error> {}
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
    pub fn prefetch(&self, options: PrefetchOptions) -> Result<(), Error> {}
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
    pub fn watch(&self, options: WatchOptions) -> Result<(), Error> {}
}

/// Adds headers to a request before it goes out.
#[ffi::callback(synchronous, rules = HeaderRules)]
pub trait HeaderSource: Send + Sync {
    /// A request's URL; the result is the headers to add.
    fn headers(&self, url: &str) -> Vec<RequestHeader>;
}

/// A header of a request.
#[ffi::record]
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

/// A header source, for [`Runtime::set_header_source`].
#[ffi::registration]
pub struct HeaderSourcing {
    pub callback: Box<dyn HeaderSource>,
}

/// A question about a request, which its host answers, or drops for the
/// default answer: the request goes ahead.
#[ffi::object]
#[derive(Clone)]
pub struct RequestQuestion(Arc<Inner>);

#[ffi::export]
impl RequestQuestion {
    /// Stops the request.
    pub fn block(&self) -> Result<(), Error> {}
}

/// Asks about each request before it goes out.
#[ffi::callback(stream(capacity = 16, overflow = drop_newest, item = RequestAsked))]
pub trait RequestCallback: Send + Sync {
    fn ask(&self, url: &str, question: RequestQuestion, source: &Runtime);
}

/// A request that a [`RequestCallback`] asks about.
#[ffi::record]
pub struct RequestAsked {
    pub url: String,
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
    pub fn set_request_callback(&self, questioner: RequestQuestioner) -> Result<(), Error> {}
}

/// Something that happened to a runtime.
#[ffi::record]
pub struct RuntimeEvent {
    /// The id of the region that the event concerns.
    pub region: i64,
    pub message: String,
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
    #[ffi(stream = "events")]
    pub fn set_event_handler(&self, handler: RuntimeEventHandler) -> Result<(), Error> {}

    /// Stops sending the runtime's events.
    #[ffi(execution = command)]
    pub fn clear_event_handler(&self) -> Result<Completion<()>, Error> {}

    /// Limits the runtime's cache database to `bytes`.
    #[ffi(execution = command)]
    pub fn set_cache_limit(&self, bytes: u64) -> Result<Completion<()>, Error> {}

    /// Finds the [region](Region) named `name`, if there is one.
    #[ffi(execution = query)]
    pub fn find_region(&self, name: &str) -> Result<Completion<Option<Region>>, Error> {}

    /// Lists the runtime's regions once its pending commands have run.
    #[ffi(execution = query)]
    pub fn list_regions(&self) -> Result<Completion<Vec<Region>>, Error> {}

    /// Reads the runtime's settings, as JSON.
    #[ffi(execution = query)]
    pub fn read_settings(&self) -> Result<Completion<Json>, Error> {}

    /// The regions that the runtime knows of now.
    pub fn regions(&self) -> Vec<Region> {}

    /// The regions that the runtime's last download fetched.
    pub fn get_last_batch(&self) -> RegionBatch {}

    /// The zoom levels that the runtime downloads.
    pub fn get_zoom_levels(&self) -> ZoomLevels {}

    /// The size of each region of `ids` in the cache database, in bytes.
    #[ffi(result_len = ids, c_result = "sizes")]
    pub fn measure_regions(&self, ids: &[i64]) -> Result<Vec<u64>, Error> {}
}

#[ffi::export]
impl Registry {
    /// Loads the plugins at `path`, which the registry holds once it's
    /// ready.
    #[ffi(execution = operation)]
    pub fn load(path: &str) -> Result<Started<Self>, Error> {}
}
