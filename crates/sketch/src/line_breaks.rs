//! Where a text on paper that wraps may break: the one rule plain and styled text share.
//!
//! A line breaks at spaces. With [`LineBreaks::ByScript`] it also breaks inside Japanese and Chinese
//! text, which has no spaces between words: between two characters when either is one of those
//! scripts', except where a printer never would. No line starts with a closing mark or bracket, a
//! small kana, a repeat or a long-vowel mark, and none ends with an opening bracket or a currency
//! sign. A Latin word, a part number and a number stay whole beside them, and so does a Korean word,
//! which has spaces round it.

use serde::{Deserialize, Serialize};

use crate::SketchError;

type Result<T> = std::result::Result<T, SketchError>;

/// Where the lines of a wrapped text on paper may break.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineBreaks {
    /// At spaces only, whatever the text is written in.
    #[default]
    AtSpaces,
    /// At spaces, and between the characters of Japanese and Chinese text.
    ByScript,
}

impl LineBreaks {
    /// Whether this is the breaking at spaces a text saved without one has.
    pub fn is_at_spaces(&self) -> bool {
        *self == LineBreaks::AtSpaces
    }
}

/// Whether `text` has a character lines may break beside with no space there ([`LineBreaks::ByScript`]).
pub fn has_script_breaks(text: &str) -> bool {
    text.chars().any(is_east_asian)
}

/// One line of a wrapped text, with the byte each of its bytes had in the text it was broken from.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Line {
    pub text: String,
    pub source: Vec<usize>,
}

/// A stretch of a text no line breaks inside, and whether a space stands before it.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    range: std::ops::Range<usize>,
    spaced: bool,
}

/// `text`, which has no line break of its own, in lines at most `room` wide: each takes as many of its
/// pieces as fit, and a piece wider than `room` has a line to itself. `set` sets a line and measures it.
/// Spaces between two lines are dropped, and several between two words of a line become one.
pub(crate) fn break_lines<L>(text: &str, breaks: LineBreaks, room: f64, mut set: impl FnMut(&Line) -> Result<(L, f64)>) -> Result<Vec<(Line, L)>> {
    let pieces = pieces(text, breaks);
    let mut rest = pieces.as_slice();
    let mut lines = Vec::new();
    while !rest.is_empty() {
        let line = joined(text, rest.get(..1).unwrap_or(rest));
        let mut best = (set(&line)?.0, line);
        // How many pieces fit, and the fewest known not to.
        let (mut fit, mut over) = (1, rest.len() + 1);
        let mut step = 1;
        while fit + 1 < over {
            // One word more at a time. Characters are tried in growing strides, then halves: a line has many.
            let more = match breaks {
                LineBreaks::AtSpaces => fit + 1,
                LineBreaks::ByScript if over > rest.len() => (fit + step).min(rest.len()),
                LineBreaks::ByScript => fit + (over - fit) / 2,
            };
            let line = joined(text, rest.get(..more).unwrap_or(rest));
            let (laid, width) = set(&line)?;
            if width <= room {
                (fit, best) = (more, (laid, line));
                step *= 2;
            } else {
                over = more;
            }
        }
        lines.push((best.1, best.0));
        rest = rest.get(fit..).unwrap_or_default();
    }
    if lines.is_empty() {
        let line = Line::default();
        let laid = set(&line)?.0;
        lines.push((line, laid));
    }
    Ok(lines)
}

/// The line `pieces` of `text` make: one space where spaces stood between two of them.
fn joined(text: &str, pieces: &[Piece]) -> Line {
    let mut line = Line::default();
    for (i, piece) in pieces.iter().enumerate() {
        if i > 0 && piece.spaced {
            line.text.push(' ');
            // The first of the spaces, right after the piece before.
            line.source.push(line.source.last().map_or(0, |last| last + 1));
        }
        line.text.push_str(text.get(piece.range.clone()).unwrap_or_default());
        line.source.extend(piece.range.clone());
    }
    line
}

