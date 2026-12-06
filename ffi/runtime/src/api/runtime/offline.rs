//! What a runtime reports of its offline regions' downloads.

use crate::ffi;

/// The ID of an offline region in a runtime's database.
#[ffi::newtype]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OfflineRegionId(pub i64);

/// Whether an offline region is downloading.
#[ffi::remote(mln_engine::storage::offline::OfflineRegionDownloadState)]
#[repr(u32)]
pub enum OfflineRegionDownloadState {
    Inactive = 0,
    Active = 1,
}

/// The download progress of an offline region.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfflineRegionStatus {
    pub download_state: OfflineRegionDownloadState,
    /// The resources downloaded so far, tiles included.
    pub completed_resource_count: u64,
    /// The size of the downloaded resources in bytes, tiles included.
    pub completed_resource_size: u64,
    pub completed_tile_count: u64,
    pub required_tile_count: u64,
    /// The size of the downloaded tiles in bytes.
    pub completed_tile_size: u64,
    /// The resources that the region needs, tiles included. Until
    /// [`OfflineRegionStatus::required_resource_count_is_precise`] is true,
    /// this is only a lower bound.
    pub required_resource_count: u64,
    pub required_resource_count_is_precise: bool,
    /// Whether the region has downloaded every resource it needs.
    pub complete: bool,
}

impl From<&mln_engine::storage::offline::OfflineRegionStatus> for OfflineRegionStatus {
    fn from(status: &mln_engine::storage::offline::OfflineRegionStatus) -> Self {
        Self {
            download_state: status.download_state,
            completed_resource_count: status.completed_resource_count,
            completed_resource_size: status.completed_resource_size,
            completed_tile_count: status.completed_tile_count,
            required_tile_count: status.required_tile_count,
            completed_tile_size: status.completed_tile_size,
            required_resource_count: status.required_resource_count,
            required_resource_count_is_precise: status.required_resource_count_is_precise,
            complete: status.complete(),
        }
    }
}
