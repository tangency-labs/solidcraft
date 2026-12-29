//! Where a fillet's radius edit starts its solve (#33363). The solver takes the smallest step to
//! the new radius over every free point, and sharing the change between the arc and the far ends
//! of its lines is a smaller step than sliding the arc's ends along them: undimensioned lines
//! tilt. The start here has the arc at its new radius between the same two lines, so where
//! nothing else ties the corner it is already the solution and only the arc and its ends move.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cad_values::Vec2;

use crate::ENDPOINT_JOIN_TOL;
use crate::model::{ConstraintKind, CurveKind, Sketch};

/// An arc tangent to a line at each end, and where its new radius puts it.
struct Fillet {
    /// The arc's centre and ends, with their new positions.
    moves: [(usize, Vec2); 3],
    /// Each line's end on the arc, and its far end.
    ends: [(usize, usize); 2],
    lines: [usize; 2],
}

/// `sk` with the fillets whose radius differs from `old` (the value each constraint was solved for)
/// moved to their new radius between their lines.
pub(crate) struct AtNewRadii {
    /// Every one of them, whatever else is tied to it. Only good where a solve leaves each point
    /// where it is: a dimension on a line then agrees with the move, and otherwise it does not.
    /// `None` when it would be the same as `start`.
    pub in_place: Option<Sketch>,
    /// Those that nothing else holds: where the solve starts.
    pub start: Option<Sketch>,
}

/// The two moves of `sk`'s fillets. A fillet whose new ends would run past a line's far end is left
/// alone in both.
pub(crate) fn at_new_radii(sk: &Sketch, old: &[Option<f64>]) -> AtNewRadii {
    let radii = edited_radii(sk, old);
    if radii.is_empty() {
        return AtNewRadii { in_place: None, start: None };
    }
    let held = held_points(sk);
    let free = |arc: usize, f: &Fillet| is_free(sk, arc, f, &held);
    let locked = sk.locked_points();
    let unlocked = |_: usize, f: &Fillet| f.moves.iter().all(|(p, _)| locked.get(*p) == Some(&false));
    let (every, some) = (moved(sk, &radii, unlocked), moved(sk, &radii, free));
    let same = every.as_ref().map(|(_, n)| *n) == some.as_ref().map(|(_, n)| *n);
    AtNewRadii { in_place: every.filter(|_| !same).map(|(sk, _)| sk), start: some.map(|(sk, _)| sk) }
}

/// `sk` with the fillets `may` allows at their new radius, and how many there are; `None` for none.
fn moved(sk: &Sketch, radii: &BTreeMap<usize, f64>, may: impl Fn(usize, &Fillet) -> bool) -> Option<(Sketch, usize)> {
    let mut fillets: Vec<Fillet> = radii.iter().filter_map(|(&arc, &radius)| fillet(sk, arc, radius).filter(|f| may(arc, f))).collect();
    // A line rounded at both ends has to have room for both new radii.
    loop {
        let at: HashMap<usize, Vec2> = fillets.iter().flat_map(|f| f.moves).collect();
        let was = |p: usize| sk.point(p).unwrap_or_default();
        let now = |p: usize| at.get(&p).copied().unwrap_or_else(|| was(p));
        let kept = |&(near, far): &(usize, usize)| cad_geom::sketch::runs_along(now(near), now(far), was(near), was(far), ENDPOINT_JOIN_TOL);
        let before = fillets.len();
        let fits: Vec<bool> = fillets.iter().map(|f| f.ends.iter().all(kept)).collect();
        let mut fits = fits.into_iter();
        fillets.retain(|_| fits.next().unwrap_or(false));
        if fillets.len() == before {
            break;
        }
    }
    if fillets.is_empty() {
        return None;
    }
    let mut out = sk.clone();
    for (p, to) in fillets.iter().flat_map(|f| f.moves) {
        if let Some(p) = out.points.get_mut(p) {
            p.pos = to;
        }
    }
    Some((out, fillets.len()))
}

/// The new radius of each curve a changed Radius or Diameter drives, itself or through Equal.
fn edited_radii(sk: &Sketch, old: &[Option<f64>]) -> BTreeMap<usize, f64> {
    let mut radii = BTreeMap::new();
    for (c, was) in sk.constraints.iter().zip(old).filter(|(c, _)| !c.driven) {
        let (curve, value, radius) = match c.kind {
            ConstraintKind::Radius { c, value } => (c, value, value),
            ConstraintKind::Diameter { c, value } => (c, value, 0.5 * value),
            _ => continue,
        };
        if was.is_some_and(|was| was != value) {
            radii.insert(curve, radius);
        }
    }
    if radii.is_empty() {
        return radii;
    }
    let mut equal: HashMap<usize, Vec<usize>> = HashMap::new();
    for c in sk.constraints.iter().filter(|c| !c.driven) {
        if let ConstraintKind::Equal { a, b } = c.kind {
            equal.entry(a).or_default().push(b);
            equal.entry(b).or_default().push(a);
        }
    }
    let mut queue: Vec<(usize, f64)> = radii.iter().map(|(c, r)| (*c, *r)).collect();
    while let Some((curve, radius)) = queue.pop() {
        for &next in equal.get(&curve).into_iter().flatten() {
            if let std::collections::btree_map::Entry::Vacant(slot) = radii.entry(next) {
                slot.insert(radius);
                queue.push((next, radius));
            }
        }
    }
    radii
}

