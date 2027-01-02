//! An outline that is in a sketch twice, a few thousandths of a millimetre apart (#38512). SVG and
//! DXF files hold such pairs: one for the fill and one for the line, split at other points and
//! rounded. The two cross each other hundreds of times at next to no angle, so the search for
//! areas ends in the crumbs between them. Here the curves of the second drawing are found, for a
//! search without them.

use crate::Sketch;
use crate::profiles::{APART, ENDPOINT_JOIN_TOL, NODE_TOL};
use crate::union_find::{find, union};
use cad_geom::runs_along::{boxes_that_meet, runs_along, share_a_stretch, sides_beside, stays_near};
use cad_values::{Seg2, Vec2};
use solidcraft_geom::Aabb2;
use solidcraft_geom::prelude::*;

/// Pairs of pieces compared by their boxes before giving up.
const PAIR_BUDGET: usize = 20_000_000;
/// Pairs of pieces whose boxes meet, kept before giving up.
const NEAR_BUDGET: usize = 1_000_000;

/// Ends no further from each other than this are at one point, but for rounding.
const SAME_POINT: f64 = 1e-9;

/// One segment of a curve.
struct Piece {
    seg: Seg2,
    bounds: Aabb2,
    /// The pieces of other curves whose boxes meet this one's: (place of the curve in the list,
    /// place of the piece in the curve).
    near: Vec<(usize, usize)>,
}

struct Drawn {
    curve: usize,
    pieces: Vec<Piece>,
    ends: Vec<Vec2>,
    /// The places in the list of the curves with a piece near one of this curve's.
    near: Vec<usize>,
    kept: bool,
}

impl Drawn {
    fn new(sk: &Sketch, curve: usize) -> Drawn {
        let segs = sk.exact_segs(curve).unwrap_or_else(|| sk.segs(curve));
        let ends = match (segs.first(), segs.last()) {
            (Some(a), Some(b)) => vec![a.start(), b.end()],
            _ => Vec::new(),
        };
        let pieces = segs.into_iter().map(|seg| Piece { bounds: seg.bounds(), seg, near: Vec::new() }).collect();
        Drawn { curve, pieces, ends, near: Vec::new(), kept: true }
    }

    fn passes(&self, p: Vec2, tol: f64) -> bool {
        self.pieces.iter().any(|s| s.bounds.inflated(tol).contains(p) && s.seg.distance_to(p) <= tol)
    }

    fn free_form(&self) -> bool {
        self.pieces.iter().any(|s| !matches!(s.seg, Seg2::Line { .. } | Seg2::Arc { .. }))
    }
}

/// Which curves [`Drawings::once`] may leave out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeaveOut {
    /// Curves that together cross the ones that stay. A curve that keeps to one side of its
    /// neighbour may be a thin layer somebody drew.
    Crossing,
    /// Those on one side too.
    Any,
}

/// The curves of an island, and which of them are drawn a second time.
pub(crate) struct Drawings {
    drawn: Vec<Drawn>,
    /// The curves drawn a second time, in groups that end at each other, and whether each group
    /// crosses the curves that stay.
    again: Vec<(Vec<usize>, bool)>,
}

impl Drawings {
    /// Finds the curves that run along the others within [`APART`]. Lines and arcs without a
    /// free-form curve among them are cut exactly where they cross, so their areas are mostly
    /// found with both drawings. They count only when `straight` (an area can be lost with both),
    /// or as an outline whose corners are too near the other's to be told apart
    /// ([`corners_at_the_others`]). `None` where nothing is drawn twice.
    pub(crate) fn new(sk: &Sketch, curves: &[usize], straight: bool) -> Option<Drawings> {
        let mut drawn: Vec<Drawn> = curves.iter().map(|&ci| Drawn::new(sk, ci)).collect();
        let finite = |d: &Drawn| d.pieces.iter().all(|s| s.bounds.min.is_finite() && s.bounds.max.is_finite());
        if drawn.len() < 2 || !drawn.iter().all(finite) {
            return None;
        }
        note_neighbours(&mut drawn)?;
        // Whole outlines first, the last drawn first: sides of both drawings, mixed, would end
        // next to each other and not at each other. Then single sides that share their ends with
        // the first.
        for outline in outlines(&drawn, |_| true).iter().rev() {
            keep(&mut drawn, outline, false);
            // A letter can have a side too short to run along anything by itself.
            let again = outline.iter().any(|&i| along_the_others(&drawn, i)) && outline.iter().all(|&i| beside_the_others(&drawn, i, stays_near));
            if !again {
                keep(&mut drawn, outline, true);
            }
        }
        for i in (0..drawn.len()).rev() {
            if drawn.get(i).is_some_and(|d| d.kept) && along_the_others(&drawn, i) {
                keep(&mut drawn, &[i], false);
            }
        }
        let free = |i: &usize| straight || drawn.get(*i).is_some_and(Drawn::free_form);
        let again: Vec<(Vec<usize>, bool)> = outlines(&drawn, |d| !d.kept)
            .into_iter()
            .filter(|group| group.iter().any(free) || corners_at_the_others(&drawn, group))
            .map(|group| {
                let crosses = crosses_the_others(&drawn, &group);
                (group, crosses)
            })
            .collect();
        (!again.is_empty()).then_some(Drawings { drawn, again })
    }

