//! Corners of lines that a value edit turned over, kept by walking the values there.
//!
//! A sketch often holds a corner of two lines by their lengths alone, and those allow the corner
//! on either side of the line between the far ends: a bevel dimensioned at each end of a
//! profile's top line leans out or in. A large change of a value, solved in one jump, can land on
//! the other side (#41635). No constraint tells the two apart, so the solve reports success.
//!
//! Where a corner turned, the edit is solved again along the way from the old values to the new:
//! a tiny first step, then from the last two solutions carried on along their secant, over the
//! whole rest of the way or, where that turns a corner too, half of it. That solution is taken
//! only when it turns no corner and no side of a dimension; otherwise the first one stays, as
//! for an edit that has to turn a corner.
use std::collections::BTreeMap;

use cad_values::{Vec2, Vec3};

use super::{
    Analysis, Budget, DrivingValues, Hold, SmoothJoint, SolveReport, Turned, Walked, doubled_joints, flips, solve_from, solved_for, steppable,
    value_at, walked,
};
use crate::model::{ConstraintKind, CurveKind, Sketch};
use crate::union_find::{find, union};

/// A corner that bends by less than twice this (radians), or folds back to within as much of its own
/// line, has no turn: which way it goes is noise.
const CLEAR: f64 = 5e-4;
/// Where more line ends meet than this, no corners are read.
const MOST_ENDS: usize = 8;
/// The walk's first step, as a part of the whole way: small enough to stay on the stored
/// solution's side; the secant of it predicts the rest.
const FIRST_STEP: f64 = 1.0 / 1024.0;
/// Most solves one walk may spend, the first step included: an edit that has to turn a corner spends
/// them all.
const MOST_SOLVES: usize = 8;

/// Two lines that meet, each as its end there and its far end.
type Corner = [(usize, usize); 2];

/// The corners of the drawn lines of `sk` (construction lines have none): lines that share an end
/// point, or whose ends are held coincident.
fn corners(sk: &Sketch) -> Vec<Corner> {
    let n = sk.points.len();
    let mut parent: Vec<usize> = (0..n).collect();
    for c in &sk.constraints {
        if let ConstraintKind::Coincident { p, q } = c.kind
            && !c.driven
            && p < n
            && q < n
        {
            union(&mut parent, p, q);
        }
    }
    let mut meet: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
    for c in sk.curves.iter().filter(|c| !c.construction) {
        if let CurveKind::Line { a, b } = c.kind {
            meet.entry(find(&mut parent, a)).or_default().push((a, b));
            meet.entry(find(&mut parent, b)).or_default().push((b, a));
        }
    }
    let mut out = Vec::new();
    for ends in meet.values().filter(|ends| ends.len() <= MOST_ENDS) {
        for (i, &e) in ends.iter().enumerate() {
            out.extend(ends.iter().skip(i + 1).map(|&f| [e, f]));
        }
    }
    out
}

/// Which way a corner turns with the points at `at`; `None` where its lines are nearly straight
/// or one has no length.
fn turn(corner: &Corner, at: &[Vec2]) -> Option<bool> {
    let [(p, a), (_, b)] = *corner;
    let (p, a, b) = (*at.get(p)?, *at.get(a)?, *at.get(b)?);
    let flat = |p: Vec2| Vec3::new(p.x, p.y, 0.0);
    // The tangent of half the angle the corner turns by.
    let bend = cad_geom::arc_fit::corner_setback(flat(a), flat(p), flat(b))?;
    (bend > CLEAR && bend * CLEAR < 1.0).then(|| cad_geom::polyline::segment_side(b, a, p) > 0.0)
}

fn any_turned(corners: &[Corner], now: &[Vec2], before: &[Vec2]) -> bool {
    corners.iter().any(|c| turn(c, before).zip(turn(c, now)).is_some_and(|(was, is)| was != is))
}

/// Whether a corner of two drawn lines of `solved` turns the other way than with the points at
/// `before` (the same points, where they were).
pub fn turns_a_corner(solved: &Sketch, before: &[Vec2]) -> bool {
    let now: Vec<Vec2> = solved.points.iter().map(|p| p.pos).collect();
    now.len() == before.len() && any_turned(&corners(solved), &now, before)
}

/// The driving dimensions whose value `solved` has other than `stored`, each as its parameter's
/// name (its id when it has none).
fn changed_dimensions(solved: &Sketch, stored: &Sketch) -> Vec<String> {
    solved
        .constraints
        .iter()
        .zip(&stored.constraints)
        .filter(|(c, d)| !c.driven && c.id == d.id)
        .filter_map(|(c, d)| {
            let (new, old) = (c.kind.value()?, d.kind.value()?);
            (new.is_finite() && old.is_finite() && new != old).then(|| c.param.clone().unwrap_or_else(|| c.id.clone()))
        })
        .collect()
}

