//! Loose ends of a sketch's profile curves, for the sketch to show where a profile can fail.
//!
//! Profiles are read from the geometry: ends that lie together close a loop whether or not a
//! constraint ties them (see `profiles`). Two kinds of end are worth showing:
//! - an **open end** touches no other profile curve, so no profile runs through it;
//! - an **untied end** touches another profile curve only by position: the loop closes now, but
//!   nothing keeps it closed when a dimension changes or a point is dragged.
//!
//! An end is tied when it is shared with another curve's end, joined to one by coincident
//! constraints, or held on a curve (point on curve, midpoint).

use cad_values::{Seg2, Vec2};
use solidcraft_geom::Aabb2;
use solidcraft_geom::prelude::*;

use crate::model::{ConstraintKind, CurveKind, Sketch};
use crate::union_find::{find, union};

/// How close an end has to be to another curve to touch it: the distance at which profile
/// finding joins and splits curves.
pub const END_TOL: f64 = 1e-5;

/// Ends looked at, at most: a larger sketch reports nothing rather than taking long.
const MAX_ENDS: usize = 100_000;

/// What an untied end touches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndTouch {
    /// Another curve's end (a point index).
    Point(usize),
    /// Another curve, between its ends (a curve index).
    Curve(usize),
}

/// An end that touches another curve without being tied to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UntiedEnd {
    /// The end's point index.
    pub point: usize,
    /// The curve it is an end of.
    pub curve: usize,
    pub touches: EndTouch,
}

/// The open and untied ends of a sketch's drawn profile curves (point indices).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndReport {
    pub open: Vec<usize>,
    pub untied: Vec<UntiedEnd>,
}

impl EndReport {
    pub fn is_empty(&self) -> bool {
        self.open.is_empty() && self.untied.is_empty()
    }
}

/// The smallest gap at most `most` wide between two of the ends `open` ([`EndReport::open`], with the
/// report's `untied` ends) that reads as one outline left open: its two ends and its width. The gap
/// is under a hundredth of the shorter of the pieces it lies between, a piece being the curves joined
/// end to end from an end on, and no third open end is nearly as near. So the gaps a drawing means
/// are passed over: those of a dashed line, a centre mark or an arrow lie between pieces about as
/// short as they are, and hatching has the next line beside every gap.
pub fn outline_gap(sk: &Sketch, open: &[usize], untied: &[UntiedEnd], most: f64) -> Option<(usize, usize, f64)> {
    // ponytail: looks at this many points past each along x, so thousands of ends above one
    // another may hide a gap; a grid would find it.
    const AHEAD: usize = 2_000;
    let mut piece: Vec<usize> = (0..sk.points.len()).collect();
    for c in &sk.constraints {
        if let ConstraintKind::Coincident { p, q } = c.kind {
            union(&mut piece, p, q);
        }
    }
    let ends_of = |ci: usize| sk.curves.get(ci).filter(|_| profile_curve(sk, ci)).and_then(|c| c.kind.ends());
    for (a, b) in (0..sk.curves.len()).filter_map(ends_of) {
        union(&mut piece, a, b);
    }
    for end in untied {
        let touched = match end.touches {
            EndTouch::Point(q) => Some(q),
            EndTouch::Curve(ci) => ends_of(ci).map(|(a, _)| a),
        };
        if let Some(q) = touched {
            union(&mut piece, end.point, q);
        }
    }
    let mut lengths: std::collections::HashMap<usize, f64> = std::collections::HashMap::new();
    for ci in 0..sk.curves.len() {
        if let Some((a, _)) = ends_of(ci) {
            *lengths.entry(find(&mut piece, a)).or_default() += sk.segs(ci).iter().map(Seg2::length).sum::<f64>();
        }
    }
    // Each end with the widest gap it can be one side of, from left to right.
    let mut ends: Vec<(usize, Vec2, f64)> = Vec::with_capacity(open.len());
    for &p in open {
        if let Some(at) = sk.point(p).filter(|v| v.x.is_finite() && v.y.is_finite()) {
            let length = lengths.get(&find(&mut piece, p)).copied().unwrap_or(0.0);
            ends.push((p, at, (length * 0.01).min(most)));
        }
    }
    ends.sort_by(|a, b| a.1.x.total_cmp(&b.1.x).then(a.1.y.total_cmp(&b.1.y)));
    let along_x = |a: Vec2, b: Vec2| a.dist(Vec2::new(b.x, a.y));
    let third_near = |i: usize, j: usize, apart: f64| {
        [i, j].into_iter().any(|k| {
            let Some(&(_, at, _)) = ends.get(k) else { return false };
            let near = |&(m, end): &(usize, &(usize, Vec2, f64))| m != i && m != j && end.1.dist(at) < 3.0 * apart;
            let level = |(_, end): &(usize, &(usize, Vec2, f64))| along_x(end.1, at) < 3.0 * apart;
            ends.iter().enumerate().skip(k + 1).take(AHEAD).take_while(level).any(|end| near(&end))
                || ends.iter().enumerate().take(k).rev().take(AHEAD).take_while(level).any(|end| near(&end))
        })
    };
    let mut best: Option<(usize, usize, f64)> = None;
    for (i, &(p, a, wide)) in ends.iter().enumerate() {
        for (j, &(q, b, wide_b)) in ends.iter().enumerate().skip(i + 1).take(AHEAD) {
            let least = best.map_or(wide, |(_, _, d)| d.min(wide));
            if along_x(a, b) >= least {
                break;
            }
            let apart = a.dist(b);
            if apart < least.min(wide_b) && !third_near(i, j, apart) {
                best = Some((p, q, apart));
            }
        }
    }
    best
}

