use crate::ffi;

/// What a runtime reports about itself.
#[ffi::record(sized)]
pub struct RuntimeInfo {
    pub map_count: u32,
    pub cache_path: Option<String>,
    /// The runtime's cache database, as it is on disk.
    pub snapshot: Vec<u8>,
}

/// The most zoom levels that [`ZoomLevels`] holds.
#[ffi::constant]
pub const MAX_ZOOM_LEVELS: u32 = 8;

/// An offline region of a runtime's cache database.
#[ffi::record(sized)]
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub id: i64,
    pub name: String,
}

/// The regions that one download fetched.
#[ffi::record]
pub struct RegionBatch {
    pub regions: Vec<Region>,
}

/// The zoom levels that a runtime downloads, at most [`MAX_ZOOM_LEVELS`].
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoomLevels {
    #[ffi(capacity = MAX_ZOOM_LEVELS)]
    pub levels: Vec<u16>,
}
