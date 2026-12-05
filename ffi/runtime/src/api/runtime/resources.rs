//! The resources that a runtime loads, and the resource provider that a host
//! serves them through.

use std::sync::Arc;

use mln_engine::storage::chrono::Timestamp;
use mln_engine::storage::resource::Kind;
use mln_engine::storage::response::{Caching, Reason};
use mln_engine::storage::{LoadingMethod, Resource, ResourceError, Response};
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;
use parking_lot::Mutex;

use super::Runtime;
use crate::ffi;
use crate::url_rules::{self, Routes, UrlPattern};
use crate::vocab::Completion;

/// The kind of a resource that the library loads.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ResourceKind {
    Unknown = 0,
    Style = 1,
    Source = 2,
    Tile = 3,
    Glyphs = 4,
    SpriteImage = 5,
    SpriteJson = 6,
    Image = 7,
    /// A file that a plugin layer type's resource property names.
    Plugin = 8,
}

/// Maps each resource kind to the library's and back.
macro_rules! resource_kinds {
    ($($kind:ident = $engine:ident),* $(,)?) => {
        impl From<Kind> for ResourceKind {
            fn from(kind: Kind) -> Self {
                match kind {
                    $(Kind::$engine => Self::$kind,)*
                }
            }
        }

        impl From<ResourceKind> for Kind {
            fn from(kind: ResourceKind) -> Self {
                match kind {
                    $(ResourceKind::$kind => Self::$engine,)*
                }
            }
        }
    };
}

resource_kinds!(
    Unknown = Unknown,
    Style = Style,
    Source = Source,
    Tile = Tile,
    Glyphs = Glyphs,
    SpriteImage = SpriteImage,
    SpriteJson = SpriteJSON,
    Image = Image,
    Plugin = Plugin,
);

/// A set of resource kinds.
#[ffi::flags(of = ResourceKind, offset = 0, constants(
    ALL = [Unknown, Style, Source, Tile, Glyphs, SpriteImage, SpriteJson, Image, Plugin],
))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResourceKinds(u32);

impl ResourceKinds {
    /// The kinds as the URL rules hold them, where none covers every kind.
    fn covered(self) -> url_rules::ResourceKinds {
        if self.is_empty() { url_rules::ResourceKinds::ALL } else { self.iter().map(Kind::from).collect() }
    }
}

/// How a URL pattern matches a request's URL.
///
/// A pattern matches the whole URL, query included. Without flags, it matches
/// only the URL that equals it exactly.
#[ffi::flags(bits(
    /// The URL matches the pattern as a glob. `*` matches any characters
    /// except `/`, `**` matches any characters, and `?` matches one character
    /// except `/`. `\` makes the next character match only itself. For
    /// example, `https://*.example.com/tiles/**` matches every URL under
    /// `/tiles/` on each subdomain of `example.com`.
    GLOB = 0,
), c_bit_prefix = "url_match")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct UrlMatchFlags(u32);

/// The URL pattern of route or rule `index`, which covers `kinds`.
pub(crate) fn pattern(
    what: &str,
    index: usize,
    kinds: ResourceKinds,
    flags: UrlMatchFlags,
    url: &str,
) -> Result<UrlPattern, Error> {
    UrlPattern::new(what, index, kinds.covered(), flags.contains(UrlMatchFlags::GLOB), url.as_bytes())
}

/// Where a request may load its resource from.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ResourceLoadingMethod {
    /// The cache or the network.
    #[default]
    All = 0,
    CacheOnly = 1,
    NetworkOnly = 2,
}

/// The priority of a resource request.
#[ffi::remote(mln_engine::storage::resource::Priority)]
#[repr(u32)]
pub enum ResourcePriority {
    Regular = 0,
    Low = 1,
}

/// Whether a request loads a resource for a map or an offline region.
#[ffi::remote(mln_engine::storage::resource::Usage)]
#[repr(u32)]
pub enum ResourceUsage {
    Online = 0,
    Offline = 1,
}

