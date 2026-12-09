use super::gmtime;

/// The days of `month` (0 = January) of `year` in the proleptic Gregorian
/// calendar.
fn days_in_month(year: i64, month: usize) -> i64 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    match month {
        1 if leap => 29,
        1 => 28,
        3 | 5 | 8 | 10 => 30,
        _ => 31,
    }
}

/// Any timestamp is a time of a date of the calendar: a weekday, a month and
/// a day of that month, and an hour, minute and second of the day.
#[kani::proof]
fn a_timestamp_is_a_time_of_a_calendar_date() {
    let (wday, mday, month, year, hour, min, sec) = gmtime(kani::any());
    assert!(wday < 7 && month < 12);
    assert!(1 <= mday && mday <= days_in_month(year, month));
    assert!((0..24).contains(&hour) && (0..60).contains(&min) && (0..60).contains(&sec));
}