fn pieces(text: &str, breaks: LineBreaks) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut offset = 0;
    for word in text.split(' ') {
        let (start, end) = (offset, offset + word.len());
        offset = end + 1;
        if word.is_empty() {
            continue;
        }
        let mut from = start;
        if breaks == LineBreaks::ByScript {
            let mut before: (Option<char>, Option<char>) = (None, None);
            for (i, ch) in word.char_indices() {
                if before.1.is_some_and(|last| may_break(before.0, last, ch)) {
                    out.push(Piece { range: from..start + i, spaced: from == start });
                    from = start + i;
                }
                before = (before.1, Some(ch));
            }
        }
        out.push(Piece { range: from..end, spaced: from == start });
    }
    out
}

/// Whether a line may end after `last` and the next start with `ch`, where no space stands between
/// them; `earlier` is the character before `last`.
fn may_break(earlier: Option<char>, last: char, ch: char) -> bool {
    use unicode_general_category::GeneralCategory::{EnclosingMark, NonspacingMark, SpacingMark};
    // A mark, a variation selector or a joiner belongs to the character before it.
    let mark = matches!(unicode_general_category::get_general_category(ch), EnclosingMark | NonspacingMark | SpacingMark);
    let joins = |ch: char| matches!(ch, '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{feff}' | '\u{a0}');
    // A decimal point, a digit separator or a ratio's colon, full width, inside a number.
    let in_number = matches!(last, '，' | '．' | '：') && is_digit(ch) && earlier.is_some_and(is_digit);
    let dash = last == ch && matches!(ch, '—' | '―' | '─');
    (is_east_asian(last) || is_east_asian(ch))
        && !(is_hangul(last) || is_hangul(ch))
        && !(mark || joins(last) || joins(ch) || in_number || dash)
        && !never_starts_a_line(ch)
        && !never_ends_a_line(last)
}

fn is_digit(ch: char) -> bool {
    matches!(ch, '0'..='9' | '０'..='９')
}

fn is_hangul(ch: char) -> bool {
    matches!(u32::from(ch), 0x1100..=0x11ff | 0x3130..=0x318f | 0x3200..=0x321e | 0x3260..=0x327f | 0xa960..=0xa97f | 0xac00..=0xd7ff | 0xffa0..=0xffdc)
}

/// Whether `ch` is a character or a mark of Japanese or Chinese text, with no spaces round its words.
/// Full-width letters, digits and signs are not: they make words and numbers as the narrow ones do.
fn is_east_asian(ch: char) -> bool {
    let full_width_mark = matches!(ch, '！' | '（' | '）' | '，' | '．' | '：' | '；' | '？' | '［' | '］' | '｛' | '｝' | '｟' | '｠');
    let range = matches!(
        u32::from(ch),
        0x2e80..=0x2fff // radicals
            | 0x3000..=0x301b | 0x301d..=0x312f // marks, kana, bopomofo; not the wave dash of 10〜20
            | 0x3190..=0x31ff | 0x3220..=0x325f | 0x3280..=0x3357 // enclosed and squared words
            | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff // Han
            | 0xfe30..=0xfe4f | 0xff61..=0xff9f // vertical marks, half-width kana
            | 0x1aff0..=0x1b16f | 0x20000..=0x3ffff // more kana, more Han
    );
    range || full_width_mark
}

/// Closing marks and brackets, small kana, and the marks that carry on the character before them.
pub(crate) fn never_starts_a_line(ch: char) -> bool {
    const CLOSING: &str = "、。，．・：；？！）］｝｠〉》」』】〕〗〙〛〞〟”’»)]},.:;!?/‼⁇⁈⁉｡｣､･·…‥";
    const CARRIES_ON: &str = "々〻ゝゞヽヾーｰﾞﾟ゛゜〜～~゠-‐–\u{3000}";
    const SMALL_KANA: &str = "ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶｧｨｩｪｫｬｭｮｯ";
    const AFTER_A_NUMBER: &str = "％%‰℃℉°′″\"'";
    [CLOSING, CARRIES_ON, SMALL_KANA, AFTER_A_NUMBER].iter().any(|set| set.contains(ch)) || matches!(ch, '\u{31f0}'..='\u{31ff}')
}

/// Opening brackets and quotes, and the signs that stand before a number.
pub(crate) fn never_ends_a_line(ch: char) -> bool {
    "（［｛｟〈《「『【〔〖〘〚〝“‘«([{｢\"'￥¥＄$£￡€＃#№±".contains(ch)
}

#[cfg(test)]
#[path = "line_breaks_tests.rs"]
mod tests;
