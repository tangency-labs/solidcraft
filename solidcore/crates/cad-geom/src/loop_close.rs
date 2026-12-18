//! Open chains of segments closed along the boundary loops of a planar region: the plain 2D maths
//! of a cut whose outline runs out through the edge of the material (a notch from the edge, a slot
//! from a hole). The cut's walls give pieces of its outline that start and end on the region's
//! boundary; [`close_chains`] puts each end onto the boundary, and joins each chain to the next
//! one's start by the boundary between them, so that every chain ends up in a closed loop.
//!
//! | Function | What it gives |
//! |---|---|
//! | [`close_chains`] | the closed loops of some open chains, and where their ends landed on the boundary |
//!
//! The boundary is walked in one direction: an outer loop anticlockwise, a hole clockwise, which
//! is the way that keeps the material on the left. A chain has the cut's hole on its left, so
//! it runs the same way round its hole as the boundary runs round its material: the loop it closes
//! is the hole's, anticlockwise. A chain closed the other way would be closed round the material,
//! and holds none of its probe points ([`OpenChain::probe`]): that is how it is caught.

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::profile::{Loop2Geom as _, Seg2Geom as _};
use crate::vec_geom::Vec2Geom as _;

/// How near a parameter of a segment must come to 0 or 1 to be its end, and how short a piece of
/// one is no piece: rounding only.
const FLUSH: f64 = 1e-12;

/// An open chain of segments to close along a region's boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenChain {
    /// The segments, each starting where the one before ends, in the chain's own direction: the
    /// hole on its left, as an anticlockwise loop has it.
    pub segs: Vec<Seg2>,
    /// A point of the hole beside the chain, which the loop closing the chain must hold.
    pub probe: Vec2,
}

/// Why [`close_chains`] refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainsRefused {
    /// A chain with no segment, or a region with no boundary to close along.
    NothingToClose,
    /// A chain's end is further than the largest snap from every boundary loop.
    EndTooFar,
    /// A boundary loop holds an odd number of chain ends: a chain runs from one loop to another,
    /// or an end has no partner.
    EndsUnpaired,
    /// Walking the boundary on from a chain's end reaches the end of another chain before the
    /// start of one.
    EndFollowsEnd,
    /// Closing the chains comes back to a chain already closed, or leaves one with nothing to
    /// follow it.
    NoLoop,
    /// A closed loop does not hold its chain's probe point: it was closed round the material
    /// instead of the hole.
    ProbeOutside,
}

impl std::fmt::Display for ChainsRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NothingToClose => "no chain or no boundary to close it along",
            Self::EndTooFar => "a chain's end is too far from the boundary",
            Self::EndsUnpaired => "a boundary loop holds an odd number of chain ends",
            Self::EndFollowsEnd => "a chain's end is followed by an end, not a start",
            Self::NoLoop => "the chains do not close into loops",
            Self::ProbeOutside => "a chain was closed round the material",
        })
    }
}

impl std::error::Error for ChainsRefused {}

/// The chains closed: the loops, and the ends of each chain on the boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct ClosedChains {
    /// The closed loops, anticlockwise: each starts at the first not yet used chain, then goes
    /// along the boundary to the start of the next chain, and so on round to the first again.
    pub loops: Vec<Loop2>,
    /// For each chain, in the order given: where its start and its end lie on the boundary.
    pub ends: Vec<[Vec2; 2]>,
}

/// Where a chain end meets the boundary: the loop, the segment and the parameter on it (a
/// parameter of 1 is the start of the next segment), and the point.
#[derive(Clone, Copy)]
struct Foot {
    lp: usize,
    seg: usize,
    t: f64,
    at: Vec2,
}

/// A chain's end on a boundary loop.
#[derive(Clone, Copy)]
struct Hit {
    pos: (usize, f64),
    is_start: bool,
    chain: usize,
}

/// The boundary loops of `outline` in the way that keeps the material on the left: each outer
/// loop anticlockwise, then its holes clockwise.
fn boundary_loops(outline: &[Region2]) -> Vec<Vec<Seg2>> {
    let mut out = Vec::new();
    for region in outline {
        out.push(region.outer.ccw().segs);
        for hole in &region.holes {
            out.push(hole.ccw().reversed().segs);
        }
    }
    out
}

