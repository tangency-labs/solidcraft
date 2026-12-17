//! Corners of lines that an edit of a dimension's value turned over.
//!
//! Two lines of fixed lengths that meet at a corner leave two places for it (one on each side of
//! the line between their far ends). A solve that starts from the points where they were stored
//! can stop at once on the wrong one: lengthen a profile's top line by 1 mm and a 0.5 mm chamfer
//! below its end finds itself solved already, with its corner turned the other way (the lines
//! it ends then lean the wrong way, a lip where there was a bevel). Nothing in the constraints
//! tells the two places apart, so no solve reports it.
//!
//! This reads the turn of every corner of two lines before and after ([`corner_flips`]), and
//! gives a solve a better start when one turned ([`carried_seed`], [`solve_carried`]): the
//! points that the changed dimension leaves behind start where the end it moves took them
//! to. That start is only tried when a corner turned, and kept only when it turns fewer.

use std::collections::{BTreeMap, VecDeque};

use cad_values::Vec2;
use solidcraft_geom::Ring;
use solidcraft_geom::prelude::*;

use crate::model::{ConstraintKind, CurveKind, Sketch};
use crate::solver::{SolveReport, given_points, side_flips_from_stored};

/// A corner is clear when its lines are at least this far from straight (the sine of the angle
/// between them): nearer, the turn is noise, and a sketch that straightens a corner has not
/// turned it over.
const CLEAR: f64 = 1e-3;

/// A point where more lines meet than this has too many pairs to read.
const MOST_LINES_AT_A_POINT: usize = 8;

/// How far a point may be from where its end took it and still be there (mm).
const LEFT_BEHIND: f64 = 1e-7;

/// A corner that turned over: the point where the two lines meet, and the lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corner {
    pub at: usize,
    pub lines: [usize; 2],
}

/// The sketches hold the same points and constraints, so that they can be compared.
fn aligned(a: &Sketch, b: &Sketch) -> bool {
    a.points.len() == b.points.len()
        && a.curves.len() == b.curves.len()
        && a.constraints.len() == b.constraints.len()
        && a.points.iter().zip(&b.points).all(|(p, q)| p.id == q.id)
        && a.constraints.iter().zip(&b.constraints).all(|(c, d)| c.id == d.id)
}

/// The turn of the two lines `lines` that meet at point `at`: the way round the triangle of their
/// far ends and the corner runs (the sign of its area), when the lines are clearly not straight.
fn turn(sk: &Sketch, at: usize, lines: [usize; 2]) -> Option<f64> {
    let origin = sk.point(at)?;
    let far = |l: usize| -> Option<Vec2> {
        let CurveKind::Line { a, b } = sk.curves.get(l)?.kind else { return None };
        sk.point(if a == at { b } else { a })
    };
    let (f, g) = (far(lines[0])?, far(lines[1])?);
    let size = (f - origin).len() * (g - origin).len();
    if !(size > 1e-12) {
        return None;
    }
    // Twice the area over the lengths of the two sides: the sine of the angle between them.
    let sine = 2.0 * Ring::new(vec![f, origin, g]).signed_area() / size;
    (sine.abs() > CLEAR).then(|| sine.signum())
}

/// The corners of two lines (a line drawn as construction is none) whose turn `solved` has the
/// other way from `stored`, both clear. Empty when the sketches are not the same entities.
pub fn corner_flips(solved: &Sketch, stored: &Sketch) -> Vec<Corner> {
    if !aligned(solved, stored) {
        return Vec::new();
    }
    let mut at: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (l, c) in solved.curves.iter().enumerate() {
        if let CurveKind::Line { a, b } = c.kind
            && a != b
            && !c.construction
        {
            at.entry(a).or_default().push(l);
            at.entry(b).or_default().push(l);
        }
    }
    let mut out = Vec::new();
    for (&p, lines) in &at {
        if lines.len() > MOST_LINES_AT_A_POINT {
            continue;
        }
        for (i, &l) in lines.iter().enumerate() {
            for &m in lines.iter().skip(i + 1) {
                if let (Some(was), Some(now)) = (turn(stored, p, [l, m]), turn(solved, p, [l, m]))
                    && was != now
                {
                    out.push(Corner { at: p, lines: [l, m] });
                }
            }
        }
    }
    out
}

/// The two points a dimension measures between, for the dimensions that move one end of a
/// chain of lines away from the other.
fn measured(sk: &Sketch, kind: &ConstraintKind) -> Option<(usize, usize)> {
    match *kind {
        ConstraintKind::Length { l, .. } => match sk.curves.get(l)?.kind {
            CurveKind::Line { a, b } => Some((a, b)),
            _ => None,
        },
        ConstraintKind::Distance { p, q, .. } | ConstraintKind::DistanceX { p, q, .. } | ConstraintKind::DistanceY { p, q, .. } => Some((p, q)),
        _ => None,
    }
}

