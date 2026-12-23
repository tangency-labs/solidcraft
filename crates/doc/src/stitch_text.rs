//! What Stitch and a Trim that stitches say of a face left apart where an edge already joins two
//! others, and the same read back from a feature's stored text for the interface's translations.

use cad_values::Vec3;

const ONE: &str = " edge lies along an edge that two other faces already share, near ";
const SEVERAL: &str = " edges each lie along an edge that two other faces already share, the first near ";
const STITCH_END: &str = ": an edge joins only two faces, so the faces there are not all joined.";
const TRIM: &str = "the trimmed surfaces meet along an edge that already joins two faces, near ";
const TRIM_END: &str =
    ": an edge joins only two, so they can't be stitched here. Turn stitch off in this Trim, then use Stitch on all the surfaces at the end";

/// A Stitch's sentence for `count` edges (one at least) that lie along an edge two other faces
/// share, `at` a point on the first. It follows the one that says the result is open.
pub(crate) fn stitch_shared_edges(count: usize, at: Vec3) -> String {
    let said = if count == 1 { ONE } else { SEVERAL };
    format!("{count}{said}{}{STITCH_END}", point(at))
}

/// Why a Trim can't stitch its surfaces where they meet along an edge that already joins two
/// faces, `at` a point on it, and what builds instead.
pub(crate) fn trim_shared_edge(at: Vec3) -> String {
    format!("{TRIM}{}{TRIM_END}", point(at))
}

/// A point to a micrometre, never `-0.000`.
fn point(p: Vec3) -> String {
    let r = |v: f64| (v * 1000.0).round() / 1000.0 + 0.0;
    format!("({:.3}, {:.3}, {:.3})", r(p.x), r(p.y), r(p.z))
}

/// Which sentence a text holds ([`shared_edge_parts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedEdgeText {
    /// A Stitch's, with its number of edges.
    Stitch(usize),
    /// A Trim's refusal.
    Trim,
}

/// A sentence of this module found in a text ([`shared_edge_parts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedEdgeParts<'a> {
    /// The text before the sentence.
    pub before: &'a str,
    pub said: SharedEdgeText,
    /// The point it names, as written.
    pub at: &'a str,
    /// The text after the sentence.
    pub after: &'a str,
}

/// The first sentence of this module in `text`, whatever stands around it (a command's name, other
/// warnings); `None` where it holds none.
pub fn shared_edge_parts(text: &str) -> Option<SharedEdgeParts<'_>> {
    [trim(text), stitch(text, ONE), stitch(text, SEVERAL)].into_iter().flatten().min_by_key(|p| p.before.len())
}

/// The point at the start of `text`, up to `end`, and what follows `end`.
fn point_to<'a>(text: &'a str, end: &str) -> Option<(&'a str, &'a str)> {
    text.split_once(end).filter(|(at, _)| at.starts_with('(') && at.ends_with(')'))
}

fn trim(text: &str) -> Option<SharedEdgeParts<'_>> {
    let (before, rest) = text.split_once(TRIM)?;
    let (at, after) = point_to(rest, TRIM_END)?;
    Some(SharedEdgeParts { before, said: SharedEdgeText::Trim, at, after })
}

fn stitch<'a>(text: &'a str, said: &str) -> Option<SharedEdgeParts<'a>> {
    let (head, rest) = text.split_once(said)?;
    let before = head.trim_end_matches(|c: char| c.is_ascii_digit());
    let count = head.get(before.len()..)?.parse().ok().filter(|n| *n > 0)?;
    let (at, after) = point_to(rest, STITCH_END)?;
    Some(SharedEdgeParts { before, said: SharedEdgeText::Stitch(count), at, after })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        for (text, said) in [
            (stitch_shared_edges(1, at), SharedEdgeText::Stitch(1)),
            (stitch_shared_edges(12, at), SharedEdgeText::Stitch(12)),
            (trim_shared_edge(at), SharedEdgeText::Trim),
        ] {
            for (before, after) in [("", ""), ("surface.trim: ", "; another warning"), ("Stitch result `A` remains open (boundary edges: 10). ", "")]
            {
                let whole = format!("{before}{text}{after}");
                assert_eq!(shared_edge_parts(&whole), Some(SharedEdgeParts { before, said, at: written, after }), "{whole}");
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
        let all = [
            (stitch_shared_edges(1, at), SharedEdgeText::Stitch(1)),
            (stitch_shared_edges(2, at), SharedEdgeText::Stitch(2)),
            (trim_shared_edge(at), SharedEdgeText::Trim),
        ];
        for (first, said) in &all {
            for (second, then) in &all {
                let text = format!("{first}; {second}");
                let found = shared_edge_parts(&text).unwrap();
                assert_eq!((found.before, found.said), ("", *said), "{text}");
                let next = shared_edge_parts(found.after).unwrap();
                assert_eq!((next.before, next.said, next.after), ("; ", *then, ""), "{text}");
            }
        }
    }
}
