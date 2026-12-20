//! OpenStreetMap `opening_hours` style expression plugin written solely on
//! [`mln_plugin`]:
//!
//! - [`IsOpenNowPlugin`] (`org.maplibre.mlnrs.plugin.is-open-now`): evaluates an OSM
//!   `opening_hours` string against a host-controlled [`OpeningHoursClock`]
//!   (`HOST` capability).
//!
//! Registers identically on an in-process `mln_engine::RegistryBuilder`
//! (`add_expression_plugin`) and on a C Plugin ABI host
//! (`mln_plugin_c::RegistryBuilder::register_expression`).

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use chrono::DateTime;
use hashlink::LruCache;
use mln_plugin::{
    ExprArg, ExprCapabilities, ExprEvalCx, ExprOverloadDesc, ExprParams, ExprType, ExprValue, ExpressionPlugin,
};
use opening_hours::{DATE_END, OpeningHours};
use parking_lot::Mutex;

/// Style expression name for [`IsOpenNowPlugin`].
pub const IS_OPEN_NOW_EXPRESSION: &str = "org.maplibre.mlnrs.plugin.is-open-now";

/// Maximum number of parsed OSM `opening_hours` schedules retained in the
/// shared L2 LRU cache.
const OPENING_HOURS_CACHE_LIMIT: usize = 1024;

/// Maximum number of parsed schedules retained per worker thread in the
/// lock-free L1 LRU cache.
const OPENING_HOURS_L1_LIMIT: usize = 64;

thread_local! {
    static L1_CACHE: Cell<Option<LruCache<String, Arc<OpeningHours>>>> = const { Cell::new(None) };
}

fn l1_get(schedule: &str) -> Option<Arc<OpeningHours>> {
    L1_CACHE
        .try_with(|cell| {
            let mut cache = cell.take()?;
            let hit = cache.get(schedule).map(Arc::clone);
            cell.set(Some(cache));
            hit
        })
        .ok()
        .flatten()
}

fn l1_insert(schedule: &str, parsed: Arc<OpeningHours>) {
    let _ = L1_CACHE.try_with(|cell| {
        let mut cache = cell.take().unwrap_or_else(|| LruCache::new(OPENING_HOURS_L1_LIMIT));
        cache.insert(schedule.to_owned(), parsed);
        cell.set(Some(cache));
    });
}

/// Thread-safe bounded LRU cache of parsed OSM `opening_hours` schedules.
#[derive(Clone)]
struct OpeningHoursCache(Arc<Mutex<LruCache<String, Arc<OpeningHours>>>>);

impl Default for OpeningHoursCache {
    fn default() -> Self {
        Self::with_capacity(OPENING_HOURS_CACHE_LIMIT)
    }
}

impl OpeningHoursCache {
    fn with_capacity(capacity: usize) -> Self {
        Self(Arc::new(Mutex::new(LruCache::new(capacity))))
    }

    fn get_or_parse(&self, schedule: &str) -> Result<Arc<OpeningHours>, String> {
        if let Some(oh) = l1_get(schedule) {
            return Ok(oh);
        }
        let parsed = self.get_or_parse_l2(schedule)?;
        l1_insert(schedule, Arc::clone(&parsed));
        Ok(parsed)
    }

    fn get_or_parse_l2(&self, schedule: &str) -> Result<Arc<OpeningHours>, String> {
        {
            let mut cache = self.0.lock();
            if let Some(oh) = cache.get(schedule) {
                return Ok(Arc::clone(oh));
            }
        }
        let parsed = Arc::new(
            schedule.parse::<OpeningHours>().map_err(|err| format!("invalid opening_hours '{schedule}': {err}"))?,
        );
        let mut cache = self.0.lock();
        if let Some(existing) = cache.get(schedule) {
            return Ok(Arc::clone(existing));
        }
        cache.insert(schedule.to_owned(), Arc::clone(&parsed));
        Ok(parsed)
    }
}

/// Host-controlled wall clock read by [`IsOpenNowPlugin`].
///
/// Stores local wall-clock time as seconds since `1970-01-01T00:00:00` (matching
/// OSM `opening_hours` local-time semantics). An application updates this clock
/// on a cadence (for example, once per minute or as the user drags a time
/// scrubber) and then calls
/// `map.invalidate_expression_functions(Some(&[IS_OPEN_NOW_EXPRESSION]))`.
///
/// Because `OpeningHoursClock` wraps an in-process `Arc<AtomicI64>`, a single
/// update is visible across threads in a native process or a single-instance
/// Wasm build. When browser tile workers are enabled (each with its own Wasm
/// linear memory and plugin instance), the host must deliver the updated
/// timestamp to every worker and wait for each worker to apply and acknowledge
/// it before calling
/// `map.invalidate_expression_functions(Some(&[IS_OPEN_NOW_EXPRESSION]))`, so
/// relayout jobs sent over the tile-worker port cannot observe the old clock.
#[derive(Clone, Debug)]
pub struct OpeningHoursClock(Arc<AtomicI64>);