    /// The curves to search instead of all of them. Every curve that stays and ended at one left
    /// out still ends at another that stays. `None` where there is nothing to leave out, or
    /// nothing more than with [`LeaveOut::Crossing`].
    pub(crate) fn once(&mut self, leave_out: LeaveOut) -> Option<Vec<usize>> {
        self.leaving_out(leave_out, opens_a_corner)
    }

    /// As [`Drawings::once`], and the curves that stay and ended at one left out reach the first
    /// drawing ([`opens_beside_the_first`]).
    pub(crate) fn once_closed(&mut self, leave_out: LeaveOut) -> Option<Vec<usize>> {
        self.leaving_out(leave_out, |drawn, i| opens_a_corner(drawn, i) || opens_beside_the_first(drawn, i))
    }

    fn leaving_out(&mut self, leave_out: LeaveOut, opens: impl Fn(&[Drawn], usize) -> bool) -> Option<Vec<usize>> {
        if leave_out == LeaveOut::Any && self.again.iter().all(|(_, crosses)| *crosses) {
            return None;
        }
        let drawn = &mut self.drawn;
        drawn.iter_mut().for_each(|d| d.kept = true);
        for (group, _) in self.again.iter().filter(|(_, crosses)| *crosses || leave_out == LeaveOut::Any) {
            keep(drawn, group, false);
        }
        // A curve back in the list can leave others without the curve they ended at, so again
        // until nothing changes; each round but the last brings one back at least.
        let mut changed = true;
        while changed {
            changed = false;
            for i in 0..drawn.len() {
                if opens(drawn, i) {
                    keep(drawn, &[i], true);
                    changed = true;
                }
            }
        }
        let curves: Vec<usize> = drawn.iter().filter(|d| d.kept).map(|d| d.curve).collect();
        (curves.len() < drawn.len()).then_some(curves)
    }

    /// For each `wanted` curve that stays, the ones that the last [`Drawings::once`] or
    /// [`Drawings::once_closed`] left out and that run beside a stretch of it at least.
    pub(crate) fn beside(&self, wanted: impl Fn(usize) -> bool) -> std::collections::BTreeMap<usize, Vec<usize>> {
        let mut beside: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
        for d in self.drawn.iter().filter(|d| !d.kept) {
            for k in neighbours(&self.drawn, d).filter(|k| wanted(k.curve)) {
                if runs_beside(&self.drawn, d, k) {
                    beside.entry(k.curve).or_default().push(d.curve);
                }
            }
        }
        beside
    }
}

/// Whether the curves that stay lie on both sides of the ones of `group`, each seen the way it
/// was drawn.
fn crosses_the_others(drawn: &[Drawn], group: &[usize]) -> bool {
    let mut sides = (false, false);
    for d in group.iter().filter_map(|&i| drawn.get(i)) {
        for s in &d.pieces {
            let others: Vec<Seg2> = pieces_beside(drawn, s).map(|(_, o)| *o).collect();
            let (left, right) = sides_beside(&s.seg, &others, APART);
            sides = (sides.0 || left, sides.1 || right);
            if sides == (true, true) {
                return true;
            }
        }
    }
    false
}

