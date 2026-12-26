//! What Trim and Stitch say of what they leave open between two surfaces where they were to meet, a
//! narrow gap or a side that runs on past the other, and the same read back from a feature's stored
//! text for the interface's translations.

use crate::stitch_text::point;
use cad_values::Vec3;

const ONE: &str = "The side of `";
const BOTH: &str = "The sides of `";
const NEAR: &str = "` near ";
const AND: &str = " and of `";
const STOPS: &str = " stops up to ";
const STOP: &str = " stop up to ";
const SHORT_OF: &str = " mm short of `";
const ONE_END: &str = "`: the gap between them is left open.";
const BOTH_END: &str = " mm short of each other: the gap between them is left open.";
const MORE_ONE: &str = "1 more such gap is left open.";
const MORE: &str = " more such gaps are left open.";
const PAST_ONE: [&str; 4] = [" edge of `", "` runs on past `", "`, near ", ": it is left open there."];
const PAST: [&str; 4] = [" edges of `", "` run on past `", "`, the first near ", ": they are left open there."];

/// How many gaps are told one by one; the rest are counted.
const TOLD: usize = 3;

/// A gap to tell of: the surface whose side stops short with a point on that side, the other
/// surface, and a point on its side where it stops short as well.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Gap<'a> {
    pub body: &'a str,
    pub at: Vec3,
    pub other: &'a str,
    pub other_at: Option<Vec3>,
    /// The widest it is found, in mm.
    pub width: f64,
}

/// Sides of one surface that run on past the end of the line it is joined to another on, to tell of.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Past<'a> {
    /// How many edges, one at least.
    pub count: usize,
    pub body: &'a str,
    /// The surface they run on past.
    pub base: &'a str,
    /// A point on the first of them.
    pub at: Vec3,
}

/// The sentences for `past`, in their order; `None` for none. The one text for a Trim and a Stitch.
pub(crate) fn runs_past(past: &[Past<'_>]) -> Option<String> {
    let said = past.iter().map(|p| {
        let [of, on_past, near, end] = if p.count == 1 { PAST_ONE } else { PAST };
        format!("{}{of}{}{on_past}{}{near}{}{end}", p.count, p.body, p.base, point(p.at))
    });
    (!past.is_empty()).then(|| said.collect::<Vec<_>>().join(" "))
}

/// The sentences for `gaps`, in their order; `None` for none.
pub(crate) fn left_open(gaps: &[Gap<'_>]) -> Option<String> {
    let mut said: Vec<String> = gaps.iter().take(TOLD).map(sentence).collect();
    match gaps.len().saturating_sub(TOLD) {
        0 => {}
        1 => said.push(MORE_ONE.into()),
        more => said.push(format!("{more}{MORE}")),
    }
    (!said.is_empty()).then(|| said.join(" "))
}

fn sentence(gap: &Gap<'_>) -> String {
    let Gap { body, other, .. } = gap;
    let (at, width) = (point(gap.at), millimetres(gap.width));
    match gap.other_at {
        None => format!("{ONE}{body}{NEAR}{at}{STOPS}{width}{SHORT_OF}{other}{ONE_END}"),
        Some(there) => format!("{BOTH}{body}{NEAR}{at}{AND}{other}{NEAR}{}{STOP}{width}{BOTH_END}", point(there)),
    }
}

/// A width to three significant digits, so that a small gap never reads 0.
fn millimetres(width: f64) -> String {
    format!("{width:.2e}").parse::<f64>().map_or_else(|_| width.to_string(), |w| w.to_string())
}

/// Which sentence a text holds ([`left_open_parts`]); numbers and points as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOpenText<'a> {
    /// One surface's side stops short of another.
    One { body: &'a str, at: &'a str, width: &'a str, other: &'a str },
    /// Two surfaces' sides stop short of each other.
    Both { body: &'a str, at: &'a str, other: &'a str, other_at: &'a str, width: &'a str },
    /// How many more gaps there are.
    More(&'a str),
    /// Edges of one surface run on past another: how many, and a point on the first.
    Past { count: usize, body: &'a str, base: &'a str, at: &'a str },
}

/// A sentence of this module found in a text ([`left_open_parts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeftOpenParts<'a> {
    /// The text before the sentence.
    pub before: &'a str,
    pub said: LeftOpenText<'a>,
    /// The text after the sentence, which may hold more of them.
    pub after: &'a str,
}

/// The first sentence of this module in `text`, whatever stands around it (other warnings);
/// `None` where it holds none.
pub fn left_open_parts(text: &str) -> Option<LeftOpenParts<'_>> {
    [one(text), both(text), more(text), past(text, PAST_ONE), past(text, PAST)].into_iter().flatten().min_by_key(|p| p.before.len())
}

/// `at` as [`point`] writes one: three numbers.
fn is_point(at: &str) -> bool {
    let Some(inner) = at.strip_prefix('(').and_then(|at| at.strip_suffix(')')) else { return false };
    inner.split(", ").count() == 3 && inner.split(", ").all(is_number)
}

fn is_number(n: &str) -> bool {
    n.parse::<f64>().is_ok()
}

/// The name at the start of `text`, the point it is near, and what follows `end` after the point.
/// A name can hold the words that come after it, so it runs to the first ones a point follows.
fn named<'a>(text: &'a str, end: &str) -> Option<(&'a str, &'a str, &'a str)> {
    text.match_indices(NEAR).find_map(|(i, words)| {
        let name = text.get(..i)?;
        let (at, rest) = text.get(i + words.len()..)?.split_once(end)?;
        is_point(at).then_some((name, at, rest))
    })
}

fn one(text: &str) -> Option<LeftOpenParts<'_>> {
    let (before, rest) = text.split_once(ONE)?;
    let (body, at, rest) = named(rest, STOPS)?;
    let (width, rest) = rest.split_once(SHORT_OF)?;
    let (other, after) = rest.split_once(ONE_END)?;
    is_number(width).then_some(LeftOpenParts { before, said: LeftOpenText::One { body, at, width, other }, after })
}

