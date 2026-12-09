use super::*;

fn any_timestamp() -> Timestamp {
    Timestamp::from_secs(kani::any())
}

fn any_option<T>(value: impl FnOnce() -> T) -> Option<T> {
    if kani::any() { Some(value()) } else { None }
}

/// Any caching headers, with any times in them, received at any time, give a
/// freshness without a panic. `no-cache` is stale from the moment the
/// response was made, as old as its `Age` says, and must revalidate; a
/// heuristic lifetime lasts at most a week.
#[kani::proof]
fn any_caching_headers_have_a_freshness() {
    let cache_control = CacheControl {
        max_age: kani::any(),
        must_revalidate: kani::any(),
        no_cache: kani::any(),
        no_store: kani::any(),
    };
    let headers = CachingHeaders {
        cache_control: &cache_control,
        expires: any_option(any_timestamp),
        date: any_option(any_timestamp),
        age: kani::any(),
        last_modified: any_option(any_timestamp),
    };
    let received = any_timestamp();
    let freshness = headers.freshness(received);
    let (received, expires) =
        (i128::from(received.secs_since_epoch()), i128::from(freshness.expires.secs_since_epoch()));
    let age = i128::from(headers.age.unwrap_or(0).min(MAX_DELTA_SECONDS));
    assert!(freshness.must_revalidate == (cache_control.must_revalidate || cache_control.no_cache));
    assert!(freshness.no_store == cache_control.no_store);
    // Times past a timestamp's saturate.
    let saturated = |secs: i128| secs.clamp(i128::from(i64::MIN), i128::from(i64::MAX));
    if cache_control.no_cache {
        assert!(expires == saturated(received - age));
    } else if cache_control.max_age.is_none() && headers.expires.is_none() {
        assert!(saturated(received - age) <= expires);
        assert!(expires <= saturated(received - age + i128::from(MAX_HEURISTIC_LIFETIME)));
    }
}
