//! Length display: a millimetre value in one of the five design units (mm, cm, m, in, ft), with
//! a given number of decimal places. Plain functions with no dependencies, so any application or
//! component can show lengths as SolidCraft does without its document model.
//!
//! Also the minus sign: [`Signed`] and [`shown`] write the real one (`−`, U+2212) where people read
//! a number, and [`typed`] reads it, and the dashes a pasted value may have in its place, as `-`.
//!
//! Unknown unit names keep the millimetre fallback. These functions format values, not validate
//! them: non-finite inputs keep Rust's `NaN`, `inf` and `-inf` text; callers that require finite
//! measurements validate them first.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::fmt::{self, Write};

/// Units per millimetre and the unit's name. Unknown names use millimetres.
pub fn unit_scale(units: &str) -> (f64, &'static str) {
    match units {
        "cm" => (0.1, "cm"),
        "m" => (0.001, "m"),
        "in" => (1.0 / 25.4, "in"),
        "ft" => (1.0 / 304.8, "ft"),
        _ => (1.0, "mm"),
    }
}

/// Inch labels retain a meaningful fourth digit without promoting floating-point noise.
/// `value` is already converted to the requested display unit, not a millimetre value.
pub fn length_precision(value: f64, units: &str, decimals: u8) -> usize {
    let base = usize::from(decimals.min(8));
    if units != "in" {
        return base;
    }
    let needs_four = ((value * 10_000.0).round() - (value * 1000.0).round() * 10.0).abs() >= 0.5;
    base.max(if needs_four { 4 } else { 3 })
}

/// A millimetre length in the requested display unit, without a unit suffix.
pub fn length_number(mm: f64, units: &str, decimals: u8) -> String {
    let value = mm * unit_scale(units).0;
    format!("{:.*}", length_precision(value, units, decimals), value)
}

/// A length in millimetres in `units`, with `decimals` (for display).
pub fn format_length(mm: f64, units: &str, decimals: u8) -> String {
    let (_, u) = unit_scale(units);
    format!("{} {u}", length_number(mm, units, decimals))
}

/// The minus sign numbers are shown with.
pub const MINUS: char = '\u{2212}';

/// A minus wherever it stands: the hyphen a keyboard types, the minus sign, and its small (`﹣`)
/// and full-width (`－`) forms.
pub fn is_minus(c: char) -> bool {
    matches!(c, '-' | MINUS | '\u{FE63}' | '\u{FF0D}')
}

/// A dash that text programs and web pages write for a minus: the en dash (`–`), the hyphen (`‐`)
/// and the non-breaking hyphen (`‑`). It is a minus as a sign (`–5 mm`). Between two values it
/// usually means a range (`10–20 mm`), so there it is none.
pub fn is_dash(c: char) -> bool {
    matches!(c, '\u{2013}' | '\u{2010}' | '\u{2011}')
}

/// A number shown to people, with a real minus sign: `format!("{:.2} mm", Signed(v))`. The
/// precision, width, fill, alignment, `+` and `0` of the format apply as they do to an `f64`. A
/// number that rounds to zero has no sign.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Signed(pub f64);

impl fmt::Display for Signed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = self.0.abs();
        let digits = match f.precision() {
            Some(places) => format!("{size:.places$}"),
            None => format!("{size}"),
        };
        self.write(f, &digits)
    }
}

/// `{:e}`, with a real minus sign in the exponent too: `1.5e−3`.
impl fmt::LowerExp for Signed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = self.0.abs();
        let digits = match f.precision() {
            Some(places) => format!("{size:.places$e}"),
            None => format!("{size:e}"),
        };
        self.write(f, &digits.replace('-', "\u{2212}"))
    }
}