/// Whether the library keeps a loaded resource in its cache.
#[ffi::remote(mln_engine::storage::StoragePolicy)]
#[repr(u32)]
pub enum ResourceStoragePolicy {
    Permanent = 0,
    Volatile = 1,
}

/// The outcome of a resource request.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ResourceResponseStatus {
    #[default]
    Ok = 0,
    Error = 1,
    /// The resource exists and is empty.
    NoContent = 2,
    /// The earlier copy that the request's `prior_` fields describe is
    /// current.
    NotModified = 3,
}

/// Why a resource request failed.
#[ffi::enumeration]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ResourceErrorReason {
    /// A reason that no other value names.
    #[default]
    Other = 0,
    NotFound = 1,
    /// The server reported an error.
    Server = 2,
    /// The server couldn't be reached.
    Connection = 3,
    RateLimit = 4,
}

impl From<Reason> for ResourceErrorReason {
    fn from(reason: Reason) -> Self {
        match reason {
            Reason::NotFound => Self::NotFound,
            Reason::Server => Self::Server,
            Reason::Connection => Self::Connection,
            Reason::RateLimit => Self::RateLimit,
            Reason::Success | Reason::Other => Self::Other,
        }
    }
}

impl From<ResourceErrorReason> for Reason {
    fn from(reason: ResourceErrorReason) -> Self {
        match reason {
            ResourceErrorReason::Other => Self::Other,
            ResourceErrorReason::NotFound => Self::NotFound,
            ResourceErrorReason::Server => Self::Server,
            ResourceErrorReason::Connection => Self::Connection,
            ResourceErrorReason::RateLimit => Self::RateLimit,
        }
    }
}

/// The time `unix_ms` names, to the second, as the cache stores times.
fn timestamp(unix_ms: i64) -> Timestamp {
    Timestamp::from_secs(unix_ms / 1000)
}

fn unix_ms(timestamp: Timestamp) -> i64 {
    timestamp.secs_since_epoch().saturating_mul(1000)
}

/// The bytes from [`start`](Self::start) to [`end`](Self::end) of a
/// resource, both included.
#[ffi::record]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResourceRange {
    pub start: u64,
    pub end: u64,
}

/// A request that a resource provider serves.
///
/// When the cache holds an earlier copy of the resource, the `prior_` fields
/// describe it.
#[ffi::record(sized)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceRequestInfo {
    /// The URL as the style names it.
    pub requested_url: String,
    /// The URL to load, after the library expands any shorthand in
    /// [`ResourceRequestInfo::requested_url`] and before any resource
    /// transform. Routes match this URL.
    pub resolved_url: String,
    pub kind: ResourceKind,
    pub loading_method: ResourceLoadingMethod,
    pub priority: ResourcePriority,
    pub usage: ResourceUsage,
    pub storage_policy: ResourceStoragePolicy,
    /// The only bytes of the resource that the request wants, or none for all
    /// of it.
    #[ffi(bit = 0)]
    pub range: Option<ResourceRange>,
    #[ffi(bit = 1)]
    pub prior_modified_unix_ms: Option<i64>,
    #[ffi(bit = 2)]
    pub prior_expires_unix_ms: Option<i64>,
    /// The earlier copy's entity tag, or none when it has none.
    pub prior_etag: Option<String>,
    pub prior_data: Vec<u8>,
}

