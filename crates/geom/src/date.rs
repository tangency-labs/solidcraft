//! A drawing's dates (#22084): a revision's date stays the text someone typed, and one that reads as a
//! real day in ISO 8601's form (`2026-12-21`) is shown in the drawing's [`DateFormat`]. Text that is
//! not such a day (`TBC`, `Q1 2027`) is shown as typed. A day typed in the drawing's own format
//! (`21/12/2026`) is stored as ISO, so a drawing whose format changes shows every day it holds in
//! the new one. No calendar library: a day is a year 1 to 9999, a month and a day that month has.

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
}

/// One day of the calendar: a year 1 to 9999, a month 1 to 12 and a day that month has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Day {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl DateFormat {
    /// Every format, in the order a list offers them.
    pub const ALL: [DateFormat; 4] = [DateFormat::Iso, DateFormat::DayMonthYearSlash, DateFormat::MonthDayYearSlash, DateFormat::DayMonthYearDot];

    pub fn is_iso(&self) -> bool {
        *self == DateFormat::Iso
    }

    /// The format's pattern, as a hint beside a date shows it and a list names it.
    pub fn pattern(self) -> &'static str {
        match self {
            DateFormat::Iso => "YYYY-MM-DD",
            DateFormat::DayMonthYearSlash => "DD/MM/YYYY",
            DateFormat::MonthDayYearSlash => "MM/DD/YYYY",
            DateFormat::DayMonthYearDot => "DD.MM.YYYY",
        }
    }

    /// `day` in this format.
    pub fn show(self, day: Day) -> String {
        let Day { year, month, day } = day;
        match self {
            DateFormat::Iso => format!("{year:04}-{month:02}-{day:02}"),
            DateFormat::DayMonthYearSlash => format!("{day:02}/{month:02}/{year:04}"),
            DateFormat::MonthDayYearSlash => format!("{month:02}/{day:02}/{year:04}"),
            DateFormat::DayMonthYearDot => format!("{day:02}.{month:02}.{year:04}"),
        }
    }

    /// The day `text` (trimmed) writes in this format, with the digits and separators exactly as
    /// [`show`](Self::show) writes them; none for anything else.
    pub fn read(self, text: &str) -> Option<Day> {
        let text = text.trim();
        let (separator, order) = match self {
            DateFormat::Iso => ('-', [0, 1, 2]),
            DateFormat::DayMonthYearSlash => ('/', [2, 1, 0]),
            DateFormat::MonthDayYearSlash => ('/', [1, 2, 0]),
            DateFormat::DayMonthYearDot => ('.', [2, 1, 0]),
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

/// What a stored date shows in `format`: an ISO day in that format, other text as it is.
pub fn shown(text: &str, format: DateFormat) -> Cow<'_, str> {
    match DateFormat::Iso.read(text) {
        Some(day) if !format.is_iso() => Cow::Owned(format.show(day)),
        Some(day) if text != format.show(day) => Cow::Owned(format.show(day)),
        _ => Cow::Borrowed(text),
    }
}

/// What a typed date stores in a drawing whose format is `format`: a day typed in that format (or
/// in ISO's) as ISO, other text as typed.
pub fn stored(text: &str, format: DateFormat) -> Cow<'_, str> {
    match format.read(text).or_else(|| DateFormat::Iso.read(text)) {
        Some(day) => Cow::Owned(DateFormat::Iso.show(day)),
        None => Cow::Borrowed(text),
    }
}

#[cfg(test)]
#[path = "date_tests.rs"]
mod tests;