/// Whether the curves of `group` make a closed outline with each corner within
/// [`ENDPOINT_JOIN_TOL`] of a corner that stays: the search takes such ends for one point, and
/// goes from one drawing over to the other there.
fn corners_at_the_others(drawn: &[Drawn], group: &[usize]) -> bool {
    let of_group = |i: usize| group.contains(&i);
    let ends_at = |d: &Drawn, p: Vec2, tol: f64| d.ends.iter().any(|q| q.dist(p) <= tol);
    group.iter().all(|&i| {
        let Some(d) = drawn.get(i) else { return false };
        d.ends.len() == 2
            && d.ends.iter().all(|&p| {
                d.near.iter().any(|&j| j != i && of_group(j) && drawn.get(j).is_some_and(|o| ends_at(o, p, SAME_POINT)))
                    && neighbours(drawn, d).any(|k| ends_at(k, p, ENDPOINT_JOIN_TOL + SAME_POINT))
            })
    })
}

fn keep(drawn: &mut [Drawn], which: &[usize], kept: bool) {
    for &i in which {
        if let Some(d) = drawn.get_mut(i) {
            d.kept = kept;
        }
    }
}

/// The `wanted` curves that end at each other, in groups, in the order of each group's last curve.
/// Each end meets only the nearest ones: two drawings no further apart than [`ENDPOINT_JOIN_TOL`]
/// would be one group otherwise, with no whole outline to leave out.
fn outlines(drawn: &[Drawn], wanted: impl Fn(&Drawn) -> bool) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..drawn.len()).collect();
    for (i, d) in drawn.iter().enumerate() {
        if !wanted(d) {
            continue;
        }
        for (k, p) in d.ends.iter().enumerate() {
            let away = |ends: &[Vec2]| ends.iter().map(|q| p.dist(*q)).fold(f64::INFINITY, f64::min);
            // A closed curve ends at itself.
            let own = d.ends.iter().enumerate().filter(|(m, _)| *m != k).map(|(_, q)| p.dist(*q)).fold(ENDPOINT_JOIN_TOL, f64::min);
            let others: Vec<(usize, f64)> =
                d.near.iter().filter(|j| **j != i).filter_map(|&j| drawn.get(j).filter(|o| wanted(o)).map(|o| (j, away(&o.ends)))).collect();
            let nearest = others.iter().map(|(_, a)| *a).fold(own, f64::min);
            for (j, _) in others.iter().filter(|(_, a)| *a <= nearest + SAME_POINT) {
                union(&mut group, i, *j);
            }
        }
    }
    let mut out: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, _) in drawn.iter().enumerate().filter(|(_, d)| wanted(d)) {
        out.entry(find(&mut group, i)).or_default().push(i);
    }
    let mut out: Vec<Vec<usize>> = out.into_values().collect();
    out.sort_by_key(|g| g.last().copied());
    out
}

/// Fills [`Piece::near`] and [`Drawn::near`]. `None` past [`PAIR_BUDGET`] or [`NEAR_BUDGET`].
fn note_neighbours(drawn: &mut [Drawn]) -> Option<()> {
    let (places, boxes): (Vec<(usize, usize)>, Vec<(usize, Aabb2)>) =
        drawn.iter().enumerate().flat_map(|(i, d)| d.pieces.iter().enumerate().map(move |(k, s)| ((i, k), (i, s.bounds.inflated(APART))))).unzip();
    for (a, b) in boxes_that_meet(&boxes, PAIR_BUDGET, NEAR_BUDGET)? {
        let (a, b) = (*places.get(a)?, *places.get(b)?);
        for (one, two) in [(a, b), (b, a)] {
            let d = drawn.get_mut(one.0)?;
            d.pieces.get_mut(one.1)?.near.push(two);
            d.near.push(two.0);
        }
    }
    for d in drawn {
        d.near.sort_unstable();
        d.near.dedup();
    }
    Some(())
}

/// The pieces near `piece` of the curves that stay, each with its curve.
fn pieces_beside<'a>(drawn: &'a [Drawn], piece: &'a Piece) -> impl Iterator<Item = (&'a Drawn, &'a Seg2)> {
    piece.near.iter().filter_map(|&(i, k)| {
        let d = drawn.get(i).filter(|d| d.kept)?;
        Some((d, &d.pieces.get(k)?.seg))
    })
}

