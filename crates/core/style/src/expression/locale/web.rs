//! The locale services in the browser: its `Intl.Collator` and
//! `Intl.NumberFormat`, with the browser's locale data. The default locale is
//! the browser's.
//!
//! The collation keywords go to `Intl.Collator` as options, so they apply in
//! the default locale too; the resolved locale keeps those that the
//! collator's `resolvedOptions()` reports as applied. `Intl.NumberFormat`
//! rounds the double's exact binary value, so a decimal tie that the double
//! can't represent, such as 2.675, rounds by its nearest double (2.67).
//!
//! JavaScript objects stay on the thread that made them, so each thread keeps
//! its own `Intl` objects, made on first use.

use std::cmp::Ordering;

use js_sys::{Object, Reflect};
use wasm_bindgen::prelude::*;

use super::keywords::CollationKeywords;
use super::{FractionDigits, Sensitivity, Style, default_locale_override};

mod intl {
    use js_sys::Object;
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = Intl)]
        pub(super) type Collator;

        #[wasm_bindgen(constructor, js_namespace = Intl, catch)]
        pub(super) fn new(locales: &JsValue, options: &Object) -> Result<Collator, JsValue>;

        #[wasm_bindgen(method)]
        pub(super) fn compare(this: &Collator, lhs: &str, rhs: &str) -> f64;

        #[wasm_bindgen(method, js_name = resolvedOptions)]
        pub(super) fn resolved_options(this: &Collator) -> ResolvedCollatorOptions;

        pub(super) type ResolvedCollatorOptions;

        #[wasm_bindgen(method, getter)]
        pub(super) fn locale(this: &ResolvedCollatorOptions) -> String;

        #[wasm_bindgen(method, getter)]
        pub(super) fn collation(this: &ResolvedCollatorOptions) -> Option<String>;

        #[wasm_bindgen(method, getter, js_name = caseFirst)]
        pub(super) fn case_first(this: &ResolvedCollatorOptions) -> Option<String>;

        #[wasm_bindgen(method, getter)]
        pub(super) fn numeric(this: &ResolvedCollatorOptions) -> Option<bool>;
    }

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = Intl)]
        pub(super) type NumberFormat;

        #[wasm_bindgen(constructor, js_namespace = Intl, catch)]
        pub(super) fn new(locales: &JsValue, options: &Object) -> Result<NumberFormat, JsValue>;

        #[wasm_bindgen(method)]
        pub(super) fn format(this: &NumberFormat, number: f64) -> String;
    }
}

#[inline(never)]
fn set_val(object: &Object, key: &str, value: &JsValue) {
    // Setting a property of a plain object can't fail.
    let _ = Reflect::set(object, &JsValue::from_str(key), value);
}

#[inline(never)]
fn set_str(object: &Object, key: &str, value: &str) {
    set_val(object, key, &JsValue::from_str(value));
}

/// Makes an `Intl` object for a language tag, or for the default locale when
/// the tag is empty or `Intl` rejects it.
#[inline(never)]
fn construct(tag: &str, options: &Object, is_collator: bool) -> Result<JsValue, String> {
    let make = |locales: &JsValue| {
        if is_collator {
            intl::Collator::new(locales, options).map(JsValue::from)
        } else {
            intl::NumberFormat::new(locales, options).map(JsValue::from)
        }
    };
    for candidate in [tag, default_locale_override().unwrap_or_default()] {
        if !candidate.is_empty()
            && let Ok(val) = make(&JsValue::from_str(candidate))
        {
            return Ok(val);
        }
    }
    make(&JsValue::UNDEFINED).map_err(|error| error.as_string().unwrap_or_else(|| "intl error".to_owned()))
}

