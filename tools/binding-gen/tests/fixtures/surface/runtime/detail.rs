/// What a runtime reports about itself.
#[ffi::record(sized)]
pub struct RuntimeInfo {
    pub map_count: u32,
    pub cache_path: Option<String>,
    /// The runtime's cache database, as it is on disk.
    pub snapshot: Vec<u8>,
}