impl Signed {
    /// Writes `digits`, the number without its sign, with the sign and padding `f` asks for.
    fn write(&self, f: &mut fmt::Formatter<'_>, digits: &str) -> fmt::Result {
        let size = self.0.abs();
        let zero = size.is_finite() && !digits.bytes().any(|b| matches!(b, b'1'..=b'9'));
        let sign = match self.0.is_sign_negative() {
            _ if zero || self.0.is_nan() => None,
            true => Some(MINUS),
            false => f.sign_plus().then_some('+'),
        };
        let write = |f: &mut fmt::Formatter<'_>, zeros: usize| -> fmt::Result {
            if let Some(sign) = sign {
                f.write_char(sign)?;
            }
            fill(f, '0', zeros)?;
            f.write_str(digits)
        };
        let missing = f.width().unwrap_or(0).saturating_sub(digits.chars().count() + usize::from(sign.is_some()));
        // Zeros go between the sign and the digits.
        if f.sign_aware_zero_pad() {
            return write(f, missing);
        }
        let before = match f.align() {
            Some(fmt::Alignment::Left) => 0,
            Some(fmt::Alignment::Center) => missing / 2,
            Some(fmt::Alignment::Right) | None => missing,
        };
        let with = f.fill();
        fill(f, with, before)?;
        write(f, 0)?;
        fill(f, with, missing - before)
    }
}

fn fill(f: &mut fmt::Formatter<'_>, with: char, times: usize) -> fmt::Result {
    (0..times).try_for_each(|_| f.write_char(with))
}

/// A value as typed or pasted, with every minus written `-`: each [`is_minus`] character, and each
/// dash ([`is_dash`]) that is a sign. A dash is a sign at the start, after an operator, an opening
/// bracket or a comma, and in an exponent (`1e–3`). After a value it stays as it is, so whoever
/// reads the number refuses it instead of taking the range `10–20 mm` for -10 mm. Text in quotes
/// stays as typed.
///
/// One character stands for one character, so a cursor in the text keeps its place.
pub fn typed(text: &str) -> Cow<'_, str> {
    let folds = |c: char| (is_minus(c) && c != '-') || is_dash(c);
    if !text.contains(folds) {
        return Cow::Borrowed(text);
    }
    rewritten(text, |cs, i, c| if is_minus(c) || (is_dash(c) && (sign_goes(cs, i) || exponent_sign(cs, i))) { '-' } else { c })
}

/// The bytes of the longest word a file's number is read from. An `f64` written out in full has
/// fewer.
const LONGEST_NUMBER: usize = 2048;

/// [`typed`] for a word of a file that may be a number. A word longer than any number comes back as
/// it is, without a copy, so a damaged file cannot make its reader use a multiple of its size.
pub fn typed_word(word: &str) -> Cow<'_, str> {
    if word.len() > LONGEST_NUMBER { Cow::Borrowed(word) } else { typed(word) }
}

/// A finished text for people, with a real minus sign on its negative numbers: `-` right before a
/// number becomes `−` at the start and after a space, an opening bracket, a colon, a comma or an
/// operator. A hyphen anywhere else stays (`10-20`, `1/4-20`, `ISO 7380-1`, `B-B`, `box/-x`), and so
/// does everything in quotes or backticks, in a path ([`path_places`]) and in a file name
/// (`-5.step`).
///
/// [`unshown`] turns the text back.
pub fn shown(text: &str) -> Cow<'_, str> {
    if !text.contains('-') {
        return Cow::Borrowed(text);
    }
    let mut in_path = path_places(text);
    rewritten(text, |cs, i, c| if c == '-' && signs_number(cs, i) && !in_path(i) { MINUS } else { c })
}

/// A finished text for people with the `-` of its negative numbers again, as a reply or the
/// clipboard writes them: each minus sign where [`shown`] or [`Signed`] puts one, on a number or in
/// its exponent. One in a name, a path or a file name stays (`part−A`, `/tmp/Rib −5/a.step`), where
/// [`typed`], which reads a value, folds every minus. A name that ends like a number (`Rib −5`)
/// cannot be told from one unless it is in quotes.
pub fn unshown(text: &str) -> Cow<'_, str> {
    if !text.contains(MINUS) {
        return Cow::Borrowed(text);
    }
    let mut in_path = path_places(text);
    rewritten(text, |cs, i, c| {
        let sign = c == MINUS && (signs_number(cs, i) || exponent_sign(cs, i)) && !in_path(i);
        if sign { '-' } else { c }
    })
}

