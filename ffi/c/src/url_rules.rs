//! The C side of resource provider routes, resource transform rules and HTTP
//! header rules: the arrays that callers pass, their kind masks and match
//! flags, and the views of text that reaches C strings. The patterns and
//! checks themselves are the FFI runtime's (`mln_ffi_runtime::url_rules`).

use mln_engine::storage::resource::Kind;
use mln_ffi_runtime::url_rules::{
    self as rules, HeaderRule, HeaderRules, QueryRule, QueryRules, ResourceKinds, Routes, UrlPattern,
};

use crate::buffer;
use crate::error::Error;
use crate::generated::abi::{KNOWN_RESOURCE_KIND_FLAGS, KNOWN_URL_MATCH_FLAGS};
use crate::generated::types::{
    MLN_RESOURCE_KIND_GLYPHS, MLN_RESOURCE_KIND_IMAGE, MLN_RESOURCE_KIND_PLUGIN, MLN_RESOURCE_KIND_SOURCE,
    MLN_RESOURCE_KIND_SPRITE_IMAGE, MLN_RESOURCE_KIND_SPRITE_JSON, MLN_RESOURCE_KIND_STYLE, MLN_RESOURCE_KIND_TILE,
    MLN_RESOURCE_KIND_UNKNOWN, MLN_URL_MATCH_FLAG_GLOB, mln_buffer_view, mln_http_header, mln_http_header_rule,
    mln_resource_kind, mln_resource_kind_flags, mln_resource_route, mln_resource_transform_rule, mln_url_match_flags,
    mln_url_query_parameter,
};

/// Every resource kind, for the mask conversion.
const KINDS: [Kind; 9] = [
    Kind::Unknown,
    Kind::Style,
    Kind::Source,
    Kind::Tile,
    Kind::Glyphs,
    Kind::SpriteImage,
    Kind::SpriteJSON,
    Kind::Image,
    Kind::Plugin,
];

/// The header's value for a resource kind.
pub(crate) fn abi_kind(kind: Kind) -> mln_resource_kind {
    match kind {
        Kind::Unknown => MLN_RESOURCE_KIND_UNKNOWN,
        Kind::Style => MLN_RESOURCE_KIND_STYLE,
        Kind::Source => MLN_RESOURCE_KIND_SOURCE,
        Kind::Tile => MLN_RESOURCE_KIND_TILE,
        Kind::Glyphs => MLN_RESOURCE_KIND_GLYPHS,
        Kind::SpriteImage => MLN_RESOURCE_KIND_SPRITE_IMAGE,
        Kind::SpriteJSON => MLN_RESOURCE_KIND_SPRITE_JSON,
        Kind::Image => MLN_RESOURCE_KIND_IMAGE,
        Kind::Plugin => MLN_RESOURCE_KIND_PLUGIN,
    }
}

/// The kinds of a mask of `MLN_RESOURCE_KIND_FLAG_*` bits, in which no bits
/// cover every kind.
fn kinds(mask: mln_resource_kind_flags) -> ResourceKinds {
    if mask == 0 {
        return ResourceKinds::ALL;
    }
    KINDS.into_iter().filter(|&kind| (mask >> abi_kind(kind)) & 1 != 0).collect()
}

/// The bytes of a view, which must not be null with a size.
///
/// # Safety
///
/// As for [`buffer::bytes`].
unsafe fn view_bytes<'a>(view: mln_buffer_view, name: &str) -> Result<&'a [u8], Error> {
    if view.size != 0 && view.data.is_null() {
        return Err(Error::invalid_argument(format!("{name} has null data with a nonzero size")));
    }
    // SAFETY: the caller's contract.
    unsafe { buffer::bytes(view, name) }
}

/// The UTF-8 text of a view that reaches a C string: neither null with a
/// size nor holding a NUL, which would cut the string short.
///
/// # Safety
///
/// As for [`buffer::bytes`].
pub(crate) unsafe fn c_text<'a>(view: mln_buffer_view, name: &str) -> Result<&'a str, Error> {
    // SAFETY: the caller's contract.
    let bytes = unsafe { view_bytes(view, name) }?;
    if bytes.contains(&0) {
        return Err(Error::invalid_argument(format!("{name} contains embedded NUL")));
    }
    core::str::from_utf8(bytes).map_err(|_| Error::invalid_argument(format!("{name} is not valid UTF-8")))
}