/// Curves profiles are made of (the ones `find_profiles` reads).
fn profile_curve(sk: &Sketch, ci: usize) -> bool {
    sk.curves.get(ci).is_some_and(|c| !(c.construction || c.centerline || c.infinite))
}

/// Whether point `p` lies on curve `ci` as drawn, within [`END_TOL`]: on one of its exact pieces,
/// the ones profile finding reads, not on the part of its line or circle that runs on past its
/// ends.
fn on_drawn_curve(sk: &Sketch, p: usize, ci: usize) -> bool {
    let Some(at) = sk.point(p).filter(|v| v.x.is_finite() && v.y.is_finite()) else { return false };
    let near = |seg: &Seg2| seg.distance_to(at) <= END_TOL;
    // A line or an arc without building a list of segments: this runs for every point held on
    // a curve each time the sketch changes.
    match sk.line_or_arc_seg(ci) {
        Some(seg) => near(&seg),
        // A spline's exact pieces, not the sampled chords of its drawing (a point on the curve
        // can lie further than the tolerance from every chord).
        None => {
            let exact = sk.exact_pieces(ci);
            if exact.is_empty() { sk.segs(ci).iter().any(near) } else { exact.iter().any(near) }
        }
    }
}

/// Whether one of the curve ends `place_ends` (the ends at a held point's place, as (place, end)
/// pairs) is one corner with an end of curve `ci` in profile finding's `corners`
/// ([`crate::profiles::joined_end_corners`]): ends a little apart that it joins, such as a line's
/// and an arc's ends that each lie on the other curve where they meet tangentially (#14256). The
/// point is held there though it lies just past `ci`'s end.
fn joined_past_end(sk: &Sketch, ci: usize, place_ends: &[(usize, usize)], corners: &[usize]) -> bool {
    let Some((qa, qb)) = sk.curves.get(ci).and_then(|c| c.kind.ends()) else { return false };
    let corner = |p: usize| corners.get(p).copied();
    place_ends
        .iter()
        .map(|&(_, e)| e)
        .filter(|&e| e != qa && e != qb)
        .any(|e| corner(e).is_some() && (corner(e) == corner(qa) || corner(e) == corner(qb)))
}

/// A box around a segment (conservative for curved ones).
fn seg_box(s: &Seg2) -> Aabb2 {
    let hull = |pts: &[Vec2]| pts.iter().copied().collect::<Aabb2>();
    match *s {
        Seg2::Line { a, b } => hull(&[a, b]),
        Seg2::Arc { center, radius, .. } => Aabb2 { min: center, max: center }.inflated(radius.abs()),
        Seg2::Cubic { p0, p1, p2, p3 } => hull(&[p0, p1, p2, p3]),
        Seg2::Conic { a, apex, b, .. } => hull(&[a, apex, b]),
        // positive weights keep a rational piece in its controls' hull too
        Seg2::Bezier { n, p } | Seg2::Rational { n, p, .. } => hull(p.get(..=usize::from(n)).unwrap_or(p.as_slice())),
    }
}

