//! Several edges of a face on a plane moved outward at once ([`grown`]).
//!
//! Not upstream. Moved one after another, each edge would carry its neighbours on along their
//! tangents though they move too: a round beside the straight sides it runs smoothly into would come
//! out with a kink at both ends, and with a side moved first the round's tangent runs along it and
//! never meets it. So every picked edge moves as [`super::extend_trim`] moves one, and the corners
//! are settled after:
//! - between two that move, at one point both reach ([`joint`]);
//! - between one that moves and one that is kept, as for one edge alone (module `ends`).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::BTreeSet;

use crate::error::intersect::IntersectFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::intersect::api_intersectors::intersect_curves;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::surface::extend::ExtendRefusal;
use crate::topology::{Brep, EdgeId, FaceId};

use super::ends::{crosses, ended, folds, not_offset, out_at, Asked, Corner, End, Side};
use super::{
    is_straight, meet, moved_out, on_plane, outward, segment, size_and_reach, too_far, unsupported,
    widened, Grown, Meeting, Moved, NewCurve, Outline, Use, OP,
};

/// A picked edge and where it moves to.
struct Out {
    /// The edge as it was, run as the loop runs.
    was: Use,
    now: Moved,
    /// The ends of the edge moved with it, as the loop runs: where the offset starts and ends.
    ends: [Point3; 2],
}

/// An edge of the outer loop: moved, or kept.
enum Part {
    Moved(Box<Out>),
    Kept(Box<Use>),
}

/// How the loop runs from one edge into the next.
enum Turn {
    /// Neither edge moves.
    Kept,
    /// Both move: where the one ends and the other starts.
    Both([Meeting; 2]),
    /// One moves: where it ends, and what becomes of the other.
    One(End),
}

impl Turn {
    /// The end of the edge that moves, where only one does.
    fn one(&self) -> Option<&End> {
        match self {
            Turn::One(end) => Some(end),
            Turn::Kept | Turn::Both(_) => None,
        }
    }
}

/// What the edges are moved by, and in.
struct Frame {
    normal: Vec3,
    distance: f64,
    size: f64,
    reach: f64,
    tol: f64,
}

/// The loop's new curves so far, each with whether it is new ground, and which of them carry a
/// moved edge on.
#[derive(Default)]
struct Run {
    curves: Vec<(NewCurve, bool)>,
    carrying: Vec<usize>,
    /// The edge each of `carrying` carries on.
    of: Vec<EdgeId>,
}