/// Checks and copies the pattern of `what` `index`.
///
/// # Safety
///
/// As for [`buffer::bytes`] on `url`.
unsafe fn pattern(
    what: &str,
    index: usize,
    kind_mask: mln_resource_kind_flags,
    flags: mln_url_match_flags,
    url: mln_buffer_view,
) -> Result<UrlPattern, Error> {
    let reject = |reason: &str| Error::invalid_argument(format!("{what} {index} {reason}"));
    // SAFETY: the caller's contract.
    let url = unsafe { view_bytes(url, "url") }.map_err(|_| reject("has an invalid url"))?;
    if kind_mask & !KNOWN_RESOURCE_KIND_FLAGS != 0 {
        return Err(reject("has unknown kind bits"));
    }
    if flags & !KNOWN_URL_MATCH_FLAGS != 0 {
        return Err(reject("has unknown flag bits"));
    }
    Ok(UrlPattern::new(what, index, kinds(kind_mask), flags & MLN_URL_MATCH_FLAG_GLOB != 0, url)?)
}

/// A struct of the headers that leads with its `size`, in an array whose
/// elements a caller built against later headers may make larger.
///
/// # Safety
///
/// The type is a `#[repr(C)]` bindgen struct whose first field is
/// `size: u32`.
unsafe trait SizedElement: Copy {}

// SAFETY: bindgen structs of the headers that start with `size: u32`.
unsafe impl SizedElement for mln_resource_route {}
// SAFETY: as above.
unsafe impl SizedElement for mln_http_header_rule {}
// SAFETY: as above.
unsafe impl SizedElement for mln_resource_transform_rule {}

const _: () = {
    assert!(core::mem::offset_of!(mln_resource_route, size) == 0);
    assert!(core::mem::offset_of!(mln_http_header_rule, size) == 0);
    assert!(core::mem::offset_of!(mln_resource_transform_rule, size) == 0);
};

/// Copies a caller's array of `count` sized elements, stepping by each one's
/// declared size. An element smaller than this library's struct, or whose
/// size would misalign the next, is rejected.
///
/// # Safety
///
/// `elements` is null, or points to `count` readable elements, each of the
/// size it declares.
unsafe fn sized_elements<T: SizedElement>(
    elements: *const T,
    count: usize,
    what: &str,
    plural: &str,
    count_name: &str,
) -> Result<Vec<T>, Error> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if elements.is_null() {
        return Err(Error::invalid_argument(format!("{plural} must not be null with a nonzero {count_name}")));
    }
    let mut copied = Vec::with_capacity(count.min(1024));
    let mut cursor = elements;
    for index in 0..count {
        // SAFETY: the caller's contract makes the element readable, the
        // checks on the sizes before keep it aligned, and it starts with its
        // `size: u32`.
        let size = unsafe { cursor.cast::<u32>().read() } as usize;
        if size < size_of::<T>() || !size.is_multiple_of(align_of::<T>()) {
            return Err(Error::invalid_argument(format!("{what} {index} has an invalid size")));
        }
        // SAFETY: as above, and the element holds at least a `T`.
        copied.push(unsafe { cursor.read() });
        // SAFETY: the next element starts `size` bytes on, within the
        // caller's array, or just past its end after the last.
        cursor = unsafe { cursor.byte_add(size) };
    }
    Ok(copied)
}

/// The items of a caller's plain array.
///
/// # Safety
///
/// `items` is null, or points to `count` readable items.
unsafe fn items<'a, T>(items: *const T, count: usize, error: impl FnOnce() -> Error) -> Result<&'a [T], Error> {
    if count == 0 {
        return Ok(&[]);
    }
    if items.is_null() {
        return Err(error());
    }
    // SAFETY: non-null, and the caller's contract.
    Ok(unsafe { core::slice::from_raw_parts(items, count) })
}

/// Checks and copies a caller's resource provider routes.
///
/// # Safety
///
/// As for [`sized_elements`], and each route's `url` is a valid view.
pub(crate) unsafe fn routes(routes: *const mln_resource_route, count: usize) -> Result<Routes, Error> {
    // SAFETY: the caller's contract.
    let routes = unsafe { sized_elements(routes, count, "route", "routes", "route_count") }?;
    let patterns = routes
        .iter()
        .enumerate()
        // SAFETY: the caller's contract.
        .map(|(index, route)| unsafe { pattern("route", index, route.kinds, route.flags, route.url) })
        .collect::<Result<_, _>>()?;
    Ok(Routes::new(patterns))
}

/// An HTTP header's name and value, checked as
/// `mln_http_header_transform_response_set_header()` checks them. A failure's
/// message names the header but never its value.
///
/// # Safety
///
/// As for [`buffer::bytes`] on both views.
pub(crate) unsafe fn http_header(name: mln_buffer_view, value: mln_buffer_view) -> Result<(String, String), Error> {
    // SAFETY: the caller's contract.
    let name = unsafe { view_bytes(name, "HTTP header name") }?;
    // SAFETY: the caller's contract.
    let value = unsafe { view_bytes(value, "HTTP header value") }?;
    Ok(rules::http_header(name, value)?)
}