impl From<&Resource> for ResourceRequestInfo {
    fn from(resource: &Resource) -> Self {
        Self {
            requested_url: resource.url.clone(),
            // The library rewrites no URL before a provider sees it, so the
            // URL to load is the requested one.
            resolved_url: resource.url.clone(),
            kind: resource.kind.into(),
            loading_method: match resource.loading_method {
                LoadingMethod::CACHE => ResourceLoadingMethod::CacheOnly,
                LoadingMethod::NETWORK => ResourceLoadingMethod::NetworkOnly,
                _ => ResourceLoadingMethod::All,
            },
            priority: resource.priority,
            usage: resource.usage,
            storage_policy: resource.storage_policy,
            range: resource.data_range.map(|(start, end)| ResourceRange { start, end }),
            prior_modified_unix_ms: resource.prior_modified.map(unix_ms),
            prior_expires_unix_ms: resource.prior_caching.expires.map(unix_ms),
            prior_etag: resource.prior_etag.clone(),
            prior_data: resource.prior_data.as_deref().cloned().unwrap_or_default(),
        }
    }
}

/// The answer to a resource request.
#[ffi::record(sized)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceResponse {
    pub status: ResourceResponseStatus,
    /// Why the request failed, for [`ResourceResponseStatus::Error`].
    pub error_reason: ResourceErrorReason,
    /// The resource, for [`ResourceResponseStatus::Ok`].
    #[ffi(c_count = "byte_count")]
    pub bytes: Vec<u8>,
    /// A description of the error, for [`ResourceResponseStatus::Error`], or
    /// none for a generic one.
    pub error_message: Option<String>,
    /// Whether the library must not use this copy once it expires until it
    /// requests the resource again, not even while the server can't be
    /// reached, as `Cache-Control: must-revalidate` or `no-cache` says.
    pub must_revalidate: bool,
    #[ffi(bit = 0)]
    pub modified_unix_ms: Option<i64>,
    /// When this copy stops being fresh. Without it, the copy never expires.
    #[ffi(bit = 1)]
    pub expires_unix_ms: Option<i64>,
    /// The resource's entity tag, or none when it has none.
    pub etag: Option<String>,
    /// When to retry, for [`ResourceResponseStatus::Error`].
    #[ffi(bit = 2)]
    pub retry_after_unix_ms: Option<i64>,
    /// Whether the library must not store this copy, as
    /// `Cache-Control: no-store` says.
    pub no_store: bool,
}

impl From<ResourceResponse> for Response {
    fn from(response: ResourceResponse) -> Self {
        let mut native = Response {
            no_content: response.status == ResourceResponseStatus::NoContent,
            not_modified: response.status == ResourceResponseStatus::NotModified,
            modified: response.modified_unix_ms.map(timestamp),
            etag: response.etag.filter(|etag| !etag.is_empty()),
            caching: Caching {
                expires: response.expires_unix_ms.map(timestamp),
                must_revalidate: response.must_revalidate,
            },
            no_store: response.no_store,
            ..Response::default()
        };
        match response.status {
            ResourceResponseStatus::Ok => native.data = Some(Arc::new(response.bytes)),
            ResourceResponseStatus::Error => {
                let message = response
                    .error_message
                    .filter(|message| !message.is_empty())
                    .unwrap_or_else(|| "resource provider failed".to_owned());
                native.error = Some(Box::new(ResourceError::with_retry_after(
                    response.error_reason.into(),
                    message,
                    response.retry_after_unix_ms.map(timestamp),
                )));
            }
            ResourceResponseStatus::NoContent | ResourceResponseStatus::NotModified => {}
        }
        native
    }
}

/// A network request that a resource provider serves.
///
/// Answer it once, with [`complete`](Self::complete) or
/// [`pass_through`](Self::pass_through), now or later. Dropping it without
/// an answer fails the request with [`ResourceErrorReason::Other`].
///
/// # Threads
///
/// Any thread may answer it.
#[ffi::object]
#[derive(Clone)]
pub struct ResourceRequest(Arc<Mutex<Option<mln_runtime::ResourceRequest>>>);

impl ResourceRequest {
    fn new(request: mln_runtime::ResourceRequest) -> Self {
        Self(Arc::new(Mutex::new(Some(request))))
    }

    /// The request, which an answer takes.
    fn take(&self) -> Result<mln_runtime::ResourceRequest, Error> {
        self.0.lock().take().ok_or_else(|| Error::invalid_state("the resource request was answered"))
    }
}

