//! The URL patterns of resource provider routes, resource transform rules and
//! HTTP header rules, and the checks on what those carry: text that reaches C
//! strings, and HTTP header fields.
//!
//! A pattern matches the whole URL. An exact pattern matches the one URL that
//! equals it. In a glob, `*` matches any bytes but `/`, `**` any bytes, `?`
//! one byte but `/`, and `\` makes the next byte match only itself. A glob compiles into a linear automaton, so matching takes time
//! in proportion to the pattern's tokens times the URL's bytes, whatever the
//! pattern.

use std::fmt::Write as _;

use mln_engine::storage::resource::Kind;
use mln_style::error::Error;

/// The most tokens a glob may hold, which bounds the work of matching one
/// URL. A run of `*` and an escaped byte are a token each.
pub const MAX_GLOB_TOKENS: usize = 4096;

/// A set of resource kinds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResourceKinds(u8);

impl ResourceKinds {
    /// No kind.
    pub const NONE: Self = Self(0);
    /// Every kind.
    pub const ALL: Self = Self(u8::MAX);

    /// The set of `kind` alone.
    #[must_use]
    pub const fn of(kind: Kind) -> Self {
        Self(1 << kind as u8)
    }

    /// Whether the set holds `kind`.
    #[must_use]
    pub const fn contains(self, kind: Kind) -> bool {
        self.0 & Self::of(kind).0 != 0
    }

    /// Adds `kind` to the set.
    pub fn insert(&mut self, kind: Kind) {
        self.0 |= Self::of(kind).0;
    }
}

// `ALL` has one bit for each kind.
const _: () = assert!(Kind::Image as u8 == 7);

impl FromIterator<Kind> for ResourceKinds {
    fn from_iter<I: IntoIterator<Item = Kind>>(kinds: I) -> Self {
        let mut set = Self::NONE;
        kinds.into_iter().for_each(|kind| set.insert(kind));
        set
    }
}

/// `bytes`, which reach a C string, unless they hold a NUL, which would cut
/// the string short. `name` names them in the failure.
pub fn c_string_bytes<'a>(bytes: &'a [u8], name: &str) -> Result<&'a [u8], Error> {
    if bytes.contains(&0) {
        return Err(Error::invalid_argument(format!("{name} contains embedded NUL")));
    }
    Ok(bytes)
}

/// The UTF-8 text of `bytes`, which reach a C string, as for
/// [`c_string_bytes`].
pub fn c_string_text<'a>(bytes: &'a [u8], name: &str) -> Result<&'a str, Error> {
    let bytes = c_string_bytes(bytes, name)?;
    core::str::from_utf8(bytes).map_err(|_| Error::invalid_argument(format!("{name} is not valid UTF-8")))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Literal(u8),
    /// `?`
    Any,
    /// `*`
    Segment,
    /// `**`, or a longer run of `*`.
    Spanning,
}

/// A compiled glob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glob {
    tokens: Vec<Token>,
}

impl Glob {
    /// The tokens that `pattern` compiles into.
    #[must_use]
    pub fn token_count(pattern: &[u8]) -> usize {
        let mut count = 0;
        let mut index = 0;
        while index < pattern.len() {
            match pattern[index] {
                b'*' => {
                    while pattern.get(index + 1) == Some(&b'*') {
                        index += 1;
                    }
                }
                b'\\' if index + 1 < pattern.len() => index += 1,
                _ => {}
            }
            count += 1;
            index += 1;
        }
        count
    }

    #[must_use]
    pub fn new(pattern: &[u8]) -> Self {
        let mut tokens = Vec::with_capacity(Self::token_count(pattern));
        let mut index = 0;
        while index < pattern.len() {
            let token = match pattern[index] {
                b'*' => {
                    let start = index;
                    while pattern.get(index + 1) == Some(&b'*') {
                        index += 1;
                    }
                    if index == start { Token::Segment } else { Token::Spanning }
                }
                b'?' => Token::Any,
                b'\\' if index + 1 < pattern.len() => {
                    index += 1;
                    Token::Literal(pattern[index])
                }
                byte => Token::Literal(byte),
            };
            tokens.push(token);
            index += 1;
        }
        Self { tokens }
    }

