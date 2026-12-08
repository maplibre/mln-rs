//! The offline regions of a runtime without a cache database, which has none:
//! the browser build, where the browser caches the runtime's requests, and a
//! build without the `sqlite-cache` feature. Each call fails with
//! [`ErrorKind::Unsupported`](mln_style::error::ErrorKind).

use mln_engine::storage::offline::{
    OfflineRegion, OfflineRegionDefinition, OfflineRegionExpiry, OfflineRegionMetadata, OfflineRegionStatus,
};
use mln_style::error::Error;

use crate::completion::Completion;
use crate::offline_update::OfflineRegionUpdate;
use crate::runtime::Runtime;

/// The offline regions in a runtime's cache database, from
/// [`Runtime::offline`]: none without a cache database.
pub struct Offline<'a> {
    runtime: &'a Runtime,
}

fn no_database<T>(runtime: &Runtime) -> Result<T, Error> {
    let _ = runtime;
    Err(crate::runtime::no_database())
}

impl<'a> Offline<'a> {
    pub(crate) fn new(runtime: &'a Runtime) -> Self {
        Offline { runtime }
    }

    pub fn create_region(
        &self,
        definition: OfflineRegionDefinition,
        metadata: OfflineRegionMetadata,
    ) -> Result<Completion<OfflineRegion>, Error> {
        let _ = (definition, metadata);
        no_database(self.runtime)
    }

    pub fn region(&self, region_id: i64) -> Result<Completion<Option<OfflineRegion>>, Error> {
        let _ = region_id;
        no_database(self.runtime)
    }

    pub fn regions(&self) -> Result<Completion<Vec<OfflineRegion>>, Error> {
        no_database(self.runtime)
    }

    pub fn merge_regions(
        &self,
        side_database_path: impl Into<String>,
    ) -> Result<Completion<Vec<OfflineRegion>>, Error> {
        let _ = side_database_path.into();
        no_database(self.runtime)
    }

    pub fn update_region(
        &self,
        region_id: i64,
        update: OfflineRegionUpdate,
    ) -> Result<Completion<OfflineRegion>, Error> {
        let _ = (region_id, update);
        no_database(self.runtime)
    }

    pub fn region_status(&self, region_id: i64) -> Result<Completion<OfflineRegionStatus>, Error> {
        let _ = region_id;
        no_database(self.runtime)
    }

    pub fn region_expiry(&self, region_id: i64) -> Result<Completion<OfflineRegionExpiry>, Error> {
        let _ = region_id;
        no_database(self.runtime)
    }

    pub fn invalidate_region(&self, region_id: i64) -> Result<Completion<()>, Error> {
        let _ = region_id;
        no_database(self.runtime)
    }

    pub fn delete_region(&self, region_id: i64) -> Result<Completion<()>, Error> {
        let _ = region_id;
        no_database(self.runtime)
    }
}