/// The driving dimensions whose value `solved` has other than `stored`, each as its parameter's
/// name (its id when it has none).
pub fn changed_dimensions(solved: &Sketch, stored: &Sketch) -> Vec<String> {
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

/// A start for a solve again of `solved` (the stored sketch with new values, solved from where it
/// was stored) when a corner of it turned over ([`corner_flips`]): `solved`'s points, and the points
/// a changed dimension left behind, where the end that moved took them to. A dimension (a line's
/// length, a distance) moves one end by the amount it changed; what hangs from that end, along the
/// curves and not past the dimension's own line, a fixed or linked point, or a point in `held`,
/// moves with it, as far as it did not move. `None` when no corner turned, or no dimension moved
/// an end.
pub fn carried_seed(solved: &Sketch, stored: &Sketch, held: &[usize]) -> Option<Vec<Vec2>> {
    if !aligned(solved, stored) || changed_dimensions(solved, stored).is_empty() || corner_flips(solved, stored).is_empty() {
        return None;
    }
    let n = solved.points.len();
    let moved = |i: usize| match (solved.points.get(i), stored.points.get(i)) {
        (Some(now), Some(was)) => now.pos - was.pos,
        _ => Vec2::new(0.0, 0.0),
    };
    let given = given_points(solved);
    let barrier = |i: usize| given.get(i).copied().unwrap_or(true) || held.contains(&i);
    let mut next: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (l, c) in solved.curves.iter().enumerate() {
        if let Some((a, b)) = c.kind.ends()
            && a < n
            && b < n
            && a != b
        {
            next[a].push((b, l));
            next[b].push((a, l));
        }
    }
    let mut seed: Vec<Vec2> = solved.points.iter().map(|p| p.pos).collect();
    let mut carried = false;
    // The ends of every dimension that changed: each is placed by its own dimension, so another
    // dimension's carrying leaves them alone.
    let ends: Vec<usize> = solved
        .constraints
        .iter()
        .zip(&stored.constraints)
        .filter(|(c, d)| !c.driven && c.kind.value() != d.kind.value())
        .filter_map(|(c, _)| measured(solved, &c.kind))
        .flat_map(|(p, q)| [p, q])
        .collect();
    for (c, d) in solved.constraints.iter().zip(&stored.constraints) {
        if c.driven {
            continue;
        }
        let (Some(new), Some(old)) = (c.kind.value(), d.kind.value()) else { continue };
        if !(new.is_finite() && old.is_finite()) || new == old {
            continue;
        }
        let Some((p, q)) = measured(solved, &c.kind).filter(|&(p, q)| p < n && q < n) else { continue };
        let (dp, dq) = (moved(p), moved(q));
        let (origin, end, shift) = if dp.len() <= dq.len() { (p, q, dq) } else { (q, p, dp) };
        if shift.len() <= LEFT_BEHIND {
            continue;
        }
        let own = if let ConstraintKind::Length { l, .. } = c.kind { Some(l) } else { None };
        let mut seen = vec![false; n];
        seen[origin] = true;
        seen[end] = true;
        let mut queue = VecDeque::from([end]);
        while let Some(i) = queue.pop_front() {
            for &(j, l) in &next[i] {
                if seen[j] || Some(l) == own || barrier(j) {
                    continue;
                }
                seen[j] = true;
                // A point the solve left where it was, or moved by less than the end did (the
                // chamfer's corner in the other place, short of the end by the chamfer's size),
                // starts where the end took it.
                if !ends.contains(&j) && (moved(j) - shift).len() > LEFT_BEHIND {
                    seed[j] = stored.points[j].pos + shift;
                    carried = true;
                }
                queue.push_back(j);
            }
        }
    }
    carried.then_some(seed)
}

/// Solve `sk` (solved from `stored`'s points for new values, a corner of it turned over) again
/// from the start [`carried_seed`] gives, with `solve` (the solve the caller made, on the sketch
/// handed to it), and keep that solution when it keeps every orientation, turns over no side of a
/// dimension that `sk`'s solution did not, and turns fewer corners over. `None` (and `sk` as it was) when nothing turned, no start was found, or the
/// second solve is no better: then a corner that turned stays so, as the constraints allow it.
pub fn solve_carried(sk: &mut Sketch, stored: &Sketch, held: &[usize], solve: impl FnOnce(&mut Sketch) -> SolveReport) -> Option<SolveReport> {
    let seed = carried_seed(sk, stored, held)?;
    let turned = corner_flips(sk, stored).len();
    let mut trial = sk.clone();
    for (p, at) in trial.points.iter_mut().zip(&seed) {
        if !p.fixed {
            p.pos = *at;
        }
    }
    let report = solve(&mut trial);
    // The second solve starts from points no solution put there: a side of a dimension it turned
    // over that the first did not is a worse result, not a better one.
    let sides = side_flips_from_stored(sk, stored);
    let no_new_side = side_flips_from_stored(&trial, stored).iter().all(|id| sides.contains(id));
    if report.keeps_orientation() && no_new_side && corner_flips(&trial, stored).len() < turned {
        *sk = trial;
        Some(report)
    } else {
        None
    }
}

/// What a value edit turned over, for a note on the sketch: the dimensions it changed and a point
/// at each corner that turned. `None` when no dimension changed or no corner turned.
pub fn turned_corners(solved: &Sketch, stored: &Sketch) -> Option<(Vec<String>, Vec<Vec2>)> {
    let dimensions = changed_dimensions(solved, stored);
    if dimensions.is_empty() {
        return None;
    }
    let at: Vec<Vec2> = corner_flips(solved, stored).iter().filter_map(|c| solved.point(c.at)).collect();
    (!at.is_empty()).then_some((dimensions, at))
}