/// The points a fillet's edit does not place: fixed and linked ones, and those that follow a
/// group, a pattern or an offset.
fn held_points(sk: &Sketch) -> BTreeSet<usize> {
    let mut held: BTreeSet<usize> = sk.locked_points().iter().enumerate().filter_map(|(i, locked)| locked.then_some(i)).collect();
    for f in sk.frame_rows() {
        held.extend([f.o, f.x]);
        held.extend(f.points.iter().map(|(p, _)| *p));
    }
    held.extend(sk.driven_patterns().iter().flat_map(|(p, _)| p.reads().0));
    held.extend(sk.driven_offsets().iter().flat_map(|(_, o)| o.reads().0));
    held
}

/// Curve `arc` as a fillet moved to `radius`: an arc sharing each end with one line tangent to it.
fn fillet(sk: &Sketch, arc: usize, radius: f64) -> Option<Fillet> {
    let CurveKind::Arc { c, a, b } = sk.curves.get(arc)?.kind else { return None };
    // The line tangent to the arc that ends at `p`, as (line, its far end).
    let side = |p: usize| {
        sk.constraints.iter().filter(|c| !c.driven).find_map(|k| {
            let line = match k.kind {
                ConstraintKind::Tangent { a: l, b: r } | ConstraintKind::Tangent { a: r, b: l } if r == arc => l,
                _ => return None,
            };
            match sk.curves.get(line)?.kind {
                CurveKind::Line { a, b } if a == p && b != p => Some((line, b)),
                CurveKind::Line { a, b } if b == p && a != p => Some((line, a)),
                _ => None,
            }
        })
    };
    let ((line_a, far_a), (line_b, far_b)) = (side(a)?, side(b)?);
    if line_a == line_b {
        return None;
    }
    let at = |p: usize| sk.point(p);
    let (centre, [to_a, to_b]) = cad_geom::sketch::corner_at_radius(at(c)?, [(at(a)?, at(far_a)?), (at(b)?, at(far_b)?)], radius)?;
    Some(Fillet { moves: [(c, centre), (a, to_a), (b, to_b)], ends: [(a, far_a), (b, far_b)], lines: [line_a, line_b] })
}

/// Whether nothing but the lines' own directions and places ties the three points of fillet `f`
/// (curve `arc`) that move.
fn is_free(sk: &Sketch, arc: usize, f: &Fillet, held: &BTreeSet<usize>) -> bool {
    let ([(c, _), (a, _), (b, _)], [line_a, line_b]) = (f.moves, f.lines);
    if [c, a, b].iter().any(|p| held.contains(p)) {
        return false;
    }
    let shared = |i: usize, kind: &CurveKind| i != arc && (kind.uses(c) || kind.uses(a) && i != line_a || kind.uses(b) && i != line_b);
    if sk.curves.iter().enumerate().any(|(i, k)| shared(i, &k.kind)) {
        return false;
    }
    sk.constraints.iter().filter(|k| !k.driven).all(|k| {
        let (points, curves) = k.kind.indices();
        if points.iter().any(|p| [c, a, b].contains(p)) {
            return false;
        }
        let on_arc = curves.contains(&arc);
        if !on_arc && !curves.contains(&line_a) && !curves.contains(&line_b) {
            return true;
        }
        match k.kind {
            ConstraintKind::Radius { .. } | ConstraintKind::Diameter { .. } => true,
            // Equal radii, not equal lengths.
            ConstraintKind::Equal { .. } => on_arc,
            ConstraintKind::Tangent { .. } => !on_arc || curves.contains(&line_a) || curves.contains(&line_b),
            // These read where a line lies, not where it ends.
            ConstraintKind::Horizontal { .. }
            | ConstraintKind::Vertical { .. }
            | ConstraintKind::Parallel { .. }
            | ConstraintKind::Perpendicular { .. }
            | ConstraintKind::Collinear { .. }
            | ConstraintKind::PointOnCurve { .. }
            | ConstraintKind::PointLineDistance { .. }
            | ConstraintKind::LineAngle { .. }
            | ConstraintKind::Angle { .. }
            | ConstraintKind::Symmetric { .. }
            | ConstraintKind::SymmetricLines { .. } => !on_arc,
            _ => false,
        }
    })
}