#[inline(never)]
fn construct_collator(tag: &str, sensitivity: Sensitivity, keywords: &CollationKeywords) -> Result<JsValue, String> {
    let options = Object::new();
    // Never "search": see the collator contract in the parent module.
    set_str(&options, "usage", "sort");
    let sensitivity = match (sensitivity.diacritics, sensitivity.case) {
        (false, false) => "base",
        (false, true) => "case",
        (true, false) => "accent",
        (true, true) => "variant",
    };
    set_str(&options, "sensitivity", sensitivity);
    if let Some(collation) = &keywords.collation {
        set_str(&options, "collation", collation);
    }
    if let Some(case_first) = keywords.case_first {
        set_str(&options, "caseFirst", case_first.as_str());
    }
    if let Some(numeric) = keywords.numeric {
        set_val(&options, "numeric", &JsValue::from_bool(numeric));
    }
    construct(tag, &options, true)
}

#[derive(PartialEq, Eq)]
enum CacheKey {
    Collator(String, Sensitivity),
    NumberFormat(String, u8, String, FractionDigits),
}

#[cfg(not(target_feature = "atomics"))]
#[expect(unsafe_code, reason = "wasm32 without atomics is single-threaded, avoiding thread_local! overhead")]
mod cache {
    use std::cell::UnsafeCell;

    use wasm_bindgen::JsValue;

    use super::CacheKey;

    struct CacheCell(UnsafeCell<Vec<(CacheKey, JsValue)>>);

    // SAFETY: wasm32 without atomics has a single thread of execution, and
    // `with_cache` never invokes user callbacks while holding a mutable reference.
    unsafe impl Sync for CacheCell {}

    static INTL_CACHE: CacheCell = CacheCell(UnsafeCell::new(Vec::new()));

    pub(super) fn with_cache<R>(f: impl FnOnce(&mut Vec<(CacheKey, JsValue)>) -> R) -> R {
        // SAFETY: single-threaded wasm32; callers do not re-enter `with_cache`.
        f(unsafe { &mut *INTL_CACHE.0.get() })
    }
}

#[cfg(target_feature = "atomics")]
mod cache {
    use wasm_bindgen::JsValue;

    use super::CacheKey;

    thread_local! {
        #[expect(clippy::disallowed_types, reason = "thread-local !Send JS Intl cache")]
        static INTL_CACHE: std::cell::RefCell<Vec<(CacheKey, JsValue)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    pub(super) fn with_cache<R>(f: impl FnOnce(&mut Vec<(CacheKey, JsValue)>) -> R) -> R {
        INTL_CACHE.with_borrow_mut(f)
    }
}

use cache::with_cache;

#[inline(never)]
fn cache_put(key: CacheKey, value: JsValue) -> usize {
    with_cache(|cache| {
        if let Some((idx, (_, existing))) = cache.iter_mut().enumerate().find(|(_, (k, _))| *k == key) {
            *existing = value;
            idx
        } else {
            let idx = cache.len();
            cache.push((key, value));
            idx
        }
    })
}

/// An `Intl.Collator`'s settings, with the collator in each thread's cache.
pub(crate) struct Collator {
    #[cfg(not(target_feature = "atomics"))]
    cache_idx: usize,
    #[cfg(target_feature = "atomics")]
    tag: String,
    #[cfg(target_feature = "atomics")]
    sensitivity: Sensitivity,
    resolved_locale: String,
}

impl Collator {
    #[inline(never)]
    pub(crate) fn new(tag: &str, sensitivity: Sensitivity) -> Result<Self, String> {
        let keywords = CollationKeywords::parse(tag);
        let collator_js = construct_collator(tag, sensitivity, &keywords)?;
        let resolved = collator_js.unchecked_ref::<intl::Collator>().resolved_options();
        let honored = CollationKeywords {
            collation: keywords.collation.filter(|collation| resolved.collation().as_ref() == Some(collation)),
            case_first: keywords
                .case_first
                .filter(|case_first| resolved.case_first().as_deref() == Some(case_first.as_str())),
            numeric: keywords.numeric.filter(|numeric| resolved.numeric() == Some(*numeric)),
        };
        let locale = resolved.locale();
        let base = locale.as_bytes().windows(3).position(|w| w == b"-u-").map_or(locale.as_str(), |i| &locale[..i]);
        let resolved_locale = honored.append_to(base);
        let cache_idx = cache_put(CacheKey::Collator(tag.to_owned(), sensitivity), collator_js);
        #[cfg(not(target_feature = "atomics"))]
        {
            Ok(Collator { cache_idx, resolved_locale })
        }
        #[cfg(target_feature = "atomics")]
        {
            let _ = cache_idx;
            Ok(Collator { tag: tag.to_owned(), sensitivity, resolved_locale })
        }
    }

