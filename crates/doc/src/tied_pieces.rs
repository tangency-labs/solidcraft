//! The order of pieces that their least face names do not tell apart (APP-155, decision 236).
//!
//! The bodies a feature makes at once, or splits one into, take its body names in the order of
//! their face names (`lineage::order_lumps`). Points of a star have the least of them in common,
//! and between those the kernel's own order used to decide, which another kernel does not share.
//! Here such pieces are told apart by all their faces' names; [`crate::Feature::tied_pieces`]
//! keeps the order they were given, so that neither an edit nor another kernel changes it.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use solidcraft_math::Vec3Geom as _;
use solidcraft_values::Vec3;

/// One of a feature's pieces as its record tells it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TiedPiece {
    /// The names of its faces as [`steady_name`] gives them, sorted.
    pub faces: Vec<String>,
    /// Its centre of mass, in the frame the feature builds in, where another piece has the same
    /// faces. A model saved before this record says none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
}

/// A face's name without what a kernel numbers its own way: the piece of a face (`#1`) and the
/// number of a face that has no other name (`F8:face:11` is `F8:face`), also inside the name of a
/// round between two of them. Two pieces that only such numbers tell apart have the same names.
pub(crate) fn steady_name(name: &str) -> String {
    const NUMBERED: &str = ":face:";
    let mut rest = crate::naming::strip_piece(name);
    let mut steady = String::with_capacity(rest.len());
    while let Some((before, after)) = rest.split_once(NUMBERED) {
        steady.push_str(before);
        let number = after.trim_start_matches(|c: char| c.is_ascii_digit());
        steady.push_str(if number.len() < after.len() { ":face" } else { NUMBERED });
        rest = number;
    }
    steady.push_str(rest);
    steady
}

/// A piece as it is built now.
pub(crate) struct Piece {
    pub faces: BTreeSet<String>,
    /// Its centre and how near another point is the same one.
    pub at: Option<(Vec3, f64)>,
}

/// The order of tied pieces: their places in the list given, and those of them that the record
/// has but does not tell apart.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Order {
    pub places: Vec<usize>,
    pub unclear: Vec<usize>,
}

/// Orders pieces that have the same key. By their faces' names, and where those are the same as
/// they come from the kernel; pieces that `record` knows come first, as it lists them.
///
/// A piece is one of the record's by the same faces, and where several have those by its place
/// too, each only where one piece and one entry fit. An edit gives a piece a face or takes one:
/// then the one piece that has all of the entry's faces, or no other than those, is it. Whatever
/// fits several is unclear, and nothing is chosen for it.
pub(crate) fn order(pieces: &[Piece], record: Option<&[TiedPiece]>) -> Order {
    let mut places: Vec<usize> = (0..pieces.len()).collect();
    places.sort_by(|&a, &b| pieces.get(a).map(|p| &p.faces).cmp(&pieces.get(b).map(|p| &p.faces)));
    let Some(record) = record else { return Order { places, unclear: Vec::new() } };
    let entries: Vec<BTreeSet<String>> = record.iter().map(|e| e.faces.iter().cloned().collect()).collect();
    let mut entry_of: Vec<Option<usize>> = vec![None; pieces.len()];
    let same = |p: &Piece, e: usize| entries.get(e) == Some(&p.faces);
    let alone = |p: &Piece, e: usize| {
        pieces.iter().filter(|q| q.faces == p.faces).count() == 1 && (0..entries.len()).filter(|&o| entries.get(o) == entries.get(e)).count() == 1
    };
    let near = |p: &Piece, e: usize| match (p.at, record.get(e).and_then(|e| e.at)) {
        (Some((c, reach)), Some([x, y, z])) => (c - Vec3::new(x, y, z)).length() <= reach,
        _ => false,
    };
    let within = |p: &Piece, e: usize| entries.get(e).is_some_and(|e| e.is_subset(&p.faces) || p.faces.is_subset(e));
    let rules: [&dyn Fn(&Piece, usize) -> bool; 3] = [&|p, e| same(p, e) && alone(p, e), &|p, e| same(p, e) && near(p, e), &within];
    for fits in rules {
        let free = |entry_of: &[Option<usize>], e: usize| !entry_of.contains(&Some(e));
        let was = entry_of.clone();
        for (i, p) in pieces.iter().enumerate().filter(|(i, _)| was.get(*i) == Some(&None)) {
            let mut fitting = (0..entries.len()).filter(|&e| free(&was, e) && fits(p, e));
            let (Some(e), None) = (fitting.next(), fitting.next()) else { continue };
            let others = pieces.iter().enumerate().any(|(j, q)| j != i && was.get(j) == Some(&None) && fits(q, e));
            if !others && let Some(slot) = entry_of.get_mut(i) {
                *slot = Some(e);
            }
        }
    }
    // A piece that fits no entry left is new; one that fits several, or shares one, is unclear.
    let left = |e: usize| !entry_of.contains(&Some(e));
    let least = |faces: &BTreeSet<String>| faces.first().cloned();
    let unclear = pieces
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            entry_of.get(*i) == Some(&None) && (0..entries.len()).any(|e| left(e) && entries.get(e).is_some_and(|e| least(e) == least(&p.faces)))
        })
        .map(|(i, _)| i)
        .collect();
    places.sort_by_key(|&i| entry_of.get(i).copied().flatten().unwrap_or(usize::MAX));
    Order { places, unclear }
}

