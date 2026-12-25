//! Walls swept from spline curves: held between two outlines of lines and arcs.
//!
//! A flat part's wall may be swept along its direction from a polynomial B-spline. Its section is that
//! curve, which the outlines cannot compare. Between the points where the section meets its ends it is
//! held between arcs ([`cad_geom::arc_bands`]): the outline with the outer arcs holds the part, the one
//! with the inner arcs lies in it, and the two are nowhere more than the band asked for apart. Clear on
//! the first, the part is clear; overlapping on the second, it overlaps; in between it is not told
//! here.
use cad_geom::arc_bands::{ArcBand, WallCurve, lies_within_angle};
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
use solidcraft_kernel::Body;
use solidcraft_math::Aabb2;
use solidcraft_math::prelude::*;

use crate::segments::{MEET, box_gap, meetings};

/// How near a section's free-form segment has to come to a wall's curve to be read as its trace (mm).
const MATCH: f64 = 1e-6;
/// How near two bounding segments may meet to a corner they share and still count as meeting there
/// (mm): as near as a section's pieces may end apart and still join ([`crate::READ`]).
const JOINED: f64 = 1e-6;
/// Most pieces of one section, over all its free-form segments: past it the section is not read. At
/// that many its two outlines have some 8000 segments, and are compared only with a part of up to some
/// 128 (a pair is compared on its outlines up to 2^20 pairs of segments, [`crate::pair`]).
const MAX_PIECES: usize = 4096;

/// The curve that face `f` of `body` is swept from along the normal of `plane`, in the plane's
/// coordinates ([`WallCurve::of_net`]), where its surface is a polynomial B-spline.
pub(crate) fn wall_curve(body: &Body, f: usize, plane: &Plane) -> Option<WallCurve> {
    let exact = body.face_exact(f)?;
    let cad_values::brep::Surface::Spline { u_knots, v_knots, points } = &exact.surface else { return None };
    // (A face parameterised on another net than its surface's is not read.)
    if exact.form.as_ref().is_some_and(|form| *form != exact.surface) {
        return None;
    }
    WallCurve::of_net(u_knots, v_knots, points, plane)
}

/// Whether walls swept from `profiles`, each held whole between arcs no more than `band` apart, have
/// more pieces in all than one section may ([`MAX_PIECES`]): a section that crosses all of them has as
/// many, but for the rounding of where its segments end.
pub(crate) fn too_many_pieces(profiles: &[WallCurve], band: f64) -> bool {
    let mut left = MAX_PIECES;
    for profile in profiles {
        match profile.pieces_held(band, left) {
            Some(count) => left -= count,
            None => return true,
        }
    }
    false
}

/// A loop's segment as the outlines take it: as it is, or a free-form one held between arcs.
#[allow(clippy::large_enum_variant)] // a rational piece's weights make `Seg2` large; these are short-lived and few
enum Run {
    Kept(Seg2),
    Held(Vec<ArcBand>),
}

/// `regions`, a section whose free-form segments are traces of walls swept from `profiles`, as the
/// outline that holds it and the one that lies in it, each of lines and arcs, nowhere more than `band`
/// apart. `None` where a free-form segment is not the trace of one of them, or where the two outlines
/// cannot be made simple loops with nothing between them but the curves they hold.
pub(crate) fn bounded(regions: &[Region2], profiles: &[WallCurve], band: f64) -> Option<(Vec<Region2>, Vec<Region2>)> {
    bounded_counted(regions, profiles, band, &mut 0)
}

