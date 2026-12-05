//! The transforms of a runtime's requests: the resource transform, which
//! rewrites their URLs, and the HTTP header transform, which adds headers to
//! them. Each is a host's callback, or a table of rules that the library
//! applies itself.

use mln_engine::storage::http_header_transform::HttpHeaders;
use mln_style::error::Error;
#[cfg(doc)]
use mln_style::error::ErrorKind;

use super::{ResourceKind, ResourceKinds, Runtime, UrlMatchFlags, pattern};
use crate::url_rules::{self, HeaderRule, HeaderRules, QueryRule, QueryRules};
use crate::vocab::Completion;
use crate::{ffi, process_exit};

/// A query parameter that a [`ResourceTransformRule`] adds to a URL.
///
/// Give [`name`](Self::name) and [`value`](Self::value) unencoded. The
/// library percent-encodes every byte of them except the letters, digits,
/// `-`, `.`, `_`, and `~`, and adds them as `name=value`.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UrlQueryParameter {
    pub name: String,
    pub value: String,
}

/// Query parameters to add to the URLs of requests that match a pattern.
///
/// The library adds the parameters, in order, at the end of the URL's query
/// and before any fragment. It keeps the parameters that the URL already has,
/// even one with the same name.
#[ffi::record(sized)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceTransformRule {
    /// The kinds of resource that the rule covers. None covers every kind.
    pub kinds: ResourceKinds,
    pub flags: UrlMatchFlags,
    pub url: String,
    pub parameters: Vec<UrlQueryParameter>,
}

/// Rewrites the URL of a network request before the library sends it.
///
/// # Threads
///
/// Runs on a library thread, which the request waits for, so return quickly.
#[ffi::callback(synchronous, rules = ResourceTransformRules)]
pub trait ResourceTransformCallback: Send + Sync {
    /// A request's kind and URL; the result is the URL to load instead, or
    /// none to keep it.
    fn transform(&self, kind: ResourceKind, url: &str) -> Option<String>;
}

/// The rules that rewrite request URLs, which decide for a
/// [`ResourceTransformCallback`] where a host's own code can't.
///
/// The first rule that matches a request adds its parameters, and no other. A
/// request that no rule matches keeps its URL. A rule whose URL holds a NUL,
/// or is a glob of more than 4096 tokens, matches no request.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceTransformRules {
    pub rules: Vec<ResourceTransformRule>,
}

impl ResourceTransformRules {
    /// The rules, compiled, without those that can't match.
    fn compile(&self) -> QueryRules {
        let rules = self.rules.iter().enumerate().filter_map(|(index, rule)| {
            let pattern = pattern("rule", index, rule.kinds, rule.flags, &rule.url).ok()?;
            let parameters: Vec<(&str, &str)> =
                rule.parameters.iter().map(|parameter| (parameter.name.as_str(), parameter.value.as_str())).collect();
            Some(QueryRule::new(pattern, &parameters))
        });
        QueryRules::new(rules.collect())
    }
}

impl ResourceTransformCallback for ResourceTransformRules {
    fn transform(&self, kind: ResourceKind, url: &str) -> Option<String> {
        Some(self.compile().apply(kind.into(), url))
    }
}

/// How to rewrite request URLs, for [`Runtime::set_resource_transform`].
#[ffi::registration]
pub struct ResourceTransform {
    pub callback: Box<dyn ResourceTransformCallback>,
}

/// An HTTP header.
///
/// `Accept` and `User-Agent` replace the defaults the library sends for the
/// request. [`name`](Self::name) can't be a header that the library or the
/// platform manages: `Accept-Encoding`, `Connection`, `Content-Length`,
/// `Host`, `If-Modified-Since`, `If-None-Match`, `Keep-Alive`,
/// `Proxy-Authorization`, `Proxy-Connection`, `Range`, `TE`, `Trailer`,
/// `Transfer-Encoding`, or `Upgrade`. Header names ignore letter case, and a
/// later header of a name replaces an earlier one. The library drops a header with
/// a name it manages, a name that isn't an HTTP field name, or a value with
/// control characters other than tabs.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

/// Headers to add to the HTTP requests whose URL matches a pattern.
#[ffi::record(sized)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpHeaderRule {
    /// The kinds of resource that the rule covers. None covers every kind.
    pub kinds: ResourceKinds,
    pub flags: UrlMatchFlags,
    pub url: String,
    pub headers: Vec<HttpHeader>,
}

/// Sets the headers of an HTTP request before the library sends it.
///
/// # Threads
///
/// Runs on a library thread, which the request waits for, so return quickly.
#[ffi::callback(synchronous, rules = HttpHeaderRules)]
pub trait HttpHeaderTransformCallback: Send + Sync {
    /// A request's kind and URL, after any resource transform; the result is
    /// the headers to add.
    fn headers(&self, kind: ResourceKind, url: &str) -> Vec<HttpHeader>;
}

/// The rules that add headers to HTTP requests, which decide for an
/// [`HttpHeaderTransformCallback`] where a host's own code can't.
///
/// The first rule that matches a request adds its headers, and no other. A
/// rule whose URL holds a NUL, or is a glob of more than 4096 tokens, matches
/// no request.
#[ffi::record]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpHeaderRules {
    pub rules: Vec<HttpHeaderRule>,
}

