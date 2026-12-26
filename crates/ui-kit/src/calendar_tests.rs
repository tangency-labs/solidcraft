use super::*;

#[test]
fn days_count_from_1970_and_weekdays_follow() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    // 16 December 2026 is a Wednesday, 1 January 2000 a Saturday, 29 February 2024 a Thursday.
    assert_eq!(weekday(2026, 12, 16), 2);
    assert_eq!(weekday(2000, 1, 1), 5);
    assert_eq!(weekday(2024, 2, 29), 3);
}

#[test]
fn months_have_their_days_and_step_across_years() {
    assert_eq!(days_in_month(2024, 2), 29);
    assert_eq!(days_in_month(2026, 2), 28);
    assert_eq!(days_in_month(1900, 2), 28);
    assert_eq!(days_in_month(2000, 2), 29);
    assert_eq!(days_in_month(2026, 4), 30);
    assert_eq!(days_in_month(2026, 13), 0);
    assert_eq!(step_month(2026, 12, 1), (2027, 1));
    assert_eq!(step_month(2027, 1, -1), (2026, 12));
    assert_eq!(step_month(2026, 6, 0), (2026, 6));
    assert_eq!(Day::new(2026, 2, 29), None);
    assert_eq!(Day::new(2024, 2, 29), Some(Day { year: 2024, month: 2, day: 29 }));
}

/// The calendar's years are 1 to 9999: a date outside them isn't a day it shows, and its arrows
/// stop at either end instead of stepping past it.
#[test]
fn years_stay_within_the_calendars_range() {
    assert_eq!(Day::new(0, 1, 1), None);
    assert_eq!(Day::new(10_000, 1, 1), None);
    assert_eq!(Day::new(1_000_000_000_000_000_000, 12, 1), None);
    assert_eq!(Day::new(9999, 12, 31), Some(Day { year: 9999, month: 12, day: 31 }));
    assert_eq!(step_month(9999, 12, 1), (9999, 12));
    assert_eq!(step_month(1, 1, -1), (1, 1));
    assert_eq!(step_month(9999, 11, 1), (9999, 12));
}
