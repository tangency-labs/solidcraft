//! Open chains of segments closed along the boundary loops of a planar region: the plain 2D maths
//! of a cut whose outline runs out through the edge of the material (a notch from the edge, a slot
//! from a hole). The cut's walls give pieces of its outline that start and end on the region's
//! boundary; [`close_chains`] puts each end onto the boundary, and joins each chain to the next
//! one's start by the boundary between them, so that every chain ends up in a closed loop.
//!
//! | Function | What it gives |
//! |---|---|
//! | [`close_chains`] | the closed loops of some open chains, and where their ends landed on the boundary |
//! | [`without_runs_along`] | a chain less what its two ends run along the boundary |
//! | [`parted_by_runs`] | a chain parted where a stretch of it runs along the boundary, a probe point for each part |
//! | [`orient_open_chain`] | a chain turned to have the cut's hole on its left, and a point of the hole beside it |
//! | [`unhook_ends`] | a fitted chain whose first and last pieces don't start or end by running backwards |
//! | [`on_turn_near`] | a point of a roll's chart on the turn a chain is drawn on |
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

/// `at` in a chart whose `y` is an angle round an axis, on the turn that brings `y` within half a
/// turn of `around`.
#[must_use]
pub fn on_turn_near(at: Vec2, around: f64) -> Vec2 {
    use std::f64::consts::TAU;
    Vec2::new(at.x, at.y + ((around - at.y) / TAU).round() * TAU)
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

/// `segs`, an open chain, less what its two ends run along lines of the boundary of `outline`,
/// both within `tol` of one line: there the chain follows an edge the region already had (a cut's
/// wall that lies in one plane with an older cut's beside it is one face with it), and closed along
/// the boundary it would run out and back over it. A chain that runs along the boundary all the
/// way is left as it is.
#[must_use]
pub fn without_runs_along(segs: Vec<Seg2>, outline: &[Region2], tol: f64) -> Vec<Seg2> {
    let edges: Vec<[Vec2; 2]> = boundary_loops(outline)
        .into_iter()
        .flatten()
        .filter_map(|s| match s {
            Seg2::Line { a, b } => Some([a, b]),
            _ => None,
        })
        .collect();
    let from_start = |mut segs: Vec<Seg2>| {
        while let Some(&Seg2::Line { a, b }) = segs.first() {
            let length = a.dist(b);
            // How far along the chain's line, in mm, an edge that holds its start runs.
            let run = |[c, d]: &[Vec2; 2]| {
                let way = (b - a) * (1.0 / length);
                let ([c, d], off) = (
                    [*c - a, *d - a].map(|v| v.dot(way)),
                    [c, d].map(|p| way.cross(*p - a).abs()),
                );
                (off.iter().all(|o| *o <= tol) && c.min(d) <= tol).then_some(c.max(d))
            };
            let along = edges.iter().filter_map(run).fold(0.0, f64::max);
            if along <= tol {
                break;
            }
            if along < length - tol {
                if let Some(first) = segs.first_mut() {
                    *first = Seg2::Line {
                        a: a + (b - a) * (along / length),
                        b,
                    };
                }
            } else {
                segs.remove(0);
            }
        }
        segs
    };
    let turned = |segs: Vec<Seg2>| -> Vec<Seg2> { segs.iter().rev().map(Seg2::reversed).collect() };
    let left = turned(from_start(turned(from_start(segs.clone()))));
    if left.is_empty() { segs } else { left }
}

/// `chain`, turned to have the hole on its left ([`orient_open_chain`]), parted where a stretch
/// between its ends runs along a line of the boundary of `outline`, both within `tol` of one line.
/// There the region had an edge before the cut (the floor of an older notch, level with the cut's
/// wall and one face with it), and what lies beside it is open already: closed along the boundary
/// in one piece, the loop would run over that stretch and back, two areas joined by nothing.
///
/// A part's probe point lies left of the middle of its longest segment, by `step`, by a quarter of
/// that segment or half way to what else bounds the part there, whichever is least: a part can be
/// narrower than `step`. A chain with no such stretch, or that runs along the
/// boundary all the way, comes back as it is, with its own probe.
#[must_use]
pub fn parted_by_runs(
    chain: OpenChain,
    outline: &[Region2],
    tol: f64,
    step: f64,
) -> Vec<OpenChain> {
    let boundary: Vec<Seg2> = boundary_loops(outline).into_iter().flatten().collect();
    let edges: Vec<[Vec2; 2]> = boundary
        .iter()
        .filter_map(|s| match *s {
            Seg2::Line { a, b } => Some([a, b]),
            _ => None,
        })
        .collect();
    let mut parts: Vec<Vec<Seg2>> = Vec::new();
    let mut part: Vec<Seg2> = Vec::new();
    let mut parted = false;
    for seg in &chain.segs {
        let Seg2::Line { a, b } = *seg else {
            part.push(*seg);
            continue;
        };
        let length = a.dist(b);
        if length <= tol {
            part.push(*seg);
            continue;
        }
        let way = (b - a) * (1.0 / length);
        // The stretches of the segment, in mm from its start, that edges run along.
        let mut runs: Vec<[f64; 2]> = edges
            .iter()
            .filter(|e| e.iter().all(|p| way.cross(*p - a).abs() <= tol))
            .map(|[c, d]| [way.dot(*c - a), way.dot(*d - a)])
            .map(|[c, d]| [c.min(d).max(0.0), c.max(d).min(length)])
            .filter(|[from, to]| to - from > tol)
            .collect();
        if runs.is_empty() {
            part.push(*seg);
            continue;
        }
        parted = true;
        runs.sort_by(|p, q| p[0].total_cmp(&q[0]));
        let mut at = 0.0;
        for [from, to] in runs {
            if from - at > tol {
                part.push(Seg2::Line {
                    a: a + way * at,
                    b: a + way * from,
                });
            }
            parts.push(std::mem::take(&mut part));
            at = to.max(at);
        }
        if length - at > tol {
            part.push(Seg2::Line { a: a + way * at, b });
        }
    }
    parts.push(part);
    let parts: Option<Vec<OpenChain>> = parts
        .into_iter()
        .filter(|segs| !segs.is_empty())
        .map(|segs| {
            let longest = segs
                .iter()
                .max_by(|s, z| s.length().total_cmp(&z.length()))?;
            let middle = longest.point_at(0.5);
            let along = longest.point_at(0.501) - longest.point_at(0.499);
            let left = Vec2::new(-along.y, along.x) * (1.0 / along.len());
            let ahead = boundary
                .iter()
                .chain(segs.iter().filter(|s| !std::ptr::eq(*s, longest)))
                .map(|s| s.point_at(s.closest_param(middle).clamp(0.0, 1.0)))
                .filter(|p| left.dot(*p - middle) > tol)
                .map(|p| p.dist(middle))
                .fold(f64::INFINITY, f64::min);
            let probe = middle + left * step.min(longest.length() * 0.25).min(ahead * 0.5);
            (probe.x.is_finite() && probe.y.is_finite()).then_some(OpenChain { segs, probe })
        })
        .collect();
    match parts {
        Some(parts) if parted && !parts.is_empty() => parts,
        _ => vec![chain],
    }
}

/// Why [`orient_open_chain`] refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrientRefused {
    /// The chain has no segment.
    NoChain,
    /// No step moved a point of the walls far enough, or none ended clear of the chain and of its
    /// ends: there is no point of the hole to tell the side by.
    NoProbe,
    /// The probe point lies on the chain's own line: it tells no side.
    NoSide,
}