/// `text` with each character outside quotes replaced by what `with` gives for it (all characters,
/// its place among them, itself).
fn rewritten(text: &str, mut with: impl FnMut(&[char], usize, char) -> char) -> Cow<'_, str> {
    let cs: Vec<char> = text.chars().collect();
    let mut closes: Option<&[char]> = None;
    let mut doubled = false;
    let out = cs
        .iter()
        .enumerate()
        .map(|(i, &c)| match closes {
            Some(marks) => {
                if doubled {
                    doubled = false;
                } else if marks.contains(&c) {
                    // A straight mark written twice is that mark inside the text (`'it''s'`).
                    doubled = matches!(c, '\'' | '"') && cs.get(i + 1) == Some(&c);
                    closes = closes.filter(|_| doubled);
                }
                c
            }
            None => {
                closes = closing_quote(&cs, i, c);
                with(&cs, i, c)
            }
        })
        .collect();
    Cow::Owned(out)
}

/// What closes the quoted text that `c`, at `i`, opens. A straight mark after a digit, a letter or
/// a closing bracket opens none: it is an inch or foot mark (`5"`), or an apostrophe.
fn closing_quote(cs: &[char], i: usize, c: char) -> Option<&'static [char]> {
    let after_a_word = || i.checked_sub(1).and_then(|k| cs.get(k)).is_some_and(|p| p.is_alphanumeric() || matches!(p, '.' | ')' | ']' | '\'' | '"'));
    match c {
        '`' => Some(&['`']),
        '"' if !after_a_word() => Some(&['"']),
        '\'' if !after_a_word() => Some(&['\'']),
        '“' => Some(&['”']),
        '„' => Some(&['“', '”']),
        '‘' => Some(&['’']),
        '«' => Some(&['»']),
        _ => None,
    }
}

/// Whether a sign can stand at `i`: nothing before it but spaces, or an operator, an opening
/// bracket or a comma.
fn sign_goes(cs: &[char], i: usize) -> bool {
    cs.get(..i).and_then(|before| before.iter().rev().find(|c| !c.is_whitespace())).is_none_or(|&c| is_minus(c) || expects_value(c))
}

/// An operator, an opening bracket or a separator, full-width forms included: a value comes next.
fn expects_value(c: char) -> bool {
    matches!(c, '+' | '*' | '/' | '^' | '%' | '×' | '·' | '÷' | '=' | '<' | '>' | '(' | '[' | '{' | ',' | ';')
        || matches!(c, '＋' | '＊' | '／' | '＾' | '％' | '（' | '，')
}

/// Whether the character at `i` is the sign of an exponent: `1e` before it and a digit after it,
/// where the `1` is a number's and not a name's (`d1e`).
fn exponent_sign(cs: &[char], i: usize) -> bool {
    let Some((e, number)) = cs.get(..i).and_then(<[char]>::split_last) else { return false };
    let digits = number.iter().rev().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | ',')).count();
    let named = number.iter().rev().nth(digits).is_some_and(|c| c.is_alphanumeric() || *c == '_');
    matches!(e, 'e' | 'E') && number.last().is_some_and(|c| c.is_ascii_digit() || *c == '.') && !named && digit(cs, i + 1)
}

/// Whether a number starts at `i`: a digit, or a decimal point and a digit.
fn starts_number(cs: &[char], i: usize) -> bool {
    digit(cs, i) || (cs.get(i) == Some(&'.') && digit(cs, i + 1))
}

fn digit(cs: &[char], i: usize) -> bool {
    cs.get(i).is_some_and(char::is_ascii_digit)
}

