// Durations and the monotonic clock are std::time's `Duration` and
// mln_style::time's `Instant`; this module has the wall-clock `Timestamp`.

/// A wall-clock time: a signed count of seconds since the Unix epoch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

impl Timestamp {
    #[must_use]
    pub const fn from_secs(secs: i64) -> Self {
        Timestamp(secs)
    }

    #[must_use]
    pub const fn secs_since_epoch(self) -> i64 {
        self.0
    }
}

/// Returns the current wall-clock time, truncated toward zero to whole
/// seconds.
#[must_use]
pub fn now() -> Timestamp {
    let secs = match mln_style::time::SystemTime::now().duration_since(mln_style::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    Timestamp(secs)
}

// Wall-clock formatting and parsing.

/// `gmtime_r` fields for `rfc1123`: (weekday 0 = Sunday, mday, month 0-11,
/// year, hour, minute, second).
#[cfg(any(test, not(target_family = "wasm")))]
fn gmtime(secs: i64) -> (usize, i64, usize, i64, i64, i64, i64) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (hour, min, sec) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // 1970-01-01 was a Thursday.
    let wday = (days + 4).rem_euclid(7) as usize;
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let mday = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (wday, mday, (month - 1) as usize, year, hour, min, sec)
}

const SHORT_WEEK_BYTES: &[u8; 21] = b"SunMonTueWedThuFriSat";
const LONG_WEEK: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTH_BYTES: &[u8; 36] = b"JanFebMarAprMayJunJulAugSepOctNovDec";

#[cfg(any(test, not(target_family = "wasm")))]
const SHORT_WEEK: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
#[cfg(any(test, not(target_family = "wasm")))]
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Formats `timestamp` as an RFC 1123 date, e.g. "Sun, 06 Nov 1994 08:49:37
/// GMT". Formats any timestamp, including outside 1970 to 9999, such as a
/// cached response's modification date.
#[cfg(any(test, not(target_family = "wasm")))]
#[must_use]
pub(crate) fn rfc1123(timestamp: Timestamp) -> String {
    let (wday, mday, month, year, hour, min, sec) = gmtime(timestamp.secs_since_epoch());
    format!("{}, {:02} {} {:4} {:02}:{:02}:{:02} GMT", SHORT_WEEK[wday], mday, MONTHS[month], year, hour, min, sec)
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn parse_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0_u32;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u32::from(b - b'0');
    }
    Some(value)
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn find_3byte(table: &[u8], key: &[u8]) -> Option<usize> {
    table.as_chunks::<3>().0.iter().position(|chunk| chunk.as_slice() == key)
}

fn parse_month(bytes: &[u8]) -> Option<u32> {
    find_3byte(MONTH_BYTES, bytes).map(|index| (index + 1) as u32)
}