    #[must_use]
    pub fn matches(&self, candidate: &[u8]) -> bool {
        let tokens = &self.tokens;
        // `states[i]` says whether the first `i` tokens match the bytes seen
        // so far.
        let mut states = vec![false; tokens.len() + 1];
        states[0] = true;
        for (index, token) in tokens.iter().enumerate() {
            states[index + 1] = matches!(token, Token::Segment | Token::Spanning) && states[index];
        }
        for &byte in candidate {
            let mut before = states[0];
            states[0] = false;
            for (index, token) in tokens.iter().enumerate() {
                let old = states[index + 1];
                states[index + 1] = match token {
                    Token::Segment => states[index] || (old && byte != b'/'),
                    Token::Spanning => states[index] || old,
                    Token::Any => before && byte != b'/',
                    Token::Literal(literal) => before && byte == *literal,
                };
                before = old;
            }
        }
        states[tokens.len()]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Matcher {
    Exact(Vec<u8>),
    Glob(Glob),
}

/// The requests that a route or rule covers: kinds and a URL pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlPattern {
    kinds: ResourceKinds,
    matcher: Matcher,
}

impl UrlPattern {
    /// The pattern of `what` `index`, which covers `kinds` and matches `url`
    /// as a glob when `glob` is set, and exactly otherwise. It fails when
    /// `url` holds a NUL or the glob has more than [`MAX_GLOB_TOKENS`]
    /// tokens.
    pub fn new(what: &str, index: usize, kinds: ResourceKinds, glob: bool, url: &[u8]) -> Result<Self, Error> {
        let reject = |reason: &str| Error::invalid_argument(format!("{what} {index} {reason}"));
        let url = c_string_bytes(url, "url").map_err(|_| reject("has an invalid url"))?;
        let matcher = if glob {
            if Glob::token_count(url) > MAX_GLOB_TOKENS {
                return Err(reject(&format!("exceeds the glob limit of {MAX_GLOB_TOKENS} tokens")));
            }
            Matcher::Glob(Glob::new(url))
        } else {
            Matcher::Exact(url.to_vec())
        };
        Ok(Self { kinds, matcher })
    }

    /// Whether the pattern covers a request of `kind` to `url`.
    #[must_use]
    pub fn matches(&self, kind: Kind, url: &str) -> bool {
        self.kinds.contains(kind)
            && match &self.matcher {
                Matcher::Exact(exact) => exact == url.as_bytes(),
                Matcher::Glob(glob) => glob.matches(url.as_bytes()),
            }
    }
}

/// A resource provider's routes. Without routes, it serves every request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Routes(Vec<UrlPattern>);

impl Routes {
    #[must_use]
    pub fn new(routes: Vec<UrlPattern>) -> Self {
        Self(routes)
    }

    /// Whether the provider serves a request of `kind` to `url`.
    #[must_use]
    pub fn matches(&self, kind: Kind, url: &str) -> bool {
        self.0.is_empty() || self.0.iter().any(|route| route.matches(kind, url))
    }
}

/// An HTTP header's name and value, if a host may set them: a field name
/// that the library and the platform's transport don't manage, and a value
/// without control bytes but tabs. A failure's message names the header but
/// never its value.
pub fn http_header(name: &[u8], value: &[u8]) -> Result<(String, String), Error> {
    let name = c_string_bytes(name, "HTTP header name")?;
    let value = c_string_bytes(value, "HTTP header value")?;
    let is_token = |byte: &u8| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(byte);
    if name.is_empty() || !name.iter().all(is_token) {
        return Err(Error::invalid_argument("HTTP header name is not a valid field name"));
    }
    if !value.iter().all(|&byte| byte == b'\t' || (byte >= 0x20 && byte != 0x7F)) {
        return Err(Error::invalid_argument("HTTP header value contains a disallowed control byte"));
    }
    let value =
        core::str::from_utf8(value).map_err(|_| Error::invalid_argument("HTTP header value must be valid UTF-8"))?;
    // A field name is ASCII.
    let name = String::from_utf8_lossy(name).into_owned();
    if mln_runtime::is_managed_http_header(&name) {
        return Err(Error::invalid_argument(format!(
            "HTTP header \"{name}\" is managed by the library or the platform transport"
        )));
    }
    Ok((name, value.to_owned()))
}

/// Headers to add to the requests that a pattern covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderRule {
    pattern: UrlPattern,
    headers: Vec<(String, String)>,
}

impl HeaderRule {
    /// The rule that adds `headers`, each checked by [`http_header`], to the
    /// requests that `pattern` covers.
    #[must_use]
    pub fn new(pattern: UrlPattern, headers: Vec<(String, String)>) -> Self {
        Self { pattern, headers }
    }
}

/// An HTTP header transform's rules: the first that covers a request adds
/// its headers, and no other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeaderRules(Vec<HeaderRule>);