/// Checks and copies a caller's HTTP header transform rules.
///
/// # Safety
///
/// As for [`sized_elements`], and each rule's `url` and `headers` are valid.
pub(crate) unsafe fn header_rules(rules: *const mln_http_header_rule, count: usize) -> Result<HeaderRules, Error> {
    // SAFETY: the caller's contract.
    let rules = unsafe { sized_elements(rules, count, "header rule", "rules", "rule_count") }?;
    let mut copied = Vec::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        // SAFETY: the caller's contract.
        let pattern = unsafe { pattern("header rule", index, rule.kinds, rule.flags, rule.url) }?;
        // SAFETY: the caller's contract.
        let headers: &[mln_http_header] = unsafe {
            items(rule.headers, rule.header_count, || {
                Error::invalid_argument(format!("header rule {index} has null headers with a nonzero header_count"))
            })
        }?;
        let headers = headers
            .iter()
            // SAFETY: the caller's contract.
            .map(|header| unsafe { http_header(header.name, header.value) })
            .collect::<Result<_, _>>()
            .map_err(|error| Error::invalid_argument(format!("header rule {index}: {}", error.message())))?;
        copied.push(HeaderRule::new(pattern, headers));
    }
    Ok(HeaderRules::new(copied))
}

/// Checks and copies a caller's resource transform rules. A failure's message
/// names the parameter but never its value.
///
/// # Safety
///
/// As for [`sized_elements`], and each rule's `url` and `parameters` are
/// valid.
pub(crate) unsafe fn query_rules(rules: *const mln_resource_transform_rule, count: usize) -> Result<QueryRules, Error> {
    const WHAT: &str = "resource transform rule";
    // SAFETY: the caller's contract.
    let rules = unsafe { sized_elements(rules, count, WHAT, "rules", "rule_count") }?;
    let mut copied = Vec::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        // SAFETY: the caller's contract.
        let pattern = unsafe { pattern(WHAT, index, rule.kinds, rule.flags, rule.url) }?;
        // SAFETY: the caller's contract.
        let parameters: &[mln_url_query_parameter] = unsafe {
            items(rule.parameters, rule.parameter_count, || {
                Error::invalid_argument(format!("{WHAT} {index} has null parameters with a nonzero parameter_count"))
            })
        }?;
        let mut texts = Vec::with_capacity(parameters.len());
        for (number, parameter) in parameters.iter().enumerate() {
            let reject =
                |reason: &str| Error::invalid_argument(format!("{WHAT} {index} parameter {number} has {reason}"));
            if parameter.name.size == 0 {
                return Err(reject("an empty name"));
            }
            // SAFETY: the caller's contract.
            let name = unsafe { c_text(parameter.name, "name") }.map_err(|_| reject("an invalid name"))?;
            // SAFETY: the caller's contract.
            let value = unsafe { c_text(parameter.value, "value") }.map_err(|_| reject("an invalid value"))?;
            texts.push((name, value));
        }
        copied.push(QueryRule::new(pattern, &texts));
    }
    Ok(QueryRules::new(copied))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::types::{
        MLN_RESOURCE_KIND_FLAG_ALL, MLN_RESOURCE_KIND_FLAG_GLYPHS, MLN_RESOURCE_KIND_FLAG_IMAGE,
        MLN_RESOURCE_KIND_FLAG_PLUGIN, MLN_RESOURCE_KIND_FLAG_SOURCE, MLN_RESOURCE_KIND_FLAG_SPRITE_IMAGE,
        MLN_RESOURCE_KIND_FLAG_SPRITE_JSON, MLN_RESOURCE_KIND_FLAG_STYLE, MLN_RESOURCE_KIND_FLAG_TILE,
        MLN_RESOURCE_KIND_FLAG_UNKNOWN,
    };

    fn view(text: &[u8]) -> mln_buffer_view {
        mln_buffer_view { data: text.as_ptr().cast(), size: text.len() }
    }

    #[test]
    fn each_kind_has_its_value_and_flag() {
        let table = [
            (Kind::Unknown, MLN_RESOURCE_KIND_UNKNOWN, MLN_RESOURCE_KIND_FLAG_UNKNOWN),
            (Kind::Style, MLN_RESOURCE_KIND_STYLE, MLN_RESOURCE_KIND_FLAG_STYLE),
            (Kind::Source, MLN_RESOURCE_KIND_SOURCE, MLN_RESOURCE_KIND_FLAG_SOURCE),
            (Kind::Tile, MLN_RESOURCE_KIND_TILE, MLN_RESOURCE_KIND_FLAG_TILE),
            (Kind::Glyphs, MLN_RESOURCE_KIND_GLYPHS, MLN_RESOURCE_KIND_FLAG_GLYPHS),
            (Kind::SpriteImage, MLN_RESOURCE_KIND_SPRITE_IMAGE, MLN_RESOURCE_KIND_FLAG_SPRITE_IMAGE),
            (Kind::SpriteJSON, MLN_RESOURCE_KIND_SPRITE_JSON, MLN_RESOURCE_KIND_FLAG_SPRITE_JSON),
            (Kind::Image, MLN_RESOURCE_KIND_IMAGE, MLN_RESOURCE_KIND_FLAG_IMAGE),
            (Kind::Plugin, MLN_RESOURCE_KIND_PLUGIN, MLN_RESOURCE_KIND_FLAG_PLUGIN),
        ];
        assert_eq!(table.len(), KINDS.len());
        for (kind, value, flag) in table {
            assert_eq!(abi_kind(kind), value);
            assert_eq!(kinds(flag), ResourceKinds::of(kind));
        }
        assert_eq!(kinds(MLN_RESOURCE_KIND_FLAG_ALL), ResourceKinds::ALL);
        // No bits cover every kind.
        assert_eq!(kinds(0), ResourceKinds::ALL);
    }

    #[test]
    fn patterns_refuse_unknown_bits_and_bad_urls() {
        // SAFETY: each view names a live slice, or is null with a size.
        unsafe {
            let tiles = pattern("route", 0, MLN_RESOURCE_KIND_FLAG_TILE, MLN_URL_MATCH_FLAG_GLOB, view(b"**")).unwrap();
            assert!(tiles.matches(Kind::Tile, "anything"));
            assert!(!tiles.matches(Kind::Style, "anything"));
            let error = pattern("route", 3, 0, 1 << 31, view(b"**")).unwrap_err();
            assert_eq!(error.message(), "route 3 has unknown flag bits");
            let error = pattern("route", 1, 1 << 30, 0, view(b"**")).unwrap_err();
            assert_eq!(error.message(), "route 1 has unknown kind bits");
            // A bad url comes before bad bits.
            let null = mln_buffer_view { data: core::ptr::null(), size: 1 };
            let error = pattern("header rule", 2, 1 << 30, 0, null).unwrap_err();
            assert_eq!(error.message(), "header rule 2 has an invalid url");
        }
    }

    #[test]
    fn text_that_reaches_a_c_string_has_no_nul() {
        // SAFETY: each view names a live slice, or is null with a size.
        unsafe {
            assert_eq!(c_text(view(b"etag"), "etag").unwrap(), "etag");
            for (text, message) in [
                (view(b"a\0b"), "etag contains embedded NUL"),
                (view(b"\xff"), "etag is not valid UTF-8"),
                (mln_buffer_view { data: core::ptr::null(), size: 1 }, "etag has null data with a nonzero size"),
            ] {
                assert_eq!(c_text(text, "etag").unwrap_err().message(), message);
            }
        }
    }

    #[test]
    fn a_header_view_must_not_be_null_with_a_size() {
        let null = mln_buffer_view { data: core::ptr::null(), size: 1 };
        // SAFETY: each view names a live slice, or is null with a size.
        let error = unsafe { http_header(null, view(b"v")) }.unwrap_err();
        assert_eq!(error.message(), "HTTP header name has null data with a nonzero size");
        // SAFETY: as above.
        assert_eq!(unsafe { http_header(view(b"X"), view(b"v")) }.unwrap(), ("X".into(), "v".into()));
    }

    #[test]
    fn sized_elements_step_by_their_declared_size() {
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Larger {
            route: mln_resource_route,
            extra: u64,
        }
        let route = |url: &'static [u8]| mln_resource_route {
            size: size_of::<Larger>() as u32,
            kinds: 0,
            flags: 0,
            url: view(url),
        };
        let larger = [Larger { route: route(b"a"), extra: 0 }, Larger { route: route(b"b"), extra: 0 }];
        // SAFETY: an array of elements that each declare their size.
        let routes = unsafe { routes(larger.as_ptr().cast(), larger.len()) }.unwrap();
        assert!(routes.matches(Kind::Style, "b"));
        assert!(!routes.matches(Kind::Style, "c"));
        let small = [mln_resource_route { size: 4, ..route(b"a") }];
        // SAFETY: as above.
        let error = unsafe { super::routes(small.as_ptr(), 1) }.unwrap_err();
        assert_eq!(error.message(), "route 0 has an invalid size");
        // SAFETY: null with a count.
        let error = unsafe { super::routes(core::ptr::null(), 1) }.unwrap_err();
        assert_eq!(error.message(), "routes must not be null with a nonzero route_count");
    }
}