/// Face `f` of `b` with its edges `picks`, two or more, moved `distance` together (module docs): the
/// grown trim's curves and the plane that holds them, and the picked edge that each of its curves
/// in `run_on` carries on. `b` is only read.
pub(super) fn grown(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    picks: &BTreeSet<EdgeId>,
    distance: f64,
) -> Result<(Grown, Vec<EdgeId>)> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    let (surface, plane, loops) = on_plane(k, b, f)?;
    let (_, x, y) = plane.position().canonical();
    let tol = b.tolerance();
    let mut loops = loops.into_iter();
    let outer = loops
        .next()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without loops"))?;
    if picks.is_empty() || !picks.iter().all(|e| outer.iter().any(|u| u.edge == *e)) {
        return Err(SolidError::invalid_input(
            OP,
            "an edge not on the face's outer loop",
        ));
    }
    let (size, reach) = size_and_reach(k, &outer, distance)?;
    let by = Frame {
        normal: x.cross(y),
        distance,
        size,
        reach,
        tol,
    };
    let mut parts = Vec::new();
    for u in outer {
        parts.push(if picks.contains(&u.edge) {
            Part::Moved(Box::new(out(k, u, &by)?))
        } else {
            Part::Kept(Box::new(u))
        });
    }

    // the turn into each edge, from the one before it
    let last = parts.len().saturating_sub(1);
    let mut turns = Vec::new();
    for (before, after) in parts.iter().cycle().skip(last).zip(&parts) {
        turns.push(match (before, after) {
            (Part::Kept(_), Part::Kept(_)) => Turn::Kept,
            (Part::Moved(a), Part::Moved(z)) => Turn::Both(joint(k, a, z, &by)?),
            (Part::Kept(u), Part::Moved(m)) => Turn::One(corner(k, m, u, true, &by)?),
            (Part::Moved(m), Part::Kept(u)) => Turn::One(corner(k, m, u, false, &by)?),
        });
    }

    let mut corners = Vec::new();
    for turn in &turns {
        match turn {
            Turn::Kept => {}
            Turn::Both(met) => corners.extend(met.iter().map(|m| m.point)),
            Turn::One(end) => corners.push(end.met.point),
        }
    }
    let mut run = Run::default();
    for ((part, start), end) in parts.iter().zip(&turns).zip(turns.iter().cycle().skip(1)) {
        match part {
            Part::Moved(m) => {
                // (what takes all of it away is an edge moved beside it, or a kept one)
                let used_up = if matches!((start, end), (Turn::Both(_), _) | (_, Turn::Both(_))) {
                    ExtendRefusal::EdgeGone
                } else {
                    ExtendRefusal::CrossesOutline
                };
                let start = match start {
                    Turn::Both([_, met]) => met,
                    Turn::One(end) => &end.met,
                    Turn::Kept => return Err(no_corner()),
                };
                let end = match end {
                    Turn::Both([met, _]) => met,
                    Turn::One(end) => &end.met,
                    Turn::Kept => return Err(no_corner()),
                };
                push_moved(k, m, [start, end], used_up, tol, &mut run)?;
            }
            Part::Kept(u) => {
                push_kept(k, u, start.one(), end.one(), tol, &mut run)?;
            }
        }
    }
    // (carried on, the neighbours meet the moved edges at the first crossing: the check of the
    // built face sees the rest)
    let carried = |turn: &Turn| match turn {
        Turn::One(end) => matches!(end.side, Side::Carried),
        _ => true,
    };
    if !turns.iter().all(carried) && crosses(k, &run.curves, tol)? {
        return Err(too_far(ExtendRefusal::CrossesOutline));
    }
    let outline = Outline {
        curves: run.curves.into_iter().map(|(c, _)| c).collect(),
        corners,
        run_on: run.carrying,
    };
    let g = widened(k, &surface, &plane, loops, outline, distance, tol)?;
    Ok((g, run.of))
}

fn no_corner() -> SolidError {
    SolidError::invalid_input(OP, "a moved edge without its corners")
}

/// The picked edge `was` moved out.
fn out(k: &Kernel, was: Use, by: &Frame) -> Result<Out> {
    if folds(k, &was, by.normal, by.distance, by.tol)? {
        return Err(too_far(ExtendRefusal::Folds));
    }
    let now = moved_out(k, &was, by.normal, (by.distance, by.reach), by.tol)?;
    let ends = if now.straight {
        // (its line runs on past both its ends)
        let (v0, v1) = (was.start(k)?, was.end(k)?);
        let (_, out) = outward(v0, v1, by.normal)?;
        [v0 + out * by.distance, v1 + out * by.distance]
    } else {
        [now.run.start(k)?, now.run.end(k)?]
    };
    Ok(Out { was, now, ends })
}

/// Where the moved edge `m` ends at its corner with the kept edge `u`, the one `before` it or the
/// one after, and what becomes of `u` ([`ended`]).
fn corner(k: &Kernel, m: &Out, u: &Use, before: bool, by: &Frame) -> Result<End> {
    let (at, carried) = if before {
        (m.was.start(k)?, u.direction(k, true)?)
    } else {
        (m.was.end(k)?, -u.direction(k, false)?)
    };
    let met = match meet(k, (at, carried, by.reach), &m.now, !before, by.tol) {
        Ok(met) => met.is_some(),
        Err(e) => return Err(not_offset(k, &m.was, by.normal, by.distance, by.tol, e)?),
    };
    let asked = Asked {
        picked: &m.was,
        round: &[],
        moved: &m.now,
        met: [met; 2],
        normal: by.normal,
        distance: by.distance,
        size: by.size,
        tol: by.tol,
    };
    let corner = Corner {
        at,
        out: out_at(k, &m.was, !before, by.normal)?,
        carried,
        neighbour: u,
        before,
        met,
    };
    ended(k, &asked, &corner)
}

