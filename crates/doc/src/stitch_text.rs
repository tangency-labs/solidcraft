//! What Stitch, and a Trim that stitches, say of a result left open and of the faces left apart where
//! an edge already joins two others, and the same read back from a feature's stored text for the
//! interface's translations.
//!
//! A body's name can hold any of these words, and backticks. It is written with its backticks doubled
//! (`quoted`), so its end is known, and what stands before a sentence has an even number of them,
//! unless the sentence is a name's own words (`outside_names`).

use std::borrow::Cow;

use cad_values::Vec3;

const OPEN: &str = "Stitch result ";
/// The same with the start of the name after it.
const OPEN_NAME: &str = "Stitch result `";
const REMAINS: &str = " remains open (boundary edges: ";
const ONE: &str = " edge lies along an edge that two other faces already share, near ";
const SEVERAL: &str = " edges each lie along an edge that two other faces already share, the first near ";
const STITCH_END: &str = ": an edge joins only two faces, so the faces there are not all joined.";

/// `name` between backticks, those in it doubled.
pub(crate) fn quoted(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// The name at the start of `text` as [`quoted`] writes one, and what follows it; `None` where there
/// is none.
pub(crate) fn unquoted(text: &str) -> Option<(Cow<'_, str>, &str)> {
    let inner = text.strip_prefix('`')?;
    let mut ticks = inner.match_indices('`').map(|(at, _)| at).peekable();
    let end = loop {
        let at = ticks.next()?;
        if ticks.next_if_eq(&(at + 1)).is_none() {
            break at;
        }
    };
    let (name, rest) = (inner.get(..end)?, inner.get(end + 1..)?);
    let name = if name.contains('`') { Cow::Owned(name.replace("``", "`")) } else { Cow::Borrowed(name) };
    (!name.is_empty()).then_some((name, rest))
}

/// Each place where `words` stand in `text` outside every name [`quoted`] in it: what is before them
/// and what is after.
pub(crate) fn outside_names<'a>(text: &'a str, words: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
    text.match_indices(words)
        .filter_map(move |(at, _)| Some((text.get(..at)?, text.get(at + words.len()..)?)))
        .filter(|(before, _)| before.matches('`').count().is_multiple_of(2))
}

/// What a Stitch says of its result `name` with `open` free edges.
pub(crate) fn stitch_open(name: &str, open: usize) -> String {
    format!("{OPEN}{}{REMAINS}{open}).", quoted(name))
}

/// The sentence for a result left open, found in a text ([`stitch_open_parts`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StitchOpenParts<'a> {
    /// The text before the sentence.
    pub before: &'a str,
    pub body: Cow<'a, str>,
    /// How many free edges it counts, as written.
    pub count: &'a str,
    /// The text after the sentence, which may hold more of them.
    pub after: &'a str,
}

/// The first result `text` says remains open, whatever stands around it (a command's name, other
/// warnings); `None` where it says it of none.
pub fn stitch_open_parts(text: &str) -> Option<StitchOpenParts<'_>> {
    // An odd backtick is a name's from before they were doubled.
    let doubled = text.matches('`').count().is_multiple_of(2);
    let mut said = outside_names(text, OPEN).filter(|_| doubled);
    let found = said.find_map(|(before, rest)| {
        let (body, rest) = unquoted(rest)?;
        let (count, after) = edge_count(rest.strip_prefix(REMAINS)?)?;
        Some(StitchOpenParts { before, body, count, after })
    });
    found.or_else(|| saved_open_parts(text, doubled))
}

/// [`stitch_open_parts`] of a text a design was saved with before a name's backticks were doubled.
/// Where the name ends is not known then: it is read up to the last words that can follow it.
/// `even`: whether the text has an even number of backticks, as one written now has.
fn saved_open_parts(text: &str, even: bool) -> Option<StitchOpenParts<'_>> {
    let (before, name) = if even { outside_names(text, OPEN_NAME).next()? } else { text.split_once(OPEN_NAME)? };
    let (at, _) = name.rmatch_indices(REMAINS).find(|(at, _)| name.get(..*at).is_some_and(|n| n.ends_with('`')))?;
    let body = name.get(..at)?.strip_suffix('`').filter(|n| !n.is_empty())?;
    let (count, after) = edge_count(name.get(at + REMAINS.len()..)?)?;
    Some(StitchOpenParts { before, body: Cow::Borrowed(body), count, after })
}