/// [`bounded`], adding to `compared` the pairs of segments, of segments and pieces' ends, and of loops
/// and pieces that are looked at to tell whether the outlines are simple ([`simple`]).
fn bounded_counted(regions: &[Region2], profiles: &[WallCurve], band: f64, compared: &mut usize) -> Option<(Vec<Region2>, Vec<Region2>)> {
    // Where the bounds come too near something else, narrower ones may clear it.
    for narrower in [1.0, 1.0 / 16.0, 1.0 / 256.0] {
        let mut left = MAX_PIECES;
        let mut runs: Vec<Vec<Vec<Run>>> =
            regions.iter().map(|r| r.loops().map(|l| run_of(l, profiles, band * narrower, &mut left)).collect()).collect::<Option<_>>()?;
        runs.iter_mut().flatten().for_each(|lp| meet_held(lp));
        if !simple(&runs, compared) {
            continue;
        }
        let side = |outer: bool| -> Vec<Region2> {
            runs.iter()
                .map(|loops| {
                    let mut lps = loops.iter().map(|runs| Loop2 {
                        segs: runs
                            .iter()
                            .flat_map(|run| match run {
                                Run::Kept(s) => vec![*s],
                                Run::Held(pieces) => pieces.iter().map(|p| if outer { p.outer_seg() } else { p.inner_seg() }).collect(),
                            })
                            .collect(),
                    });
                    let first = lps.next().unwrap_or_default();
                    Region2 { outer: first, holes: lps.collect() }
                })
                .collect()
        };
        return Some((side(true), side(false)));
    }
    None
}

/// Loop `lp` as the outlines take it, segment by segment ([`held`]): a free-form one taken to end where
/// the next one starts, so that pieces of consecutive ones meet at one point. `left` is how many more
/// pieces the section may have, less those made here.
fn run_of(lp: &Loop2, profiles: &[WallCurve], band: f64, left: &mut usize) -> Option<Vec<Run>> {
    let count = lp.segs.len();
    (0..count).map(|k| held(lp.segs.get(k)?, lp.segs.get((k + 1) % count)?.start(), profiles, band, left)).collect()
}

/// A loop's lines that meet a held piece made to end where it does: a section's pieces end apart by as
/// much as it is read to ([`crate::READ`]), and the outlines' loops have to close.
fn meet_held(lp: &mut [Run]) {
    let count = lp.len();
    for k in 0..count {
        let ends = |run: Option<&Run>, first: bool| match run {
            Some(Run::Held(pieces)) => {
                if first {
                    pieces.first().map(|p| p.a)
                } else {
                    pieces.last().map(|p| p.b)
                }
            }
            _ => None,
        };
        let (before, after) = (ends(lp.get((k + count - 1) % count), false), ends(lp.get((k + 1) % count), true));
        if let Some(Run::Kept(Seg2::Line { a, b })) = lp.get_mut(k) {
            *a = before.unwrap_or(*a);
            *b = after.unwrap_or(*b);
        }
    }
}

/// Segment `s` of a section as the outlines take it: a line or an arc as it is, a free-form one held
/// between arcs, from its start to `end`, where it is the trace of a wall swept from one of `profiles`,
/// in no more than `left` pieces, which it takes from them.
fn held(s: &Seg2, end: Vec2, profiles: &[WallCurve], band: f64, left: &mut usize) -> Option<Run> {
    if matches!(s, Seg2::Line { .. } | Seg2::Arc { .. }) {
        return Some(Run::Kept(*s));
    }
    let trace = [s.start(), s.point_at(0.25), s.point_at(0.5), s.point_at(0.75), end];
    let pieces = profiles.iter().find_map(|profile| profile.held(trace, s.derivative(0.5), MATCH, band, *left))?;
    *left = left.checked_sub(pieces.len())?;
    Some(Run::Held(pieces))
}

/// A segment of the outlines, and the corners of its loop it runs between: `(region, loop, corner)`
/// at each end.
struct Placed {
    seg: Seg2,
    ends: [(usize, usize, usize); 2],
    /// The piece it holds, for the bounds of one: its index among all.
    piece: Option<usize>,
}

