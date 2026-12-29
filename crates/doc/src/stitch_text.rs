//! What Stitch, and a Trim that stitches, say of the faces left apart where an edge already joins
//! two others, and the same read back from a feature's stored text for the interface's translations.

#[cfg(test)]
use solidcraft_values::Vec3;

const ONE: &str = " edge lies along an edge that two other faces already share, near ";
const SEVERAL: &str = " edges each lie along an edge that two other faces already share, the first near ";
const STITCH_END: &str = ": an edge joins only two faces, so the faces there are not all joined.";

/// The sentence for `count` edges (one at least) that lie along an edge two other faces
/// share, `at` a point on the first. A Stitch's follows the one that says the result is open.
///
/// Only the tests of the reading write it: here a Stitch joins every sheet that meets on an edge
/// (decision 116, scx PF6623), so nothing is left apart for this reason. A design saved by SolidCraft main
/// may still hold the sentence, so it is read.
#[cfg(test)]
fn stitch_shared_edges(count: usize, at: Vec3) -> String {
    let said = if count == 1 { ONE } else { SEVERAL };
    format!("{count}{said}{}{STITCH_END}", point(at))
}

/// A point to a micrometre, never `-0.000`.
#[cfg(test)]
fn point(p: Vec3) -> String {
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
fn point_to<'a>(text: &'a str, end: &str) -> Option<(&'a str, &'a str)> {
    text.split_once(end).filter(|(at, _)| at.starts_with('(') && at.ends_with(')'))
}

fn stitch<'a>(text: &'a str, said: &str) -> Option<SharedEdgeParts<'a>> {
    let (head, rest) = text.split_once(said)?;
    let before = head.trim_end_matches(|c: char| c.is_ascii_digit());
    let count = head.get(before.len()..)?.parse().ok().filter(|n| *n > 0)?;
    let (at, after) = point_to(rest, STITCH_END)?;
    Some(SharedEdgeParts { before, count, at, after })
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