/// Where two moved edges meet that met at a corner, `before` ending there and `after` starting: the
/// end of the one and the start of the other. Where the edges ran smoothly into each other their
/// moved ends are one point still. Where the corner sticks out, each is carried on along its end
/// tangent to the point `distance` from both tangents; two lines meet there at any corner. Where
/// it points into the face and one is curved, the two cross before their ends: at the crossing
/// nearest the corner.
fn joint(k: &Kernel, before: &Out, after: &Out, by: &Frame) -> Result<[Meeting; 2]> {
    let apart = || unsupported("two picked edges no longer meet once both are moved");
    let v = after.was.start(k)?;
    let ([_, a], [z, _]) = (before.ends, after.ends);
    let at_own_end = |m: &Out, at_end: bool, point: Point3, carried_from: Option<Point3>| Meeting {
        point,
        t: if m.now.run.same == at_end {
            m.now.run.interval.max()
        } else {
            m.now.run.interval.min()
        },
        carried_from,
    };
    if (a - z).length() <= by.tol {
        // a curve ends on its own offset; a line can be drawn to there
        let point = if before.now.straight { z } else { a };
        return Ok([
            at_own_end(before, true, point, None),
            at_own_end(after, false, point, None),
        ]);
    }
    let (d0, d1) = (
        before.was.direction(k, true)?,
        after.was.direction(k, false)?,
    );
    let sticks_out = d0.cross(d1).dot(by.normal) > 0.0;
    if sticks_out || (before.now.straight && after.now.straight) {
        let (n0, n1) = (d0.cross(by.normal), d1.cross(by.normal));
        let point = v + (n0 + n1) * (by.distance / (1.0 + n0.dot(n1)));
        // (an edge that turns straight back has no such point: not finite, or out of reach)
        let near = (point - v).length();
        if !(near.is_finite() && near <= by.reach) {
            return Err(apart());
        }
        let carried = |m: &Out, end: Point3| {
            (!m.now.straight && (point - end).length() > by.tol).then_some(end)
        };
        return Ok([
            at_own_end(before, true, point, carried(before, a)),
            at_own_end(after, false, point, carried(after, z)),
        ]);
    }
    let crossing = intersect_curves(k, &before.now.run.curve, &after.now.run.curve, true);
    let found = match crossing {
        Ok(found) => found,
        Err(e)
            if matches!(
                e.intersect_failure(),
                Some(IntersectFailure::NoIntersection)
            ) =>
        {
            return Err(apart());
        }
        Err(e) => return Err(e),
    };
    let points = found.points.unwrap_or_default();
    let mut best: Option<(Point3, f64, f64)> = None;
    for ((&p, &s), &t) in points.iter().zip(&found.params1).zip(&found.params2) {
        if best.is_none_or(|(q, _, _)| (p - v).length() < (q - v).length()) {
            best = Some((p, s, t));
        }
    }
    let (point, s, t) = best.ok_or_else(apart)?;
    let on = |t: f64| Meeting {
        point,
        t,
        carried_from: None,
    };
    Ok([on(s), on(t)])
}

