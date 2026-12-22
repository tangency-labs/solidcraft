use super::*;

fn day(year: u16, month: u8, d: u8) -> Day {
    Day::new(year, month, d).unwrap()
}

/// A day is one the calendar has: months of 30 and 31 days, 29 February only in a leap year (every
/// fourth, not a century unless the 400th), years 1 to 9999.
#[test]
fn a_day_is_one_the_calendar_has() {
    assert!(Day::new(2024, 2, 29).is_some());
    assert!(Day::new(2000, 2, 29).is_some(), "the 400th year is a leap year");
    assert!(Day::new(1900, 2, 29).is_none(), "a century is not");
    assert!(Day::new(2026, 2, 29).is_none());
    assert!(Day::new(2026, 4, 31).is_none());
    assert!(Day::new(2026, 12, 31).is_some());
    for (y, m, d) in [(0, 1, 1), (10000, 1, 1), (2026, 0, 1), (2026, 13, 1), (2026, 1, 0), (2026, 1, 32)] {
        assert!(Day::new(y, m, d).is_none(), "{y}-{m}-{d}");
    }
    assert!(Day::new(1, 1, 1).is_some() && Day::new(9999, 12, 31).is_some());
}

/// An ISO day reads only as `YYYY-MM-DD` with every digit (trimmed); anything else is text.
#[test]
fn an_iso_day_reads_only_in_its_own_form() {
    assert_eq!(DateFormat::Iso.read(" 2026-12-21 "), Some(day(2026, 12, 21)));
    for text in ["2026-1-5", "26-12-21", "2026/12/21", "2026-12-21T10:00", "2026-02-30", "TBC", "", "2026-12-2a", "+026-12-21", "2026-12"] {
        assert_eq!(DateFormat::Iso.read(text), None, "{text:?}");
    }
}

/// Each format writes a day, and reads back exactly the day it wrote.
#[test]
fn each_format_writes_a_day_and_reads_it_back() {
    let d = day(2026, 3, 7);
    let written: Vec<String> = DateFormat::ALL.iter().map(|f| f.show(d)).collect();
    assert_eq!(written, ["2026-03-07", "07/03/2026", "03/07/2026", "07.03.2026"]);
    for format in DateFormat::ALL {
        assert_eq!(format.read(&format.show(d)), Some(d), "{format:?}");
        assert_eq!(format.read(&format.show(day(1, 1, 1))), Some(day(1, 1, 1)), "{format:?}");
    }
    // The same digits read in a format they aren't written in are another day, or none.
    assert_eq!(DateFormat::MonthDayYearSlash.read("07/03/2026"), Some(day(2026, 7, 3)));
    assert_eq!(DateFormat::MonthDayYearSlash.read("21/12/2026"), None);
    assert_eq!(DateFormat::DayMonthYearDot.read("07/03/2026"), None);
    assert_eq!(DateFormat::ALL.map(DateFormat::pattern), ["YYYY-MM-DD", "DD/MM/YYYY", "MM/DD/YYYY", "DD.MM.YYYY"]);
}

/// A stored ISO day shows in the drawing's format; other text shows as typed.
#[test]
fn a_stored_day_shows_in_the_drawings_format_and_other_text_as_typed() {
    assert_eq!(shown("2026-12-21", DateFormat::DayMonthYearSlash), "21/12/2026");
    assert_eq!(shown("2026-12-21", DateFormat::MonthDayYearSlash), "12/21/2026");
    assert_eq!(shown("2026-12-21", DateFormat::DayMonthYearDot), "21.12.2026");
    assert_eq!(shown("2026-12-21", DateFormat::Iso), "2026-12-21");
    assert_eq!(shown(" 2026-12-21 ", DateFormat::Iso), "2026-12-21", "trimmed, as any format shows it");
    for text in ["TBC", "Q1 2027", "21/12/2026", "2026-02-30", ""] {
        assert_eq!(shown(text, DateFormat::DayMonthYearSlash), text, "{text:?}");
    }
}

/// A day typed in the drawing's format, or in ISO's, stores as ISO; other text stores as typed.
#[test]
fn a_typed_day_stores_as_iso() {
    assert_eq!(stored("21/12/2026", DateFormat::DayMonthYearSlash), "2026-12-21");
    assert_eq!(stored("12/21/2026", DateFormat::MonthDayYearSlash), "2026-12-21");
    assert_eq!(stored("21.12.2026", DateFormat::DayMonthYearDot), "2026-12-21");
    assert_eq!(stored("2026-12-21", DateFormat::DayMonthYearDot), "2026-12-21");
    assert_eq!(stored(" 2026-12-21 ", DateFormat::Iso), "2026-12-21");
    // Not this drawing's format: as typed, so nothing is guessed.
    assert_eq!(stored("21/12/2026", DateFormat::DayMonthYearDot), "21/12/2026");
    assert_eq!(stored("TBC", DateFormat::DayMonthYearSlash), "TBC");
    // Stored then shown gives back what was typed in the drawing's format.
    for format in DateFormat::ALL {
        let typed = format.show(day(2027, 1, 31));
        assert_eq!(shown(&stored(&typed, format), format), typed, "{format:?}");
    }
}
