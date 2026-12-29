//! Numbers with a sign or a unit in text that reads from the right (#19012). After an Arabic word the Unicode
//! bidirectional algorithm takes a number apart: `±0.2 mm` reads `mm 0.2±`, its sign and its unit on the wrong sides
//! of it. On paper a value is read as it was written, from the left, so each one is kept whole where it stands.
//!
//! Only the order on paper: a model's own sketch text keeps the shape it was saved with.

use std::ops::Range;

use unicode_bidi::{BidiInfo, Level};

/// The most letters a unit has: a longer word after a number is a word.
const UNIT_LETTERS: usize = 5;

/// `line` in the order it reads, its base direction `level` when that is given. `whole`: each value of [`values`] in
/// a line with right-to-left letters is one piece from left to right.
pub(crate) fn in_order(line: &str, level: Option<Level>, whole: bool) -> BidiInfo<'_> {
    let mut info = BidiInfo::new(line, level);
    if !whole || !info.has_rtl() {
        return info;
    }
    // The first level from left to right inside text that reads from the right.
    let inside = Level::new(2).unwrap_or_else(|_| Level::ltr());
    for value in values(line) {
        let Some(levels) = info.levels.get_mut(value) else { continue };
        let first = levels.first().copied();
        if levels.iter().any(|level| level.is_rtl() || Some(*level) != first) {
            levels.fill(inside);
        }
    }
    info
}

/// Where `line` has a number that isn't only digits: with a sign before it, a unit after it, a tolerance, or more
/// numbers it belongs to (`80 × 50 mm`, `2026-12-24`).
fn values(line: &str) -> Vec<Range<usize>> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let in_a_word = at.checked_sub(1).and_then(|before| chars.get(before)).is_some_and(|(_, c)| c.is_alphanumeric() && !reads_from_the_right(*c));
        match (!in_a_word).then(|| value_end(&chars, at)).flatten() {
            Some(end) => {
                let byte = |at: usize| chars.get(at).map_or(line.len(), |(byte, _)| *byte);
                found.push(byte(at)..byte(end));
                at = end;
            }
            None => at += 1,
        }
    }
    found
}

/// Where the value that starts at `start` of `chars` ends, when one does.
fn value_end(chars: &[(usize, char)], start: usize) -> Option<usize> {
    let c = |at: usize| chars.get(at).map(|(_, c)| *c);
    let digit = |at: usize| c(at).is_some_and(|c| c.is_ascii_digit());
    let space = |at: usize| usize::from(c(at).is_some_and(|c| matches!(c, ' ' | '\u{a0}' | '\u{2009}' | '\u{202f}')));
    // A sign with its number; one that isn't a plus or a minus may stand a space before it.
    let signed = |at: usize| match c(at) {
        Some('+' | '-' | '−') => digit(at + 1).then_some(at + 1),
        Some('±' | '∓' | '≤' | '≥' | '<' | '>' | '~' | '≈' | '⌀' | 'Ø' | '∅') => {
            let number = at + 1 + space(at + 1);
            digit(number).then_some(number)
        }
        _ => None,
    };
    let mut at = signed(start).or_else(|| digit(start).then_some(start))?;
    let mut more = at > start;
    loop {
        while digit(at) {
            at += 1;
        }
        // Another number of the same value: a decimal, a date, a range, a size, the second limit.
        let joined =
            matches!(c(at), Some('.' | ',' | ':' | '/' | '-' | '−' | '–')).then(|| if digit(at + 1) { Some(at + 1) } else { signed(at + 1) });
        let times = at + space(at);
        let by = matches!(c(times), Some('×' | 'x')).then(|| times + 1 + space(times + 1)).filter(|at| digit(*at));
        if let Some(next) = joined.flatten().or(by) {
            (at, more) = (next, true);
            continue;
        }
        if let Some(end) = unit_end(chars, at) {
            (at, more) = (end, true);
        }
        // A tolerance after it.
        let sign = at + space(at);
        match c(sign).filter(|c| matches!(c, '±' | '+' | '−' | '-')).and_then(|_| signed(sign)) {
            Some(next) if at > start => (at, more) = (next, true),
            _ => break,
        }
    }
    more.then_some(at)
}

/// Where the unit after a number ends, the number ending at `at`: `mm`, ` kg`, `°`, ` °C`, `%`, ` N/mm²`.
fn unit_end(chars: &[(usize, char)], at: usize) -> Option<usize> {
    let c = |at: usize| chars.get(at).map(|(_, c)| *c);
    let start = at + usize::from(c(at).is_some_and(|c| matches!(c, ' ' | '\u{a0}' | '\u{2009}' | '\u{202f}')));
    let (mut end, mut letters) = (start, 0);
    while let Some(now) = c(end) {
        match now {
            'A'..='Z' | 'a'..='z' | 'µ' | 'μ' | 'Ω' => letters += 1,
            '°' | '%' | '‰' | '′' | '″' | '"' | '\'' | '²' | '³' => {}
            '/' | '·' if end > start && c(end + 1).is_some_and(|c| c.is_ascii_alphabetic()) => letters = 0,
            _ => break,
        }
        if letters > UNIT_LETTERS {
            return None;
        }
        end += 1;
    }
    (end > start && !c(end).is_some_and(char::is_alphanumeric)).then_some(end)
}

fn reads_from_the_right(c: char) -> bool {
    use unicode_bidi::BidiClass::{AL, R};
    matches!(unicode_bidi::bidi_class(c), AL | R)
}

#[cfg(test)]
#[path = "quantities_tests.rs"]
mod tests;