/// The open and untied ends of the drawn profile curves (lines, arcs and open free-form curves
/// that are not construction, projected or text). Positions are the sketch's current ones.
pub fn loose_ends(sk: &Sketch) -> EndReport {
    let n = sk.points.len();
    // Coincident constraints join points into one place.
    let mut group: Vec<usize> = (0..n).collect();
    for c in &sk.constraints {
        if let ConstraintKind::Coincident { p, q } = c.kind {
            union(&mut group, p, q);
        }
    }
    // Per place: how many profile curve ends meet there, and whether a point there is held
    // on a profile curve.
    let mut ends_at = vec![0usize; n];
    let mut held = vec![false; n];
    let mut ends: Vec<(usize, usize)> = Vec::new();
    for (ci, c) in sk.curves.iter().enumerate() {
        if !profile_curve(sk, ci) {
            continue;
        }
        let Some((a, b)) = c.kind.ends() else { continue };
        for p in [a, b] {
            let g = find(&mut group, p);
            if let Some(k) = ends_at.get_mut(g) {
                *k += 1;
            }
        }
        // Lines shorter than profile finding keeps are left out of profiles too.
        let degenerate = matches!(c.kind, CurveKind::Line { .. }) && sk.point(a).zip(sk.point(b)).is_some_and(|(pa, pb)| pa.dist(pb) <= END_TOL);
        if c.link.is_none() && !degenerate {
            ends.push((a, ci));
            if b != a {
                ends.push((b, ci));
            }
        }
    }
    // Too many ends to report: stop before the work below, profile finding's corners included.
    if ends.len() > MAX_ENDS {
        return EndReport::default();
    }
    // Points held on a curve but not where it is drawn, with that curve: looked at once all the
    // others are known.
    let mut past: Vec<(usize, usize)> = Vec::new();
    for c in &sk.constraints {
        // Held only where the point is on the curve as drawn. The solver keeps a point on a
        // line's or an arc's whole line or circle, so an end can sit just past the other curve's
        // end: its constraint holds, but no profile closes there (T-2362). An end just past it
        // that profile finding makes one corner with the curve's end is held, as the profile
        // closes. The ends at the point's place include those of points coincident with it.
        let (p, target) = match c.kind {
            ConstraintKind::PointOnCurve { p, c } | ConstraintKind::PointAlong { p, c, .. } | ConstraintKind::Midpoint { p, l: c } => (p, c),
            _ => continue,
        };
        if !profile_curve(sk, target) {
            continue;
        }
        let g = find(&mut group, p);
        // Only a place where exactly one profile curve ends can be loose: elsewhere the hold
        // changes nothing, so the geometry below is skipped.
        if ends_at.get(g).copied().unwrap_or(0) != 1 {
            continue;
        }
        if held.get(g).copied().unwrap_or(true) || on_drawn_curve(sk, p, target) {
            if let Some(h) = held.get_mut(g) {
                *h = true;
            }
            continue;
        }
        past.push((p, target));
    }
    // Those held just past a curve's end: tied where profile finding makes that end and theirs one
    // corner. Profile finding's corners are worked out only around them, and each profile curve
    // end's place is listed, sorted by place. Repeats (a point shared by two curves) don't change
    // the result.
    past.retain(|&(p, _)| !held.get(find(&mut group, p)).copied().unwrap_or(true));
    if !past.is_empty() {
        let targets: Vec<usize> = past.iter().map(|&(_, target)| target).collect();
        let corners = crate::profiles::joined_end_corners(sk, &targets);
        let places: std::collections::HashSet<usize> = past.iter().map(|&(p, _)| find(&mut group, p)).collect();
        let mut place_ends = Vec::new();
        for (ci, c) in sk.curves.iter().enumerate() {
            if let Some((a, b)) = c.kind.ends().filter(|_| profile_curve(sk, ci)) {
                for e in [a, b] {
                    let g = find(&mut group, e);
                    if places.contains(&g) {
                        place_ends.push((g, e));
                    }
                }
            }
        }
        place_ends.sort_unstable();
        for (p, target) in past {
            let g = find(&mut group, p);
            let at_place = &place_ends[place_ends.partition_point(|e| e.0 < g)..place_ends.partition_point(|e| e.0 <= g)];
            if joined_past_end(sk, target, at_place, &corners)
                && let Some(h) = held.get_mut(g)
            {
                *h = true;
            }
        }
    }
    // Ends tied to nothing: the ones to look at by position.
    let mut free: Vec<(usize, usize, Vec2)> = Vec::new();
    for &(p, ci) in &ends {
        let g = find(&mut group, p);
        if ends_at.get(g).copied().unwrap_or(0) >= 2 || held.get(g).copied().unwrap_or(false) {
            continue;
        }
        if let Some(at) = sk.point(p).filter(|v| v.x.is_finite() && v.y.is_finite()) {
            free.push((p, ci, at));
        }
    }
    if free.is_empty() {
        return EndReport::default();
    }
    free.sort_by(|a, b| a.2.x.total_cmp(&b.2.x));
    // What each free end touches: another curve's end first, else another curve's span.
    let mut touch: Vec<Option<EndTouch>> = vec![None; free.len()];
    for (ci, c) in sk.curves.iter().enumerate() {
        if !profile_curve(sk, ci) {
            continue;
        }
        let curve_ends = c.kind.ends();
        for seg in sk.segs(ci) {
            let Aabb2 { min: lo, max: hi } = seg_box(&seg);
            let first = free.partition_point(|f| f.2.x < lo.x - END_TOL);
            for (k, &(p, own, at)) in free.iter().enumerate().skip(first) {
                if at.x > hi.x + END_TOL {
                    break;
                }
                if at.y < lo.y - END_TOL || at.y > hi.y + END_TOL || matches!(touch.get(k), Some(Some(EndTouch::Point(_)))) {
                    continue;
                }
                // Another end of a curve (its own other end too: a loop drawn as one curve).
                let at_end = curve_ends.and_then(|(a, b)| [a, b].into_iter().find(|&q| q != p && sk.point(q).is_some_and(|v| v.dist(at) <= END_TOL)));
                let found = match at_end {
                    Some(q) => Some(EndTouch::Point(q)),
                    None if ci != own && seg.distance_to(at) <= END_TOL => Some(EndTouch::Curve(ci)),
                    None => None,
                };
                if let (Some(found), Some(slot)) = (found, touch.get_mut(k))
                    && (slot.is_none() || matches!(found, EndTouch::Point(_)))
                {
                    *slot = Some(found);
                }
            }
        }
    }
    // Free ends that touch each other are one place, however many meet there: each is tied to
    // the place's first end, which is tied to what it touches outside the place (if anything).
    let index: std::collections::HashMap<usize, usize> = free.iter().enumerate().map(|(k, f)| (f.0, k)).collect();
    let mut place: Vec<usize> = (0..free.len()).collect();
    for (k, t) in touch.iter().enumerate() {
        if let Some(EndTouch::Point(q)) = t
            && let Some(&j) = index.get(q)
        {
            union(&mut place, k, j);
        }
    }
    let mut first: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (k, f) in free.iter().enumerate() {
        let root = find(&mut place, k);
        let e = first.entry(root).or_insert(f.0);
        *e = (*e).min(f.0);
    }
    let mut report = EndReport::default();
    for (k, &(p, curve, _)) in free.iter().enumerate() {
        let Some(t) = touch.get(k).copied().flatten() else {
            report.open.push(p);
            continue;
        };
        let root = find(&mut place, k);
        let anchor = first.get(&root).copied().unwrap_or(p);
        let touches = match t {
            _ if anchor != p => EndTouch::Point(anchor),
            // The place's first end: tied to what it touches outside the place.
            EndTouch::Point(q) if index.contains_key(&q) => continue,
            t => t,
        };
        report.untied.push(UntiedEnd { point: p, curve, touches });
    }
    report.open.sort_unstable();
    report.open.dedup();
    report.untied.sort_by_key(|u| u.point);
    report.untied.dedup_by_key(|u| u.point);
    report
}