/// The number of edges at the start of `text`, one at least, and what follows the sentence.
fn edge_count(text: &str) -> Option<(&str, &str)> {
    let (count, after) = text.split_once(").")?;
    let digits = count.bytes().all(|c| c.is_ascii_digit()) && count.parse::<usize>().is_ok_and(|n| n > 0);
    digits.then_some((count, after))
}

/// The sentence for `count` edges (one at least) that lie along an edge two other faces
/// share, `at` a point on the first. A Stitch's follows the one that says the result is open.
pub(crate) fn stitch_shared_edges(count: usize, at: Vec3) -> String {
    let said = if count == 1 { ONE } else { SEVERAL };
    format!("{count}{said}{}{STITCH_END}", point(at))
}

/// A point to a micrometre, never `-0.000`.
pub(crate) fn point(p: Vec3) -> String {
    let r = |v: f64| (v * 1000.0).round() / 1000.0 + 0.0;
    format!("({:.3}, {:.3}, {:.3})", r(p.x), r(p.y), r(p.z))
}

/// A sentence of this module found in a text ([`shared_edge_parts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedEdgeParts<'a> {
    /// The text before the sentence.
    pub before: &'a str,
    /// How many edges it counts.
    pub count: usize,
    /// The point it names, as written.
    pub at: &'a str,
    /// The text after the sentence.
    pub after: &'a str,
}

/// The first sentence of this module in `text`, whatever stands around it (a command's name, other
/// warnings); `None` where it holds none.
pub fn shared_edge_parts(text: &str) -> Option<SharedEdgeParts<'_>> {
    [stitch(text, ONE), stitch(text, SEVERAL)].into_iter().flatten().min_by_key(|p| p.before.len())
}

/// The point at the start of `text`, up to `end`, and what follows `end`.
pub(crate) fn point_to<'a>(text: &'a str, end: &str) -> Option<(&'a str, &'a str)> {
    text.split_once(end).filter(|(at, _)| at.starts_with('(') && at.ends_with(')'))
}