impl HeaderRules {
    #[must_use]
    pub fn new(rules: Vec<HeaderRule>) -> Self {
        Self(rules)
    }

    /// The headers for a request of `kind` to `url`.
    #[must_use]
    pub fn headers(&self, kind: Kind, url: &str) -> Vec<(String, String)> {
        self.0.iter().find(|rule| rule.pattern.matches(kind, url)).map(|rule| rule.headers.clone()).unwrap_or_default()
    }
}

/// Query parameters to add to the URLs that a pattern covers, encoded and
/// joined with `&`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryRule {
    pattern: UrlPattern,
    query: String,
}

impl QueryRule {
    /// The rule that adds `parameters`, as name and value, to the URLs that
    /// `pattern` covers.
    #[must_use]
    pub fn new(pattern: UrlPattern, parameters: &[(&str, &str)]) -> Self {
        let mut query = String::new();
        for (name, value) in parameters {
            if !query.is_empty() {
                query.push('&');
            }
            percent_encode(&mut query, name);
            query.push('=');
            percent_encode(&mut query, value);
        }
        Self { pattern, query }
    }
}

/// A resource transform's rules: the first that covers a request adds its
/// parameters, and no other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryRules(Vec<QueryRule>);

impl QueryRules {
    #[must_use]
    pub fn new(rules: Vec<QueryRule>) -> Self {
        Self(rules)
    }

    /// `url` with the parameters of the first rule that covers it, or as it
    /// is.
    #[must_use]
    pub fn apply(&self, kind: Kind, url: &str) -> String {
        match self.0.iter().find(|rule| rule.pattern.matches(kind, url)) {
            Some(rule) => append_query(url, &rule.query),
            None => url.to_owned(),
        }
    }
}

/// Percent-encodes every byte of `text` but RFC 3986's unreserved
/// characters.
fn percent_encode(out: &mut String, text: &str) {
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
}

