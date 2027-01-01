//! Provider routing, cache metadata and single-use request handles.

use std::sync::Arc;

use mln_engine::storage::chrono::Timestamp;
use mln_engine::storage::resource::{Kind, Priority, Usage};
use mln_engine::storage::response::{Caching, Reason};
use mln_engine::storage::{LoadingMethod, Resource, ResourceError, Response, ResponseBody, StoragePolicy};
use mln_rpc::api::events::{Notice, ResourceTask};
use mln_rpc::api::resources::{self as wire, ResourceAnswer, ResourceOutcome};
use parking_lot::Mutex;

use crate::host::error::Error;
use crate::host::handles::{HandleKind, HandleTable};
use crate::host::mailbox::Host;
use crate::{ResourceProvider, ResourceRequest};

pub(crate) fn resource_type(kind: Kind) -> mln_rpc::api::resources::ResourceType {
    use mln_rpc::api::resources::ResourceType;
    match kind {
        Kind::Unknown => ResourceType::Unknown,
        Kind::Style => ResourceType::Style,
        Kind::Source => ResourceType::Source,
        Kind::Tile => ResourceType::Tile,
        Kind::Glyphs => ResourceType::Glyphs,
        Kind::SpriteImage => ResourceType::SpriteImage,
        Kind::SpriteJSON => ResourceType::SpriteJson,
        Kind::Image => ResourceType::Image,
        Kind::Plugin => ResourceType::Plugin,
    }
}

pub(crate) fn failure(input: mln_rpc::api::resources::ResourceError, fallback: &str) -> ResourceError {
    use mln_rpc::api::events::ResourceFailure;
    let reason = match input.reason {
        ResourceFailure::Other => Reason::Other,
        ResourceFailure::NotFound => Reason::NotFound,
        ResourceFailure::Server => Reason::Server,
        ResourceFailure::Connection => Reason::Connection,
        ResourceFailure::RateLimit => Reason::RateLimit,
    };
    let message = if input.message.is_empty() { fallback.to_owned() } else { input.message };
    ResourceError::with_retry_after(reason, message, input.retry_after_unix_ms.map(timestamp))
}

static REQUESTS: HandleTable<Mutex<Option<ResourceRequest>>> = HandleTable::new(HandleKind::ResourceRequest);

pub(crate) fn dispose(handle: u64) -> Result<(), Error> {
    if let Some(object) = REQUESTS.retire(handle)? {
        let request = object.lock().take();
        drop(request);
    }
    Ok(())
}

fn unix_ms(timestamp: Timestamp) -> i64 {
    timestamp.secs_since_epoch().saturating_mul(1000)
}

/// The timestamp that `unix_ms` names, to the second, as the cache stores
/// them.
fn timestamp(unix_ms: i64) -> Timestamp {
    Timestamp::from_secs(unix_ms / 1000)
}

fn metadata(runtime: u64, resource: &Resource) -> wire::ResourceRequest {
    let prior = resource.prior.as_ref();
    wire::ResourceRequest {
        runtime: mln_rpc::api::RuntimeHandle(runtime),
        url: resource.url.clone(),
        resource_type: resource_type(resource.kind),
        loading_method: match resource.loading_method {
            LoadingMethod::CacheOnly => wire::ResourceLoadingMethod::CacheOnly,
            LoadingMethod::NetworkOnly => wire::ResourceLoadingMethod::NetworkOnly,
            LoadingMethod::All => wire::ResourceLoadingMethod::All,
        },
        priority: match resource.priority {
            Priority::Regular => wire::ResourcePriority::Regular,
            Priority::Low => wire::ResourcePriority::Low,
        },
        usage: match resource.usage {
            Usage::Online => wire::ResourceUsage::Online,
            Usage::Offline => wire::ResourceUsage::Offline,
        },
        storage_policy: match resource.storage_policy {
            StoragePolicy::Permanent => wire::ResourceStoragePolicy::Permanent,
            StoragePolicy::Volatile => wire::ResourceStoragePolicy::Volatile,
        },
        range: resource.data_range.map(|(start, end)| wire::ResourceRange { start, end }),
        prior_modified_unix_ms: prior.and_then(|p| p.modified).map(unix_ms),
        prior_expires_unix_ms: prior.and_then(|p| p.caching.expires).map(unix_ms),
        prior_etag: prior.and_then(|p| p.etag.clone()).unwrap_or_default(),
    }
}

struct HostProvider {
    host: Host,
    runtime: u64,
    routes: Vec<wire::ResourceRoute>,
}

pub(crate) fn provider(
    host: Host,
    runtime: u64,
    config: wire::ResourceProvider,
) -> Result<impl ResourceProvider, Error> {
    if config.routes.iter().any(|route| route.url_prefix.contains('\0')) {
        return Err(Error::invalid_argument("route URL prefix must not contain embedded NUL"));
    }
    Ok(HostProvider { host, runtime, routes: config.routes })
}