/// The part of `seg` from parameter `t0` to `t1`, none when that is no length.
fn trim_seg(seg: &Seg2, t0: f64, t1: f64) -> Option<Seg2> {
    if t1 - t0 <= FLUSH || (t1 - t0).is_nan() {
        return None;
    }
    let out = seg.part(t0, t1);
    (out.length() > FLUSH).then_some(out)
}

/// The nearest point of the boundary loops to `pt`, none further than `max_snap`.
fn project(loops: &[Vec<Seg2>], pt: Vec2, max_snap: f64) -> Result<Foot, ChainsRefused> {
    let mut best: Option<(f64, Foot)> = None;
    for (lp, segs) in loops.iter().enumerate() {
        for (seg, s) in segs.iter().enumerate() {
            let t = s.closest_param(pt).clamp(0.0, 1.0);
            let at = s.point_at(t);
            let d = at.dist(pt);
            if best.as_ref().is_none_or(|(b, _)| d < *b) {
                best = Some((d, Foot { lp, seg, t, at }));
            }
        }
    }
    let (d, foot) = best.ok_or(ChainsRefused::NothingToClose)?;
    if d.is_nan() || d > max_snap {
        return Err(ChainsRefused::EndTooFar);
    }
    // The end of a segment is the start of the next one.
    let n = loops.get(foot.lp).map_or(1, Vec::len).max(1);
    let (seg, t) = if foot.t >= 1.0 - FLUSH {
        ((foot.seg + 1) % n, 0.0)
    } else if foot.t <= FLUSH {
        (foot.seg, 0.0)
    } else {
        (foot.seg, foot.t)
    };
    Ok(Foot { seg, t, ..foot })
}

/// Move the start (`start`) or the end of `segs` onto `proj`: a line's end is moved, any other
/// segment keeps its own and gets a line to `proj`.
fn snap_chain_end(segs: &mut Vec<Seg2>, proj: Vec2, start: bool) {
    let cur = if start {
        segs.first().map(Seg2::start)
    } else {
        segs.last().map(Seg2::end)
    };
    let Some(cur) = cur else { return };
    if cur.dist(proj) <= FLUSH {
        return;
    }
    if start {
        if let Some(Seg2::Line { a, .. }) = segs.first_mut() {
            *a = proj;
        } else {
            segs.insert(0, Seg2::Line { a: proj, b: cur });
        }
    } else if let Some(Seg2::Line { b, .. }) = segs.last_mut() {
        *b = proj;
    } else {
        segs.push(Seg2::Line { a: cur, b: proj });
    }
}

/// The pieces of the directed loop `loop_segs` walking forward from `(si, t0)` to `(ei, t1)`
/// (a segment and a parameter on it); all the way round when `(ei, t1)` is not ahead of
/// `(si, t0)` on its own segment.
fn boundary_arc(loop_segs: &[Seg2], (si, t0): (usize, f64), (ei, t1): (usize, f64)) -> Vec<Seg2> {
    let n = loop_segs.len();
    if n == 0 || (si == ei && (t1 - t0).abs() <= FLUSH) {
        return Vec::new();
    }
    if si == ei && t1 > t0 {
        return loop_segs
            .get(si)
            .and_then(|s| trim_seg(s, t0, t1))
            .into_iter()
            .collect();
    }
    let mut out: Vec<Seg2> = loop_segs
        .get(si)
        .and_then(|s| trim_seg(s, t0, 1.0))
        .into_iter()
        .collect();
    for k in 1..n {
        let idx = (si + k) % n;
        if idx == ei {
            break;
        }
        out.extend(loop_segs.get(idx).copied());
    }
    out.extend(loop_segs.get(ei).and_then(|s| trim_seg(s, 0.0, t1)));
    out
}