/// Whether the outlines of `runs` are simple and hold nothing but their curves between them: no two
/// segments of either, or of the two, meet but at a corner they share (beyond the two bounds of one
/// piece, which meet at its ends); no segment leaves a corner into the band of a piece there; and no
/// loop lies in the band of a piece of another. Only what is near is looked at: segments whose boxes
/// come near along x, from a sweep over them in order; the ends of pieces near a segment's ends; the
/// pieces whose box holds a corner of a loop. Each of those adds one to `compared`.
fn simple(runs: &[Vec<Vec<Run>>], compared: &mut usize) -> bool {
    let mut segs: Vec<Placed> = Vec::new();
    let mut bands: Vec<(ArcBand, (usize, usize))> = Vec::new();
    let mut corners: Vec<Vec<Vec<Vec2>>> = Vec::new();
    for (r, loops) in runs.iter().enumerate() {
        let mut region = Vec::new();
        for (l, lp) in loops.iter().enumerate() {
            let mut at = Vec::new();
            for run in lp {
                match run {
                    Run::Kept(s) => at.push((*s, None, s.start())),
                    Run::Held(pieces) => at.extend(pieces.iter().map(|p| (p.outer_seg(), Some(*p), p.a))),
                }
            }
            let count = at.len();
            let mut points = Vec::with_capacity(count);
            for (k, (s, piece, start)) in at.into_iter().enumerate() {
                points.push(start);
                let ends = [(r, l, k), (r, l, (k + 1) % count)];
                match piece {
                    None => segs.push(Placed { seg: s, ends, piece: None }),
                    Some(p) => {
                        segs.push(Placed { seg: s, ends, piece: Some(bands.len()) });
                        segs.push(Placed { seg: p.inner_seg(), ends, piece: Some(bands.len()) });
                        bands.push((p, (r, l)));
                    }
                }
            }
            region.push(points);
        }
        corners.push(region);
    }
    let corner = |(r, l, k): (usize, usize, usize)| corners.get(r).and_then(|x| x.get(l)).and_then(|x| x.get(k)).copied();
    let boxed: Vec<(&Placed, Aabb2)> = segs.iter().map(|s| (s, s.seg.bounds())).collect();
    // Whether two segments meet but at a corner they share, `s` the one before `t`.
    let cross = |(s, x): &(&Placed, Aabb2), (t, y): &(&Placed, Aabb2)| {
        // (Two segments of the section itself are as it is; the two bounds of a piece meet only at its
        // ends, two circles meeting at most twice.)
        if (s.piece.is_none() && t.piece.is_none()) || (s.piece.is_some() && s.piece == t.piece) || box_gap(x, y) > MEET {
            return false;
        }
        let shared: Vec<Vec2> = s.ends.iter().filter(|e| t.ends.contains(e)).filter_map(|e| corner(*e)).collect();
        meetings(&s.seg, &t.seg).any(|p| !shared.iter().any(|c| c.dist(p) <= JOINED))
    };
    // The boxes in order of their least x: each is compared with those after it that start no further
    // along x than it ends, and a little (twice `MEET`, beyond the rounding of the box test that
    // follows). A box that is no number is compared with every other.
    let finite = |b: &Aabb2| [b.min.x, b.min.y, b.max.x, b.max.y].iter().all(|x| x.is_finite());
    let (mut along, wild): (Vec<usize>, Vec<usize>) = (0..boxed.len()).partition(|i| boxed.get(*i).is_some_and(|(_, b)| finite(b)));
    let least_x = |i: &usize| boxed.get(*i).map_or(f64::NAN, |(_, b)| b.min.x);
    along.sort_by(|i, j| least_x(i).total_cmp(&least_x(j)));
    let pair = |i: usize, j: usize| match (boxed.get(i.min(j)), boxed.get(i.max(j))) {
        (Some(s), Some(t)) => cross(s, t),
        _ => false,
    };
    for (k, &i) in along.iter().enumerate() {
        let Some((_, x)) = boxed.get(i) else { continue };
        for &j in along.iter().skip(k + 1) {
            if least_x(&j) - x.max.x > 2.0 * MEET {
                break;
            }
            *compared += 1;
            if pair(i, j) {
                return false;
            }
        }
    }
    for &i in &wild {
        for j in (0..boxed.len()).filter(|j| *j != i) {
            *compared += 1;
            if pair(i, j) {
                return false;
            }
        }
    }
    // At each end of a piece, the segments either side of the corner leave it out of the piece's band:
    // between the two bounds there, near it, is only the curve. The ends of pieces in order of x, to
    // find those near a segment's ends.
    let mut ends: Vec<(f64, usize, usize)> = Vec::new();
    for (p, (bounds, _)) in bands.iter().enumerate() {
        for (end, at) in [(0, bounds.a), (1, bounds.b)] {
            if at.x.is_finite() && at.y.is_finite() {
                ends.push((at.x, p, end));
            }
        }
    }
    ends.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut near = Vec::new();
    for s in &segs {
        near.clear();
        for q in [s.seg.start(), s.seg.end()] {
            let from = ends.partition_point(|e| e.0 < q.x - 2.0 * JOINED);
            near.extend(ends.iter().skip(from).take_while(|e| e.0 <= q.x + 2.0 * JOINED).map(|e| (e.1, e.2)));
        }
        near.sort_unstable();
        near.dedup();
        for &(p, end) in &near {
            *compared += 1;
            let Some((bounds, _)) = bands.get(p) else { continue };
            if s.piece == Some(p) {
                continue;
            }
            let at = if end == 0 { bounds.a } else { bounds.b };
            // The direction `s` leaves the corner the piece has at that end, where it has one there.
            let leaves = if s.seg.start().dist(at) <= JOINED && corner(s.ends[0]).is_some_and(|c| c.dist(at) <= JOINED) {
                s.seg.derivative(0.0)
            } else if s.seg.end().dist(at) <= JOINED && corner(s.ends[1]).is_some_and(|c| c.dist(at) <= JOINED) {
                -s.seg.derivative(1.0)
            } else {
                continue;
            };
            let (o, i) = (bounds_seg_leaving(bounds, end, true), bounds_seg_leaving(bounds, end, false));
            if lies_within_angle(o, i, leaves) {
                return false;
            }
        }
    }
    // A loop that meets no band's bounds lies in it whole, or out of it whole: one corner of it tells,
    // its first unless that is at an end of the piece. The band lies in the box of its two bounds: a
    // piece whose box (and a little more) does not hold the first corner does not hold the loop.
    let lens: Vec<Aabb2> = bands.iter().map(|(b, _)| b.outer_seg().bounds().union(&b.inner_seg().bounds())).collect();
    let holds = |b: &Aabb2, p: Vec2| {
        let pad = 2.0 * JOINED;
        !(p.x < b.min.x - pad || p.y < b.min.y - pad || p.x > b.max.x + pad || p.y > b.max.y + pad)
    };
    for (r, region) in corners.iter().enumerate() {
        for (l, points) in region.iter().enumerate() {
            let Some(first) = points.first() else { continue };
            for ((bounds, owner), lens) in bands.iter().zip(&lens) {
                if *owner == (r, l) || !holds(lens, *first) {
                    continue;
                }
                *compared += 1;
                let away = points.iter().find(|p| p.dist(bounds.a) > JOINED && p.dist(bounds.b) > JOINED);
                if away.is_some_and(|p| bounds.holds(*p)) {
                    return false;
                }
            }
        }
    }
    true
}

/// The direction the outer (or inner) bound of `bounds` leaves its corner at end `end` (0 at `a`, 1 at
/// `b`) into the band.
fn bounds_seg_leaving(bounds: &ArcBand, end: usize, outer: bool) -> Vec2 {
    let s = if outer { bounds.outer_seg() } else { bounds.inner_seg() };
    if end == 0 { s.derivative(0.0) } else { -s.derivative(1.0) }
}

#[cfg(test)]
mod tests;