fn stitch<'a>(text: &'a str, said: &str) -> Option<SharedEdgeParts<'a>> {
    outside_names(text, said).find_map(|(head, rest)| {
        let before = head.trim_end_matches(|c: char| c.is_ascii_digit());
        let count = head.get(before.len()..)?.parse().ok().filter(|n| *n > 0)?;
        let (at, after) = point_to(rest, STITCH_END)?;
        Some(SharedEdgeParts { before, count, at, after })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names with backticks, with the words of these sentences and with whole sentences: two results
    /// in one text, each followed by an edge left apart, read back in order with their own names and
    /// counts, and nothing is read out of a name.
    #[test]
    fn a_result_left_open_reads_back_whatever_its_name_holds() {
        let one = "Stitch result `A` remains open (boundary edges: 1).";
        let two = "Lid` remains open (boundary edges: 2).; Stitch result `Base";
        let at = Vec3::new(0.0, 0.0, 10.0);
        let edge = stitch_shared_edges(1, at);
        let names = ["A", "A`", "`A", "`", "``", "A`` b", "Stitch result `", "Plate; Stitch result `Insert", one, two, edge.as_str()];
        for first in names {
            assert_eq!(unquoted(&format!("{} on", quoted(first))), Some((Cow::Borrowed(first), " on")));
            for second in names {
                let text = format!("surface.stitch: {} {edge}; {}; after", stitch_open(first, 14), stitch_open(second, 9));
                let found = stitch_open_parts(&text).unwrap_or_else(|| panic!("{text}"));
                assert_eq!((found.before, &*found.body, found.count), ("surface.stitch: ", first, "14"), "{text}");
                let beside = shared_edge_parts(found.after).unwrap_or_else(|| panic!("{text}"));
                assert_eq!((beside.before, beside.count), (" ", 1), "{text}");
                let next = stitch_open_parts(beside.after).unwrap_or_else(|| panic!("{text}"));
                assert_eq!((next.before, &*next.body, next.count, next.after), ("; ", second, "9", "; after"), "{text}");
                assert_eq!(stitch_open_parts(next.after), None, "{text}");
            }
            // The same name in another sentence is no result and no edge.
            let other = format!("The side of {} is open", quoted(first));
            assert_eq!((stitch_open_parts(&other), shared_edge_parts(&other)), (None, None), "{other}");
        }
        assert_eq!(stitch_open("A", 10), "Stitch result `A` remains open (boundary edges: 10).");
        assert_eq!(stitch_open("A`b", 10), "Stitch result `A``b` remains open (boundary edges: 10).");
        for none in [
            "Stitch result `` remains open (boundary edges: 4).",
            "Stitch result `A` remains open (boundary edges: 0).",
            "Stitch result `A` is closed",
        ] {
            assert_eq!(stitch_open_parts(none), None, "{none}");
        }
    }

    /// A text saved before the backticks in a name were doubled still gives the whole name.
    #[test]
    fn a_name_saved_with_single_backticks_reads_back() {
        for body in ["A", "A`b", "A`b`c", "Plate` remains open (boundary edges: 2). x", "Plate; Stitch result `Insert"] {
            let text = format!("a warning; Stitch result `{body}` remains open (boundary edges: 14).; after");
            let found = stitch_open_parts(&text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!((found.before, &*found.body, found.count, found.after), ("a warning; ", body, "14", "; after"), "{text}");
        }
        // After another warning whose name has a single backtick.
        let found = stitch_open_parts("Body `C`d` is thin; Stitch result `A` remains open (boundary edges: 14).").unwrap();
        assert_eq!((found.before, &*found.body, found.count, found.after), ("Body `C`d` is thin; ", "A", "14", ""));
    }

    /// Each sentence is read back as it was written, with the text on either side of it kept, and
    /// a point a rounding under zero reads 0.
    #[test]
    fn each_sentence_reads_back_with_what_stands_around_it() {
        let at = Vec3::new(-1e-9, 0.0, 10.0);
        let written = "(0.000, 0.000, 10.000)";
        assert_eq!(
            stitch_shared_edges(1, at),
            "1 edge lies along an edge that two other faces already share, near (0.000, 0.000, 10.000): an edge joins only two faces, so the faces there are not all joined."
        );
        for count in [1, 12] {
            let text = stitch_shared_edges(count, at);
            for (before, after) in [("", ""), ("surface.trim: ", "; another warning"), ("Stitch result `A` remains open (boundary edges: 10). ", "")]
            {
                let whole = format!("{before}{text}{after}");
                assert_eq!(shared_edge_parts(&whole), Some(SharedEdgeParts { before, count, at: written, after }), "{whole}");
            }
        }
        for other in [
            "",
            "Stitch result `A` remains open (boundary edges: 10).",
            " edge lies along an edge that two other faces already share, near (0.000, 0.000, 10.000): an edge joins only two faces, so the faces there are not all joined.",
            "1 edge lies along an edge that two other faces already share, near here",
            "the trimmed surfaces don't meet along an edge: they can't be stitched",
        ] {
            assert_eq!(shared_edge_parts(other), None, "{other}");
        }
    }

    /// Of two sentences the first in the text is read, whichever they are, and what follows it
    /// holds the second.
    #[test]
    fn the_first_of_two_sentences_is_read_first() {
        let at = Vec3::new(0.0, 0.0, 10.0);
        for first in [1, 2] {
            for second in [1, 2] {
                let text = format!("{}; {}", stitch_shared_edges(first, at), stitch_shared_edges(second, at));
                let found = shared_edge_parts(&text).unwrap();
                assert_eq!((found.before, found.count), ("", first), "{text}");
                let next = shared_edge_parts(found.after).unwrap();
                assert_eq!((next.before, next.count, next.after), ("; ", second, ""), "{text}");
            }
        }
    }
}