#[ffi::export]
impl ResourceRequest {
    /// Answers the request.
    ///
    /// A failed answer fails the request with [`ResourceErrorReason::Other`],
    /// as dropping it does.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the library cancelled the request,
    ///   or it was answered.
    pub fn complete(self, response: ResourceResponse) -> Result<(), Error> {
        self.take()?.respond(response.into())
    }

    /// Hands the request back to the library to load as usual.
    ///
    /// A failed call fails the request with [`ResourceErrorReason::Other`],
    /// as dropping it does.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the library cancelled the request,
    ///   or it was answered.
    pub fn pass_through(self) -> Result<(), Error> {
        self.take()?.pass_through()
    }

    /// Reads whether the library cancelled the request, which then no longer
    /// accepts an answer. An answered request reads as cancelled.
    #[ffi(c_result = "cancelled")]
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.lock().as_ref().is_none_or(mln_runtime::ResourceRequest::is_cancelled)
    }

    /// Waits for the library to cancel the request, so that its provider can
    /// stop working on it.
    ///
    /// Completes with true once the library cancels the request, at once if
    /// it has, and with false once the request is answered or dropped first.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the request was answered, or an
    ///   earlier cancellation of it is pending.
    #[ffi(execution = operation)]
    pub fn cancellation(&self) -> Result<Completion<bool>, Error> {
        let (completion, resolve) = Completion::channel();
        let request = self.0.lock();
        let Some(request) = request.as_ref() else {
            return Err(Error::invalid_state("the resource request was answered"));
        };
        // Answers false when the request drops the callback without calling
        // it, as an answer does.
        let cancelled = Cancelled(Some(Box::new(resolve)));
        match request.on_cancel(move || cancelled.resolve(true)) {
            Ok(()) => Ok(completion),
            Err(error) if error.kind == mln_style::error::ErrorKind::Cancelled => Ok(Completion::ready(Ok(true))),
            Err(error) => Err(error),
        }
    }
}

/// What a request's cancellation resolves with: true when the library
/// cancels it, and false when it drops unresolved.
struct Cancelled(Option<Resolve>);

/// What resolves a request's cancellation.
type Resolve = Box<dyn FnOnce(Result<bool, Error>) + Send>;

impl Cancelled {
    fn resolve(mut self, cancelled: bool) {
        if let Some(resolve) = self.0.take() {
            resolve(Ok(cancelled));
        }
    }
}

impl Drop for Cancelled {
    fn drop(&mut self) {
        if let Some(resolve) = self.0.take() {
            resolve(Ok(false));
        }
    }
}

/// The requests that a resource provider serves.
#[ffi::record(sized)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceRoute {
    /// The kinds of resource that the route covers. None covers every kind.
    pub kinds: ResourceKinds,
    pub flags: UrlMatchFlags,
    pub url: String,
}

/// Serves a network request in place of the library.
///
/// Answer `request` with [`ResourceRequest::complete`], or hand it back to
/// the library with [`ResourceRequest::pass_through`]. Either can come now or
/// later, from any thread. A request dropped without an answer fails.
#[ffi::callback(stream(capacity = 256, overflow = drop_newest, item = ResourceRequested))]
pub trait ResourceProviderCallback: Send + Sync {
    /// A request, as `info` describes it.
    fn request(&self, info: ResourceRequestInfo, request: ResourceRequest);
}

/// A request that a [`ResourceProviderCallback`] serves.
#[ffi::record]
pub struct ResourceRequested {
    /// What the request asks for.
    pub info: ResourceRequestInfo,
    /// The request, which its answer takes and dropping fails.
    pub request: ResourceRequest,
}

/// A resource provider, for [`Runtime::set_resource_provider`].
#[ffi::registration(revoke = Runtime::clear_resource_provider)]
pub struct ResourceProvider {
    pub callback: Box<dyn ResourceProviderCallback>,
    /// The requests that the provider serves. Without routes, it serves every
    /// network request.
    pub routes: Vec<ResourceRoute>,
}