    #[inline(never)]
    pub(crate) fn compare(&self, lhs: &str, rhs: &str) -> Ordering {
        #[cfg(not(target_feature = "atomics"))]
        let cmp = with_cache(|cache| {
            cache.get(self.cache_idx).map(|(_, val)| val.unchecked_ref::<intl::Collator>().compare(lhs, rhs))
        });
        #[cfg(target_feature = "atomics")]
        let cmp = {
            let existing = with_cache(|cache| {
                cache
                    .iter()
                    .find(|(k, _)| matches!(k, CacheKey::Collator(t, s) if t == &self.tag && *s == self.sensitivity))
                    .map(|(_, v)| v.clone())
            });
            let val = match existing {
                Some(v) => Ok(v),
                None => {
                    let keywords = CollationKeywords::parse(&self.tag);
                    construct_collator(&self.tag, self.sensitivity, &keywords).map(|v| {
                        cache_put(CacheKey::Collator(self.tag.clone(), self.sensitivity), v.clone());
                        v
                    })
                }
            };
            val.ok().map(|v| v.unchecked_ref::<intl::Collator>().compare(lhs, rhs))
        };
        match cmp {
            Some(c) => c.partial_cmp(&0.0).unwrap_or(Ordering::Equal),
            None => lhs.cmp(rhs),
        }
    }

    pub(crate) fn resolved_locale(&self) -> &str {
        &self.resolved_locale
    }
}

/// Formats with an `Intl.NumberFormat` in the decimal, currency or unit
/// style, which applies the default fraction limits itself.
#[inline(never)]
pub(crate) fn format_number(
    number: f64,
    tag: &str,
    style: Style<'_>,
    digits: FractionDigits,
) -> Result<String, String> {
    let (kind, param) = match style {
        Style::Decimal => (0u8, ""),
        Style::Currency(currency) => (1u8, currency),
        Style::Unit(unit) => (2u8, unit),
    };
    if let Some(formatted) = with_cache(|cache| {
        cache
            .iter()
            .find(|(k, _)| matches!(k, CacheKey::NumberFormat(t, k, p, d) if t == tag && *k == kind && p == param && *d == digits))
            .map(|(_, val)| val.unchecked_ref::<intl::NumberFormat>().format(number))
    }) {
        return Ok(formatted);
    }
    let options = Object::new();
    set_str(
        &options,
        "style",
        match kind {
            0 => "decimal",
            1 => "currency",
            _ => "unit",
        },
    );
    if kind == 1 {
        set_str(&options, "currency", param);
    } else if kind == 2 {
        set_str(&options, "unit", param);
        set_str(&options, "unitDisplay", "short");
    }
    if let Some(min) = digits.min {
        set_val(&options, "minimumFractionDigits", &JsValue::from_f64(f64::from(min)));
    }
    if let Some(max) = digits.max {
        set_val(&options, "maximumFractionDigits", &JsValue::from_f64(f64::from(max)));
    }
    set_str(&options, "roundingMode", "halfEven");
    let val = construct(tag, &options, false)?;
    let formatted = val.unchecked_ref::<intl::NumberFormat>().format(number);
    with_cache(|cache| cache.push((CacheKey::NumberFormat(tag.to_owned(), kind, param.to_owned(), digits), val)));
    Ok(formatted)
}
