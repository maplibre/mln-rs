//! Regular expression style expression plugins written solely on
//! [`mln_plugin`]:
//!
//! - [`RegexMatchPlugin`] (`org.maplibre.mlnrs.plugin.regex-match`): tests whether a regular
//!   expression matches anywhere in a string.
//! - [`RegexReplacePlugin`] (`org.maplibre.mlnrs.plugin.regex-replace`): replaces all regex
//!   matches in a string (supporting `$1` capture groups).
//!
//! Both plugins register identically on an in-process
//! `mln_engine::RegistryBuilder` (`add_expression_plugin`) and on a C Plugin
//! ABI host (`mln_plugin_c::RegistryBuilder::register_expression`).

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

use std::cell::Cell;
use std::sync::Arc;

use hashlink::LruCache;
use mln_plugin::{ExprArg, ExprEvalCx, ExprOverloadDesc, ExprParams, ExprType, ExprValue, ExpressionPlugin};
use parking_lot::Mutex;
use regex::Regex;

/// Style expression name for [`RegexMatchPlugin`].
pub const REGEX_MATCH_EXPRESSION: &str = "org.maplibre.mlnrs.plugin.regex-match";

/// Style expression name for [`RegexReplacePlugin`].
pub const REGEX_REPLACE_EXPRESSION: &str = "org.maplibre.mlnrs.plugin.regex-replace";

/// Maximum number of compiled regular expressions retained in a [`RegexCache`].
const REGEX_CACHE_LIMIT: usize = 256;

/// Maximum number of compiled regular expressions retained per worker thread in
/// the lock-free L1 LRU cache.
const REGEX_L1_LIMIT: usize = 32;

thread_local! {
    static L1_CACHE: Cell<Option<LruCache<String, Arc<Regex>>>> = const { Cell::new(None) };
}

fn l1_get(pattern: &str) -> Option<Arc<Regex>> {
    L1_CACHE
        .try_with(|cell| {
            let mut cache = cell.take()?;
            let hit = cache.get(pattern).map(Arc::clone);
            cell.set(Some(cache));
            hit
        })
        .ok()
        .flatten()
}

fn l1_insert(pattern: &str, compiled: Arc<Regex>) {
    let _ = L1_CACHE.try_with(|cell| {
        let mut cache = cell.take().unwrap_or_else(|| LruCache::new(REGEX_L1_LIMIT));
        cache.insert(pattern.to_owned(), compiled);
        cell.set(Some(cache));
    });
}

/// Thread-safe bounded LRU cache of compiled regular expressions that can be
/// shared between [`RegexMatchPlugin`] and [`RegexReplacePlugin`].
#[derive(Clone)]
pub struct RegexCache(Arc<Mutex<LruCache<String, Arc<Regex>>>>);

impl Default for RegexCache {
    fn default() -> Self {
        Self::with_capacity(REGEX_CACHE_LIMIT)
    }
}

impl std::fmt::Debug for RegexCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegexCache").finish_non_exhaustive()
    }
}

impl RegexCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn with_capacity(capacity: usize) -> Self {
        Self(Arc::new(Mutex::new(LruCache::new(capacity))))
    }

    fn get_or_compile(&self, pattern: &str) -> Result<Arc<Regex>, String> {
        if let Some(re) = l1_get(pattern) {
            return Ok(re);
        }
        let compiled = self.get_or_compile_l2(pattern)?;
        l1_insert(pattern, Arc::clone(&compiled));
        Ok(compiled)
    }

    fn get_or_compile_l2(&self, pattern: &str) -> Result<Arc<Regex>, String> {
        {
            let mut cache = self.0.lock();
            if let Some(re) = cache.get(pattern) {
                return Ok(Arc::clone(re));
            }
        }
        let compiled = Arc::new(Regex::new(pattern).map_err(|err| format!("invalid regex '{pattern}': {err}"))?);
        let mut cache = self.0.lock();
        if let Some(existing) = cache.get(pattern) {
            return Ok(Arc::clone(existing));
        }
        cache.insert(pattern.to_owned(), Arc::clone(&compiled));
        Ok(compiled)
    }
}

