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
    let written: Vec<String> = DateFormat::ALL.iter().map(|f| f.show(d).unwrap()).collect();
    assert_eq!(written, ["2026-03-07", "07/03/2026", "03/07/2026", "07.03.2026"]);
    for format in DateFormat::ALL {
        assert_eq!(format.read(&format.show(d).unwrap()), Some(d), "{format:?}");
        assert_eq!(format.read(&format.show(day(1, 1, 1)).unwrap()), Some(day(1, 1, 1)), "{format:?}");
    }
    // The same digits read in a format they aren't written in are another day, or none.
    assert_eq!(DateFormat::MonthDayYearSlash.read("07/03/2026"), Some(day(2026, 7, 3)));
    assert_eq!(DateFormat::MonthDayYearSlash.read("21/12/2026"), None);
    assert_eq!(DateFormat::DayMonthYearDot.read("07/03/2026"), None);
    assert_eq!(DateFormat::ALL.map(DateFormat::pattern), ["YYYY-MM-DD", "DD/MM/YYYY", "MM/DD/YYYY", "DD.MM.YYYY"].map(Some));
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

/// A day typed in the drawing's format, or in ISO's, stores as ISO; text that isn't a date stores as
/// typed.
#[test]
fn a_typed_day_stores_as_iso() {
    let stores = |text: &str, format: DateFormat| stored(text, format).unwrap().into_owned();
    assert_eq!(stores("21/12/2026", DateFormat::DayMonthYearSlash), "2026-12-21");
    assert_eq!(stores("12/21/2026", DateFormat::MonthDayYearSlash), "2026-12-21");
    assert_eq!(stores("21.12.2026", DateFormat::DayMonthYearDot), "2026-12-21");
    assert_eq!(stores("2026-12-21", DateFormat::DayMonthYearDot), "2026-12-21");
    assert_eq!(stores(" 2026-12-21 ", DateFormat::Iso), "2026-12-21");
    for format in DateFormat::ALL {
        for text in ["TBC", "Q1 2027", "1 May 2026", "12/2026", "2026", "", "2026-12-21 at noon"] {
            assert_eq!(stores(text, format), text, "{format:?}");
        }
        // Stored then shown gives back what was typed in the drawing's format.
        let typed = format.show(day(2027, 1, 31)).unwrap();
        assert_eq!(shown(&stores(&typed, format), format), typed, "{format:?}");
    }
}

/// A day spelt another way is read in the drawing's order when it can only be one day (#22084): one
/// digit for a day or a month, another separator, the year first. In an ISO drawing, which has no order
/// for a day and a month before a year, 21/12/2026 is one day and 02/12/2026 is two. What is no day in
/// the drawing's order, or could be another, is refused: never swapped, and never kept as text.
#[test]
fn a_day_spelt_another_way_is_read_only_when_it_is_one_day() {
    use DateFormat::{DayMonthYearDot, DayMonthYearSlash, Iso, MonthDayYearSlash};
    for (text, format, meant) in [
        ("2/12/2026", DayMonthYearSlash, Some("2026-12-02")),
        ("02.12.2026", DayMonthYearSlash, Some("2026-12-02")),
        ("2-12-2026", DayMonthYearDot, Some("2026-12-02")),
        ("2/12/2026", MonthDayYearSlash, Some("2026-02-12")),
        ("2026/12/2", MonthDayYearSlash, Some("2026-12-02")),
        ("2026. 12. 02.", Iso, Some("2026-12-02")),
        ("2,12,2026", DayMonthYearSlash, Some("2026-12-02")),
        ("21/12/2026", Iso, Some("2026-12-21")),
        ("12/21/2026", Iso, Some("2026-12-21")),
        ("5/5/2026", Iso, Some("2026-05-05")),
        ("02/12/2026", Iso, None),
        ("12/21/2026", DayMonthYearSlash, None),
        ("21/12/2026", MonthDayYearSlash, None),
        ("31/02/2026", DayMonthYearSlash, None),
        ("2026-02-30", Iso, None),
        ("2/12/26", DayMonthYearSlash, None),
        ("1.2.3", DayMonthYearDot, None),
        ("02/12/02026", DayMonthYearSlash, None),
    ] {
        assert_eq!(stored(text, format).ok().as_deref(), meant, "{text} in {format:?}");
        assert_eq!(format.typed(None, text).map(|day| Iso.show(day).unwrap()).as_deref(), meant, "{text} in {format:?}: the calendar");
    }
}