/// Close `chains` along the boundary loops of `outline` (a region's outer loops and their holes).
///
/// Each chain's start and end is put onto the nearest boundary loop, no further than `max_snap`
/// from it (the chain's own end is moved there: a line's end is moved, another kind of segment
/// gets a line on). Each loop's chain ends, in the order the loop runs, must alternate an end and
/// the start of the next chain: from each end the boundary is followed forward (an outer loop
/// anticlockwise, a hole clockwise) to that start, and the chains and the stretches of boundary
/// between them make the closed loops. Each loop must hold the probe point ([`OpenChain::probe`])
/// of each of its chains, else it was closed round the material instead of the hole.
///
/// # Errors
/// [`ChainsRefused`]: a chain with no segment or an outline with no loop, an end too far from
/// the boundary, an odd number of ends on a loop (a chain between two loops, say), an end
/// followed by an end, or a closed loop that does not hold its probe point.
pub fn close_chains(
    chains: &[OpenChain],
    outline: &[Region2],
    max_snap: f64,
) -> Result<ClosedChains, ChainsRefused> {
    let loops = boundary_loops(outline);
    let mut snapped: Vec<Vec<Seg2>> = chains.iter().map(|c| c.segs.clone()).collect();
    let mut ends: Vec<[Vec2; 2]> = Vec::with_capacity(chains.len());
    let mut per_loop: Vec<Vec<Hit>> = vec![Vec::new(); loops.len()];
    for (chain, segs) in snapped.iter_mut().enumerate() {
        let (Some(p0), Some(p1)) = (segs.first().map(Seg2::start), segs.last().map(Seg2::end))
        else {
            return Err(ChainsRefused::NothingToClose);
        };
        let (f0, f1) = (
            project(&loops, p0, max_snap)?,
            project(&loops, p1, max_snap)?,
        );
        snap_chain_end(segs, f0.at, true);
        snap_chain_end(segs, f1.at, false);
        ends.push([f0.at, f1.at]);
        for (foot, is_start) in [(f0, true), (f1, false)] {
            per_loop
                .get_mut(foot.lp)
                .ok_or(ChainsRefused::NothingToClose)?
                .push(Hit {
                    pos: (foot.seg, foot.t),
                    is_start,
                    chain,
                });
        }
    }

    for hits in &mut per_loop {
        if !hits.len().is_multiple_of(2) {
            return Err(ChainsRefused::EndsUnpaired);
        }
        hits.sort_by(|a, b| {
            a.pos
                .0
                .cmp(&b.pos.0)
                .then_with(|| a.pos.1.total_cmp(&b.pos.1))
                .then_with(|| a.is_start.cmp(&b.is_start))
        });
    }

    // After each chain: the chain that follows it along the boundary, and the boundary between.
    let mut next_after: Vec<Option<(usize, Vec<Seg2>)>> = vec![None; chains.len()];
    for (hits, loop_segs) in per_loop.iter().zip(&loops) {
        for (idx, hit) in hits.iter().enumerate() {
            if hit.is_start {
                continue;
            }
            let next = hits
                .get((idx + 1) % hits.len())
                .ok_or(ChainsRefused::NoLoop)?;
            if !next.is_start {
                return Err(ChainsRefused::EndFollowsEnd);
            }
            let arc = boundary_arc(loop_segs, hit.pos, next.pos);
            if let Some(slot) = next_after.get_mut(hit.chain) {
                *slot = Some((next.chain, arc));
            }
        }
    }

    let mut used = vec![false; chains.len()];
    let mut closed_loops = Vec::new();
    for first in 0..chains.len() {
        if used.get(first) != Some(&false) {
            continue;
        }
        let (mut segs, mut members, mut cur) = (Vec::new(), Vec::new(), first);
        loop {
            match used.get_mut(cur) {
                Some(u) if !*u => *u = true,
                _ => return Err(ChainsRefused::NoLoop),
            }
            members.push(cur);
            segs.extend(snapped.get(cur).into_iter().flatten().copied());
            let Some((next, arc)) = next_after.get(cur).and_then(Option::as_ref) else {
                return Err(ChainsRefused::NoLoop);
            };
            segs.extend(arc.iter().copied());
            cur = *next;
            if cur == first {
                break;
            }
        }
        let closed = Loop2 { segs };
        let holds_probes = members
            .iter()
            .all(|&m| chains.get(m).is_some_and(|c| closed.contains(c.probe)));
        if !holds_probes {
            return Err(ChainsRefused::ProbeOutside);
        }
        closed_loops.push(closed);
    }
    Ok(ClosedChains {
        loops: closed_loops,
        ends,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// The lines through `points`, end to end.
    fn lines(points: &[(f64, f64)]) -> Vec<Seg2> {
        points
            .windows(2)
            .map(|w| match *w {
                [(ax, ay), (bx, by)] => Seg2::Line {
                    a: pt(ax, ay),
                    b: pt(bx, by),
                },
                _ => unreachable!("windows of two"),
            })
            .collect()
    }

    fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
        Loop2::polygon(&[pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)])
    }

    /// A 10 x 10 sheet, with a hole from (4, 4) to (6, 6) when `holed`.
    fn sheet(holed: bool) -> Vec<Region2> {
        let holes = if holed {
            vec![rectangle(4.0, 4.0, 6.0, 6.0)]
        } else {
            Vec::new()
        };
        vec![Region2 {
            outer: rectangle(0.0, 0.0, 10.0, 10.0),
            holes,
        }]
    }

    fn chain(points: &[(f64, f64)], probe: (f64, f64)) -> OpenChain {
        OpenChain {
            segs: lines(points),
            probe: pt(probe.0, probe.1),
        }
    }

    /// A notch 2 wide and 3 deep from the bottom edge, the chain running round it with the notch
    /// on its left: the boundary from its end at (4, 0) on to its start at (6, 0) closes it.
    fn notch() -> OpenChain {
        chain(
            &[(6.0, 0.0), (6.0, 3.0), (4.0, 3.0), (4.0, 0.0)],
            (5.0, 1.5),
        )
    }

    fn area(l: &Loop2) -> f64 {
        l.signed_area()
    }

    /// The chains' ends as given, to rounding.
    fn assert_ends(got: &[[Vec2; 2]], want: &[[(f64, f64); 2]]) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            for (p, (x, y)) in g.iter().zip(w) {
                assert!(p.dist(pt(*x, *y)) < 1e-9, "{p:?} is not ({x}, {y})");
            }
        }
    }

    /// One chain on the outer loop: the loop it closes is the notch, anticlockwise, 2 x 3, and its
    /// ends are the chain's own where they already lie on the boundary.
    #[test]
    fn a_chain_on_the_outer_loop_closes_along_it() {
        let closed = close_chains(&[notch()], &sheet(false), 1e-3).unwrap();
        assert_eq!(closed.loops.len(), 1);
        let notch_loop = &closed.loops[0];
        assert!(notch_loop.is_ccw());
        assert!(
            (area(notch_loop) - 6.0).abs() < 1e-9,
            "{}",
            area(notch_loop)
        );
        assert_eq!(notch_loop.segs.len(), 4);
        assert_ends(&closed.ends, &[[(6.0, 0.0), (4.0, 0.0)]]);
    }

    /// Ends 0.001 and 0.002 off the edge, within the largest snap, are moved onto it, and the
    /// loop is the same; a snap smaller than that refuses.
    #[test]
    fn ends_near_the_boundary_snap_onto_it_no_further_than_the_snap() {
        let near = chain(
            &[(6.0, 0.001), (6.0, 3.0), (4.0, 3.0), (4.0, 0.002)],
            (5.0, 1.5),
        );
        let closed = close_chains(std::slice::from_ref(&near), &sheet(false), 0.01).unwrap();
        assert_ends(&closed.ends, &[[(6.0, 0.0), (4.0, 0.0)]]);
        assert!((area(&closed.loops[0]) - 6.0).abs() < 1e-9);
        assert_eq!(
            close_chains(&[near], &sheet(false), 0.0015),
            Err(ChainsRefused::EndTooFar)
        );
    }

    /// A strip 4 wide cut across the whole sheet is two chains on the one loop: from the end of
    /// each the boundary runs to the start of the other, so they make one loop, 4 x 10. A probe
    /// of the second chain on the wrong side of it refuses the loop too.
    #[test]
    fn two_chains_on_one_loop_close_into_one_loop() {
        let left = chain(&[(3.0, 10.0), (3.0, 0.0)], (3.5, 5.0));
        let right = chain(&[(7.0, 0.0), (7.0, 10.0)], (6.5, 5.0));
        let closed = close_chains(&[left.clone(), right.clone()], &sheet(false), 1e-3).unwrap();
        assert_eq!(closed.loops.len(), 1);
        let strip = &closed.loops[0];
        assert!(strip.is_ccw());
        assert!((area(strip) - 40.0).abs() < 1e-9, "{}", area(strip));
        assert_eq!(strip.segs.len(), 4);
        let outside = OpenChain {
            probe: pt(8.5, 5.0),
            ..right
        };
        assert_eq!(
            close_chains(&[left, outside], &sheet(false), 1e-3),
            Err(ChainsRefused::ProbeOutside)
        );
    }

    /// Two notches from the same edge, each followed along the boundary by its own start, are two
    /// loops.
    #[test]
    fn two_notches_on_one_edge_close_separately() {
        let far = chain(
            &[(9.0, 0.0), (9.0, 1.0), (8.0, 1.0), (8.0, 0.0)],
            (8.5, 0.5),
        );
        let closed = close_chains(&[notch(), far], &sheet(false), 1e-3).unwrap();
        assert_eq!(closed.loops.len(), 2);
        let areas: Vec<f64> = closed.loops.iter().map(area).collect();
        assert!(
            (areas[0] - 6.0).abs() < 1e-9 && (areas[1] - 1.0).abs() < 1e-9,
            "{areas:?}"
        );
    }

    /// A slot from a hole of the region closes along the hole, which runs clockwise.
    #[test]
    fn a_chain_on_a_hole_closes_along_the_hole() {
        let slot = chain(
            &[(4.0, 5.5), (3.0, 5.5), (3.0, 4.5), (4.0, 4.5)],
            (3.5, 5.0),
        );
        let closed = close_chains(&[slot], &sheet(true), 1e-3).unwrap();
        assert_eq!(closed.loops.len(), 1);
        assert!(
            (area(&closed.loops[0]) - 1.0).abs() < 1e-9,
            "{}",
            area(&closed.loops[0])
        );
        assert_ends(&closed.ends, &[[(4.0, 5.5), (4.0, 4.5)]]);
    }

    /// A chain from the outer loop to the hole has one end on each: refused, an odd number on
    /// each.
    #[test]
    fn ends_on_two_different_loops_are_refused() {
        let across = chain(&[(2.0, 0.0), (2.0, 2.0), (4.0, 5.0)], (2.5, 1.0));
        assert_eq!(
            close_chains(&[across], &sheet(true), 1e-3),
            Err(ChainsRefused::EndsUnpaired)
        );
    }

    /// A probe outside the loop it closes refuses it: a point in the sheet away from the notch,
    /// and the same notch run the other way, which closes the boundary round the material.
    #[test]
    fn a_probe_outside_the_closed_loop_is_refused() {
        let away = OpenChain {
            probe: pt(5.0, 5.0),
            ..notch()
        };
        assert_eq!(
            close_chains(&[away], &sheet(false), 1e-3),
            Err(ChainsRefused::ProbeOutside)
        );
        let round_the_material = OpenChain {
            segs: lines(&[(4.0, 0.0), (4.0, 3.0), (6.0, 3.0), (6.0, 0.0)]),
            probe: pt(5.0, 1.5),
        };
        assert_eq!(
            close_chains(&[round_the_material], &sheet(false), 1e-3),
            Err(ChainsRefused::ProbeOutside)
        );
    }

    /// A chain with no segment, or a region with no boundary, has nothing to close along; two ends
    /// that follow each other along the boundary are refused.
    #[test]
    fn nothing_to_close_and_an_end_after_an_end_are_refused() {
        let empty = OpenChain {
            segs: Vec::new(),
            probe: pt(0.0, 0.0),
        };
        assert_eq!(
            close_chains(&[empty], &sheet(false), 1e-3),
            Err(ChainsRefused::NothingToClose)
        );
        assert_eq!(
            close_chains(&[notch()], &[], 1e-3),
            Err(ChainsRefused::NothingToClose)
        );
        // Two chains starting at one point and ending either side of it: along the boundary the
        // end of the second is followed by the end of the first.
        let a = chain(
            &[(2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 0.0)],
            (1.5, 0.5),
        );
        let b = chain(
            &[(2.0, 0.0), (2.0, 1.0), (3.0, 1.0), (3.0, 0.0)],
            (2.5, 0.5),
        );
        assert_eq!(
            close_chains(&[a, b], &sheet(false), 1e-3),
            Err(ChainsRefused::EndFollowsEnd)
        );
    }
}
