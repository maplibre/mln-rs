// The clocks of std::time. On wasm32-unknown-unknown (the browser
// build) std's `Instant::now()` and `SystemTime::now()` panic, as there is no
// OS clock; on wasm32 we read `performance.now()` / `Date.now()` directly
// without `web_time`'s `thread_local!` machinery, and re-export `std::time`
// everywhere else. Every crate reads the clocks through here.

#[cfg(not(target_family = "wasm"))]
pub use web_time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_family = "wasm")]
mod wasm_clock {
    use core::ops::{Add, AddAssign, Sub, SubAssign};
    use core::time::Duration;

    use wasm_bindgen::prelude::wasm_bindgen;

    #[wasm_bindgen(
        inline_js = "export function mln_now_ms(){return typeof performance!=='undefined'?performance.now():Date.now();}"
    )]
    extern "C" {
        fn mln_now_ms() -> f64;
    }

    fn ms_to_nanos(ms: f64) -> u64 {
        if ms <= 0.0 || !ms.is_finite() { 0 } else { (ms * 1_000_000.0) as u64 }
    }

    fn dur_to_nanos(d: Duration) -> u64 {
        u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
    }

    /// Monotonic browser timestamp in nanoseconds (`performance.now()`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Instant(u64);

    impl Instant {
        #[must_use]
        pub fn now() -> Self {
            Self(ms_to_nanos(mln_now_ms()))
        }

        #[must_use]
        pub fn checked_duration_since(&self, earlier: Self) -> Option<Duration> {
            self.0.checked_sub(earlier.0).map(Duration::from_nanos)
        }

        #[must_use]
        pub fn saturating_duration_since(&self, earlier: Self) -> Duration {
            Duration::from_nanos(self.0.saturating_sub(earlier.0))
        }

        #[must_use]
        pub fn duration_since(&self, earlier: Self) -> Duration {
            self.saturating_duration_since(earlier)
        }

        #[must_use]
        pub fn elapsed(&self) -> Duration {
            Self::now().saturating_duration_since(*self)
        }

        #[must_use]
        pub fn checked_add(&self, duration: Duration) -> Option<Self> {
            u64::try_from(duration.as_nanos()).ok().and_then(|ns| self.0.checked_add(ns)).map(Self)
        }

        #[must_use]
        pub fn checked_sub(&self, duration: Duration) -> Option<Self> {
            u64::try_from(duration.as_nanos()).ok().and_then(|ns| self.0.checked_sub(ns)).map(Self)
        }
    }

    impl Add<Duration> for Instant {
        type Output = Self;
        fn add(self, rhs: Duration) -> Self {
            Self(self.0.saturating_add(dur_to_nanos(rhs)))
        }
    }

    impl AddAssign<Duration> for Instant {
        fn add_assign(&mut self, rhs: Duration) {
            *self = *self + rhs;
        }
    }

    impl Sub<Duration> for Instant {
        type Output = Self;
        fn sub(self, rhs: Duration) -> Self {
            Self(self.0.saturating_sub(dur_to_nanos(rhs)))
        }
    }

    impl SubAssign<Duration> for Instant {
        fn sub_assign(&mut self, rhs: Duration) {
            *self = *self - rhs;
        }
    }

    impl Sub<Instant> for Instant {
        type Output = Duration;
        fn sub(self, rhs: Instant) -> Duration {
            self.saturating_duration_since(rhs)
        }
    }

    /// Error returned by [`SystemTime::duration_since`] when `earlier` is later.
    #[derive(Clone, Debug)]
    pub struct SystemTimeError(Duration);

    impl SystemTimeError {
        #[must_use]
        pub fn duration(&self) -> Duration {
            self.0
        }
    }

    /// Wall-clock browser timestamp in milliseconds since Unix epoch (`Date.now()`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct SystemTime(u64);

    /// The Unix epoch (`1970-01-01 00:00:00 UTC`).
    pub const UNIX_EPOCH: SystemTime = SystemTime(0);

    impl SystemTime {
        #[must_use]
        pub fn now() -> Self {
            let ms = js_sys::Date::now();
            Self(if ms <= 0.0 || !ms.is_finite() { 0 } else { ms as u64 })
        }

        /// Returns the duration elapsed since `earlier`, or an error if `earlier` is later.
        pub fn duration_since(&self, earlier: Self) -> Result<Duration, SystemTimeError> {
            match self.0.checked_sub(earlier.0) {
                Some(ms) => Ok(Duration::from_millis(ms)),
                None => Err(SystemTimeError(Duration::from_millis(earlier.0 - self.0))),
            }
        }

        #[must_use]
        pub fn checked_add(&self, duration: Duration) -> Option<Self> {
            u64::try_from(duration.as_millis()).ok().and_then(|ms| self.0.checked_add(ms)).map(Self)
        }

        #[must_use]
        pub fn checked_sub(&self, duration: Duration) -> Option<Self> {
            u64::try_from(duration.as_millis()).ok().and_then(|ms| self.0.checked_sub(ms)).map(Self)
        }
    }

    impl Add<Duration> for SystemTime {
        type Output = Self;
        fn add(self, rhs: Duration) -> Self {
            Self(self.0.saturating_add(u64::try_from(rhs.as_millis()).unwrap_or(u64::MAX)))
        }
    }

    impl Sub<Duration> for SystemTime {
        type Output = Self;
        fn sub(self, rhs: Duration) -> Self {
            Self(self.0.saturating_sub(u64::try_from(rhs.as_millis()).unwrap_or(u64::MAX)))
        }
    }
}

#[cfg(target_family = "wasm")]
pub use wasm_clock::{Instant, SystemTime, UNIX_EPOCH};

/// Process-wide origin for signed-nanosecond timestamps shared between the
/// host clock (`clock_now_ns` / `Map::time_point_ns`) and plugin frame clocks
/// (`FrameInfo::time_point_ns` / `EvaluateCx::time_point_ns`).
static CLOCK_ORIGIN: crate::once::OnceCell<Instant> = crate::once::OnceCell::new();

/// Converts `instant` to signed nanoseconds relative to the process-wide
/// monotonic origin. Instants earlier than the origin return negative values.
#[must_use]
pub fn instant_to_ns(instant: Instant) -> i64 {
    let origin = *CLOCK_ORIGIN.get_or_init(Instant::now);
    if let Some(after) = instant.checked_duration_since(origin) {
        i64::try_from(after.as_nanos()).unwrap_or(i64::MAX)
    } else if let Some(before) = origin.checked_duration_since(instant) {
        let nanos = i64::try_from(before.as_nanos()).unwrap_or(i64::MAX);
        nanos.saturating_neg()
    } else {
        0
    }
}

/// Returns the current monotonic clock timestamp in signed nanoseconds
/// relative to the same process-wide origin as [`instant_to_ns`].
#[must_use]
pub fn clock_now_ns() -> i64 {
    instant_to_ns(Instant::now())
}