/// What a value edit turned over, for a note on the sketch: the dimensions it changed and where each
/// corner that turned is now. `None` when no dimension changed, no corner turned, or the two are not
/// the same points and constraints.
pub fn turned_corners(solved: &Sketch, stored: &Sketch) -> Option<(Vec<String>, Vec<Vec2>)> {
    let same = solved.points.len() == stored.points.len()
        && solved.constraints.len() == stored.constraints.len()
        && solved.points.iter().zip(&stored.points).all(|(p, q)| p.id == q.id)
        && solved.constraints.iter().zip(&stored.constraints).all(|(c, d)| c.id == d.id);
    let dimensions = if same { changed_dimensions(solved, stored) } else { Vec::new() };
    if dimensions.is_empty() {
        return None;
    }
    let places = |sk: &Sketch| -> Vec<Vec2> { sk.points.iter().map(|p| p.pos).collect() };
    let (now, before) = (places(solved), places(stored));
    let turned = corners(solved).into_iter().filter(|c| any_turned(std::slice::from_ref(c), &now, &before));
    let at: Vec<Vec2> = turned.filter_map(|[(p, _), _]| now.get(p).copied()).collect();
    (!at.is_empty()).then_some((dimensions, at))
}

/// `sk` is `start` (the stored sketch, solved for the values `old`, with its new values) solved in
/// one jump. When that turned a corner, solve the edit again on the way there (see the module) and
/// put that in `sk`. `None`, and `sk` as it was, when no corner turned or the walk doesn't arrive
/// with every corner and side as it was, and none of `joints` (the smooth joints of `start`) doubled
/// back.
pub(super) fn keep_corners(
    sk: &mut Sketch,
    start: &Sketch,
    old: &DrivingValues,
    joints: &[SmoothJoint],
    analysis: Analysis,
    budget: &mut Budget,
) -> Option<SolveReport> {
    let changed: Vec<(usize, f64, f64)> = start
        .constraints
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let (new, was) = (c.kind.value()?, *old.get(&c.id)?);
            (was != new && was.is_finite() && new.is_finite()).then_some((i, was, new))
        })
        .collect();
    if changed.is_empty() {
        return None;
    }
    let corners = corners(start);
    let before = walked(start);
    if !any_turned(&corners, &walked(sk).0, &before.0)
        || !changed.iter().all(|&(i, was, new)| start.constraints.get(i).is_some_and(|c| steppable(&c.kind, was, new)))
        || !solved_for(start, old)
    {
        return None;
    }
    // The sketch with its values `t` of the way, drawn at `from`.
    let at = |t: f64, from: &Walked| -> Sketch {
        let mut step = start.clone();
        for (p, s) in step.points.iter_mut().zip(&from.0) {
            p.pos = *s;
        }
        for (c, r) in step.curves.iter_mut().zip(&from.1) {
            if let (
                CurveKind::Circle { r: radius, .. } | CurveKind::Ellipse { r: radius, .. } | CurveKind::EllipticalArc { r: radius, .. },
                Some(r),
            ) = (&mut c.kind, r)
            {
                *radius = *r;
            }
        }
        for &(i, was, new) in &changed {
            if let Some(c) = step.constraints.get_mut(i) {
                let value = value_at(&c.kind, was, new, t);
                c.kind.set_value(value);
            }
        }
        step
    };
    let stored = at(0.0, &before);
    // Solved from `from`, its sides and turns those of the last step's points `last`.
    let mut solve = |t: f64, from: &Walked, last: &Walked, step_analysis: Analysis| -> Option<(Sketch, SolveReport)> {
        if budget.numeric_exhausted() {
            return None;
        }
        let mut step = at(t, from);
        let left = budget.numeric_left().unwrap_or(0);
        let mut own = Budget::full().for_edit(left);
        // An edit, not a drag to where `last` is: what nothing ties down may move as a whole.
        let report = solve_from(&mut step, &Hold::default(), Some(&last.0), step_analysis, Some(&[]), &mut own);
        budget.charge_numeric(left.saturating_sub(own.numeric_left().unwrap_or(0)));
        let kept = report.ok()
            && !any_turned(&corners, &walked(&step).0, &before.0)
            && flips(&step, &stored, Turned::Both, 0.0).is_empty()
            && doubled_joints(&step, joints).is_empty();
        kept.then_some((step, report))
    };
    let (first, _) = solve(FIRST_STEP, &before, &before, Analysis::StatusOnly)?;
    let (mut last, mut here) = ((0.0, before.clone()), (FIRST_STEP, walked(&first)));
    let mut next = 1.0;
    for _ in 1..MOST_SOLVES {
        let k = (next - here.0) / (here.0 - last.0);
        let (now, then) = (&here.1, &last.1);
        let ahead: Walked = (
            now.0.iter().zip(&then.0).map(|(s, p)| *s + (*s - *p) * k).collect(),
            now.1.iter().zip(&then.1).map(|(s, p)| s.zip(*p).map(|(s, p)| s + (s - p) * k).or(*s)).collect(),
        );
        match solve(next, &ahead, now, Analysis::StatusOnly) {
            Some((done, report)) if next >= 1.0 => {
                // There: what else the caller asks of the solve is worked out for this one only.
                let there = walked(&done);
                let (done, report) = if analysis == Analysis::StatusOnly { (done, report) } else { solve(1.0, &there, &there, analysis)? };
                *sk = done;
                return Some(report);
            }
            Some((step, _)) => {
                let grown = (next + 2.0 * (next - here.0)).min(1.0);
                last = std::mem::replace(&mut here, (next, walked(&step)));
                next = grown;
            }
            None => next = here.0 + (next - here.0) / 2.0,
        }
    }
    None
}
