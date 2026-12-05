//! `runtime.h`'s resource requests: the handles through which a resource
//! provider answers the requests it serves.

use mln_ffi_runtime::api::runtime::ResourceRequest;

use crate::error::Error;
use crate::handles::{self, CObject, HandleKind, HandleTable};

static REQUESTS: HandleTable<ResourceRequest> = HandleTable::new(HandleKind::ResourceRequest);

impl CObject for ResourceRequest {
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

/// Ends `handle`, which fails its request if no answer came first.
pub(crate) fn release(handle: u64) -> Result<(), Error> {
    handles::remove::<ResourceRequest>(handle).map(drop)
}