impl std::fmt::Display for OrientRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoChain => "the chain has no segment",
            Self::NoProbe => "no point of the hole lies clear of the chain",
            Self::NoSide => "the chain's side of the hole cannot be told",
        })
    }
}

impl std::error::Error for OrientRefused {}

/// Turn `segs`, an open chain, so that the hole lies on its left (as an anticlockwise loop has its
/// inside), and give a point of the hole beside it, the chain's probe point for [`close_chains`].
///
/// `steps` are points of the chain's walls and where a step of `step` along the wall's normal into
/// the hole puts them, both read in the chart the chain is drawn in: `[from, to]`. A step that
/// moved its point by no more than a thousandth of `step` is left out. Of the others the probe is
/// the `to` farthest clear of the chain and of its two ends, the first of equals, and it must be
/// clear of them by more than a thousandth of `step`. The side the probe lies on is read from the
/// chain's nearest segment: the turn from a short chord of it, round its closest point, to the
/// probe. The chain is reversed, segment order and each segment, when that turn is clockwise.
///
/// # Errors
/// [`OrientRefused`]: a chain with no segment, no step that gives a probe clear of the chain, or a
/// probe on the line of the chain's nearest chord.
pub fn orient_open_chain(
    segs: &mut Vec<Seg2>,
    steps: &[[Vec2; 2]],
    step: f64,
) -> Result<Vec2, OrientRefused> {
    let (Some(end0), Some(end1)) = (segs.first().map(Seg2::start), segs.last().map(Seg2::end))
    else {
        return Err(OrientRefused::NoChain);
    };
    let least = step * 1e-3;
    let mut best: Option<(f64, Vec2)> = None;
    for &[from, to] in steps {
        let moved = from.dist(to);
        if moved.is_nan() || moved <= least {
            continue;
        }
        let clear = segs
            .iter()
            .map(|s| s.point_at(s.closest_param(to).clamp(0.0, 1.0)).dist(to))
            .fold(f64::INFINITY, f64::min);
        let score = clear.min(end0.dist(to)).min(end1.dist(to));
        if best.is_none_or(|(m, _)| score > m) {
            best = Some((score, to));
        }
    }
    let Some((score, probe)) = best.filter(|(m, _)| *m > least) else {
        return Err(OrientRefused::NoProbe);
    };
    let nearest = segs
        .iter()
        .map(|s| (s, s.closest_param(probe).clamp(0.0, 1.0)))
        .min_by(|(s, t), (z, u)| {
            s.point_at(*t)
                .dist(probe)
                .total_cmp(&z.point_at(*u).dist(probe))
        });
    let Some((s, t)) = nearest else {
        return Err(OrientRefused::NoChain);
    };
    let turn = Loop2::polygon(&[
        s.point_at((t - 1e-3).max(0.0)),
        s.point_at((t + 1e-3).min(1.0)),
        probe,
    ])
    .signed_area();
    if turn.abs() <= score * 1e-12 {
        return Err(OrientRefused::NoSide);
    }
    if turn < 0.0 {
        *segs = segs.iter().rev().map(Seg2::reversed).collect();
    }
    Ok(probe)
}

