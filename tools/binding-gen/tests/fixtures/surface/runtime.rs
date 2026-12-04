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
#[ffi::object]
#[derive(Clone)]
pub struct Registry(Arc<Inner>);

/// A runtime, which owns maps and their resources.
#[ffi::object]
#[derive(Clone)]
pub struct Runtime(Arc<Inner>);

/// The settings of a new runtime.
#[ffi::options]
#[derive(Default)]
pub struct RuntimeOptions {
    /// The cache database's path, or none for no cache.
    pub cache_path: Option<String>,
    pub registry: Option<Registry>,
    #[ffi(bit = 0)]
    pub maximum_cache_size: Option<u64>,
    pub tags: Vec<String>,
}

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

    /// Reads the runtime's [info](RuntimeInfo); see [`Self::dispose`].
    pub fn get_info(&self) -> RuntimeInfo {}
}

impl Runtime {
    fn internal(&self) {}
}