impl OpeningHoursClock {
    /// Creates a clock initialized to `local_unix_seconds`.
    #[must_use]
    pub fn new(local_unix_seconds: i64) -> Self {
        Self(Arc::new(AtomicI64::new(local_unix_seconds)))
    }

    /// Updates the local wall-clock timestamp read by [`IsOpenNowPlugin`].
    pub fn set_unix_seconds(&self, local_unix_seconds: i64) {
        self.0.store(local_unix_seconds, Ordering::Relaxed);
    }

    /// Returns the current local wall-clock timestamp in seconds since
    /// `1970-01-01T00:00:00`.
    #[must_use]
    pub fn unix_seconds(&self) -> i64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// `["org.maplibre.mlnrs.plugin.is-open-now", ["get", "opening_hours"]] -> boolean` (`HOST` capability).
/// Evaluating it is an error while the clock is past the year 9999, the last
/// that schedules cover.
#[derive(Clone)]
pub struct IsOpenNowPlugin {
    clock: OpeningHoursClock,
    cache: OpeningHoursCache,
}

impl IsOpenNowPlugin {
    /// Creates a new plugin reading local wall-clock time from `clock`.
    #[must_use]
    pub fn new(clock: OpeningHoursClock) -> Self {
        Self { clock, cache: OpeningHoursCache::default() }
    }
}

impl std::fmt::Debug for IsOpenNowPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IsOpenNowPlugin").field("clock", &self.clock).finish_non_exhaustive()
    }
}

impl ExpressionPlugin for IsOpenNowPlugin {
    fn name(&self) -> &'static str {
        IS_OPEN_NOW_EXPRESSION
    }

    fn overloads(&self) -> Vec<ExprOverloadDesc> {
        vec![
            ExprOverloadDesc::new(ExprParams::Fixed(vec![ExprType::String]), ExprType::Boolean)
                .with_capabilities(ExprCapabilities::HOST),
        ]
    }

    fn evaluate(
        &self,
        _overload_index: usize,
        args: &[ExprArg<'_>],
        _cx: &ExprEvalCx<'_>,
    ) -> Result<ExprValue, String> {
        let [ExprArg::String(schedule)] = args else {
            return Err("org.maplibre.mlnrs.plugin.is-open-now expects (string)".into());
        };
        let seconds = self.clock.unix_seconds();
        // Schedules cover the dates before `DATE_END`, and the state of a
        // later time is not theirs to give.
        let now = DateTime::from_timestamp(seconds, 0)
            .map(|time| time.naive_utc())
            .filter(|now| *now < DATE_END)
            .ok_or_else(|| format!("opening_hours timestamp out of range: {seconds}"))?;
        let parsed = self.cache.get_or_parse(schedule)?;
        Ok(ExprValue::Bool(parsed.is_open(now)))
    }
}

/// Registers [`IsOpenNowPlugin`] with `clock` on `registrar`.
pub fn register<R: mln_plugin::PluginRegistrar>(registrar: &mut R, clock: OpeningHoursClock) -> mln_plugin::Result<()> {
    registrar.add_expression_plugin(IsOpenNowPlugin::new(clock))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_cache_evicts_least_recently_used_without_clearing_hot_entries() {
        let cache = OpeningHoursCache::with_capacity(3);
        let s0 = "Mo 08:00-17:00";
        let s1 = "Tu 08:00-17:00";
        let s2 = "We 08:00-17:00";
        let s3 = "Th 08:00-17:00";

        let first = cache.get_or_parse_l2(s0).expect("s0");
        let _ = cache.get_or_parse_l2(s1).expect("s1");
        let _ = cache.get_or_parse_l2(s2).expect("s2");
        // Promote s0 so s1 becomes the least recently used entry.
        let promoted = cache.get_or_parse_l2(s0).expect("s0 hit");
        assert!(Arc::ptr_eq(&first, &promoted));

        let _ = cache.get_or_parse_l2(s3).expect("s3");
        let guard = cache.0.lock();
        assert_eq!(guard.len(), 3);
        assert!(guard.contains_key(s0), "recently used schedule must stay cached");
        assert!(!guard.contains_key(s1), "least recently used schedule must be evicted");
        assert!(guard.contains_key(s2));
        assert!(guard.contains_key(s3));
    }
}