fn neighbours<'a>(drawn: &'a [Drawn], d: &'a Drawn) -> impl Iterator<Item = &'a Drawn> + Clone {
    d.near.iter().filter_map(|&j| drawn.get(j)).filter(|o| o.kept)
}

fn along_the_others(drawn: &[Drawn], i: usize) -> bool {
    beside_the_others(drawn, i, runs_along)
}

/// Whether each piece of the curve at `i` lies along the curves that stay, as `lies` says.
fn beside_the_others(drawn: &[Drawn], i: usize, lies: impl Fn(&Seg2, &[Seg2], f64) -> bool) -> bool {
    let Some(d) = drawn.get(i) else { return false };
    !d.pieces.is_empty()
        && d.pieces.iter().all(|s| {
            let others: Vec<Seg2> = pieces_beside(drawn, s).map(|(_, o)| *o).collect();
            lies(&s.seg, &others, APART)
        })
}

/// Whether the curve at `i` is left out and one that stays ended there and now ends at nothing.
fn opens_a_corner(drawn: &[Drawn], i: usize) -> bool {
    let Some(d) = drawn.get(i).filter(|d| !d.kept) else { return false };
    d.ends.iter().any(|p| ended_at(drawn, d, *p).any(|(k, q)| !neighbours(drawn, k).any(|o| o.passes(q, NODE_TOL))))
}

/// Whether the curve at `i` is left out and the first drawing doesn't stand in for it where others
/// end: the ones that ended at one of its ends meet only each other now, a hair off the first
/// drawing, or one that ended at its middle stops there. The areas on its two sides can run together
/// through that gap, and one that stood on it is open (#42633). A shape that only touches the curve
/// looks the same.
fn opens_beside_the_first(drawn: &[Drawn], i: usize) -> bool {
    let Some(d) = drawn.get(i).filter(|d| !d.kept) else { return false };
    let mut corners: Vec<Vec<(&Drawn, Vec2)>> = d.ends.iter().map(|p| ended_at(drawn, d, *p).collect()).collect();
    let at_the_middle = |q: Vec2| d.passes(q, NODE_TOL) && d.ends.iter().all(|p| p.dist(q) > ENDPOINT_JOIN_TOL);
    corners.extend(neighbours(drawn, d).flat_map(|k| k.ends.iter().filter(|q| at_the_middle(**q)).map(move |q| vec![(k, *q)])));
    corners.retain(|at| !at.is_empty());
    if corners.is_empty() {
        return false;
    }
    let first: Vec<&Drawn> = neighbours(drawn, d).filter(|k| runs_beside(drawn, d, k)).collect();
    // The search takes ends for one point further apart where both are ends of lines or arcs.
    let reaches = |k: &Drawn, q: Vec2, o: &Drawn| {
        std::ptr::eq(k, o) || o.passes(q, NODE_TOL) || !k.free_form() && !o.free_form() && o.ends.iter().any(|e| e.dist(q) <= ENDPOINT_JOIN_TOL)
    };
    // A side too short to run beside anything has no other drawing here.
    !first.is_empty() && corners.iter().any(|at| !at.iter().any(|(k, q)| first.iter().any(|o| reaches(k, *q, o))))
}

/// The curves that stay and end at `p`, an end of `d`, each with its end there. A closed curve ends
/// at itself.
fn ended_at<'a>(drawn: &'a [Drawn], d: &'a Drawn, p: Vec2) -> impl Iterator<Item = (&'a Drawn, Vec2)> {
    let closed = |k: &Drawn| matches!(k.ends.as_slice(), [a, b] if a.dist(*b) <= NODE_TOL);
    neighbours(drawn, d)
        .filter(move |k| !closed(k))
        .flat_map(move |k| k.ends.iter().copied().filter(move |q| q.dist(p) <= ENDPOINT_JOIN_TOL).map(move |q| (k, q)))
}

/// Whether `k`, which stays, runs beside a stretch of `d` at least.
fn runs_beside(drawn: &[Drawn], d: &Drawn, k: &Drawn) -> bool {
    d.pieces.iter().any(|s| pieces_beside(drawn, s).any(|(c, o)| std::ptr::eq(c, k) && share_a_stretch(&s.seg, o, APART)))
}