/// The format stands beside a date written in it and beside an empty cell, for whoever fills it in, never
/// beside a date in another form or other text.
#[test]
fn a_format_stands_only_by_a_date_in_it() {
    let format = DateFormat::DayMonthYearSlash;
    for text in ["", " ", "21/12/2026", "3 21/12/2026"] {
        assert!(format.stands_by(text), "{text:?}");
    }
    for text in ["2026-12-21", "12/21/2026", "21.12.2026", "TBC"] {
        assert!(!format.stands_by(text), "{text:?}");
    }
}

/// The region of a locale gives the order its dates are written in, and a date written so is read
/// back in that order, whatever separates its numbers; text that isn't a date, or a day the month
/// hasn't, reads as none.
#[test]
fn a_region_writes_its_dates_in_its_own_order_and_reads_them_back() {
    let d = day(2026, 12, 2);
    for (locale, want) in [
        (Some("en-AU"), "02/12/2026"),
        (Some("en_AU.UTF-8"), "02/12/2026"),
        (Some("en-GB"), "02/12/2026"),
        (Some("en-US"), "12/02/2026"),
        (Some("de-DE"), "02.12.2026"),
        (Some("ja-JP"), "2026/12/02"),
        (Some("en-ZA"), "2026/12/02"),
        (Some("hu-HU"), "2026. 12. 02."),
        (Some("sv-SE"), "2026-12-02"),
        (Some("nl-NL"), "02-12-2026"),
        (Some("zh-Hans-CN"), "2026/12/02"),
        (Some("en"), "2026-12-02"),
        (None, "2026-12-02"),
    ] {
        assert_eq!(region_text(locale, d), want, "{locale:?}");
        assert_eq!(region_day(locale, want), Some(d), "{locale:?}");
    }
    assert_eq!(region_day(Some("en-AU"), "2-12-2026"), Some(d));
    assert_eq!(region_day(Some("en-US"), "12/2/2026"), Some(d));
    for text in ["", "today", "31/02/2026", "02/13/2026", "1/2", "99999999/02/12/2026", "1/2/3/4"] {
        assert_eq!(region_day(Some("en-AU"), text), None, "{text}");
    }
}

/// A chosen format writes a day the same on every computer; a drawing saved before formats writes it
/// in the computer's order. Each reads back what it writes, and a stored ISO day.
#[test]
fn only_the_computers_format_follows_the_computer() {
    let d = day(2026, 12, 2);
    for (locale, theirs) in [("en-US", "12/02/2026"), ("en-GB", "02/12/2026"), ("de-DE", "02.12.2026"), ("ja-JP", "2026/12/02")] {
        assert_eq!(DateFormat::Iso.written(Some(locale), d), "2026-12-02", "{locale}");
        assert_eq!(DateFormat::MonthDayYearSlash.written(Some(locale), d), "12/02/2026", "{locale}");
        assert_eq!(DateFormat::Computer.written(Some(locale), d), theirs, "{locale}");
        for format in DateFormat::ALL.into_iter().chain([DateFormat::Computer]) {
            assert_eq!(format.typed(Some(locale), &format.written(Some(locale), d)), Some(d), "{format:?}, {locale}");
            assert_eq!(format.typed(Some(locale), "2026-12-02"), Some(d), "{format:?}, {locale}: as stored");
            assert_eq!(format.typed(Some(locale), "TBC"), None, "{format:?}, {locale}");
        }
    }
    assert_eq!(DateFormat::Iso.typed(Some("en-US"), "12/02/2026"), None, "an order is not guessed at, whatever the computer's");
}

/// The computer's format keeps every date as text: stored as typed, shown as stored, with no pattern
/// to print beside it.
#[test]
fn the_computers_format_keeps_dates_as_text() {
    let format = DateFormat::Computer;
    for text in ["02/12/2026", "12/02/2026", "02.12.2026", "2026-12-02", "TBC", ""] {
        assert_eq!((stored(text, format), shown(text, format)), (Ok(text.into()), text.into()), "{text:?}");
    }
    assert_eq!((format.pattern(), format.show(day(2026, 12, 2)), format.read("2026-12-02")), (None, None, None));
    assert_eq!(serde_json::to_value(format).unwrap(), "computer");
}
