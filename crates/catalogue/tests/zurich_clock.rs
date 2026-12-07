//! F30, F23: the comparison point «Gestern bis ‹Uhrzeit›» of the cost card is yesterday at the same
//! Swiss clock time, also across the changes of the clock in March and October.

use catalogue::energy::zurich::{Clock, DAY, at_clock, days_from_civil, local, yesterday_at_clock};

const HOUR: i64 = 3600;

/// The UTC time of a Swiss clock time that occurs once: the test states the offset it expects.
fn utc(year: i64, month: u32, day: u32, hour: i64, minute: i64, offset_hours: i64) -> i64 {
    days_from_civil(year, month, day) * DAY + hour * HOUR + minute * 60 - offset_hours * HOUR
}

#[test]
fn an_ordinary_day_compares_with_exactly_one_day_earlier() {
    let now = utc(2026, 6, 15, 14, 20, 2);
    assert_eq!(yesterday_at_clock(now), (now - DAY, Clock::Once));
    let winter = utc(2026, 1, 10, 9, 5, 1);
    assert_eq!(yesterday_at_clock(winter), (winter - DAY, Clock::Once));
}

#[test]
fn the_monday_after_the_spring_change_compares_by_clock_time() {
    // Monday 2026-03-30 10:00 summer time; Sunday 2026-03-29 10:00 was already summer time
    let now = utc(2026, 3, 30, 10, 0, 2);
    let (cutoff, clock) = yesterday_at_clock(now);
    assert_eq!(clock, Clock::Once);
    assert_eq!(cutoff, utc(2026, 3, 29, 10, 0, 2));
    assert_eq!(cutoff, now - DAY);
    // Sunday 01:30 was still winter time: the comparison point of Monday 01:30
    let early = utc(2026, 3, 30, 1, 30, 2);
    assert_eq!(yesterday_at_clock(early), (utc(2026, 3, 29, 1, 30, 1), Clock::Once));
    assert_eq!(early - yesterday_at_clock(early).0, DAY - HOUR, "the same clock time lies 23 hours back");
}

#[test]
fn a_clock_time_the_spring_change_skips_is_named_and_ends_at_three() {
    // Monday 2026-03-30 02:30: on Sunday the clock went from 02:00 straight to 03:00
    let now = utc(2026, 3, 30, 2, 30, 2);
    let (cutoff, clock) = yesterday_at_clock(now);
    assert_eq!(clock, Clock::Missing);
    assert_eq!(cutoff, utc(2026, 3, 29, 3, 0, 2), "the end of the skip, 03:00 summer time");
    assert_eq!(local(cutoff).rem_euclid(DAY), 3 * HOUR);
    assert_eq!(at_clock(days_from_civil(2026, 3, 29), 2 * HOUR).1, Clock::Missing);
    assert_eq!(at_clock(days_from_civil(2026, 3, 29), 3 * HOUR), (utc(2026, 3, 29, 3, 0, 2), Clock::Once));
}

#[test]
fn a_clock_time_the_autumn_change_repeats_takes_its_first_occurrence() {
    // Monday 2026-10-26 02:30 winter time: on Sunday 02:30 came twice, first in summer time
    let now = utc(2026, 10, 26, 2, 30, 1);
    let (cutoff, clock) = yesterday_at_clock(now);
    assert_eq!(clock, Clock::Twice);
    assert_eq!(cutoff, utc(2026, 10, 25, 2, 30, 2));
    assert_eq!(now - cutoff, DAY + HOUR, "the first 02:30 lies 25 hours back");
    // Monday 10:00 compares with Sunday 10:00 winter time, after the 25-hour night
    let later = utc(2026, 10, 26, 10, 0, 1);
    assert_eq!(yesterday_at_clock(later), (utc(2026, 10, 25, 10, 0, 1), Clock::Once));
}

#[test]
fn on_the_day_of_a_change_the_comparison_lies_in_the_other_offset() {
    // Sunday 2026-10-25 12:00 winter time compares with Saturday 12:00 summer time: 25 hours
    let now = utc(2026, 10, 25, 12, 0, 1);
    assert_eq!(yesterday_at_clock(now), (utc(2026, 10, 24, 12, 0, 2), Clock::Once));
    assert_eq!(now - yesterday_at_clock(now).0, DAY + HOUR);
    // Sunday 2026-03-29 12:00 summer time compares with Saturday 12:00 winter time: 23 hours
    let spring = utc(2026, 3, 29, 12, 0, 2);
    assert_eq!(yesterday_at_clock(spring), (utc(2026, 3, 28, 12, 0, 1), Clock::Once));
    assert_eq!(spring - yesterday_at_clock(spring).0, DAY - HOUR);
}
