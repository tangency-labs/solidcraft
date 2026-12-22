//! A drawing's dates (#22084): a revision's date stays the text someone typed, and one that reads as a
//! real day in ISO 8601's form (`2026-12-21`) is shown in the drawing's [`DateFormat`]. Text that is
//! not such a day (`TBC`, `Q1 2027`) is shown as typed. A day typed in the drawing's own format
//! (`21/12/2026`) is stored as ISO, so a drawing whose format changes shows every day it holds in
//! the new one. No calendar library: a day is a year 1 to 9999, a month and a day that month has.
//!
//! A drawing saved before it had a format is in [`DateFormat::Computer`]: a date the app fills in is
//! text in the order the computer's region writes dates ([`region_text`]), as it was then, and every
//! date is stored and shown as typed.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// How a drawing shows a day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    /// `2026-12-21` (ISO 8601).
    #[default]
    Iso,
    /// `21/12/2026`.
    DayMonthYearSlash,
    /// `12/21/2026`.
    MonthDayYearSlash,
    /// `21.12.2026`.
    DayMonthYearDot,
    /// As the computer a date is written on writes dates ([`region_text`]): what a drawing saved before
    /// it had a format keeps, set as it opens. It has no pattern of its own, so its dates are stored
    /// and shown as text, and no hint of a format is printed.
    Computer,
}

/// One day of the calendar: a year 1 to 9999, a month 1 to 12 and a day that month has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Day {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl DateFormat {
    /// Every format a day has a pattern in, in the order a list offers them: all but
    /// [`Computer`](Self::Computer).
    pub const ALL: [DateFormat; 4] = [DateFormat::Iso, DateFormat::DayMonthYearSlash, DateFormat::MonthDayYearSlash, DateFormat::DayMonthYearDot];

    pub fn is_iso(&self) -> bool {
        *self == DateFormat::Iso
    }

    /// The format's pattern, as a hint beside a date shows it and a list names it; none for
    /// [`Computer`](Self::Computer), whose dates are in no one pattern.
    pub fn pattern(self) -> Option<&'static str> {
        match self {
            DateFormat::Iso => Some("YYYY-MM-DD"),
            DateFormat::DayMonthYearSlash => Some("DD/MM/YYYY"),
            DateFormat::MonthDayYearSlash => Some("MM/DD/YYYY"),
            DateFormat::DayMonthYearDot => Some("DD.MM.YYYY"),
            DateFormat::Computer => None,
        }
    }

    /// `day` in this format; none for [`Computer`](Self::Computer), which needs the computer's region
    /// ([`written`](Self::written)).
    pub fn show(self, day: Day) -> Option<String> {
        let Day { year, month, day: d } = day;
        match self {
            DateFormat::Iso => Some(iso(day)),
            DateFormat::DayMonthYearSlash => Some(format!("{d:02}/{month:02}/{year:04}")),
            DateFormat::MonthDayYearSlash => Some(format!("{month:02}/{d:02}/{year:04}")),
            DateFormat::DayMonthYearDot => Some(format!("{d:02}.{month:02}.{year:04}")),
            DateFormat::Computer => None,
        }
    }

    /// `day` as the app writes it into a drawing in this format, on a computer whose region is
    /// `locale`'s: only [`Computer`](Self::Computer) follows the region.
    pub fn written(self, locale: Option<&str>, day: Day) -> String {
        self.show(day).unwrap_or_else(|| region_text(locale, day))
    }

    /// The day `text` reads as in a drawing in this format, on a computer whose region is `locale`'s:
    /// one written as [`written`](Self::written) writes it, or in ISO's form as it is stored.
    pub fn typed(self, locale: Option<&str>, text: &str) -> Option<Day> {
        let read = if self == DateFormat::Computer { region_day(locale, text) } else { self.read(text) };
        read.or_else(|| DateFormat::Iso.read(text))
    }

    /// The day `text` (trimmed) writes in this format, with the digits and separators exactly as
    /// [`show`](Self::show) writes them; none for anything else, and always for
    /// [`Computer`](Self::Computer).
    pub fn read(self, text: &str) -> Option<Day> {
        let text = text.trim();
        let (separator, order) = match self {
            DateFormat::Iso => ('-', [0, 1, 2]),
            DateFormat::DayMonthYearSlash => ('/', [2, 1, 0]),
            DateFormat::MonthDayYearSlash => ('/', [1, 2, 0]),
            DateFormat::DayMonthYearDot => ('.', [2, 1, 0]),
            DateFormat::Computer => return None,
        };
        let parts: Vec<&str> = text.split(separator).collect();
        let [a, b, c] = parts.as_slice() else { return None };
        let parts = [*a, *b, *c];
        let widths = order.map(|field| if field == 0 { 4 } else { 2 });
        let mut fields = [0u16; 3];
        for (part, (field, width)) in parts.iter().zip(order.iter().zip(widths)) {
            if part.len() != width || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            fields[*field] = part.parse().ok()?;
        }
        Day::new(fields[0], u8::try_from(fields[1]).ok()?, u8::try_from(fields[2]).ok()?)
    }
}