fn parse_hms(bytes: &[u8]) -> Option<(u32, u32, u32)> {
    if bytes.len() != 8 || bytes[2] != b':' || bytes[5] != b':' {
        return None;
    }
    Some((parse_digits(&bytes[0..2])?, parse_digits(&bytes[3..5])?, parse_digits(&bytes[6..8])?))
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm, inverse of [`gmtime`]).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// An HTTP date (`Expires`, `Last-Modified`, `Retry-After`, ...) in any of
/// the three formats RFC 9110 §5.6.7 has recipients accept: IMF-fixdate
/// ("Sun, 06 Nov 1994 08:49:37 GMT"), RFC 850 and asctime. `None` when it is
/// none of them or falls outside the years 1970 to 9999.
#[must_use]
pub(crate) fn parse_http_date(date: &str) -> Option<Timestamp> {
    let b = date.trim().as_bytes();
    let (year, month, day, hms) = if b.len() == 29
        && b[3] == b','
        && b[4] == b' '
        && b[7] == b' '
        && b[11] == b' '
        && b[16] == b' '
        && b.ends_with(b" GMT")
        && find_3byte(SHORT_WEEK_BYTES, &b[0..3]).is_some()
    {
        // IMF-fixdate: "Sun, 06 Nov 1994 08:49:37 GMT"
        (parse_digits(&b[12..16])?, parse_month(&b[8..11])?, parse_digits(&b[5..7])?, &b[17..25])
    } else if b.len() == 24
        && b[3] == b' '
        && b[7] == b' '
        && b[10] == b' '
        && b[19] == b' '
        && find_3byte(SHORT_WEEK_BYTES, &b[0..3]).is_some()
    {
        // asctime: "Sun Nov  6 08:49:37 1994"
        let day_bytes = if b[8] == b' ' { &b[9..10] } else { &b[8..10] };
        (parse_digits(&b[20..24])?, parse_month(&b[4..7])?, parse_digits(day_bytes)?, &b[11..19])
    } else {
        // RFC 850: "Sunday, 06-Nov-94 08:49:37 GMT"
        let comma = b.iter().position(|&c| c == b',')?;
        let rest = b.get(comma + 1..)?;
        if rest.len() != 23
            || !LONG_WEEK.iter().any(|day_name| day_name.as_bytes() == &b[..comma])
            || rest[0] != b' '
            || rest[3] != b'-'
            || rest[7] != b'-'
            || rest[10] != b' '
            || !rest.ends_with(b" GMT")
        {
            return None;
        }
        let yy = parse_digits(&rest[8..10])?;
        let year = if yy < 70 { 2000 + yy } else { 1900 + yy };
        (year, parse_month(&rest[4..7])?, parse_digits(&rest[1..3])?, &rest[11..19])
    };
    let (hour, min, sec) = parse_hms(hms)?;
    if !(1970..=9999).contains(&year)
        || day == 0
        || day > days_in_month(i64::from(year), month)
        || hour > 23
        || min > 59
        || sec > 59
    {
        return None;
    }
    let days = days_from_civil(i64::from(year), month, day);
    let secs = days * 86_400 + i64::from(hour) * 3_600 + i64::from(min) * 60 + i64::from(sec);
    Some(Timestamp::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc1123_formats_and_parses_back() {
        assert_eq!(rfc1123(Timestamp::from_secs(784_111_777)), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(rfc1123(Timestamp::from_secs(0)), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(rfc1123(Timestamp::from_secs(951_782_400)), "Tue, 29 Feb 2000 00:00:00 GMT");
        for secs in [0, 784_111_777, 951_782_400, 1_445_412_480, 4_102_444_800, 253_402_300_799] {
            let ts = Timestamp::from_secs(secs);
            assert_eq!(parse_http_date(&rfc1123(ts)), Some(ts));
        }
    }

    #[test]
    fn an_http_date_parses_in_each_of_its_formats() {
        let date = Some(Timestamp::from_secs(784_111_777));
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), date);
        assert_eq!(parse_http_date("  Sun, 06 Nov 1994 08:49:37 GMT  "), date);
        assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"), date);
        assert_eq!(parse_http_date("Sun Nov  6 08:49:37 1994"), date);
        assert_eq!(parse_http_date("Tue Nov 16 08:49:37 1994"), Some(Timestamp::from_secs(784_111_777 + 10 * 86_400)));
        assert_eq!(parse_http_date("Saturday, 01-Jan-00 00:00:00 GMT"), Some(Timestamp::from_secs(946_684_800)));
        assert_eq!(parse_http_date("Thursday, 01-Jan-70 00:00:00 GMT"), Some(Timestamp::from_secs(0)));
        assert_eq!(parse_http_date("Tue, 29 Feb 2000 00:00:00 GMT"), Some(Timestamp::from_secs(951_782_400)));
        assert_eq!(parse_http_date("Thu, 29 Feb 2024 12:34:56 GMT"), Some(Timestamp::from_secs(1_709_210_096)));
        assert_eq!(parse_http_date("Fri, 01 Jan 2100 00:00:00 GMT"), Some(Timestamp::from_secs(4_102_444_800)));
        assert_eq!(parse_http_date("Fri, 31 Dec 9999 23:59:59 GMT"), Some(Timestamp::from_secs(253_402_300_799)));
        for invalid in [
            "Thu, 01 Jan 1960 00:00:00 GMT",
            "Mon, 29 Feb 2100 00:00:00 GMT",
            "Tue, 29 Feb 1999 00:00:00 GMT",
            "Sun, 00 Nov 1994 08:49:37 GMT",
            "Sun, 31 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 24:00:00 GMT",
            "Sun, 06 Nov 1994 08:60:00 GMT",
            "Sun, 06 Nov 1994 08:49:60 GMT",
            "Sun, 06 Nov 1994 08:49:37 +0100",
            "Foo, 06 Nov 1994 08:49:37 GMT",
            "Funday, 06-Nov-94 08:49:37 GMT",
            "Sun, 06 Foo 1994 08:49:37 GMT",
            "0",
            "",
        ] {
            assert_eq!(parse_http_date(invalid), None, "{invalid}");
        }
    }
}