/// `["org.maplibre.mlnrs.plugin.regex-match", text, pattern] -> boolean`.
#[derive(Clone, Debug, Default)]
pub struct RegexMatchPlugin {
    cache: RegexCache,
}

impl RegexMatchPlugin {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_cache(cache: RegexCache) -> Self {
        Self { cache }
    }
}

impl ExpressionPlugin for RegexMatchPlugin {
    fn name(&self) -> &'static str {
        REGEX_MATCH_EXPRESSION
    }

    fn overloads(&self) -> Vec<ExprOverloadDesc> {
        vec![ExprOverloadDesc::new(ExprParams::Fixed(vec![ExprType::String, ExprType::String]), ExprType::Boolean)]
    }

    fn evaluate(
        &self,
        _overload_index: usize,
        args: &[ExprArg<'_>],
        _cx: &ExprEvalCx<'_>,
    ) -> Result<ExprValue, String> {
        let [ExprArg::String(text), ExprArg::String(pattern)] = args else {
            return Err("org.maplibre.mlnrs.plugin.regex-match expects (string, string)".into());
        };
        let re = self.cache.get_or_compile(pattern)?;
        Ok(ExprValue::Bool(re.is_match(text)))
    }
}

/// `["org.maplibre.mlnrs.plugin.regex-replace", text, pattern, replacement] -> string`.
#[derive(Clone, Debug, Default)]
pub struct RegexReplacePlugin {
    cache: RegexCache,
}

impl RegexReplacePlugin {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_cache(cache: RegexCache) -> Self {
        Self { cache }
    }
}

impl ExpressionPlugin for RegexReplacePlugin {
    fn name(&self) -> &'static str {
        REGEX_REPLACE_EXPRESSION
    }

    fn overloads(&self) -> Vec<ExprOverloadDesc> {
        vec![ExprOverloadDesc::new(
            ExprParams::Fixed(vec![ExprType::String, ExprType::String, ExprType::String]),
            ExprType::String,
        )]
    }

    fn evaluate(
        &self,
        _overload_index: usize,
        args: &[ExprArg<'_>],
        _cx: &ExprEvalCx<'_>,
    ) -> Result<ExprValue, String> {
        let [ExprArg::String(text), ExprArg::String(pattern), ExprArg::String(replacement)] = args else {
            return Err("org.maplibre.mlnrs.plugin.regex-replace expects (string, string, string)".into());
        };
        let re = self.cache.get_or_compile(pattern)?;
        Ok(ExprValue::String(re.replace_all(text, *replacement).into_owned()))
    }
}

/// Registers [`RegexMatchPlugin`] and [`RegexReplacePlugin`] (sharing one
/// [`RegexCache`]) on `registrar`.
pub fn register<R: mln_plugin::PluginRegistrar>(registrar: &mut R) -> mln_plugin::Result<()> {
    let cache = RegexCache::new();
    registrar.add_expression_plugin(RegexMatchPlugin::with_cache(cache.clone()))?;
    registrar.add_expression_plugin(RegexReplacePlugin::with_cache(cache))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_cache_evicts_least_recently_used_without_clearing_hot_patterns() {
        let cache = RegexCache::with_capacity(3);
        let p0 = "^a\\d+$";
        let p1 = "^b\\d+$";
        let p2 = "^c\\d+$";
        let p3 = "^d\\d+$";

        let first = cache.get_or_compile_l2(p0).expect("p0");
        let _ = cache.get_or_compile_l2(p1).expect("p1");
        let _ = cache.get_or_compile_l2(p2).expect("p2");
        // Promote p0 so p1 becomes the least recently used entry.
        let promoted = cache.get_or_compile_l2(p0).expect("p0 hit");
        assert!(Arc::ptr_eq(&first, &promoted));

        let _ = cache.get_or_compile_l2(p3).expect("p3");
        let guard = cache.0.lock();
        assert_eq!(guard.len(), 3);
        assert!(guard.contains_key(p0), "recently used pattern must stay cached");
        assert!(!guard.contains_key(p1), "least recently used pattern must be evicted");
        assert!(guard.contains_key(p2));
        assert!(guard.contains_key(p3));
    }
}