/// The moved edge `m` from `start` to `end` as curves of the new loop, with the straight edges
/// that carry a curved one on; refused with `used_up` where nothing of it is left between them.
fn push_moved(
    k: &Kernel,
    m: &Out,
    [start, end]: [&Meeting; 2],
    used_up: ExtendRefusal,
    tol: f64,
    to: &mut Run,
) -> Result<()> {
    let (w0, w1) = (start.point, end.point);
    if m.now.straight {
        // it still runs the way it did, its new ends in order along it (a curved one is checked
        // by its parameters at the ends, below: its chord need not run along its start tangent,
        // as an arc's does not)
        if (w1 - w0).dot(m.was.direction(k, false)?) <= tol {
            return Err(too_far(used_up));
        }
        let mut c = segment(w0, w1)?;
        c.from = Some(m.was.edge);
        to.curves.push((c, true));
        return Ok(());
    }
    if start.t == end.t || (end.t > start.t) != m.was.same {
        return Err(too_far(used_up));
    }
    let mut curve = m.now.run.curve.copy(k)?;
    let mut span = Extent1d::from_raw(start.t.min(end.t), start.t.max(end.t));
    curve.trim(k, &mut span, TrimMode::Silent)?;
    if let Some(from) = start.carried_from {
        to.carrying.push(to.curves.len());
        to.of.push(m.was.edge);
        to.curves.push((segment(w0, from)?, true));
    }
    let moved = NewCurve {
        from: Some(m.was.edge),
        curve,
        orientation: m.was.orientation(),
    };
    to.curves.push((moved, true));
    if let Some(from) = end.carried_from {
        to.carrying.push(to.curves.len());
        to.of.push(m.was.edge);
        to.curves.push((segment(from, w1)?, true));
    }
    Ok(())
}

/// The kept edge `u` as curves of the new loop, between the corners where the edge before it
/// (`start`) and the edge after it (`end`) moved, if they did: carried on, joined by a straight side,
/// cut back or left out as those say ([`Side`]).
fn push_kept(
    k: &Kernel,
    u: &Use,
    start: Option<&End>,
    end: Option<&End>,
    tol: f64,
    to: &mut Run,
) -> Result<()> {
    let passed = || too_far(ExtendRefusal::CrossesOutline);
    if [start, end]
        .iter()
        .flatten()
        .any(|e| matches!(e.side, Side::Gone))
    {
        // the one moved edge ran along it to its other end, where the edge there has not moved
        return if start.is_some() && end.is_some() {
            Err(passed())
        } else {
            Ok(())
        };
    }
    let straight = is_straight(&u.curve, tol)?;
    let (v0, v1) = (u.start(k)?, u.end(k)?);
    // the edge's own new ends, and the straight sides beyond them
    let own = |end: Option<&End>, v: Point3| match end {
        Some(End {
            met,
            side: Side::Carried | Side::Cut(_),
        }) if straight => met.point,
        Some(End {
            met,
            side: Side::Cut(_),
        }) => met.point,
        _ => v,
    };
    let (w0, w1) = (own(start, v0), own(end, v1));
    let beyond =
        |end: Option<&End>, w: Point3| end.map(|e| e.met.point).filter(|p| (*p - w).length() > 0.0);
    if let Some(from) = beyond(start, w0) {
        to.curves.push((segment(from, w0)?, true));
    }
    let cut = |end: Option<&End>| match end {
        Some(End {
            side: Side::Cut(t), ..
        }) => Some(*t),
        _ => None,
    };
    if straight && (w0 != v0 || w1 != v1) {
        if (w1 - w0).dot(v1 - v0) <= 0.0 {
            return Err(passed());
        }
        let mut c = segment(w0, w1)?;
        c.from = Some(u.edge);
        let carried = |end: Option<&End>| end.is_some_and(|e| matches!(e.side, Side::Carried));
        to.curves.push((c, carried(start) || carried(end)));
    } else {
        let mut curve = u.curve.copy(k)?;
        let (min, max) = (u.interval.min(), u.interval.max());
        let (at_min, at_max) = if u.same {
            (cut(start), cut(end))
        } else {
            (cut(end), cut(start))
        };
        if at_min.is_some() || at_max.is_some() {
            let (t0, t1) = (at_min.unwrap_or(min), at_max.unwrap_or(max));
            if t1 <= t0 {
                return Err(passed());
            }
            curve.trim(k, &mut Extent1d::from_raw(t0, t1), TrimMode::Silent)?;
        }
        let kept = NewCurve {
            from: Some(u.edge),
            curve,
            orientation: u.orientation(),
        };
        to.curves.push((kept, false));
    }
    if let Some(on) = beyond(end, w1) {
        to.curves.push((segment(w1, on)?, true));
    }
    Ok(())
}