/// Whether the minus at `i` is the sign of a number, and not part of a file name that starts like
/// one (`-5.step`, `-5_rev`).
fn signs_number(cs: &[char], i: usize) -> bool {
    if !starts_number(cs, i + 1) || !follows_a_break(cs, i) {
        return false;
    }
    let mut after = cs.iter().skip(i + 1).skip_while(|c| c.is_ascii_digit() || **c == ',').peekable();
    match after.next() {
        Some('_') => false,
        Some('.') => !after.peek().is_some_and(|c| c.is_alphabetic()),
        _ => true,
    }
}

/// Tells, for the places of a text in rising order, which of them are in a path: `/tmp/Rib -5/a.step`,
/// `C:\\Rib -5\\a.step`, `~/a -2.step`. A path may have spaces, so it goes to its file extension, or
/// without one to the word after its last separator, but not past a quote, a line end or a comma,
/// colon or semicolon with a space after it.
fn path_places(text: &str) -> impl FnMut(usize) -> bool {
    let cs: Vec<char> = if text.contains(['/', '\\']) { text.chars().collect() } else { Vec::new() };
    let mut paths: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut i, mut limit) = (0, 0);
    while i < cs.len() {
        if !path_starts(&cs, i) {
            i += 1;
            continue;
        }
        if limit <= i {
            limit = (i..cs.len()).find(|&k| path_stops(&cs, k)).unwrap_or(cs.len());
        }
        match path_end(&cs, i, limit) {
            Some(end) => {
                paths.push(i..end);
                i = end.max(i + 1);
            }
            // Nothing before the limit ends a path, so none starts there either.
            None => i = limit.max(i + 1),
        }
    }
    let mut paths = paths.into_iter().peekable();
    move |at| {
        while paths.next_if(|path| path.end <= at).is_some() {}
        paths.peek().is_some_and(|path| path.contains(&at))
    }
}

fn is_separator(c: Option<&char>) -> bool {
    matches!(c, Some('/' | '\\'))
}

/// Whether an absolute path, or one from the home folder or from here, starts at `i`.
fn path_starts(cs: &[char], i: usize) -> bool {
    let fresh = i.checked_sub(1).and_then(|k| cs.get(k)).is_none_or(|c| !c.is_alphanumeric() && !matches!(c, '/' | '\\' | '.' | '_' | '-' | ')'));
    if !fresh {
        return false;
    }
    let next = |n: usize| cs.get(i + n);
    match cs.get(i) {
        // `1 / 2` and `2 /-3` are divisions.
        Some('/' | '\\') => next(1).is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '\\' | '.' | '_' | '~')),
        Some('~') => is_separator(next(1)),
        Some('.') => is_separator(next(1)) || (next(1) == Some(&'.') && is_separator(next(2))),
        Some(c) if c.is_ascii_alphabetic() => next(1) == Some(&':') && is_separator(next(2)),
        _ => false,
    }
}

/// Whether no path goes past `i`.
fn path_stops(cs: &[char], i: usize) -> bool {
    match cs.get(i) {
        Some('"' | '`' | '\n' | '\r' | '“' | '”' | '»' | '：' | '，' | '；' | '。') => true,
        Some(':' | ',' | ';') => cs.get(i + 1).is_none_or(|c| c.is_whitespace()),
        _ => false,
    }
}

/// Where the path from `start` ends: after its file extension, or else after the word its last
/// separator is before. None when it is a single name (`/tmp`), which holds no sign.
fn path_end(cs: &[char], start: usize, limit: usize) -> Option<usize> {
    let mut last = None;
    for i in start + 1..limit {
        match cs.get(i) {
            Some('/' | '\\') => last = Some(i),
            Some('.') if cs.get(i + 1).is_some_and(char::is_ascii_alphabetic) => {
                let end = (i + 1..limit).find(|&k| cs.get(k).is_none_or(|c| !c.is_ascii_alphanumeric())).unwrap_or(limit);
                if cs.get(end).is_none_or(|c| c.is_whitespace() || matches!(c, '.' | ',' | ';' | ':' | ')' | ']') || path_stops(cs, end)) {
                    return Some(end);
                }
            }
            _ => {}
        }
    }
    last.map(|last| (last..limit).find(|&k| cs.get(k).is_none_or(|c| c.is_whitespace())).unwrap_or(limit))
}