fn both(text: &str) -> Option<LeftOpenParts<'_>> {
    let (before, rest) = text.split_once(BOTH)?;
    let (body, at, rest) = named(rest, AND)?;
    let (other, other_at, rest) = named(rest, STOP)?;
    let (width, after) = rest.split_once(BOTH_END)?;
    is_number(width).then_some(LeftOpenParts { before, said: LeftOpenText::Both { body, at, other, other_at, width }, after })
}

fn more(text: &str) -> Option<LeftOpenParts<'_>> {
    if let Some((before, after)) = text.split_once(MORE_ONE).filter(|(b, _)| !b.ends_with(|c: char| c.is_ascii_digit())) {
        return Some(LeftOpenParts { before, said: LeftOpenText::More("1"), after });
    }
    let (head, after) = text.split_once(MORE)?;
    let before = head.trim_end_matches(|c: char| c.is_ascii_digit());
    let count = head.get(before.len()..).filter(|c| !c.is_empty())?;
    Some(LeftOpenParts { before, said: LeftOpenText::More(count), after })
}

/// As [`named`], a name can hold the words that follow it: the first are taken that the rest of the
/// sentence follows.
fn past<'a>(text: &'a str, [of, on_past, near, end]: [&str; 4]) -> Option<LeftOpenParts<'a>> {
    text.match_indices(of).find_map(|(i, _)| {
        let head = text.get(..i)?;
        let before = head.trim_end_matches(|c: char| c.is_ascii_digit());
        let count = head.get(before.len()..)?.parse().ok().filter(|n| *n > 0)?;
        let (body, rest) = text.get(i + of.len()..)?.split_once(on_past)?;
        rest.match_indices(near).find_map(|(j, _)| {
            let base = rest.get(..j)?;
            let (at, after) = rest.get(j + near.len()..)?.split_once(end)?;
            is_point(at).then_some(LeftOpenParts { before, said: LeftOpenText::Past { count, body, base, at }, after })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gap<'a>(body: &'a str, other: &'a str, other_at: Option<Vec3>, width: f64) -> Gap<'a> {
        Gap { body, at: Vec3::new(3.0, -1e-9, 10.0), other, other_at, width }
    }

    /// Each sentence is read back as it was written, in order, with what stands around them kept.
    /// Five gaps are three sentences and a count of two; four, a count of one. A point a rounding
    /// under zero reads 0.
    #[test]
    fn the_sentences_read_back_in_order_with_what_stands_around_them() {
        let there = Some(Vec3::new(0.0, 3.0, 10.0));
        let gaps = [
            gap("Sheet A", "B", None, 3.0),
            gap("B", "Sheet A", there, 0.0578),
            gap("C", "B", None, 12.0),
            gap("D", "B", None, 1.0),
            gap("E", "B", None, 1.0),
        ];
        let at = "(3.000, 0.000, 10.000)";
        let first = LeftOpenText::One { body: "Sheet A", at, width: "3", other: "B" };
        let second = LeftOpenText::Both { body: "B", at, other: "Sheet A", other_at: "(0.000, 3.000, 10.000)", width: "0.0578" };
        let third = LeftOpenText::One { body: "C", at, width: "12", other: "B" };
        for (count, last) in [(5, "2"), (4, "1")] {
            let text = format!("before; {}; after", left_open(&gaps[..count]).unwrap());
            let mut rest = text.as_str();
            for (before, said) in [("before; ", first), (" ", second), (" ", third), (" ", LeftOpenText::More(last))] {
                let found = left_open_parts(rest).unwrap_or_else(|| panic!("{rest}"));
                assert_eq!((found.before, found.said), (before, said));
                rest = found.after;
            }
            assert_eq!(rest, "; after");
            assert_eq!(left_open_parts(rest), None);
        }
        assert_eq!(left_open(&[]), None);
    }

    /// A surface's name can hold the words that follow it in the sentence: it is read whole.
    #[test]
    fn a_name_that_holds_the_words_after_it_is_read_whole() {
        let at = "(3.000, 0.000, 10.000)";
        let there = Some(Vec3::new(0.0, 3.0, 10.0));
        for (a, b) in [("A` near B", "C"), ("A", "B` near C"), ("A` near (1, 2)", "B` near C` near D")] {
            let text = left_open(&[gap(a, b, None, 3.0), gap(a, b, there, 2.0)]).unwrap();
            let first = left_open_parts(&text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(first.said, LeftOpenText::One { body: a, at, width: "3", other: b }, "{text}");
            let second = left_open_parts(first.after).unwrap_or_else(|| panic!("{text}"));
            let said = LeftOpenText::Both { body: a, at, other: b, other_at: "(0.000, 3.000, 10.000)", width: "2" };
            assert_eq!((second.before, second.said, second.after), (" ", said, ""), "{text}");
        }
    }

    /// The sentences for sides that run on past another read back with what stands around them, one
    /// edge and several, with gaps before them, and with a base named with the words that follow it.
    #[test]
    fn a_side_that_runs_on_past_another_reads_back() {
        let at = Vec3::new(45.0, -1e-9, 0.0);
        let written = "(45.000, 0.000, 0.000)";
        let past = |count, base| Past { count, body: "Wall", base, at };
        assert_eq!(runs_past(&[]), None);
        assert_eq!(
            runs_past(&[past(1, "Base"), past(2, "Floor")]).unwrap(),
            "1 edge of `Wall` runs on past `Base`, near (45.000, 0.000, 0.000): it is left open there. \
             2 edges of `Wall` run on past `Floor`, the first near (45.000, 0.000, 0.000): they are left open there."
        );
        let gaps = left_open(&[gap("A", "B", None, 3.0)]).unwrap();
        for base in ["Base", "B`, near C", "B`, the first near C"] {
            let text = format!("{gaps}; {}; after", runs_past(&[past(1, base), past(12, base)]).unwrap());
            let mut rest = left_open_parts(&text).unwrap().after;
            for (before, count) in [("; ", 1), (" ", 12)] {
                let found = left_open_parts(rest).unwrap_or_else(|| panic!("{rest}"));
                let said = LeftOpenText::Past { count, body: "Wall", base, at: written };
                assert_eq!((found.before, found.said), (before, said), "{text}");
                rest = found.after;
            }
            assert_eq!(rest, "; after");
        }
        for other in ["an edge of `A` runs on past `B`, near (1, 2, 3): it is left open there.", "1 edge of `A` runs on past `B`, near here"] {
            assert_eq!(left_open_parts(other), None, "{other}");
        }
    }

    /// A width keeps three significant digits however small it is.
    #[test]
    fn a_small_width_never_reads_zero() {
        for (width, said) in [(3.0, "3"), (2.999_999_9, "3"), (3.3541, "3.35"), (0.057_81, "0.0578"), (0.000_012_34, "0.0000123"), (139.4, "139")] {
            assert_eq!(millimetres(width), said);
        }
    }
}
