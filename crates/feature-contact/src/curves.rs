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
use solidcraft_math::prelude::*;

use crate::segments::{MEET, box_gap, meetings};

/// How near a section's free-form segment has to come to a wall's curve to be read as its trace (mm).
const MATCH: f64 = 1e-6;
/// How near two bounding segments may meet to a corner they share and still count as meeting there
/// (mm): as near as a section's pieces may end apart and still join ([`crate::READ`]).
const JOINED: f64 = 1e-6;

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

/// A loop's segment as the outlines take it: as it is, or a free-form one held between arcs.
enum Run {
    Kept(Seg2),
    Held(Vec<ArcBand>),
}

/// `regions`, a section whose free-form segments are traces of walls swept from `profiles`, as the
/// outline that holds it and the one that lies in it, each of lines and arcs, nowhere more than `band`
/// apart. `None` where a free-form segment is not the trace of one of them, or where the two outlines
/// cannot be made simple loops with nothing between them but the curves they hold.
pub(crate) fn bounded(regions: &[Region2], profiles: &[WallCurve], band: f64) -> Option<(Vec<Region2>, Vec<Region2>)> {
    // Where the bounds come too near something else, narrower ones may clear it.
    for narrower in [1.0, 1.0 / 16.0, 1.0 / 256.0] {
        let mut runs: Vec<Vec<Vec<Run>>> =
            regions.iter().map(|r| r.loops().map(|l| run_of(l, profiles, band * narrower)).collect()).collect::<Option<_>>()?;
        runs.iter_mut().flatten().for_each(|lp| meet_held(lp));
        if !simple(&runs) {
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
/// the next one starts, so that pieces of consecutive ones meet at one point.
fn run_of(lp: &Loop2, profiles: &[WallCurve], band: f64) -> Option<Vec<Run>> {
    let count = lp.segs.len();
    (0..count).map(|k| held(lp.segs.get(k)?, lp.segs.get((k + 1) % count)?.start(), profiles, band)).collect()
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
/// between arcs, from its start to `end`, where it is the trace of a wall swept from one of `profiles`.
fn held(s: &Seg2, end: Vec2, profiles: &[WallCurve], band: f64) -> Option<Run> {
    if matches!(s, Seg2::Line { .. } | Seg2::Arc { .. }) {
        return Some(Run::Kept(*s));
    }
    let trace = [s.start(), s.point_at(0.25), s.point_at(0.5), s.point_at(0.75), end];
    profiles.iter().find_map(|profile| profile.held(trace, s.derivative(0.5), MATCH, band)).map(Run::Held)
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
/// loop lies in the band of a piece of another.
fn simple(runs: &[Vec<Vec<Run>>]) -> bool {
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
    let boxes: Vec<_> = segs.iter().map(|s| s.seg.bounds()).collect();
    for (i, s) in segs.iter().enumerate() {
        for (j, t) in segs.iter().enumerate().skip(i + 1) {
            // (Two segments of the section itself are as it is; the two bounds of a piece meet only at
            // its ends, two circles meeting at most twice.)
            if (s.piece.is_none() && t.piece.is_none()) || (s.piece.is_some() && s.piece == t.piece) {
                continue;
            }
            if let (Some(x), Some(y)) = (boxes.get(i), boxes.get(j))
                && box_gap(x, y) > MEET
            {
                continue;
            }
            let shared: Vec<Vec2> = s.ends.iter().filter(|e| t.ends.contains(e)).filter_map(|e| corner(*e)).collect();
            if meetings(&s.seg, &t.seg).any(|p| !shared.iter().any(|c| c.dist(p) <= JOINED)) {
                return false;
            }
        }
    }
    // At each end of a piece, the segments either side of the corner leave it out of the piece's band:
    // between the two bounds there, near it, is only the curve.
    for s in &segs {
        for (p, (bounds, _)) in bands.iter().enumerate() {
            if s.piece == Some(p) {
                continue;
            }
            for (end, at) in [(0, bounds.a), (1, bounds.b)] {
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
    }
    // A loop that meets no band's bounds lies in it whole, or out of it whole: one corner of it tells.
    for (r, region) in corners.iter().enumerate() {
        for (l, points) in region.iter().enumerate() {
            for (bounds, owner) in &bands {
                if *owner == (r, l) {
                    continue;
                }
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
