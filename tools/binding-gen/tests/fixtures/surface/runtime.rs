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
}