/// What a feature's record says of `pieces`, in the order they are given: the faces of each, and
/// its place where another has the same.
pub(crate) fn record(pieces: &[Piece]) -> Vec<TiedPiece> {
    let twice = |p: &Piece| pieces.iter().filter(|q| q.faces == p.faces).count() > 1;
    let mark = |p: &Piece| TiedPiece { faces: p.faces.iter().cloned().collect(), at: p.at.filter(|_| twice(p)).map(|(c, _)| [c.x, c.y, c.z]) };
    pieces.iter().map(mark).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(faces: &[&str], x: f64) -> Piece {
        Piece { faces: faces.iter().map(ToString::to_string).collect(), at: Some((Vec3::new(x, 0.0, 0.0), 1e-6)) }
    }

    #[test]
    fn a_kernels_own_numbers_are_no_part_of_a_steady_name() {
        for (name, steady) in [
            ("F2:side:l1", "F2:side:l1"),
            ("F2:side#1", "F2:side"),
            ("F8:face:11", "F8:face"),
            ("F4:face:3@F6.1", "F4:face@F6.1"),
            ("F38:blend(F4:face:3@F6.2|F8:face:11)", "F38:blend(F4:face@F6.2|F8:face)"),
        ] {
            assert_eq!(steady_name(name), steady);
        }
    }

    /// The points of a star on line `a`, each with another second side: by all their faces' names,
    /// however the kernel lists them, and as the record lists them where there is one.
    #[test]
    fn pieces_with_one_least_name_go_by_all_their_names() {
        let (b, c, d) = (|| piece(&["a", "b"], 1.0), || piece(&["a", "c"], 2.0), || piece(&["a", "d"], 3.0));
        assert_eq!(order(&[d(), b(), c()], None).places, [1, 2, 0]);
        assert_eq!(order(&[b(), c(), d()], None).places, [0, 1, 2]);
        let saved = record(&[c(), d(), b()]);
        assert!(saved.iter().all(|p| p.at.is_none()), "{saved:?}");
        for now in [[b(), c(), d()], [d(), c(), b()]] {
            let got = order(&now, Some(&saved));
            let named: Vec<BTreeSet<String>> = got.places.iter().map(|i| now[*i].faces.clone()).collect();
            assert_eq!(named, [c().faces, d().faces, b().faces]);
            assert_eq!(got.unclear, [0_usize; 0]);
        }
    }

    /// An edit that gives one point a face more, or adds a piece, leaves the others their places.
    #[test]
    fn an_edited_piece_keeps_its_place() {
        let saved = record(&[piece(&["a", "c"], 2.0), piece(&["a", "d"], 3.0), piece(&["a", "b"], 1.0)]);
        let now = [piece(&["a", "b"], 1.0), piece(&["a", "aa", "d"], 3.0), piece(&["a", "c"], 2.0), piece(&["a", "e"], 9.0)];
        assert_eq!(order(&now, Some(&saved)), Order { places: vec![2, 1, 0, 3], unclear: vec![] });
    }

    /// Pieces with the same names throughout are known by their place alone, and only while each
    /// is where it was: otherwise they are said to be unclear.
    #[test]
    fn pieces_with_the_same_names_are_told_by_place_or_not_at_all() {
        let (p, q) = (|| piece(&["a", "b"], 1.0), || piece(&["a", "b"], 2.0));
        let saved = record(&[q(), p()]);
        assert!(saved.iter().all(|p| p.at.is_some()), "{saved:?}");
        assert_eq!(order(&[p(), q()], Some(&saved)), Order { places: vec![1, 0], unclear: vec![] });
        assert_eq!(order(&[piece(&["a", "b"], 1.5), piece(&["a", "b"], 2.5)], Some(&saved)).unclear, [0, 1]);
        // As a release's saved model gives them, without a place.
        let nowhere: Vec<TiedPiece> = saved.into_iter().map(|p| TiedPiece { at: None, ..p }).collect();
        assert_eq!(order(&[p(), q()], Some(&nowhere)).unclear, [0, 1]);
    }
}