/// Whether the character at `i` starts something new: it stands first, or after a space, an
/// opening bracket, a colon, a comma, an operator or the mark of a range. A `/` after a letter is no
/// operator but part of a name (`box/-2`), and a `-` right after a `%` joins a range (`10%-20%`).
fn follows_a_break(cs: &[char], i: usize) -> bool {
    let before = |n: usize| i.checked_sub(n).and_then(|k| cs.get(k)).copied();
    match before(1) {
        None => true,
        Some('/') => before(2).is_some_and(|c| !c.is_alphabetic() && c != '_'),
        Some('%' | '％') => false,
        Some(c) => c.is_whitespace() || expects_value(c) || matches!(c, ':' | '|' | '±' | '≤' | '≥' | '≈' | '…' | '–') || wide_break(c),
    }
}

/// The full-width marks of Chinese and Japanese text, which take no space after them (`偏移：−5`).
fn wide_break(c: char) -> bool {
    matches!(c, '：' | '；' | '、' | '。' | '｜' | '＝' | '＜' | '＞' | '［' | '｛' | '【' | '〔' | '《' | '〈' | '～')
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::{Signed, format_length, length_number, length_precision, shown, typed, typed_word, unit_scale, unshown};

    #[test]
    fn signed_numbers_have_a_real_minus_and_none_on_a_rounded_zero() {
        for (v, text) in [
            (5.0, "5.00"),
            (-5.0, "−5.00"),
            (-12.345, "−12.35"),
            (0.0, "0.00"),
            (-0.0, "0.00"),
            (-0.004, "0.00"),
            (-0.006, "−0.01"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "−inf"),
            (f64::NAN, "NaN"),
            (-f64::NAN, "NaN"),
        ] {
            assert_eq!(format!("{:.2}", Signed(v)), text, "{v}");
        }
        assert_eq!(format!("{} {} {}", Signed(-2.5), Signed(-3.0), Signed(-0.0)), "−2.5 −3 0");
        assert_eq!(format!("{:.0} {:.0}", Signed(-0.4), Signed(-0.6)), "0 −1");
    }

    #[test]
    fn signed_numbers_take_the_width_fill_alignment_plus_and_zeros_of_an_f64() {
        // A negative number reads as the `f64` does, but for the character of the sign.
        for v in [-12.5, -0.75, 3.25, 1234.5, f64::NEG_INFINITY, f64::INFINITY, f64::NAN] {
            for (signed, plain) in [
                (format!("{:8.1}", Signed(v)), format!("{v:8.1}")),
                (format!("{:<8.1}|", Signed(v)), format!("{v:<8.1}|")),
                (format!("{:^9.1}|", Signed(v)), format!("{v:^9.1}|")),
                (format!("{:*>9.2}", Signed(v)), format!("{v:*>9.2}")),
                (format!("{:+.1}", Signed(v)), format!("{v:+.1}")),
                (format!("{:09.3}", Signed(v)), format!("{v:09.3}")),
                (format!("{:+09.3}", Signed(v)), format!("{v:+09.3}")),
                (format!("{:2}", Signed(v)), format!("{v:2}")),
            ] {
                assert_eq!(signed, plain.replace('-', "−"), "{v}");
            }
        }
        // Exponents: the sign of the number and the one of its exponent.
        for (signed, plain) in [
            (format!("{:.1e}", Signed(-0.00123)), format!("{:.1e}", -0.00123)),
            (format!("{:e}", Signed(0.0000117)), format!("{:e}", 0.0000117)),
            (format!("{:>10.2e}|", Signed(-0.05)), format!("{:>10.2e}|", -0.05)),
            (format!("{:010.2e}", Signed(-0.05)), format!("{:010.2e}", -0.05)),
            (format!("{:+.1e}", Signed(2500.0)), format!("{:+.1e}", 2500.0)),
        ] {
            assert_eq!(signed, plain.replace('-', "−"));
            assert_eq!(typed(&signed), plain);
        }
        assert_eq!(format!("{:.1e}", Signed(-0.0)), "0.0e0");
        // A rounded zero keeps its width without a sign.
        assert_eq!(format!("{:7.2}|{:+.1}|{:06.2}", Signed(-0.001), Signed(0.0), Signed(-0.001)), "   0.00|0.0|000.00");
    }

    #[test]
    fn every_minus_is_typed_as_a_hyphen_and_a_dash_only_as_a_sign() {
        for (text, read) in [
            ("−5 mm", "-5 mm"),
            ("﹣5 mm", "-5 mm"),
            ("－5 mm", "-5 mm"),
            ("20 mm − 5 mm", "20 mm - 5 mm"),
            ("10−20", "10-20"),
            ("1e−3 mm", "1e-3 mm"),
            // A dash as a sign.
            ("–5 mm", "-5 mm"),
            ("‐5 mm", "-5 mm"),
            ("‑5 mm", "-5 mm"),
            (" – 5 mm", " - 5 mm"),
            ("2 * –5", "2 * -5"),
            ("2 − –5", "2 - -5"),
            ("max(–5; –3, –1)", "max(-5; -3, -1)"),
            ("=–d1", "=-d1"),
            ("7 % –4", "7 % -4"),
            ("7％–4", "7％-4"),
            ("1e–3 mm", "1e-3 mm"),
            ("2,5E‑3", "2,5E-3"),
            // A dash after a value may mean a range.
            ("10–20 mm", "10–20 mm"),
            ("10 mm – 20 mm", "10 mm – 20 mm"),
            ("(a)–5", "(a)–5"),
            ("5\"–3\"", "5\"–3\""),
            ("a–b", "a–b"),
            ("d1e–3", "d1e–3"),
            ("5–", "5–"),
            // An em dash is no minus anywhere.
            ("—5", "—5"),
            // Text in quotes stays as typed.
            ("'a–b' + '−5'", "'a–b' + '−5'"),
            ("'STRIP−' + (−k)", "'STRIP−' + (-k)"),
            ("'it''s −5' + −k", "'it''s −5' + -k"),
            ("'' + −k", "'' + -k"),
            ("'−", "'−"),
            ("5' − 3\"", "5' - 3\""),
            ("", ""),
        ] {
            assert_eq!(typed(text), read, "{text}");
            assert_eq!(typed(text).chars().count(), text.chars().count(), "{text}");
        }
        assert!(matches!(typed("-5 mm"), Cow::Borrowed("-5 mm")), "text without such a character is not copied");
    }

    #[test]
    fn shown_text_has_a_real_minus_on_numbers_and_typed_turns_it_back() {
        for (text, read) in [
            ("-5 mm", "−5 mm"),
            ("(-5, 3)", "(−5, 3)"),
            ("[-90, 90]", "[−90, 90]"),
            ("(3,-5)", "(3,−5)"),
            ("from -5 to -.5", "from −5 to −.5"),
            ("2*-3", "2*−3"),
            ("1/-3", "1/−3"),
            ("10^-3", "10^−3"),
            ("7 % -4", "7 % −4"),
            ("-90…-45", "−90…−45"),
            ("5\" -3", "5\" −3"),
            ("it can't be -5", "it can't be −5"),
            // Full-width marks have no space after them.
            ("偏移：-5 mm", "偏移：−5 mm"),
            ("（-5，-3）、-2。-1；-4", "（−5，−3）、−2。−1；−4"),
            // Paths and file names, and a number after one.
            ("/tmp/Rib -5/a.step", "/tmp/Rib -5/a.step"),
            ("/tmp/Rib -5.step: offset -5 mm", "/tmp/Rib -5.step: offset −5 mm"),
            ("saved /tmp/a.b/c -5.step at -5 mm/min", "saved /tmp/a.b/c -5.step at −5 mm/min"),
            ("C:\\Rib -5\\a -2.step, -5", "C:\\Rib -5\\a -2.step, −5"),
            ("~/a -2/b is -3 mm off", "~/a -2/b is −3 mm off"),
            ("Rib -5.step", "Rib -5.step"),
            ("-5_rev2 -5", "-5_rev2 −5"),
            ("in /tmp, -5", "in /tmp, −5"),
            ("6 / -3 or 6 /-3", "6 / −3 or 6 /−3"),
            ("-5. Then", "−5. Then"),
            // Hyphens, not signs.
            ("10-20", "10-20"),
            ("10%-20%", "10%-20%"),
            ("1/4-20", "1/4-20"),
            ("M8x1", "M8x1"),
            ("B-B", "B-B"),
            ("ISO 7380-1", "ISO 7380-1"),
            ("2026-12-25", "2026-12-25"),
            ("1e-5", "1e-5"),
            ("box/-x", "box/-x"),
            ("box/-2", "box/-2"),
            ("--param", "--param"),
            ("-", "-"),
            // Text in quotes and backticks.
            ("\"STRIP-5\"", "\"STRIP-5\""),
            ("the name \"-5\" is taken at -5", "the name \"-5\" is taken at −5"),
            ("unexpected `-5`", "unexpected `-5`"),
            ("„-5“ -5", "„-5“ −5"),
        ] {
            assert_eq!(shown(text), read, "{text}");
            assert_eq!(typed(&shown(text)), text, "{text}");
            assert_eq!(unshown(&shown(text)), text, "{text}");
        }
        assert!(matches!(shown("5 mm"), Cow::Borrowed("5 mm")));
        // Every text of up to five of these characters comes back too, wherever its quotes are.
        let marks = ['-', '5', 'e', ' ', '\'', '`', '/', '(', ')', ','];
        for n in 0..marks.len().pow(5) {
            let text: String = (0..5).map(|place| marks[n / marks.len().pow(place) % marks.len()]).collect();
            assert_eq!(typed(&shown(&text)), text);
            assert_eq!(unshown(&shown(&text)), text);
        }
    }

    #[test]
    fn unshown_text_has_hyphens_on_its_numbers_and_keeps_its_names() {
        for (text, read) in [
            ("−5.00 mm", "-5.00 mm"),
            ("(−5, 3,−2.5)", "(-5, 3,-2.5)"),
            ("Y · −25.40 mm", "Y · -25.40 mm"),
            ("−90…−45", "-90…-45"),
            ("−1.5e−3 mm", "-1.5e-3 mm"),
            ("Moved part−A by −5 mm", "Moved part−A by -5 mm"),
            // Names and paths.
            ("part−A", "part−A"),
            ("/tmp/part−5/B−2.sc", "/tmp/part−5/B−2.sc"),
            ("Saved /tmp/Rib −5/part −2.step", "Saved /tmp/Rib −5/part −2.step"),
            ("C:\\Rib −5\\a.step: −5 mm", "C:\\Rib −5\\a.step: -5 mm"),
            ("could not read Teil −5.step (−1.5e−3 mm)", "could not read Teil −5.step (-1.5e-3 mm)"),
            ("/tmp/−5/1e−3/a", "/tmp/−5/1e−3/a"),
            ("偏移：−5，角度：−3.5°", "偏移：-5，角度：-3.5°"),
            ("d1e−3", "d1e−3"),
            ("10−20", "10−20"),
            ("10–20 mm", "10–20 mm"),
            ("the name \"−5\" at −5", "the name \"−5\" at -5"),
            ("−", "−"),
            ("", ""),
        ] {
            assert_eq!(unshown(text), read, "{text}");
        }
        for v in [-5.0, -1.5e-7, 2.5e-3] {
            assert_eq!(unshown(&format!("({:.3e}, {:e})", Signed(v), Signed(v))), format!("({v:.3e}, {v:e})"));
        }
        assert!(matches!(unshown("-5 mm"), Cow::Borrowed("-5 mm")));
    }

    #[test]
    fn a_word_longer_than_any_number_is_not_copied() {
        assert_eq!(typed_word("−5"), "-5");
        // The longest `f64`, written out in full, is still read.
        let least = format!("−{:.1074}", f64::from_bits(1));
        assert_eq!(typed_word(&least).parse(), Ok(-f64::from_bits(1)));
        let damaged = "−".repeat(1 << 20);
        assert!(matches!(typed_word(&damaged), Cow::Borrowed(word) if word == damaged));
    }

    #[test]
    fn all_design_units_keep_bare_and_suffixed_labels() {
        for (mm, units, bare, suffixed) in [
            (12.5, "mm", "12.50", "12.50 mm"),
            (125.0, "cm", "12.50", "12.50 cm"),
            (12_500.0, "m", "12.50", "12.50 m"),
            (317.5, "in", "12.500", "12.500 in"),
            (3810.0, "ft", "12.50", "12.50 ft"),
        ] {
            assert_eq!(length_number(mm, units, 2), bare, "{units}");
            assert_eq!(format_length(mm, units, 2), suffixed, "{units}");
        }
    }

    #[test]
    fn inch_labels_keep_three_or_four_digits_without_promoting_noise() {
        for (mm, decimals, expected) in [
            (25.4, 0, "1.000"),
            (25.4 * 1.234, 2, "1.234"),
            (25.4 * 1.2345, 0, "1.2345"),
            (-25.4 * 1.2345, 3, "-1.2345"),
            (25.4 * 0.001, 2, "0.001"),
            (25.4 * (1.0 + 1e-12), 2, "1.000"),
            (25.4, 4, "1.0000"),
            (25.4, 5, "1.00000"),
            (0.0, 0, "0.000"),
        ] {
            assert_eq!(length_number(mm, "in", decimals), expected, "{mm} mm, {decimals} places");
        }
    }

    #[test]
    fn precision_uses_the_converted_value_and_caps_requested_places() {
        assert_eq!(length_precision(1.2345, "in", 2), 4);
        assert_eq!(length_precision(1.234, "in", 2), 3);
        assert_eq!(length_precision(1.2345, "mm", 2), 2);
        assert_eq!(length_precision(1.2345, "in", 6), 6);
        assert_eq!(length_precision(1.2345, "in", u8::MAX), 8);
        assert_eq!(length_precision(1.2345, "mm", u8::MAX), 8);
        assert_eq!(length_number(12.5, "mm", u8::MAX), "12.50000000");
        assert_eq!(length_number(25.4, "in", u8::MAX), "1.00000000");
    }

    #[test]
    fn rounding_and_signed_zero_keep_the_existing_display_policy() {
        for (mm, decimals, expected) in [
            (0.0, 2, "0.00"),
            (-0.0, 2, "-0.00"),
            (-0.0001, 2, "-0.00"),
            (-12.5, 2, "-12.50"),
            (12.5, 0, "12"),
            (13.5, 0, "14"),
            (-12.5, 0, "-12"),
            (-13.5, 0, "-14"),
            (1.25, 1, "1.2"),
            (1.75, 1, "1.8"),
        ] {
            assert_eq!(length_number(mm, "mm", decimals), expected, "{mm} mm, {decimals} places");
        }
        assert_eq!(format_length(-0.0, "in", 2), "-0.000 in");
    }

    #[test]
    fn unknown_display_units_keep_the_millimetre_fallback() {
        for units in ["", "inch", " in ", "IN", "unsupported"] {
            assert_eq!(unit_scale(units), (1.0, "mm"), "{units}");
            assert_eq!(length_number(25.4, units, 2), "25.40", "{units}");
            assert_eq!(format_length(25.4, units, 2), "25.40 mm", "{units}");
        }
    }

    #[test]
    fn non_finite_text_is_preserved_without_claiming_validation() {
        assert_eq!(length_number(f64::NAN, "mm", 2), "NaN");
        assert_eq!(format_length(f64::INFINITY, "in", u8::MAX), "inf in");
        assert_eq!(format_length(f64::NEG_INFINITY, "cm", 2), "-inf cm");
    }
}