impl ResourceProvider for HostProvider {
    fn serves(&self, kind: Kind, url: &str) -> bool {
        let kind = resource_type(kind);
        self.routes.is_empty()
            || self.routes.iter().any(|route| {
                (route.kinds.is_empty() || route.kinds.contains(&kind)) && url.starts_with(&route.url_prefix)
            })
    }

    fn request(&self, request: ResourceRequest) {
        let resource = request.resource();
        let input = metadata(self.runtime, resource);
        let prior = resource.prior.as_ref().and_then(|p| p.withheld.clone());
        let object = Arc::new(Mutex::new(Some(request)));
        let Ok(handle) = REQUESTS.insert(Arc::clone(&object)) else { return };
        self.host.request(
            handle,
            &Notice::ResourceRequest(ResourceTask { request: mln_rpc::api::ResourceRequestHandle(handle), input }),
            prior.as_deref().map_or(&[], Vec::as_slice),
        );

        // Publish first so cancellation cannot overtake its request. A wake
        // may have already answered or disposed of it on this same thread.
        let host = self.host.clone();
        let registration = {
            let pending = object.lock();
            let Some(request) = pending.as_ref() else { return };
            request.on_cancel(move || host.cancelled(handle))
        };
        if registration.is_err() {
            self.host.cancelled(handle);
        }
    }
}

fn response(answer: ResourceAnswer, bytes: &[u8]) -> Result<Option<Response>, Error> {
    if !bytes.is_empty() && answer.outcome != ResourceOutcome::Data {
        return Err(Error::invalid_argument("only resource data accepts bytes"));
    }
    if answer.etag.contains('\0') {
        return Err(Error::invalid_argument("etag must not contain embedded NUL"));
    }
    let mut response = Response::no_content();
    response.body = match answer.outcome {
        ResourceOutcome::Data => ResponseBody::Data(Arc::new(bytes.to_vec())),
        ResourceOutcome::NoContent => ResponseBody::NoContent,
        ResourceOutcome::NotModified => ResponseBody::NotModified,
        ResourceOutcome::PassThrough => return Ok(None),
        ResourceOutcome::Fail(error) => ResponseBody::Error(Box::new(failure(error, "resource provider failed"))),
    };
    response.modified = answer.modified_unix_ms.map(timestamp);
    response.etag = (!answer.etag.is_empty()).then_some(answer.etag);
    response.caching =
        Caching { expires: answer.expires_unix_ms.map(timestamp), must_revalidate: answer.must_revalidate };
    response.no_store = answer.no_store;
    Ok(Some(response))
}

pub(crate) fn answer(handle: u64, answer: ResourceAnswer, bytes: &[u8]) -> Result<(), Error> {
    let object = REQUESTS.remove(handle)?;
    let request = object.lock().take().ok_or_else(|| Error::invalid_state("resource request already answered"))?;
    match response(answer, bytes)? {
        Some(response) => request.respond(response)?,
        None => request.pass_through()?,
    }
    Ok(())
}

pub(crate) fn cancelled(handle: u64) -> Result<bool, Error> {
    let object = REQUESTS.get(handle)?;
    Ok(object.lock().as_ref().is_none_or(ResourceRequest::is_cancelled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_data_response_can_carry_bytes() {
        let bytes = b"tile";
        let answer = ResourceAnswer { modified_unix_ms: Some(1_700_000_000_999), ..Default::default() };
        let native = response(answer, bytes).unwrap().unwrap();
        assert_eq!(native.data().map(|d| d.as_slice()), Some(&bytes[..]));
        assert_eq!(native.modified, Some(Timestamp::from_secs(1_700_000_000)));
        assert_eq!(native.caching, Caching::default());
        assert!(!native.no_store);
        for outcome in [ResourceOutcome::PassThrough, ResourceOutcome::NoContent, ResourceOutcome::NotModified] {
            assert!(response(ResourceAnswer { outcome, ..Default::default() }, bytes).is_err());
        }
    }

    #[test]
    fn a_resource_failure_carries_the_retry_time() {
        let error = mln_rpc::api::resources::ResourceError {
            reason: mln_rpc::api::events::ResourceFailure::RateLimit,
            message: String::new(),
            retry_after_unix_ms: Some(2000),
        };
        let answer = ResourceAnswer { outcome: ResourceOutcome::Fail(error), ..Default::default() };
        let native = response(answer, &[]).unwrap().unwrap();
        assert_eq!(
            native.error_ref().unwrap(),
            &ResourceError::with_retry_after(
                Reason::RateLimit,
                "resource provider failed",
                Some(Timestamp::from_secs(2))
            )
        );
    }

    #[test]
    fn revalidation_preserves_cache_directives() {
        let answer = ResourceAnswer {
            outcome: ResourceOutcome::NotModified,
            expires_unix_ms: Some(1000),
            must_revalidate: true,
            no_store: true,
            ..Default::default()
        };
        let native = response(answer, &[]).unwrap().unwrap();
        assert_eq!(native.caching, Caching { expires: Some(Timestamp::from_secs(1)), must_revalidate: true });
        assert!(native.no_store);
    }
}
