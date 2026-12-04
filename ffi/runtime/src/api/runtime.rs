//! Create runtimes, control how they load and cache resources, and receive
//! their events.

use crate::ffi;

/// A maintenance action on a runtime's cache database.
///
/// The cache database is the file that mln_runtime_options.cache_path names. It
/// holds the ambient cache, meaning the resources that maps loaded, and the
/// offline regions.
#[ffi::remote(mln_runtime::CacheDatabaseOperation)]
#[repr(u32)]
pub enum CacheDatabaseOperation {
    /// Deletes the ambient cache's resources and frees the space they used.
    /// Offline regions keep their resources.
    Clear = 1,
    /// Keeps the ambient cache's resources, but makes them stale: maps check each
    /// one with the server when they next use it, and show it meanwhile unless
    /// the server requires checking it first. Offline regions keep their
    /// resources as they are.
    Invalidate = 2,
    /// Compacts the whole database file to free the disk space that it no longer
    /// uses.
    Pack = 3,
    /// Deletes the whole database, offline regions included, and starts an empty
    /// one.
    Reset = 4,
}