/// A host's provider, as the runtime calls it.
struct Provider {
    callback: Box<dyn ResourceProviderCallback>,
    routes: Routes,
}

impl mln_runtime::ResourceProvider for Provider {
    fn serves(&self, kind: Kind, url: &str) -> bool {
        self.routes.matches(kind, url)
    }

    fn request(&self, request: mln_runtime::ResourceRequest) {
        let info = ResourceRequestInfo::from(request.resource());
        self.callback.request(info, ResourceRequest::new(request));
    }
}

#[ffi::export]
impl Runtime {
    /// Serves the runtime's network requests through a callback.
    ///
    /// The provider receives the network requests that its routes match, and
    /// the library loads the rest as usual. A provider can serve URL schemes
    /// that the library can't load itself. The provider replaces the one set
    /// before.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidArgument`] when a route's URL holds a NUL, or is
    ///   a glob of more than 4096 tokens.
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    #[ffi(stream = "resource_requests", execution = command)]
    pub fn set_resource_provider(&self, provider: ResourceProvider) -> Result<Completion<()>, Error> {
        let routes = provider
            .routes
            .iter()
            .enumerate()
            .map(|(index, route)| pattern("route", index, route.kinds, route.flags, &route.url))
            .collect::<Result<_, _>>()?;
        self.inner().set_resource_provider(Provider { callback: provider.callback, routes: Routes::new(routes) })
    }

    /// Removes the runtime's resource provider, so the library loads every
    /// request itself.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    #[ffi(execution = command)]
    pub fn clear_resource_provider(&self) -> Result<Completion<()>, Error> {
        self.inner().clear_resource_provider()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_response_carries_its_resource_times_and_caching_rules_to_the_second() {
        let native = Response::from(ResourceResponse {
            bytes: b"tile".to_vec(),
            modified_unix_ms: Some(1_700_000_000_999),
            expires_unix_ms: Some(1_000),
            etag: Some(String::new()),
            must_revalidate: true,
            no_store: true,
            ..ResourceResponse::default()
        });
        assert_eq!(native.data.as_deref().map(Vec::as_slice), Some(&b"tile"[..]));
        assert_eq!(native.modified, Some(Timestamp::from_secs(1_700_000_000)));
        assert_eq!(native.caching, Caching { expires: Some(Timestamp::from_secs(1)), must_revalidate: true });
        assert_eq!((native.etag, native.no_store, native.error), (None, true, None));
    }

    #[test]
    fn a_failed_response_carries_its_reason_message_and_retry_time() {
        let failure = |error_message: Option<&str>| {
            let native = Response::from(ResourceResponse {
                status: ResourceResponseStatus::Error,
                error_reason: ResourceErrorReason::RateLimit,
                error_message: error_message.map(str::to_owned),
                retry_after_unix_ms: Some(2_000),
                ..ResourceResponse::default()
            });
            assert_eq!(native.data, None);
            native.error.map(|error| *error)
        };
        let retry_after = Some(Timestamp::from_secs(2));
        for (message, expected) in [
            (None, "resource provider failed"),
            (Some(""), "resource provider failed"),
            (Some("slow down"), "slow down"),
        ] {
            let expected = ResourceError::with_retry_after(Reason::RateLimit, expected, retry_after);
            assert_eq!(failure(message), Some(expected));
        }
    }

    #[test]
    fn an_empty_answer_carries_no_data() {
        for status in [ResourceResponseStatus::NoContent, ResourceResponseStatus::NotModified] {
            let native =
                Response::from(ResourceResponse { status, bytes: b"x".to_vec(), ..ResourceResponse::default() });
            let empty = (status == ResourceResponseStatus::NoContent, status == ResourceResponseStatus::NotModified);
            assert_eq!((native.data, native.no_content, native.not_modified), (None, empty.0, empty.1));
        }
    }
}