/// `url` with `query` at the end of its query, before any fragment.
fn append_query(url: &str, query: &str) -> String {
    let fragment = url.find('#').unwrap_or(url.len());
    let (base, rest) = url.split_at(fragment);
    let mut rewritten = String::with_capacity(url.len() + query.len() + 1);
    rewritten.push_str(base);
    if !query.is_empty() {
        if !base.contains('?') {
            rewritten.push('?');
        } else if !base.ends_with(['?', '&']) {
            rewritten.push('&');
        }
        rewritten.push_str(query);
    }
    rewritten.push_str(rest);
    rewritten
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glob(pattern: &str, url: &str) -> bool {
        Glob::new(pattern.as_bytes()).matches(url.as_bytes())
    }

    #[test]
    fn globs_match_segments_trees_and_single_bytes() {
        assert!(glob("https://*.example.com/tiles/**", "https://a.example.com/tiles/1/2/3.pbf"));
        assert!(!glob("https://*.example.com/tiles/**", "https://a.b/c.example.com/tiles/1"));
        assert!(glob("http://127.0.0.1:*/routed/**", "http://127.0.0.1:8080/routed/style.json"));
        assert!(!glob("custom://*", "custom://a/b"));
        assert!(glob("custom://**", "custom://a/b"));
        assert!(glob("custom://?", "custom://a"));
        assert!(!glob("custom://?", "custom:///"));
        assert!(!glob("custom://?", "custom://ab"));
        assert!(glob("**", ""));
        assert!(glob("a*", "a"));
        assert!(!glob("", "a"));
        assert!(glob("", ""));
    }

    #[test]
    fn an_escape_matches_its_byte_only() {
        assert!(glob(r"a\*b", "a*b"));
        assert!(!glob(r"a\*b", "axb"));
        assert!(glob(r"a\?", "a?"));
        assert!(!glob(r"a\?", "ab"));
        // A trailing backslash is a literal one.
        assert!(glob("a\\", "a\\"));
    }

    #[test]
    fn tokens_count_runs_and_escapes_once() {
        assert_eq!(Glob::token_count(b"****"), 1);
        assert_eq!(Glob::token_count(b"\\?\\?"), 2);
        assert_eq!(Glob::token_count(b"a?*b**"), 5);
        // A matcher that backtracks at each star would try every way to
        // split the bytes between the stars, and not finish.
        let many = "a".repeat(4096 * 4);
        assert!(!Glob::new(b"**a**a**a**a**b").matches(many.as_bytes()));
    }

    #[test]
    fn a_query_goes_before_the_fragment() {
        assert_eq!(append_query("http://h/a", "k=v"), "http://h/a?k=v");
        assert_eq!(append_query("http://h/a?x=1", "k=v"), "http://h/a?x=1&k=v");
        assert_eq!(append_query("http://h/a?", "k=v"), "http://h/a?k=v");
        assert_eq!(append_query("http://h/a?x=1&", "k=v"), "http://h/a?x=1&k=v");
        assert_eq!(append_query("http://h/a#top", "k=v"), "http://h/a?k=v#top");
        assert_eq!(append_query("http://h/a", ""), "http://h/a");
    }

    #[test]
    fn parameters_encode_all_but_unreserved_bytes() {
        let mut out = String::new();
        percent_encode(&mut out, "a/b \u{e9}&c=~-._+%41");
        assert_eq!(out, "a%2Fb%20%C3%A9%26c%3D~-._%2B%2541");
    }

    #[test]
    fn headers_must_be_fields_the_library_does_not_manage() {
        assert_eq!(http_header(b"X-Token", b"a b").unwrap(), ("X-Token".into(), "a b".into()));
        let refused: [(&[u8], &[u8], &str); 6] = [
            (b"Bad Name", b"v", "HTTP header name is not a valid field name"),
            (b"", b"v", "HTTP header name is not a valid field name"),
            (b"X", b"bad\r\nvalue", "HTTP header value contains a disallowed control byte"),
            (b"range", b"bytes=0-1", "HTTP header \"range\" is managed by the library or the platform transport"),
            (b"X", b"\xff", "HTTP header value must be valid UTF-8"),
            (b"X", b"a\0b", "HTTP header value contains embedded NUL"),
        ];
        for (name, value, message) in refused {
            assert_eq!(http_header(name, value).unwrap_err().message, message);
        }
    }

    #[test]
    fn patterns_cover_their_kinds() {
        let pattern = UrlPattern::new("route", 0, ResourceKinds::ALL, false, b"custom://a").unwrap();
        assert!(pattern.matches(Kind::Style, "custom://a"));
        assert!(pattern.matches(Kind::Image, "custom://a"));
        assert!(!pattern.matches(Kind::Style, "custom://b"));
        let tiles = UrlPattern::new("route", 0, ResourceKinds::of(Kind::Tile), true, b"**").unwrap();
        assert!(tiles.matches(Kind::Tile, "anything"));
        assert!(!tiles.matches(Kind::Style, "anything"));
        let none = UrlPattern::new("route", 0, ResourceKinds::NONE, true, b"**").unwrap();
        assert!(!none.matches(Kind::Unknown, "anything"));
    }

    #[test]
    fn a_pattern_refuses_a_nul_and_an_oversized_glob() {
        let error = UrlPattern::new("route", 3, ResourceKinds::ALL, false, b"a\0b").unwrap_err();
        assert_eq!(error.message, "route 3 has an invalid url");
        let long = "?".repeat(MAX_GLOB_TOKENS + 1);
        let error = UrlPattern::new("header rule", 1, ResourceKinds::ALL, true, long.as_bytes()).unwrap_err();
        assert_eq!(error.message, "header rule 1 exceeds the glob limit of 4096 tokens");
        // As an exact pattern, the same URL has no tokens to bound.
        assert!(UrlPattern::new("route", 0, ResourceKinds::ALL, false, long.as_bytes()).is_ok());
    }

    #[test]
    fn the_first_rule_that_covers_a_request_applies() {
        let pattern = |url: &[u8]| UrlPattern::new("rule", 0, ResourceKinds::ALL, true, url).unwrap();
        let rules = QueryRules::new(vec![
            QueryRule::new(pattern(b"http://a/**"), &[("key", "a b"), ("v", "1")]),
            QueryRule::new(pattern(b"**"), &[("other", "x")]),
        ]);
        assert_eq!(rules.apply(Kind::Tile, "http://a/1"), "http://a/1?key=a%20b&v=1");
        assert_eq!(rules.apply(Kind::Tile, "http://b/1"), "http://b/1?other=x");
        let headers = HeaderRules::new(vec![HeaderRule::new(pattern(b"http://a/**"), vec![("X".into(), "1".into())])]);
        assert_eq!(headers.headers(Kind::Style, "http://a/s"), [("X".to_owned(), "1".to_owned())]);
        assert_eq!(headers.headers(Kind::Style, "http://b/s"), []);
        assert!(Routes::default().matches(Kind::Tile, "anything"));
        assert!(!Routes::new(vec![pattern(b"http://a/**")]).matches(Kind::Tile, "http://b/1"));
    }
}
