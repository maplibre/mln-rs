//! `plugin_source.h`'s tile requests: the handles through which a plugin
//! source answers the tile fetches it gets.

use mln_ffi_runtime::api::plugin_source::TileRequest;

use crate::error::Error;
use crate::handles::{self, CObject, HandleKind, HandleTable};

static REQUESTS: HandleTable<TileRequest> = HandleTable::new(HandleKind::TileRequest);

impl CObject for TileRequest {
    type Entry = Self;

    fn table() -> &'static HandleTable<Self> {
        &REQUESTS
    }

    fn object(entry: &Self) -> Self {
        entry.clone()
    }

    fn adopt(request: Self) -> Result<Self, Error> {
        Ok(request)
    }
}

/// Ends `handle`, which fails its tile load if no answer came first.
pub(crate) fn release(handle: u64) -> Result<(), Error> {
    handles::remove::<TileRequest>(handle).map(drop)
}
