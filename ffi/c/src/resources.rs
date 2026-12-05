//! `runtime.h`'s resource requests: the handles through which a resource
//! provider answers the requests it serves.

use mln_engine::storage::ResourceError;
use mln_engine::storage::chrono::Timestamp;
use mln_engine::storage::response::Reason;
use mln_ffi_runtime::api::runtime::ResourceRequest;

use crate::error::Error;
use crate::generated::types::{
    MLN_RESOURCE_ERROR_REASON_CONNECTION, MLN_RESOURCE_ERROR_REASON_NOT_FOUND, MLN_RESOURCE_ERROR_REASON_OTHER,
    MLN_RESOURCE_ERROR_REASON_RATE_LIMIT, MLN_RESOURCE_ERROR_REASON_SERVER, mln_resource_error_reason,
};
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

fn error_reason(reason: mln_resource_error_reason) -> Option<Reason> {
    match reason {
        MLN_RESOURCE_ERROR_REASON_OTHER => Some(Reason::Other),
        MLN_RESOURCE_ERROR_REASON_NOT_FOUND => Some(Reason::NotFound),
        MLN_RESOURCE_ERROR_REASON_SERVER => Some(Reason::Server),
        MLN_RESOURCE_ERROR_REASON_CONNECTION => Some(Reason::Connection),
        MLN_RESOURCE_ERROR_REASON_RATE_LIMIT => Some(Reason::RateLimit),
        _ => None,
    }
}

/// The library's error for a reason the headers name, `Other` for any other.
pub(crate) fn resource_error(
    reason: mln_resource_error_reason,
    message: String,
    retry_after: Option<Timestamp>,
) -> ResourceError {
    ResourceError::with_retry_after(error_reason(reason).unwrap_or(Reason::Other), message, retry_after)
}

/// Whether the headers name `reason`.
pub(crate) fn is_error_reason(reason: mln_resource_error_reason) -> bool {
    error_reason(reason).is_some()
}
