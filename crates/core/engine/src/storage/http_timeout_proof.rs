use super::*;

fn any_timestamp() -> Timestamp {
    Timestamp::from_secs(kani::any())
}

fn any_reason() -> Reason {
    match kani::any::<u8>() % 5 {
        0 => Reason::NotFound,
        1 => Reason::Server,
        2 => Reason::Connection,
        3 => Reason::RateLimit,
        _ => Reason::Other,
    }
}

/// The wait from any time until any other is the seconds between them, and
/// none once the other has passed.
#[kani::proof]
fn until_is_the_seconds_left_or_none() {
    let (timestamp, now) = (any_timestamp(), any_timestamp());
    let wait = until(timestamp, now);
    let (timestamp, now) = (i128::from(timestamp.secs_since_epoch()), i128::from(now.secs_since_epoch()));
    assert!(wait.subsec_nanos() == 0);
    if timestamp > now {
        assert!(now + i128::from(wait.as_secs()) == timestamp);
    } else {
        assert!(wait.is_zero());
    }
}

/// A failure retries after whole seconds, or never for a resource that isn't
/// there: a server's `Retry-After` waits at least as long as it asks and at
/// least a second, and a backoff waits a second to a minute, longer the more
/// failures came before it. It holds for any number of failures and any
/// `Retry-After` at any time.
#[kani::proof]
fn a_retry_waits_at_least_a_second_and_backs_off_at_most_a_minute() {
    let (reason, failed, now) = (any_reason(), kani::any::<u32>(), any_timestamp());
    let retry_after = if kani::any() { Some(any_timestamp()) } else { None };
    let timeout = error_retry_timeout(reason, failed, retry_after, now);
    match (reason, retry_after) {
        (Reason::NotFound | Reason::Other, _) => assert!(timeout.is_none()),
        (Reason::Server | Reason::RateLimit, Some(retry_after)) => {
            let Some(timeout) = timeout else { panic!("a server that asks for a retry gets one") };
            assert!(timeout.subsec_nanos() == 0);
            assert!(timeout >= Duration::from_secs(1) && timeout >= until(retry_after, now));
        }
        (Reason::RateLimit, None) => assert!(timeout == Some(DEFAULT_RATE_LIMIT_TIMEOUT)),
        (Reason::Server | Reason::Connection, _) => {
            let Some(timeout) = timeout else { panic!("a backoff retries") };
            assert!(timeout.subsec_nanos() == 0);
            assert!(Duration::from_secs(1) <= timeout && timeout <= Duration::from_secs(60));
            if failed < u32::MAX {
                assert!(error_retry_timeout(reason, failed + 1, retry_after, now) >= Some(timeout));
            }
        }
    }
}