impl Day {
    /// The day, when the calendar has it: a year 1 to 9999, a month 1 to 12, a day that month has
    /// (29 February only in a leap year).
    pub fn new(year: u16, month: u8, day: u8) -> Option<Day> {
        let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        ((1..=9999).contains(&year) && (1..=days).contains(&day)).then_some(Day { year, month, day })
    }
}

/// `day` in ISO 8601's form, as it is stored.
fn iso(day: Day) -> String {
    let Day { year, month, day } = day;
    format!("{year:04}-{month:02}-{day:02}")
}

/// `day` as the region of `locale` (a BCP 47 tag such as `en-AU`, or a POSIX one such as
/// `en_AU.UTF-8`) writes it: day first in most places (`02/12/2026`, `02.12.2026` in much of
/// Europe), month first in the United States and a few others (`12/02/2026`), year first in East
/// Asia and South Africa (`2026/12/02`), Hungary (`2026. 12. 02.`) and Sweden, Lithuania and Canada
/// (`2026-12-02`). A locale with no region, or none at all, gives ISO 8601 (`2026-12-02`).
pub fn region_text(locale: Option<&str>, day: Day) -> String {
    let region = locale
        .and_then(|tag| tag.split(['.', '@']).next())
        .and_then(|tag| tag.split(['-', '_']).skip(1).find(|part| part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic())))
        .map(str::to_ascii_uppercase);
    let Day { year: y, month: m, day: d } = day;
    match region.as_deref() {
        None | Some("SE" | "LT" | "CA") => iso(day),
        Some("US" | "PR" | "PH" | "FM" | "MH" | "PW") => format!("{m:02}/{d:02}/{y:04}"),
        Some("CN" | "JP" | "KR" | "TW" | "HK" | "MO" | "ZA") => format!("{y:04}/{m:02}/{d:02}"),
        Some("HU") => format!("{y:04}. {m:02}. {d:02}."),
        Some(
            "DE" | "AT" | "CH" | "RU" | "PL" | "CZ" | "SK" | "NO" | "FI" | "DK" | "UA" | "TR" | "RO" | "HR" | "SI" | "RS" | "BY" | "KZ" | "IS" | "EE"
            | "LV" | "BG",
        ) => format!("{d:02}.{m:02}.{y:04}"),
        Some("NL") => format!("{d:02}-{m:02}-{y:04}"),
        Some(_) => format!("{d:02}/{m:02}/{y:04}"),
    }
}

/// The day `text` reads, written as the region of `locale` writes dates ([`region_text`]): its three
/// numbers in that region's order, whatever separates them. None when it isn't a day.
pub fn region_day(locale: Option<&str>, text: &str) -> Option<Day> {
    let numbers = |text: &str| {
        let parts = text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty());
        parts.map(|n| n.parse::<u16>().ok()).collect::<Option<Vec<u16>>>()
    };
    let typed = numbers(text)?;
    if typed.len() != 3 {
        return None;
    }
    let order = numbers(&region_text(locale, Day { year: 2000, month: 11, day: 22 }))?;
    let pick = |value: u16| order.iter().position(|n| *n == value).and_then(|i| typed.get(i).copied());
    Day::new(pick(2000)?, u8::try_from(pick(11)?).ok()?, u8::try_from(pick(22)?).ok()?)
}

/// What a stored date shows in `format`: an ISO day in that format, other text as it is, and any text
/// as it is in [`DateFormat::Computer`].
pub fn shown(text: &str, format: DateFormat) -> Cow<'_, str> {
    match DateFormat::Iso.read(text).and_then(|day| format.show(day)) {
        Some(shown) if shown != text => Cow::Owned(shown),
        _ => Cow::Borrowed(text),
    }
}

/// What a typed date stores in a drawing whose format is `format`: a day typed in that format (or
/// in ISO's) as ISO, other text as typed. In [`DateFormat::Computer`] a day in the region's order is
/// such text.
pub fn stored(text: &str, format: DateFormat) -> Cow<'_, str> {
    match format.read(text).or_else(|| DateFormat::Iso.read(text)) {
        Some(day) => Cow::Owned(iso(day)),
        None => Cow::Borrowed(text),
    }
}

#[cfg(test)]
#[path = "date_tests.rs"]
mod tests;