/// Straightens the first and the last piece of `segs`, cubics fitted through points in order,
/// where one leaves its outer end backwards.
///
/// A spline that takes its points `a`, `b`, `c` as evenly spaced leaves `a` along `4 b - 3 a - c`.
/// Where `b` is less than a quarter of the way to `c`, that points away from `b`: the curve runs
/// past its end and doubles back. Such a piece is drawn again between the same two points. It
/// leaves `a` the way the parabola through `a`, `b` and `c` does, spaced by their distances, and
/// meets `b` the way the next piece leaves it, so that no corner is made there. Every other piece
/// is kept, and with it every point the chain was fitted through.
pub fn unhook_ends(segs: &mut [Seg2]) {
    if let [first, next, ..] = segs
        && let Some(s) = unhooked(first, next)
    {
        *first = s;
    }
    if let [.., before, last] = segs
        && let Some(s) = unhooked(&last.reversed(), &before.reversed())
    {
        *last = s.reversed();
    }
}

/// `first` drawn again without its hook ([`unhook_ends`]), with `next` the piece after it; none
/// where it has no hook.
fn unhooked(first: &Seg2, next: &Seg2) -> Option<Seg2> {
    let Seg2::Cubic {
        p0: a,
        p1: control,
        p3: b,
        ..
    } = *first
    else {
        return None;
    };
    if (control - a).dot(b - a) >= 0.0 {
        return None;
    }
    let c = next.end();
    let (near, far) = (a.dist(b), b.dist(c));
    let (to_b, to_c) = ((b - a).normalized()?, (c - b).normalized()?);
    let leave = (to_b * (2.0 * near + far) - to_c * near) * (1.0 / (near + far));
    let meet = next.start_tangent();
    // A chain that turns back at `b` has no hook of this kind to take out.
    if leave.dot(to_b) <= 0.0 || meet.dot(to_b) <= 0.0 {
        return None;
    }
    let third = near / 3.0;
    Some(Seg2::Cubic {
        p0: a,
        p1: a + leave * third,
        p2: b - meet * third,
        p3: b,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// An angle of 0.1 near 6.2 is the one a turn on, 0.1 + 2 pi; near 3 it stays.
    #[test]
    fn a_point_of_a_rolls_chart_comes_to_the_turn_near_another() {
        let near = on_turn_near(pt(5.0, 0.1), 6.2);
        assert_eq!(near.x, 5.0);
        assert!((near.y - (0.1 + std::f64::consts::TAU)).abs() < 1e-12);
        assert_eq!(on_turn_near(pt(5.0, 0.1), 3.0), pt(5.0, 0.1));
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

    /// The sheet cut off along y = 5, across its hole: one chain from the outer loop to the hole and
    /// one from the hole on to the outer loop. Together they close, round the hole's lower half and
    /// the sheet's lower edge: 10 x 5 less 2 x 1 of the hole. Either alone does not.
    #[test]
    fn chains_that_meet_a_hole_from_both_sides_close_round_it() {
        let left = chain(&[(4.0, 5.0), (0.0, 5.0)], (2.0, 4.9));
        let right = chain(&[(10.0, 5.0), (6.0, 5.0)], (8.0, 4.9));
        for alone in [&left, &right] {
            assert_eq!(
                close_chains(std::slice::from_ref(alone), &sheet(true), 1e-3),
                Err(ChainsRefused::EndsUnpaired)
            );
        }
        let closed = close_chains(&[left, right], &sheet(true), 1e-3).unwrap();
        assert_eq!(closed.loops.len(), 1);
        let below = &closed.loops[0];
        assert!((area(below) - 48.0).abs() < 1e-9, "{}", area(below));
        assert!(!below.contains(pt(5.0, 4.5)) && below.contains(pt(5.0, 3.5)));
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

    /// A chain round a cut from (3, 4) to (6, 6) beside a hole from (4, 4) to (6, 6) runs along the
    /// hole's edges to x = 6 at both ends: those runs come off, and what is left closes into the
    /// 1 x 2 beside the hole. A chain clear of the edges, and one along them all the way, stay.
    #[test]
    fn runs_along_the_boundary_come_off_a_chains_ends() {
        let beside = lines(&[(6.0, 6.0), (3.0, 6.0), (3.0, 4.0), (6.0, 4.0)]);
        let left = without_runs_along(beside, &sheet(true), 1e-6);
        assert_eq!(
            left,
            lines(&[(4.0, 6.0), (3.0, 6.0), (3.0, 4.0), (4.0, 4.0)])
        );
        let open = OpenChain {
            segs: left,
            probe: pt(3.5, 5.0),
        };
        let closed = close_chains(&[open], &sheet(true), 1e-2).unwrap();
        assert!((area(&closed.loops[0]) - 2.0).abs() < 1e-12);
        for kept in [notch().segs, lines(&[(2.0, 0.0), (5.0, 0.0)])] {
            assert_eq!(without_runs_along(kept.clone(), &sheet(false), 1e-6), kept);
        }
    }

    /// A cut from (3, 0) to (9, 4), over a notch from (5, 0) to (6, 4) as deep as it is: its floor
    /// runs along the notch's, and the chain is parted there. The two parts close beside the notch,
    /// 2 x 4 and 3 x 4. In one piece the loop runs over the notch's floor and back. A cut deeper
    /// than the notch has no such stretch, and stays whole.
    #[test]
    fn a_run_along_an_older_notchs_floor_parts_a_chain() {
        let notched = [Region2 {
            outer: Loop2::polygon(&[
                pt(0.0, 0.0),
                pt(5.0, 0.0),
                pt(5.0, 4.0),
                pt(6.0, 4.0),
                pt(6.0, 0.0),
                pt(10.0, 0.0),
                pt(10.0, 10.0),
                pt(0.0, 10.0),
            ]),
            holes: Vec::new(),
        }];
        let cut = |deep: f64| {
            chain(
                &[(9.0, 0.0), (9.0, deep), (3.0, deep), (3.0, 0.0)],
                (8.0, 1.0),
            )
        };
        let parts = parted_by_runs(cut(4.0), &notched, 1e-6, 0.05);
        assert_eq!(parts.len(), 2, "{parts:?}");
        let closed = close_chains(&parts, &notched, 1e-3).unwrap();
        let mut areas: Vec<f64> = closed.loops.iter().map(area).collect();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 2, "{closed:?}");
        assert!(
            (areas[0] - 8.0).abs() < 1e-9 && (areas[1] - 12.0).abs() < 1e-9,
            "{areas:?}"
        );
        for deep in [3.9, 4.1] {
            assert_eq!(parted_by_runs(cut(deep), &notched, 1e-6, 0.05), [cut(deep)]);
        }
        // A part far narrower than the step keeps its probe inside.
        let narrow = chain(
            &[(9.0, 0.0), (9.0, 4.0), (4.99, 4.0), (4.99, 0.0)],
            (8.0, 1.0),
        );
        let parts = parted_by_runs(narrow, &notched, 1e-6, 0.05);
        let closed = close_chains(&parts, &notched, 1e-3).unwrap();
        let mut areas: Vec<f64> = closed.loops.iter().map(area).collect();
        areas.sort_by(f64::total_cmp);
        assert!(
            areas.len() == 2 && (areas[0] - 0.04).abs() < 1e-9 && (areas[1] - 12.0).abs() < 1e-9,
            "{areas:?}"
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

    /// A step of a chain's wall: the point, and where a step along the wall's normal puts it.
    fn step_into(from: (f64, f64), to: (f64, f64)) -> [Vec2; 2] {
        [pt(from.0, from.1), pt(to.0, to.1)]
    }

    /// A chain with the hole on its left is kept as it is, and gives the probe; the same chain
    /// with the hole on its right is turned round, segments reversed in order and each.
    #[test]
    fn a_chain_is_turned_to_have_the_hole_on_its_left() {
        let along = lines(&[(0.0, 0.0), (10.0, 0.0)]);
        // The hole above the line, on the left of a chain running to +x.
        let above = [step_into((5.0, 0.0), (5.0, 0.05))];
        let mut kept = along.clone();
        let probe = orient_open_chain(&mut kept, &above, 0.05).unwrap();
        assert_eq!(kept, along);
        assert!(probe.dist(pt(5.0, 0.05)) < 1e-12, "{probe:?}");
        // The hole below it: on the right.
        let below = [step_into((5.0, 0.0), (5.0, -0.05))];
        let mut turned = along.clone();
        let probe = orient_open_chain(&mut turned, &below, 0.05).unwrap();
        assert!(probe.dist(pt(5.0, -0.05)) < 1e-12, "{probe:?}");
        assert_eq!(turned, lines(&[(10.0, 0.0), (0.0, 0.0)]));
        // Two segments: reversed in order too.
        let mut bent = lines(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)]);
        orient_open_chain(&mut bent, &[step_into((5.0, 2.0), (5.05, 2.0))], 0.05).unwrap();
        assert_eq!(bent, lines(&[(5.0, 5.0), (5.0, 0.0), (0.0, 0.0)]));
    }

    /// Of several steps the probe is the one farthest clear of the chain and of its ends; steps
    /// that moved their point by next to nothing are left out.
    #[test]
    fn the_probe_is_the_point_farthest_clear_of_the_chain_and_its_ends() {
        let mut chain = lines(&[(0.0, 0.0), (10.0, 0.0)]);
        let steps = [
            step_into((5.0, 0.0), (5.0, 0.05)),
            step_into((5.0, 0.0), (5.0, 0.2)),
            // Clear of the line but close to the end at (10, 0).
            step_into((9.9, 0.0), (9.9, 0.1)),
            // Did not move.
            step_into((3.0, 0.0), (3.0, 0.0)),
        ];
        let probe = orient_open_chain(&mut chain, &steps, 0.05).unwrap();
        assert!(probe.dist(pt(5.0, 0.2)) < 1e-12, "{probe:?}");
    }

    /// No chain, no step, a step that did not move, or a probe on the chain: no probe, no side.
    #[test]
    fn a_chain_with_no_clear_probe_is_refused() {
        let mut none: Vec<Seg2> = Vec::new();
        assert_eq!(
            orient_open_chain(&mut none, &[step_into((1.0, 0.0), (1.0, 1.0))], 0.05),
            Err(OrientRefused::NoChain)
        );
        let mut line = lines(&[(0.0, 0.0), (10.0, 0.0)]);
        assert_eq!(
            orient_open_chain(&mut line, &[], 0.05),
            Err(OrientRefused::NoProbe)
        );
        let unmoved = [step_into((5.0, 0.0), (5.0, 0.0))];
        assert_eq!(
            orient_open_chain(&mut line, &unmoved, 0.05),
            Err(OrientRefused::NoProbe)
        );
        // The step runs along the chain: the probe is on it.
        let along = [step_into((5.0, 0.0), (6.0, 0.0))];
        assert_eq!(
            orient_open_chain(&mut line, &along, 0.05),
            Err(OrientRefused::NoProbe)
        );
        assert_eq!(line, lines(&[(0.0, 0.0), (10.0, 0.0)]));
    }

    /// An end of a curved chain off the boundary gets a line onto it, the curve kept: a quarter
    /// disc of radius 1 centred 0.002 above the edge.
    #[test]
    fn an_arc_end_off_the_boundary_gets_a_line_to_it() {
        let mut segs = vec![Seg2::Arc {
            center: pt(5.0, 0.002),
            radius: 1.0,
            start: 0.0,
            sweep: std::f64::consts::FRAC_PI_2,
        }];
        segs.extend(lines(&[(5.0, 1.002), (4.0, 1.002), (4.0, 0.0)]));
        let arc_notch = OpenChain {
            segs,
            probe: pt(4.5, 0.5),
        };
        let closed = close_chains(std::slice::from_ref(&arc_notch), &sheet(false), 0.01).unwrap();
        assert_ends(&closed.ends, &[[(6.0, 0.0), (4.0, 0.0)]]);
        let l = &closed.loops[0];
        // The line onto the edge, the arc, two lines, then the edge back.
        assert_eq!(l.segs.len(), 5);
        assert!(
            (area(l) - (1.0 + std::f64::consts::FRAC_PI_4)).abs() < 1e-2,
            "{}",
            area(l)
        );
    }

    /// The control points of a cubic, as numbers.
    fn controls(s: &Seg2) -> [(f64, f64); 4] {
        let Seg2::Cubic { p0, p1, p2, p3 } = *s else {
            panic!("a cubic: {s:?}")
        };
        [p0, p1, p2, p3].map(|p| (p.x, p.y))
    }

    /// Points at 0, 0.3 and 3.3 along a line: evenly spaced, the spline leaves the first at the rate
    /// (4 x 0.3 - 3.3) / 2 = -1.05, so its first control point is at -0.35, before the start. Drawn
    /// again, the piece is straight and even: its control points are at 0.1 and 0.2. The next piece
    /// is kept, and so is the chain run the other way round.
    #[test]
    fn a_hook_at_either_end_of_a_fitted_chain_is_straightened() {
        let cubic = |x: [f64; 4]| Seg2::Cubic {
            p0: pt(x[0], 0.0),
            p1: pt(x[1], 0.0),
            p2: pt(x[2], 0.0),
            p3: pt(x[3], 0.0),
        };
        let hooked = [cubic([0.0, -0.35, -0.2, 0.3]), cubic([0.3, 0.8, 2.3, 3.3])];
        let near = |s: &Seg2, want: [f64; 4]| {
            for ((x, y), w) in controls(s).into_iter().zip(want) {
                assert!(
                    (x - w).abs() < 1e-12 && y.abs() < 1e-12,
                    "{s:?} vs {want:?}"
                );
            }
        };
        let mut chain = hooked;
        unhook_ends(&mut chain);
        near(&chain[0], [0.0, 0.1, 0.2, 0.3]);
        assert_eq!(chain[1], hooked[1]);
        let mut back: Vec<Seg2> = hooked.iter().rev().map(Seg2::reversed).collect();
        unhook_ends(&mut back);
        near(&back[1], [0.3, 0.2, 0.1, 0.0]);
        assert_eq!(back[0], hooked[1].reversed());
    }

    /// Off a line the piece still meets the next one with no corner, and only goes forward. A chain
    /// that leaves both its ends forwards is kept as it is.
    #[test]
    fn a_straightened_end_meets_the_next_piece_with_no_corner() {
        let next = Seg2::Cubic {
            p0: pt(0.1, 0.01),
            p1: pt(0.3, 0.05),
            p2: pt(0.7, 0.45),
            p3: pt(1.0, 1.0),
        };
        let first = Seg2::Cubic {
            p0: pt(0.0, 0.0),
            p1: pt(-0.1, -0.16),
            p2: pt(-0.1, -0.03),
            p3: pt(0.1, 0.01),
        };
        let mut chain = [first, next];
        unhook_ends(&mut chain);
        let [(x0, _), (x1, _), (x2, _), (x3, _)] = controls(&chain[0]);
        assert!(x0 < x1 && x1 < x2 && x2 < x3, "{:?}", chain[0]);
        assert_eq!((x0, x3), (0.0, 0.1));
        assert!(chain[0].end_tangent().dot(next.start_tangent()) > 1.0 - 1e-12);
        assert_eq!(chain[1], next);
        let kept = chain;
        unhook_ends(&mut chain);
        assert_eq!(chain, kept);
    }
}
