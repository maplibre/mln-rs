//! Network requests that the host can serve or transform.

use mln_wire::Wire;

use super::events::ResourceFailure;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ResourceType {
    Unknown,
    Style,
    Source,
    Tile,
    Glyphs,
    SpriteImage,
    SpriteJson,
    Image,
    Plugin,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct TransformRequest {
    pub runtime: super::RuntimeHandle,
    pub resource_type: ResourceType,
    /// Original URL, including on retries.
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct RequestChanges {
    pub url: Option<String>,
    pub headers: Vec<HttpHeader>,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ResourceError {
    pub reason: ResourceFailure,
    pub message: String,
    pub retry_after_unix_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum TransformAnswer {
    Send(RequestChanges),
    Fail(ResourceError),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ResourceOutcome {
    /// The separate bulk payload holds the bytes, which can be empty.
    #[default]
    Data,
    NoContent,
    NotModified,
    PassThrough,
    Fail(ResourceError),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ResourceAnswer {
    pub outcome: ResourceOutcome,
    pub modified_unix_ms: Option<i64>,
    pub expires_unix_ms: Option<i64>,
    pub must_revalidate: bool,
    pub no_store: bool,
    pub etag: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ResourceRoute {
    /// Empty matches every kind.
    #[wire(describe = crate::schema::DefaultEmpty)]
    pub kinds: Vec<ResourceType>,
    /// Matched byte-for-byte before transforms.
    #[wire(describe = crate::schema::DefaultEmpty)]
    pub url_prefix: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ResourceProvider {
    /// Serve any matching route, or every network request if empty.
    #[wire(describe = crate::schema::DefaultEmpty)]
    pub routes: Vec<ResourceRoute>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ResourceLoadingMethod {
    All,
    CacheOnly,
    NetworkOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ResourcePriority {
    Regular,
    Low,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ResourceUsage {
    Online,
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ResourceStoragePolicy {
    Permanent,
    Volatile,
}

/// Both endpoints are inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ResourceRange {
    pub start: u64,
    pub end: u64,
}

/// The bulk payload holds any withheld copy from the cache.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct ResourceRequest {
    pub runtime: super::RuntimeHandle,
    pub url: String,
    pub resource_type: ResourceType,
    pub loading_method: ResourceLoadingMethod,
    pub priority: ResourcePriority,
    pub usage: ResourceUsage,
    pub storage_policy: ResourceStoragePolicy,
    pub range: Option<ResourceRange>,
    pub prior_modified_unix_ms: Option<i64>,
    pub prior_expires_unix_ms: Option<i64>,
    pub prior_etag: String,
}