impl HttpHeaderTransformCallback for HttpHeaderRules {
    fn headers(&self, kind: ResourceKind, url: &str) -> Vec<HttpHeader> {
        let rules = self.rules.iter().enumerate().filter_map(|(index, rule)| {
            let pattern = pattern("rule", index, rule.kinds, rule.flags, &rule.url).ok()?;
            let headers = rule.headers.iter().map(|header| (header.name.clone(), header.value.clone())).collect();
            Some(HeaderRule::new(pattern, headers))
        });
        HeaderRules::new(rules.collect())
            .headers(kind.into(), url)
            .into_iter()
            .map(|(name, value)| HttpHeader { name, value })
            .collect()
    }
}

/// Headers to add to HTTP requests, for
/// [`Runtime::set_http_header_transform`].
#[ffi::registration]
pub struct HttpHeaderTransform {
    pub callback: Box<dyn HttpHeaderTransformCallback>,
}

/// The headers of `headers` that a host may set, a later one of a name in
/// place of an earlier one.
fn checked_headers(headers: Vec<HttpHeader>) -> HttpHeaders {
    let mut checked = HttpHeaders::new();
    for header in headers {
        let Ok((name, value)) = url_rules::http_header(header.name.as_bytes(), header.value.as_bytes()) else {
            continue;
        };
        match checked.iter_mut().find(|(existing, _)| existing.eq_ignore_ascii_case(&name)) {
            Some(existing) => *existing = (name, value),
            None => checked.push((name, value)),
        }
    }
    checked
}

#[ffi::export]
impl Runtime {
    /// Rewrites the URLs of the runtime's network requests.
    ///
    /// The transform replaces the one set before.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    #[ffi(execution = command)]
    pub fn set_resource_transform(&self, transform: ResourceTransform) -> Result<Completion<()>, Error> {
        let callback = transform.callback;
        self.inner().set_resource_transform(move |kind, url: &str, finished| {
            let rewritten = if process_exit::exiting() { None } else { callback.transform(kind.into(), url) };
            finished(Ok(rewritten.filter(|url| !url.is_empty()).unwrap_or_else(|| url.to_owned())));
        })
    }

    /// Stops rewriting the URLs of the runtime's network requests.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    #[ffi(execution = command)]
    pub fn clear_resource_transform(&self) -> Result<Completion<()>, Error> {
        self.inner().clear_resource_transform()
    }

    /// Adds headers to the runtime's HTTP requests.
    ///
    /// The transform replaces the one set before. A redirect to another
    /// origin drops its headers.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    ///
    /// # Web
    ///
    /// A request with added headers fails if the server redirects it, and a
    /// cross-origin one needs the server's CORS preflight to allow the
    /// headers.
    #[ffi(execution = command)]
    pub fn set_http_header_transform(&self, transform: HttpHeaderTransform) -> Result<Completion<()>, Error> {
        let callback = transform.callback;
        self.inner().set_http_header_transform(move |kind, url| {
            if process_exit::exiting() {
                return HttpHeaders::new();
            }
            checked_headers(callback.headers(kind.into(), url))
        })
    }

    /// Stops adding headers to the runtime's HTTP requests.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidState`] when the runtime was released.
    #[ffi(execution = command)]
    pub fn clear_http_header_transform(&self) -> Result<Completion<()>, Error> {
        self.inner().clear_http_header_transform()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(name: &str, value: &str) -> HttpHeader {
        HttpHeader { name: name.to_owned(), value: value.to_owned() }
    }

    #[test]
    fn a_rule_that_cannot_match_gives_way_to_the_next() {
        let long_glob = "?".repeat(4097);
        let rule = |url: &str, name: &str| ResourceTransformRule {
            kinds: ResourceKinds::default(),
            flags: UrlMatchFlags::GLOB,
            url: url.to_owned(),
            parameters: vec![UrlQueryParameter { name: name.to_owned(), value: "1".to_owned() }],
        };
        let rules =
            ResourceTransformRules { rules: vec![rule("a\0**", "nul"), rule(&long_glob, "long"), rule("**", "any")] };
        assert_eq!(rules.transform(ResourceKind::Style, "http://a/s.json"), Some("http://a/s.json?any=1".to_owned()));

        let header_rule = |url: &str, name: &str| HttpHeaderRule {
            kinds: ResourceKinds::default(),
            flags: UrlMatchFlags::GLOB,
            url: url.to_owned(),
            headers: vec![header(name, "1")],
        };
        let rules = HttpHeaderRules {
            rules: vec![header_rule("a\0**", "X-Nul"), header_rule(&long_glob, "X-Long"), header_rule("**", "X-Any")],
        };
        assert_eq!(rules.headers(ResourceKind::Style, "http://a/s.json"), vec![header("X-Any", "1")]);
    }

    #[test]
    fn a_request_gets_the_headers_it_can_send_with_a_later_name_winning() {
        let headers = vec![
            header("X-Token", "a"),
            header("Bad Name", "b"),
            header("X-Split", "c\r\nd"),
            header("Range", "bytes=0-1"),
            header("X-Tab", "e\tf"),
            header("x-token", "g"),
        ];
        assert_eq!(
            checked_headers(headers),
            vec![("x-token".to_owned(), "g".to_owned()), ("X-Tab".to_owned(), "e\tf".to_owned())]
        );
    }
}
