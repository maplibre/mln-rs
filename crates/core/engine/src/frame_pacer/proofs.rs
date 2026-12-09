//! The throttle's grid, for any limit and any refresh times. Together the
//! proofs bound the callbacks: each one takes the grid's next point, which
//! then moves at least a period on and stays within a period and the slack of
//! the callback, so that `n` callbacks span at least `n - 2` periods less the
//! slack; and a refresh a period after the last callback always calls back.

use std::time::Duration;

use super::{Limit, Throttle};

fn any_time() -> Duration {
    let (secs, nanos): (u64, u32) = kani::any();
    kani::assume(nanos < 1_000_000_000);
    Duration::new(secs, nanos)
}

/// Any limit, or none. A limit's period is a second over its frames per
/// second, and its slack is less than the period: this takes any period up
/// to a second, and any slack up to the period.
fn any_limit() -> Option<Limit> {
    let (period, slack): (u32, u32) = kani::any();
    kani::assume(period < 1_000_000_000 && slack <= period);
    let period = if kani::any() { Duration::from_secs(1) } else { Duration::new(0, period) };
    let limit = Limit { frames_per_second: kani::any(), period, slack: Duration::new(0, slack) };
    if kani::any() { Some(limit) } else { None }
}

/// Whether the grid's next point, if any, is within the limit's period and
/// its slack after the last callback.
fn grid_follows_the_last_callback(throttle: &Throttle) -> bool {
    match (throttle.next, throttle.limit, throttle.last) {
        (None, ..) => true,
        (Some(next), Some(limit), Some(last)) => {
            last <= next && last.checked_add(limit.period + limit.slack).is_none_or(|bound| next <= bound)
        }
        (Some(_), ..) => false,
    }
}

/// Any throttle whose grid follows its last callback, as a new one's does.
fn any_throttle() -> Throttle {
    let throttle = Throttle {
        limit: any_limit(),
        next: if kani::any() { Some(any_time()) } else { None },
        last: if kani::any() { Some(any_time()) } else { None },
    };
    kani::assume(grid_follows_the_last_callback(&throttle));
    throttle
}

/// A refresh at any time, or a new limit, keeps the grid's next point within
/// a period and the slack of the last callback.
#[kani::proof]
fn the_grid_stays_within_a_period_of_the_last_callback() {
    assert!(grid_follows_the_last_callback(&Throttle::new(any_limit())));
    let mut throttle = any_throttle();
    if kani::any() {
        throttle.admit(any_time());
    } else {
        throttle.set_limit(any_limit());
    }
    assert!(grid_follows_the_last_callback(&throttle));
}

/// A callback on a clock that doesn't move backward moves the grid's next
/// point at least a period on.
#[kani::proof]
fn a_callback_moves_the_grid_a_period_on() {
    let mut throttle = any_throttle();
    let time = any_time();
    kani::assume(throttle.last.is_none_or(|last| last <= time));
    let (limit, next) = (throttle.limit, throttle.next);
    if throttle.admit(time)
        && let (Some(limit), Some(next)) = (limit, next)
    {
        assert!(next.checked_add(limit.period).is_none_or(|bound| throttle.next.unwrap() >= bound));
    }
}

/// A refresh on a clock that doesn't move backward that doesn't call back
/// leaves the throttle as it was.
#[kani::proof]
fn a_refused_refresh_changes_nothing() {
    let mut throttle = any_throttle();
    let time = any_time();
    kani::assume(throttle.last.is_none_or(|last| last <= time));
    let (limit, next, last) = (throttle.limit, throttle.next, throttle.last);
    if !throttle.admit(time) {
        assert!(throttle.limit == limit && throttle.next == next && throttle.last == last);
    }
}

/// A refresh a period or more after the last callback calls back, and
/// without a limit, every refresh does.
#[kani::proof]
fn a_refresh_a_period_after_the_last_callback_calls_back() {
    let mut throttle = any_throttle();
    let time = any_time();
    if let (Some(limit), Some(last)) = (throttle.limit, throttle.last) {
        kani::assume(last.checked_add(limit.period).is_some_and(|bound| time >= bound));
    }
    assert!(throttle.admit(time));
}
