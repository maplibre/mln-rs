use super::Registry;
use crate::ffi;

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
    #[ffi(c_count = "status_count")]
    pub statuses: Vec<u32>,
    #[ffi(c_count = "stretch_x_count")]
    pub stretch_x: Vec<f32>,
}
