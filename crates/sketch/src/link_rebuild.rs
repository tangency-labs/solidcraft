//! Rebuilding a link whose shape changed ([`Sketch::update_link`]) without losing what the
//! sketch's own geometry held on it. The new entities are made first; the sketch's curves and
//! constraints on the old ones move to the new ones that match them (the same corner, the same
//! circle, the same side or the piece of it that is left); only then do the old ones go.
use cad_geom::det::DetMath;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::FRAC_PI_2;

use cad_values::Vec2;
use solidcraft_geom::Aabb2;
use solidcraft_geom::prelude::*;

use super::{LCurve, Layout, curve_points, pair_by_radius, point_roles, radii_apart, same_shape};
use crate::model::{ConstraintKind, CurveKind, Result, Sketch};

/// Positions closer than this, relative to their distance from the origin, are one place.
const TOL: f64 = 1e-6;
/// How near a right angle (radians, a cosine within about 1e-6 of 0) a face-named line may turn
/// and still say which way it runs ([`face_curve_identities`]).
const PERPENDICULAR: f64 = 1e-6;

/// Centres of a link's circles closer than this, times one plus the smaller radius, are one
/// centre when circles are matched. Circles fitted to the section of a body of revolution come
/// back about one point where its faces are cylinders, cones and tori, and where they are
/// splines about points some 1e-5 mm apart (6e-7 of their radius of 18 mm).
const CONCENTRIC: f64 = 1e-5;

/// Most (old point, new point) pairs compared to match points, and most circles compared to match
/// circles ([`circle_map`]); past it nothing is matched, or no more circles are.
const MAX_MATCH_WORK: usize = 4_000_000;

/// Coarsely, what a point is to the curves that use it ([`point_roles`]): a centre, an end,
/// another point of a curve (a conic's apex, an ellipse's major point, a spline's inner point)
/// or a point on its own. A point is only matched with one of its kind.
fn kind_of(roles: &[usize; 10]) -> u8 {
    let any = |of: &[usize]| of.iter().any(|i| roles.get(*i).is_some_and(|n| *n > 0));
    if any(&[1, 2, 6]) {
        0
    } else if any(&[0, 3, 4, 8]) {
        1
    } else if any(&[5, 7, 9]) {
        2
    } else {
        3
    }
}

/// How deep the loops of a face's boundary each old and each new curve is on lie
/// ([`super::loops::depths`]): a curve only becomes one as deep as it was.
pub(super) type Depths = (Vec<usize>, Vec<usize>);

/// The kinds of the points of `curves` ([`kind_of`]), told apart by whether a point is on the
/// outer loop, on a hole or on both when the `depths` of the curves are known.
fn point_kinds(curves: &[LCurve], points: usize, depths: Option<&[usize]>) -> Vec<u8> {
    let mut kinds: Vec<u8> = point_roles(curves, points).iter().map(kind_of).collect();
    for (curve, depth) in curves.iter().zip(depths.unwrap_or_default()) {
        for p in curve_points(curve) {
            if let Some(kind) = kinds.get_mut(p) {
                *kind |= if *depth == 0 { 4 } else { 8 };
            }
        }
    }
    kinds
}

/// The new point (an index into `new`) each `needed` old point becomes: the one of its kind
/// where it was (it did not move), else the one of its kind nearest to where it was relative
/// to the whole link (the link grew or shrank around it), when that one is clearly the nearest.
/// Two old points never become one new point.
fn match_points(old: &[Vec2], old_kind: &[u8], new: &[Vec2], new_kind: &[u8], needed: &[usize]) -> Vec<Option<usize>> {
    let mut map = vec![None; old.len()];
    if needed.len().saturating_mul(new.len()) > MAX_MATCH_WORK {
        return map;
    }
    let (old_box, new_box): (Aabb2, Aabb2) = (old.iter().copied().collect(), new.iter().copied().collect());
    // (old, new, found where it was)
    let mut claims: Vec<(usize, usize, bool)> = Vec::new();
    for &k in needed {
        let (Some(p), Some(kind)) = (old.get(k), old_kind.get(k)) else { continue };
        let candidates = || new.iter().enumerate().filter(|(i, _)| new_kind.get(*i) == Some(kind));
        if let Some((i, _)) = candidates().find(|(_, q)| q.dist(*p) <= TOL * (1.0 + p.len())) {
            claims.push((k, i, true));
            continue;
        }
        let at = old_box.relative(*p);
        let (mut best, mut second): (Option<(usize, f64)>, f64) = (None, f64::INFINITY);
        for (i, q) in candidates() {
            let d = new_box.relative(*q).dist(at);
            match best {
                Some((_, b)) if d >= b => second = second.min(d),
                _ => {
                    second = best.map_or(second, |(_, b)| b);
                    best = Some((i, d));
                }
            }
        }
        if let Some((i, d)) = best
            && d < 0.1
            && d < second * 0.5
        {
            claims.push((k, i, false));
        }
    }
    // Per new point: (claims found where they were, all claims).
    let mut count: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for &(_, i, exact) in &claims {
        let n = count.entry(i).or_default();
        n.0 += usize::from(exact);
        n.1 += 1;
    }
    for &(k, i, exact) in &claims {
        // A point found where it was wins over one found by its place in the link.
        let (found, all) = count.get(&i).copied().unwrap_or_default();
        let rivals = if exact { found } else { all }.saturating_sub(1);
        if rivals == 0
            && let Some(slot) = map.get_mut(k)
        {
            *slot = Some(i);
        }
    }
    map
}

/// How long the part of segment `u`–`w` along segment `p`–`q` is, when `u`–`w` lies on the line
/// through `p` and `q`; else 0.
fn overlap(p: Vec2, q: Vec2, u: Vec2, w: Vec2) -> f64 {
    let Some(dir) = (q - p).normalized() else { return 0.0 };
    let tol = TOL * (1.0 + p.len().max(q.len()));
    if (u - p).cross(dir).abs() > tol || (w - p).cross(dir).abs() > tol {
        return 0.0;
    }
    let (tu, tw) = ((u - p).dot(dir), (w - p).dot(dir));
    let (lo, hi) = (tu.min(tw).max(0.0), tu.max(tw).min(p.dist(q)));
    if hi - lo > tol { hi - lo } else { 0.0 }
}

/// The new whole circle (an index into `lay.curves`) old arc `c` lies on: the one circle about
/// the point `c`'s centre became, of `c`'s radius. A closed circular edge was once read as its
/// two halves and is one circle now; both halves lie on it.
fn circle_of_arc(c: &LCurve, old: &[Vec2], map: &[Option<usize>], lay: &Layout) -> Option<usize> {
    let LCurve::Arc(centre, a, _) = *c else { return None };
    let new_centre = map.get(centre).copied().flatten()?;
    let radius = old.get(centre)?.dist(*old.get(a)?);
    let tol = TOL * (1.0 + radius);
    only(lay.curves.iter().enumerate().filter(|(_, n)| matches!(n, LCurve::Circle(x, r) if *x == new_centre && (r - radius).abs() <= tol)))
        .map(|(j, _)| j)
}

/// The new arc (an index into `lay.curves`) old arc `c` is when its centre became a different
/// point: the one arc between the points `c`'s ends became whose centre is where `c`'s was (or
/// where the point `c`'s centre became is). Two concentric arcs saved on one centre point can be
/// read again with centres apart by more than the layout merges but within [`TOL`] (#20280: a
/// shelled wall's rim and its outer rim); the old centre becomes only one of the two, and the
/// other arc is still the same arc.
fn arc_about_same_centre(c: &LCurve, old: &[Vec2], map: &[Option<usize>], lay: &Layout) -> Option<usize> {
    let LCurve::Arc(centre, a, b) = *c else { return None };
    let (ma, mb) = (map.get(a).copied().flatten()?, map.get(b).copied().flatten()?);
    let was = *old.get(centre)?;
    let became = map.get(centre).copied().flatten().and_then(|i| lay.pts.get(i)).copied();
    let near = |p: Vec2, q: Vec2| p.dist(q) <= TOL * (1.0 + p.len().max(q.len()));
    only(lay.curves.iter().enumerate().filter(|(_, n)| {
        matches!(**n, LCurve::Arc(x, y, z) if y == ma && z == mb
            && lay.pts.get(x).is_some_and(|p| near(*p, was) || became.is_some_and(|q| near(*p, q))))
    }))
    .map(|(j, _)| j)
}

/// The one item of `items`, if there is exactly one.
pub(super) fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    match (items.next(), items.next()) {
        (Some(x), None) => Some(x),
        _ => None,
    }
}

/// Whether circles of radii `r` and `s` about `p` and `q` are about one centre: within
/// [`CONCENTRIC`] times one plus the smaller radius.
fn concentric(p: Vec2, r: f64, q: Vec2, s: f64) -> bool {
    p.dist(q) <= CONCENTRIC * (1.0 + r.abs().min(s.abs()))
}

/// A circle that takes part in matching: its index, centre point, centre and radius.
type Circle = (usize, usize, Vec2, f64);

/// Circles by radius class and centre cell. A circle of radius r is in class floor(log2(1 + |r|)),
/// whose cells have the side [`CONCENTRIC`] × 2^(class + 1): no smaller than the distance
/// [`concentric`] allows between its centre and any other circle's. A link's geometry lies within
/// [`crate::MAX_COORD`], so there are at most 31 classes and no cell index saturates.
type CircleGrid = BTreeMap<(i32, i64, i64), Vec<Circle>>;

/// The radius class of a circle of radius `r` ([`CircleGrid`]).
fn circle_class(r: f64) -> i32 {
    (1.0 + r.abs()).det_log2().floor().clamp(0.0, 1000.0) as i32
}

/// The side of the cells of radius class `class` ([`CircleGrid`]).
fn class_side(class: i32) -> f64 {
    CONCENTRIC * 2f64.det_powi(class.saturating_add(1))
}

/// The cell of side `side` point `p` is in (`as` saturates far out).
fn cell_of(p: Vec2, side: f64) -> (i64, i64) {
    ((p.x / side).floor() as i64, (p.y / side).floor() as i64)
}

/// The circles of `curves` that `keep` lets take part ([`CircleGrid`]).
fn circle_grid(curves: &[LCurve], pts: &[Vec2], keep: &dyn Fn(usize) -> bool) -> CircleGrid {
    let mut grid = CircleGrid::new();
    for (k, c) in curves.iter().enumerate() {
        if let LCurve::Circle(x, r) = *c
            && keep(k)
            && let Some(p) = pts.get(x)
        {
            let class = circle_class(r);
            let (i, j) = cell_of(*p, class_side(class));
            grid.entry((class, i, j)).or_default().push((k, x, *p, r));
        }
    }
    grid
}

/// The circles of `grid` in the cells around point `p`, in each radius class of `classes`: every
/// circle [`concentric`] with one about `p` is among them. It looks in 9 cells a class.
fn around<'a>(grid: &'a CircleGrid, classes: &'a BTreeSet<i32>, p: Vec2) -> impl Iterator<Item = &'a Circle> {
    classes
        .iter()
        .flat_map(move |&class| {
            let (x, y) = cell_of(p, class_side(class));
            (-1..=1).flat_map(move |dx| (-1..=1).map(move |dy| (class, x.saturating_add(dx), y.saturating_add(dy))))
        })
        .filter_map(|k| grid.get(&k))
        .flatten()
}

/// The new circle (an index into `lay.curves`) each old circle `pick` names (indices into `cur`)
/// becomes, among the new circles not `taken`, family by family: the old circles [`concentric`]
/// with one, and the new ones on the points their centres became or concentric with the first of
/// those (with the seed's centre, where none became a point), paired by radius
/// ([`pair_by_radius`]), a circle `held` before one nothing holds. The `context` circles are in the
/// families but not paired, and a circle whose radius is not told from one of theirs is not paired
/// either (a circle the held pass could not tell from a held one). Families are seeded in the order
/// of the old circles; where some are held, only from held circles, and only the held circles keep
/// their pairs. Circles are looked for in the cells about a centre ([`around`]), so the work grows
/// with the number of circles; past [`MAX_MATCH_WORK`] cells and circles looked at, no more
/// families are matched. Concentric circles fitted about one point and read again about centres
/// some 1e-5 mm apart, or the other way round, are still each other's, and no two old circles
/// become one new one.
fn circle_map(
    cur: &[LCurve],
    old: &[Vec2],
    map: &[Option<usize>],
    lay: &Layout,
    pick: &BTreeSet<usize>,
    held: &BTreeSet<usize>,
    context: &BTreeSet<usize>,
    taken: &BTreeSet<usize>,
) -> BTreeMap<usize, usize> {
    let olds = circle_grid(cur, old, &|k| pick.contains(&k) || context.contains(&k));
    let news = circle_grid(&lay.curves, &lay.pts, &|j| !taken.contains(&j));
    let classes = |grid: &CircleGrid| grid.keys().map(|k| k.0).collect::<BTreeSet<i32>>();
    let (old_classes, new_classes) = (classes(&olds), classes(&news));
    let mut seeds: Vec<&Circle> = olds.values().flatten().collect();
    seeds.sort_by_key(|o| o.0);
    let (mut grouped, mut used, mut out) = (BTreeSet::new(), BTreeSet::new(), BTreeMap::new());
    let mut work = 0usize;
    'families: for &&(k, _, at, r) in &seeds {
        if grouped.contains(&k) || !pick.contains(&k) || !(held.is_empty() || held.contains(&k)) {
            continue;
        }
        if work > MAX_MATCH_WORK {
            break;
        }
        let mut seen = 9 * old_classes.len();
        let mut family: Vec<&Circle> =
            around(&olds, &old_classes, at).inspect(|_| seen += 1).filter(|o| !grouped.contains(&o.0) && concentric(o.2, o.3, at, r)).collect();
        family.sort_by_key(|o| o.0);
        family.dedup_by_key(|o| o.0);
        grouped.extend(family.iter().map(|o| o.0));
        // The `context` circles are not paired, and neither is one whose radius is not told from
        // one of theirs.
        let shaped: Vec<f64> = family.iter().filter(|o| context.contains(&o.0)).map(|o| o.3).collect();
        family.retain(|o| !context.contains(&o.0) && shaped.iter().all(|s| radii_apart(o.3, *s)));
        // The points the family's centres became; the first of them is where it is now, or where
        // the seed's was when none became a point (centres that merge or split where the section
        // did not move are found where they were, and no new point stands for them).
        let on: BTreeSet<usize> = family.iter().filter_map(|o| map.get(o.1).copied().flatten()).collect();
        let to = family.iter().find_map(|o| map.get(o.1).copied().flatten()).and_then(|i| lay.pts.get(i)).copied().unwrap_or(at);
        let starts: Vec<Vec2> = if on.is_empty() { vec![to] } else { on.iter().filter_map(|i| lay.pts.get(*i)).copied().collect() };
        let mut fresh: BTreeMap<usize, f64> = BTreeMap::new();
        for p in starts {
            seen += 9 * new_classes.len();
            for n in around(&news, &new_classes, p) {
                seen += 1;
                if work.saturating_add(seen) > MAX_MATCH_WORK {
                    break 'families;
                }
                if !used.contains(&n.0) && (on.contains(&n.1) || concentric(n.2, n.3, to, r)) {
                    fresh.insert(n.0, n.3);
                }
            }
        }
        work = work.saturating_add(seen);
        if work > MAX_MATCH_WORK {
            break;
        }
        let fresh: Vec<(usize, f64)> = fresh.into_iter().collect();
        let family: Vec<(usize, f64, bool)> = family.iter().map(|o| (o.0, o.3, held.contains(&o.0))).collect();
        // Where some are held, the free circles of their families wait for the circles nothing
        // holds, which are matched to what the held ones leave.
        for (i, j) in pair_by_radius(&family, &fresh).unwrap_or_default().into_iter().filter(|(i, _)| held.is_empty() || held.contains(i)) {
            used.insert(j);
            out.insert(i, j);
        }
    }
    out
}

/// The new curve (an index into `lay.curves`) old curve `k` of `cur` becomes, and whether it is
/// only a piece of the line it was: for a circle the one `circles` gives it ([`circle_map`]);
/// else the curve of the same kind on the points its points became, for an arc without one the
/// arc between the same ends about the same centre ([`arc_about_same_centre`]) or else the
/// whole circle it lies on ([`circle_of_arc`], a piece too), or for a line without one, the
/// longest new line along it (where it was, or between the points its ends became). Only a new
/// curve `same_loop` allows for `k` is taken.
fn match_curve(
    k: usize,
    cur: &[LCurve],
    circles: &BTreeMap<usize, usize>,
    old: &[Vec2],
    map: &[Option<usize>],
    lay: &Layout,
    same_loop: &dyn Fn(usize, usize) -> bool,
) -> Option<(usize, bool)> {
    let c = cur.get(k)?;
    if let LCurve::Circle(..) = c {
        return circles.get(&k).filter(|j| same_loop(k, **j)).map(|j| (*j, false));
    }
    let mapped: Option<Vec<usize>> = curve_points(c).iter().map(|p| map.get(*p).copied().flatten()).collect();
    if let Some(m) = &mapped {
        let hit = only(lay.curves.iter().enumerate().filter(|(j, n)| {
            let at = curve_points(n);
            same_loop(k, *j) && same_shape(c, n) && (at == *m || matches!(c, LCurve::Line(..)) && at.iter().rev().eq(m.iter()))
        }));
        if let Some((j, _)) = hit {
            return Some((j, false));
        }
    }
    if let Some(j) = arc_about_same_centre(c, old, map, lay).filter(|j| same_loop(k, *j)) {
        return Some((j, false));
    }
    if let Some(j) = circle_of_arc(c, old, map, lay).filter(|j| same_loop(k, *j)) {
        return Some((j, true));
    }
    let LCurve::Line(a, b) = *c else { return None };
    let (p, q) = (*old.get(a)?, *old.get(b)?);
    let ends = match mapped.as_deref() {
        Some([x, y]) => lay.pts.get(*x).zip(lay.pts.get(*y)),
        _ => None,
    };
    let mut best: Option<(usize, f64)> = None;
    for (j, n) in lay.curves.iter().enumerate().filter(|(j, _)| same_loop(k, *j)) {
        let LCurve::Line(x, y) = *n else { continue };
        let (Some(u), Some(w)) = (lay.pts.get(x), lay.pts.get(y)) else { continue };
        let along = overlap(p, q, *u, *w).max(ends.map_or(0.0, |(p2, q2)| overlap(*p2, *q2, *u, *w)));
        if along > 0.0 && best.is_none_or(|(_, o)| along > o) {
            best = Some((j, along));
        }
    }
    best.map(|(j, _)| (j, true))
}

/// Does `k` depend on where line `c` ends, not only on the line it lies on? It cannot move to a
/// piece of `c` then.
fn needs_whole_line(k: &ConstraintKind, c: usize) -> bool {
    use ConstraintKind::*;
    match *k {
        Midpoint { l, .. } | Length { l, .. } => l == c,
        Equal { a, b } | Smooth { a, b } | SlotOverallLength { a, b, .. } => a == c || b == c,
        _ => false,
    }
}

/// Does `k` depend on where arc `c` ends, not only on the circle it lies on? It cannot move to
/// that whole circle then.
pub(super) fn needs_arc_ends(k: &ConstraintKind, c: usize) -> bool {
    use ConstraintKind::*;
    match *k {
        Midpoint { l, .. } => l == c,
        ArcSweep { c: x, .. } | ArcLength { c: x, .. } | PointAlong { c: x, .. } => x == c,
        Smooth { a, b } | SlotOverallLength { a, b, .. } => a == c || b == c,
        _ => false,
    }
}

/// Twice the signed area a closed spline's control polygon encloses (its start, its inner points,
/// back to the start): positive where it turns anticlockwise. `None` for another curve or a point
/// it does not have.
pub(super) fn spline_turn(c: &LCurve, pts: &[Vec2]) -> Option<f64> {
    let LCurve::Spline(a, _, f, n, ..) = *c else { return None };
    let ring: Vec<Vec2> = std::iter::once(a).chain(f..f + n).map(|k| pts.get(k).copied()).collect::<Option<_>>()?;
    let next = ring.iter().skip(1).chain(ring.first());
    Some(ring.iter().zip(next).map(|(p, q)| p.x * q.y - q.x * p.y).sum())
}

/// Names have already fixed a one-to-one whole-edge correspondence. Returns
/// `old_curve_idx -> (fresh_curve_idx, direction)` where `direction` is `Some(reversed)` when
/// traversal direction is witnessed and `None` when a moved open curve's direction is not yet
/// established (so offsets never silently assume unchanged orientation; #29086).
/// Pieces of an Intersect section that exact face names pair (`by_face`) are paired by
/// [`face_curve_identities`] instead.
fn named_curve_identities(
    cur: &[LCurve],
    old: &[Vec2],
    lay: &Layout,
    names: &[(usize, usize)],
    by_face: bool,
) -> BTreeMap<usize, (usize, Option<bool>)> {
    if by_face {
        return face_curve_identities(cur, old, lay, names);
    }
    let old_all = old;
    let ends = |c: &LCurve| match *c {
        LCurve::Line(a, b) | LCurve::Arc(_, a, b) | LCurve::Conic(a, b, ..) | LCurve::Spline(a, b, ..) => Some([a, b]),
        _ => None,
    };
    names
        .iter()
        .filter_map(|&(i, j)| {
            let (a, b) = (cur.get(i)?, lay.curves.get(j)?);
            // Canonically oriented curves (CCW arcs, circles, ellipses) keep their orientation
            // whenever they keep their kind.
            if matches!(
                (a, b),
                (LCurve::Arc(..), LCurve::Arc(..)) | (LCurve::Circle(..), LCurve::Circle(..)) | (LCurve::Ellipse(..), LCurve::Ellipse(..))
            ) {
                return Some((i, (j, Some(false))));
            }
            if let (Some([a0, a1]), Some([b0, b1])) = (ends(a), ends(b)) {
                let old = [*old.get(a0)?, *old.get(a1)?];
                let fresh = [*lay.pts.get(b0)?, *lay.pts.get(b1)?];
                // A closed spline (its ends one point, in both readings) is the whole named edge
                // wherever its ends lie: the way its control polygon turns says whether the fresh
                // reading runs the other way.
                let near = |p: Vec2, q: Vec2| p.dist(q) <= TOL * (1.0 + p.len().max(q.len()));
                if near(old[0], old[1]) && near(fresh[0], fresh[1]) {
                    if let (Some(was), Some(now)) = (spline_turn(a, old_all), spline_turn(b, &lay.pts))
                        && (was * now).abs() > 0.0
                    {
                        return Some((i, (j, Some(was * now < 0.0))));
                    }
                    return same_shape(a, b).then_some((i, (j, None)));
                }
                let agrees = |points: &[Vec2]| solidcraft_kernel::curves::ordered_nearby_points(&old, points, TOL, 16).unwrap_or(false);
                match (agrees(&fresh), agrees(&[fresh[1], fresh[0]])) {
                    (true, false) => return Some((i, (j, Some(false)))),
                    (false, true) => return Some((i, (j, Some(true)))),
                    _ => {}
                }
            }
            same_shape(a, b).then_some((i, (j, None)))
        })
        .collect()
}

/// How many places along a spline stand for its course ([`spline_course`]).
const COURSE: usize = 33;

/// Places at equal steps along the points of spline `c`, first to last: the course the spline takes
/// through the section, whatever number of points it is held in. `None` for another curve, or one
/// with no length.
fn spline_course(c: &LCurve, pts: &[Vec2]) -> Option<Vec<Vec2>> {
    if !matches!(c, LCurve::Spline(..)) {
        return None;
    }
    let line: Vec<Vec2> = curve_points(c).into_iter().map(|p| pts.get(p).copied()).collect::<Option<_>>()?;
    let steps: Vec<(Vec2, Vec2, f64)> = line.iter().zip(line.iter().skip(1)).map(|(p, q)| (*p, *q, p.dist(*q))).collect();
    let length: f64 = steps.iter().map(|s| s.2).sum();
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let mut out = Vec::with_capacity(COURSE);
    let (mut walked, mut at) = (0.0, 0usize);
    for k in 0..COURSE {
        let want = length * k as f64 / (COURSE - 1) as f64;
        while let Some(s) = steps.get(at)
            && walked + s.2 < want
            && at + 1 < steps.len()
        {
            walked += s.2;
            at += 1;
        }
        let (p, q, d) = *steps.get(at)?;
        out.push(p.lerp(q, if d > 0.0 { ((want - walked) / d).clamp(0.0, 1.0) } else { 0.0 }));
    }
    Some(out)
}

/// How far apart two ends of a section's outline may lie and still be one: the distance over which
/// a sketch joins ends.
const JOINED: f64 = 1e-4;

/// How far the box about an outline that nothing changed may be off, for its size: a body read by
/// another version has its section's points elsewhere on the same curve. A pin made a little wider
/// than its neighbour is farther off than that in its neighbour's place.
const STOOD: f64 = 1e-3;

/// The separate outlines `curves` make, each as its curves and the box about them: curves that share
/// an end are of one. `None` past [`MAX_MATCH_WORK`], or when an end has no place.
fn outlines(curves: &[LCurve], pts: &[Vec2]) -> Option<Vec<(BTreeSet<usize>, Aabb2)>> {
    if curves.len().saturating_mul(curves.len()) > MAX_MATCH_WORK {
        return None;
    }
    let mut groups: Vec<(Vec<Vec2>, BTreeSet<usize>)> = Vec::new();
    for (k, c) in curves.iter().enumerate() {
        let ends = match *c {
            LCurve::Line(a, b) | LCurve::Arc(_, a, b) | LCurve::Conic(a, b, ..) | LCurve::Spline(a, b, ..) => vec![*pts.get(a)?, *pts.get(b)?],
            LCurve::Circle(..) | LCurve::Ellipse(..) => Vec::new(),
        };
        let (mut joined, mut of) = (ends.clone(), BTreeSet::from([k]));
        groups.retain(|(g, others)| {
            let apart = !g.iter().any(|p| ends.iter().any(|q| p.dist(*q) <= JOINED));
            if !apart {
                joined.extend(g);
                of.extend(others);
            }
            apart
        });
        groups.push((joined, of));
    }
    let about = |of: &BTreeSet<usize>| of.iter().filter_map(|k| curves.get(*k)).flat_map(curve_points).filter_map(|p| pts.get(p).copied()).collect();
    Some(groups.into_iter().map(|(_, of)| (about(&of), of)).map(|(size, of)| (of, size)).collect())
}

/// The splines of an Intersect section that are held ones, told by the course they take through
/// the section, as `old curve -> (new curve, runs the other way)`. An exact section's spline has
/// as many points as its shape needs, so a body that only grew by 0.01 mm can give it others, and
/// no point stands for another (#41430). Only for splines the match by points left over: `taken`
/// are the pairs of an old and a new curve it has made, and they stay as they are.
///
/// A pin of a row can stand where its neighbour stood, so a place alone is no proof. One of three
/// readings of the change has to hold, the first that does:
///
/// 1. Nothing moved: every spline left over is found where it was, for its own size. With an
///    outline more or fewer than before, that is all of the side that has fewer.
/// 2. The whole section changed, so no outline stands just as it stood ([`STOOD`]): its splines are
///    told by their place in the box about it, which a body that moves or changes size keeps. A row
///    whose pitch changed has one pin that stands: fewer than half the outlines may, if that place
///    then tells every spline left over and the ones already paired keep theirs.
/// 3. The others stand: an outline that changed is the one it lies on, middle on middle, and its
///    splines are told by their place in its own box. Where one lies on none, or outlines came or
///    went, a pin was exchanged or moved by itself, and only those that stand as they stood are
///    paired.
///
/// Whichever holds, pins that traded places fit it too. So none of its pairs counts, but those of
/// outlines that stand as they stood, when an outline changed to a size that was another's, or
/// left its own to another.
///
/// A pair is one only when each is clearly the nearest to the other, by the rule for points in
/// [`match_points`]; else the spline has no match, and what used it says so. Past
/// [`MAX_MATCH_WORK`] none is paired. An open spline whose direction is not clear has none
/// (`None`), as in [`named_curve_identities`].
fn section_splines_by_place(
    cur: &[LCurve],
    old: &[Vec2],
    lay: &Layout,
    taken: &BTreeSet<(usize, usize)>,
    same_loop: &dyn Fn(usize, usize) -> bool,
) -> BTreeMap<usize, (usize, Option<bool>)> {
    let courses = |curves: &[LCurve], pts: &[Vec2], taken: &BTreeSet<usize>| -> Vec<(usize, Vec<Vec2>)> {
        curves.iter().enumerate().filter(|(k, _)| !taken.contains(k)).filter_map(|(k, c)| Some((k, spline_course(c, pts)?))).collect()
    };
    let (was, now) = taken.iter().copied().unzip();
    let (held, fresh) = (courses(cur, old, &was), courses(&lay.curves, &lay.pts, &now));
    if held.len().saturating_mul(fresh.len()).saturating_mul(COURSE * COURSE) > MAX_MATCH_WORK {
        return BTreeMap::new();
    }
    let pair = |held: &[(usize, Vec<Vec2>)], fresh: &[(usize, Vec<Vec2>)], in_place: bool| {
        let mut out = BTreeMap::new();
        // How far the places of `a` are from the nearest of `b`, on average: neither the start nor
        // the direction matters.
        let off = |a: &[Vec2], b: &[Vec2]| a.iter().map(|p| b.iter().map(|q| p.dist(*q)).fold(f64::INFINITY, f64::min)).sum::<f64>() / a.len() as f64;
        let size = |a: &[Vec2]| if in_place { a.iter().copied().collect::<Aabb2>().diagonal() } else { 1.0 };
        let apart: Vec<(usize, usize, f64, f64)> = held
            .iter()
            .flat_map(|(k, a)| fresh.iter().filter(|(j, _)| same_loop(*k, *j)).map(|(j, b)| (*k, *j, off(a, b).max(off(b, a)), size(a))))
            .collect();
        for &(k, j, d, size) in &apart {
            let clear = d < 0.1 * size && apart.iter().all(|&(k2, j2, d2, _)| (k2 == k) == (j2 == j) || d < d2 * 0.5);
            let (Some((_, a)), Some((_, b))) = (held.iter().find(|h| h.0 == k), fresh.iter().find(|f| f.0 == j)) else { continue };
            let closed = |c: Option<&LCurve>| matches!(c, Some(LCurve::Spline(a, b, _, _, _, _, periodic, _)) if a == b || *periodic);
            let (was, now) = (cur.get(k), lay.curves.get(j));
            // An open spline is not the closed one, or the other way round.
            if !clear || closed(was) != closed(now) {
                continue;
            }
            let reversed = if closed(was) {
                match (was.and_then(|c| spline_turn(c, old)), now.and_then(|c| spline_turn(c, &lay.pts))) {
                    (Some(was), Some(now)) if (was * now).abs() > 0.0 => Some(was * now < 0.0),
                    _ => None,
                }
            } else {
                let along = |b: &mut dyn Iterator<Item = &Vec2>| a.iter().zip(b).map(|(p, q)| p.dist(*q)).sum::<f64>();
                let (same, other) = (along(&mut b.iter()), along(&mut b.iter().rev()));
                if same < other * 0.5 {
                    Some(false)
                } else if other < same * 0.5 {
                    Some(true)
                } else {
                    None
                }
            };
            out.insert(k, (j, reversed));
        }
        out
    };
    let (Some(before), Some(after)) = (outlines(cur, old), outlines(&lay.curves, &lay.pts)) else { return BTreeMap::new() };
    let found = pair(&held, &fresh, true);
    let all = match before.len().cmp(&after.len()) {
        std::cmp::Ordering::Less => held.len(),
        std::cmp::Ordering::Equal => held.len().max(fresh.len()),
        std::cmp::Ordering::Greater => fresh.len(),
    };
    let outline = |all: &[(BTreeSet<usize>, Aabb2)], k: usize| all.iter().find(|(of, _)| of.contains(&k)).map(|(_, about)| *about);
    let stood = |k: usize, j: usize| {
        outline(&before, k).zip(outline(&after, j)).is_some_and(|(a, b)| a.min.dist(b.min).max(a.max.dist(b.max)) <= STOOD * a.diagonal())
    };
    let still: BTreeMap<usize, (usize, Option<bool>)> = found.clone().into_iter().filter(|(k, (j, _))| stood(*k, *j)).collect();
    // Pins that trade places stand where outlines stood, so every place fits. Their sizes tell: the
    // old size of an outline that changed is another's now, or its new size was another's.
    let settle = |pairs: BTreeMap<usize, (usize, Option<bool>)>| {
        let at = |all: &[(BTreeSet<usize>, Aabb2)], k: usize| all.iter().position(|(of, _)| of.contains(&k));
        let made: BTreeSet<(usize, usize)> =
            pairs.iter().map(|(k, (j, _))| (*k, *j)).chain(taken.iter().copied()).filter_map(|(k, j)| at(&before, k).zip(at(&after, j))).collect();
        let sizes = |all: &[(BTreeSet<usize>, Aabb2)]| -> Vec<Vec2> { all.iter().map(|(_, about)| about.size()).collect() };
        let (was, now) = (sizes(&before), sizes(&after));
        let same = |i: usize, j: usize| was.get(i).zip(now.get(j)).is_some_and(|(a, b)| a.dist(*b) <= STOOD * a.len());
        let (kept, changed): (Vec<(usize, usize)>, Vec<(usize, usize)>) = made.iter().copied().partition(|(i, j)| same(*i, *j));
        let traded = changed.iter().any(|&(i, j)| {
            (0..now.len()).any(|other| other != j && same(i, other) && kept.iter().all(|(_, j)| *j != other))
                || (0..was.len()).any(|other| other != i && same(other, j) && kept.iter().all(|(i, _)| *i != other))
        });
        if traded { still.clone() } else { pairs }
    };
    if found.len() == all {
        return settle(found);
    }
    if before.len() != after.len() {
        return still;
    }
    let within = |courses: &[(usize, Vec<Vec2>)], of: Option<&BTreeSet<usize>>, about: &Aabb2| -> Vec<(usize, Vec<Vec2>)> {
        let own = courses.iter().filter(|(k, _)| of.is_none_or(|of| of.contains(k)));
        own.map(|(k, a)| (*k, a.iter().map(|p| about.relative(*p)).collect())).collect()
    };
    let (was, now): (Aabb2, Aabb2) = (old.iter().copied().collect(), lay.pts.iter().copied().collect());
    let whole = pair(&within(&held, None, &was), &within(&fresh, None, &now), false);
    let known: BTreeSet<(usize, usize)> = taken.iter().copied().chain(still.iter().map(|(k, (j, _))| (*k, *j))).collect();
    let standing = before.iter().filter(|(of, _)| known.iter().any(|(k, j)| of.contains(k) && stood(*k, *j))).count();
    let keeps_its_place = |k: usize, j: usize| {
        let (a, b) = (outline(&before, k), outline(&after, j));
        a.zip(b).is_some_and(|(a, b)| was.relative(a.center()).dist(now.relative(b.center())) < 0.1)
    };
    let explained = whole.len() == all
        && still.iter().all(|(k, (j, _))| whole.get(k).is_some_and(|(to, _)| to == j))
        && known.iter().all(|(k, j)| keeps_its_place(*k, *j));
    if standing == 0 || (2 * standing < before.len() && explained) {
        return settle(whole);
    }
    let left = |all: &[(BTreeSet<usize>, Aabb2)], over: &[(usize, Vec<Vec2>)]| -> Vec<(BTreeSet<usize>, Aabb2)> {
        all.iter().filter(|(of, _)| over.iter().any(|(k, _)| of.contains(k))).cloned().collect()
    };
    let (changed, fits) = (left(&before, &held), left(&after, &fresh));
    let lies_on = |a: &Aabb2, b: &Aabb2| a.contains(b.center()) && b.contains(a.center());
    let mut out = BTreeMap::new();
    for (of, about) in &changed {
        let on: Vec<_> = fits.iter().filter(|(_, b)| lies_on(about, b)).collect();
        let [(new, now)] = on.as_slice() else { return still };
        if changed.iter().filter(|(_, a)| lies_on(a, now)).count() != 1 {
            return still;
        }
        out.extend(pair(&within(&held, Some(of), about), &within(&fresh, Some(new), now), false));
    }
    settle(out)
}

/// The curves of a section that exact face names pair with held ones, wherever the faces moved to:
/// a pair of the same kind of curve is the same curve. No geometry decides which curve is which,
/// only that the pair is the same kind. A line runs the way it did, or the other way, by the angle
/// between its old and new directions ([`cad_geom::vector::angle_between`]): under a right angle
/// it runs the same way, past one the other way, however far it turned. A line that turned to
/// within [`PERPENDICULAR`] of a right angle, or has no length, has no witness here (`None`), and
/// the rebuild settles it from its ends.
fn face_curve_identities(cur: &[LCurve], old: &[Vec2], lay: &Layout, names: &[(usize, usize)]) -> BTreeMap<usize, (usize, Option<bool>)> {
    names
        .iter()
        .filter_map(|&(i, j)| {
            let (a, b) = (cur.get(i)?, lay.curves.get(j)?);
            match (a, b) {
                (LCurve::Line(a0, a1), LCurve::Line(b0, b1)) => {
                    let (was, now) = (*old.get(*a1)? - *old.get(*a0)?, *lay.pts.get(*b1)? - *lay.pts.get(*b0)?);
                    let reverse = cad_geom::vector::angle_between([was.x, was.y, 0.0], [now.x, now.y, 0.0], TOL * TOL)
                        .filter(|angle| (angle - FRAC_PI_2).abs() >= PERPENDICULAR)
                        .map(|angle| angle > FRAC_PI_2);
                    Some((i, (j, reverse)))
                }
                (LCurve::Circle(..), LCurve::Circle(..)) | (LCurve::Ellipse(..), LCurve::Ellipse(..)) => Some((i, (j, Some(false)))),
                (LCurve::Arc(..), LCurve::Arc(..)) | (LCurve::Conic(..), LCurve::Conic(..)) => Some((i, (j, Some(false)))),
                _ => None,
            }
        })
        .collect()
}

/// Old layout point -> new layout point in `map`, for the ends and centres of the curves exact face
/// names pair (`identities`, from [`face_curve_identities`]): a point is where its paired curves
/// put it when all of them that run through it agree, and no other point goes there. Where the
/// curves through a point disagree (a corner between a face that moved and one that did not), the
/// match by place stands, unless the point it found is another's by its faces. A line whose
/// direction is not witnessed puts its ends nowhere: the match by place stands for them.
fn face_points(map: &mut [Option<usize>], cur: &[LCurve], lay: &Layout, identities: &BTreeMap<usize, (usize, Option<bool>)>) {
    let mut seen: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (k, (j, reverse)) in identities {
        let pairs: Vec<(usize, usize)> = match (cur.get(*k), lay.curves.get(*j)) {
            (Some(LCurve::Line(a0, a1)), Some(LCurve::Line(b0, b1))) if *reverse == Some(true) => vec![(*a0, *b1), (*a1, *b0)],
            (Some(LCurve::Line(a0, a1)), Some(LCurve::Line(b0, b1))) if *reverse == Some(false) => vec![(*a0, *b0), (*a1, *b1)],
            (Some(LCurve::Circle(a, _)), Some(LCurve::Circle(b, _))) => vec![(*a, *b)],
            (Some(LCurve::Arc(a0, a1, a2)), Some(LCurve::Arc(b0, b1, b2))) => vec![(*a0, *b0), (*a1, *b1), (*a2, *b2)],
            _ => Vec::new(),
        };
        for (old, new) in pairs {
            seen.entry(old).or_default().insert(new);
        }
    }
    let mut claims: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (old, news) in &seen {
        if let (1, Some(new)) = (news.len(), news.first()) {
            claims.entry(*new).or_default().push(*old);
        }
    }
    let by_face: BTreeMap<usize, usize> = claims
        .into_iter()
        .filter_map(|(new, olds)| match olds.as_slice() {
            [old] => Some((*old, new)),
            _ => None,
        })
        .collect();
    let taken: BTreeSet<usize> = by_face.values().copied().collect();
    for (old, slot) in map.iter_mut().enumerate() {
        if let Some(new) = by_face.get(&old) {
            *slot = Some(*new);
        } else if slot.is_some_and(|new| taken.contains(&new)) {
            *slot = None;
        }
    }
}

impl Sketch {
    /// Rebuild link `id`, whose entities are `points` and `curves` (laid out as `cur`, when they
    /// still are a layout), for its new shape `lay`. A curve of the sketch's own on an old point
    /// moves to the new point that matches it, or else to a free point of its own where it was;
    /// a constraint moves to the new points and curves that match, and goes only when one of
    /// them has no match. A new point or curve that matches an old one takes its id; one that
    /// nothing in the sketch holds is matched afterwards, to what the held ones left, and not
    /// at all past [`MAX_MATCH_WORK`]. With `depths`, nothing on the outer loop of a face moves to
    /// a hole, or the other way round. With `by_course`, a section's splines that find no match so
    /// are told by the course they run ([`section_splines_by_place`]). All or nothing: on an error the sketch is as it was.
    pub(super) fn rebuild_link(
        &mut self,
        id: &str,
        lay: &Layout,
        points: &[usize],
        curves: &[usize],
        cur: Option<&[LCurve]>,
        named_edges: &[(usize, usize)],
        by_face: bool,
        depths: Option<&Depths>,
        by_course: bool,
    ) -> Result<()> {
        let saved = self.clone();
        let rebuilt = self.rebuild_link_in_place(id, lay, points, curves, cur, named_edges, by_face, depths, by_course);
        if rebuilt.is_err() {
            *self = saved;
        }
        rebuilt
    }

    fn rebuild_link_in_place(
        &mut self,
        id: &str,
        lay: &Layout,
        points: &[usize],
        curves: &[usize],
        cur: Option<&[LCurve]>,
        named_edges: &[(usize, usize)],
        by_face: bool,
        depths: Option<&Depths>,
        by_course: bool,
    ) -> Result<()> {
        let same_loop = |k: usize, j: usize| depths.is_none_or(|(old, new)| old.get(k) == new.get(j));
        let keep = self.links.clone();
        // Parameter refresh can rebuild text outside an open group without a direct sketch edit.
        let outside_groups: BTreeSet<String> = self
            .groups
            .iter()
            .filter(|b| {
                b.open.as_ref().is_some_and(|o| curves.iter().filter_map(|&i| self.curves.get(i)).any(|c| o.outside.contains(&c.id)))
                    && self.link(id).is_some_and(|l| l.kind == crate::LinkKind::Text)
            })
            .map(|b| b.id.clone())
            .collect();
        let old_point: BTreeMap<usize, usize> = points.iter().enumerate().map(|(k, p)| (*p, k)).collect();
        let old_curve: BTreeMap<usize, usize> = curves.iter().enumerate().map(|(k, c)| (*c, k)).collect();
        let old_ids: BTreeSet<String> = points.iter().filter_map(|p| self.points.get(*p)).map(|p| p.id.clone()).collect();
        let old_pos: Vec<Vec2> = points.iter().map(|p| self.points.get(*p).map_or(Vec2::ZERO, |q| q.pos)).collect();
        let mut identities = named_curve_identities(cur.unwrap_or_default(), &old_pos, lay, named_edges, by_face);
        let named_old: BTreeSet<usize> = identities.keys().copied().collect();
        let named_fresh: BTreeSet<usize> = identities.values().map(|(j, _)| *j).collect();
        // What refers to the old entities: the sketch's own curves and its constraints.
        let mut needed: BTreeSet<usize> = BTreeSet::new();
        let mut needed_curves: BTreeSet<usize> = BTreeSet::new();
        for c in self.curves.iter().filter(|c| c.link.as_deref() != Some(id)) {
            needed.extend(c.kind.point_ids().iter().filter_map(|p| old_point.get(p)));
        }
        for k in &self.constraints {
            let (ps, cs) = k.kind.indices();
            needed.extend(ps.iter().filter_map(|p| old_point.get(p)));
            needed_curves.extend(cs.iter().filter_map(|c| old_curve.get(c)));
        }
        for c in needed_curves.iter().filter_map(|k| cur.and_then(|cur| cur.get(*k))) {
            needed.extend(curve_points(c));
        }
        // An arc's centre, to find the whole circle the arc may be now ([`circle_of_arc`]).
        needed.extend(cur.unwrap_or_default().iter().filter_map(|c| match *c {
            LCurve::Arc(centre, ..) => Some(centre),
            _ => None,
        }));
        let first_curve = self.curves.len();
        let made = self.build_link(id, lay)?;
        // Old local point -> new layout point, old local curve -> (new layout curve, a piece).
        // `id_points` and `id_curves` add the entities nothing in the sketch holds: features
        // outside it pick a profile by the ids of its curves (#14249). They are matched after the
        // held ones, only to new entities no held one took, so what the sketch holds moves as
        // before.
        let (point_map, curve_map, id_points, id_curves) = match cur {
            Some(cur) => {
                let old_kind = point_kinds(cur, points.len(), depths.map(|d| d.0.as_slice()));
                let mut new_kind = point_kinds(&lay.curves, lay.pts.len(), depths.map(|d| d.1.as_slice()));
                let held: Vec<usize> = needed.iter().copied().collect();
                let mut map = match_points(&old_pos, &old_kind, &lay.pts, &new_kind, &held);
                if by_face {
                    face_points(&mut map, cur, lay, &identities);
                }
                let needed_geom: BTreeSet<usize> = needed_curves.iter().copied().filter(|k| !named_old.contains(k)).collect();
                // Past the work bound no point was matched, and no circle is either.
                let within_held = held.len().saturating_mul(lay.pts.len()) <= MAX_MATCH_WORK;
                let circles = if within_held && needed_geom.iter().any(|k| matches!(cur.get(*k), Some(LCurve::Circle(..)))) {
                    circle_map(cur, &old_pos, &map, lay, &(0..cur.len()).collect(), &needed_geom, &named_old, &named_fresh)
                } else {
                    BTreeMap::new()
                };
                let curve_map: BTreeMap<usize, (usize, bool)> = needed_geom
                    .iter()
                    .filter_map(|k| {
                        let (j, piece) = match_curve(*k, cur, &circles, &old_pos, &map, lay, &same_loop)?;
                        (!named_fresh.contains(&j)).then_some((*k, (j, piece)))
                    })
                    .collect();
                // A new point a held one became is no candidate any more.
                for i in map.iter().flatten() {
                    if let Some(kind) = new_kind.get_mut(*i) {
                        *kind = u8::MAX;
                    }
                }
                let rest: Vec<usize> = (0..points.len()).filter(|k| !needed.contains(k)).collect();
                let mut id_points = match_points(&old_pos, &old_kind, &lay.pts, &new_kind, &rest);
                for (slot, held) in id_points.iter_mut().zip(&map) {
                    if held.is_some() {
                        *slot = *held;
                    }
                }
                // Past the work bound no point was matched, and the curves are not either.
                let within = rest.len().saturating_mul(lay.pts.len()) <= MAX_MATCH_WORK;
                let mut taken: BTreeSet<usize> = curve_map.values().map(|(j, _)| *j).chain(named_fresh.iter().copied()).collect();
                let taken_old: BTreeSet<usize> = needed_curves.iter().copied().chain(named_old.iter().copied()).collect();
                // The circles nothing holds, among the new ones the held and named ones left.
                let free: BTreeSet<usize> = (0..cur.len()).filter(|k| !taken_old.contains(k)).collect();
                let none = BTreeSet::new();
                let id_circles = if within { circle_map(cur, &old_pos, &id_points, lay, &free, &none, &taken_old, &taken) } else { BTreeMap::new() };
                // (a piece, old curve, new curve): whole matches take their curve first.
                let mut found: Vec<(bool, usize, usize)> = free
                    .iter()
                    .filter(|_| within)
                    .filter_map(|&k| {
                        let (j, piece) = match_curve(k, cur, &id_circles, &old_pos, &id_points, lay, &same_loop)?;
                        Some((piece, k, j))
                    })
                    .collect();
                found.sort_by_key(|f| f.0);
                let mut id_curves: BTreeMap<usize, usize> = BTreeMap::new();
                for (_, k, j) in found {
                    if taken.insert(j) {
                        id_curves.insert(k, j);
                    }
                }
                (map, curve_map, id_points, id_curves)
            }
            None => (vec![None; points.len()], BTreeMap::new(), vec![None; points.len()], BTreeMap::new()),
        };
        if by_course && self.link(id).is_some_and(|l| l.kind == crate::LinkKind::Intersect) {
            let by_points = curve_map.iter().map(|(k, (j, _))| (*k, *j)).chain(id_curves.iter().map(|(k, j)| (*k, *j)));
            let paired: BTreeSet<(usize, usize)> = identities.iter().map(|(k, (j, _))| (*k, *j)).chain(by_points).collect();
            let placed = section_splines_by_place(cur.unwrap_or_default(), &old_pos, lay, &paired, &same_loop);
            // A place at a share of a spline that runs the other way now is at the rest of it.
            let turned: BTreeSet<usize> =
                placed.iter().filter(|(_, (_, way))| *way == Some(true)).filter_map(|(k, _)| curves.get(*k).copied()).collect();
            for k in &mut self.constraints {
                if let ConstraintKind::PointAlong { c, at, .. } = &mut k.kind
                    && turned.contains(c)
                {
                    *at = 1.0 - *at;
                }
            }
            identities.extend(placed);
        }
        // Arcs that are one whole circle now (old local curve -> new layout curve), and their
        // ends, which no new point stands for: the circle each of those lay on. What the sketch
        // held on such an end keeps its place, on the circle.
        let arcs_on_circles: BTreeMap<usize, usize> = cur
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter_map(|(k, c)| Some((k, circle_of_arc(c, &old_pos, &point_map, lay).filter(|j| same_loop(k, *j))?)))
            .collect();
        let mut end_on_circle: BTreeMap<usize, usize> = BTreeMap::new();
        for (k, j) in &arcs_on_circles {
            if let Some(LCurve::Arc(_, a, b)) = cur.and_then(|cur| cur.get(*k)) {
                for e in [*a, *b] {
                    if point_map.get(e).copied().flatten().is_none()
                        && let Some(p) = points.get(e)
                    {
                        end_on_circle.entry(*p).or_insert(first_curve + j);
                    }
                }
            }
        }
        let new_point =
            |p: usize| old_point.get(&p).and_then(|k| point_map.get(*k).copied().flatten()).and_then(|li| made.get(li).copied().flatten());
        // A point of the sketch's own curves with no match stays where it was, as a free point.
        let mut free: BTreeMap<usize, usize> = BTreeMap::new();
        let unmatched: BTreeSet<usize> = self
            .curves
            .iter()
            .filter(|c| c.link.as_deref() != Some(id))
            .flat_map(|c| c.kind.point_ids())
            .filter(|p| old_point.contains_key(p) && new_point(*p).is_none())
            .collect();
        let mut held_on: Vec<(usize, usize)> = Vec::new();
        for p in unmatched {
            let pos = self.points.get(p).map_or(Vec2::ZERO, |q| q.pos);
            let point = self.add_point(pos, None)?;
            free.insert(p, point);
            if let Some(c) = end_on_circle.get(&p) {
                held_on.push((point, *c));
            }
        }
        let to_point = |p: usize| if old_point.contains_key(&p) { new_point(p).or_else(|| free.get(&p).copied()) } else { Some(p) };
        // Resolve unknown directions on named open curves from endpoint matches or adjacency to
        // already-oriented named curves (such as CCW arcs).
        if let Some(cur) = cur {
            let open_ends = |c: &LCurve| match *c {
                LCurve::Line(a, b) | LCurve::Arc(_, a, b) | LCurve::Conic(a, b, ..) | LCurve::Spline(a, b, ..) if a != b => Some([a, b]),
                _ => None,
            };
            let mut witnessed_pts: BTreeMap<usize, usize> = BTreeMap::new();
            for (&k, &(j, dir)) in &identities {
                let Some(rev) = dir else { continue };
                if let (Some([a0, a1]), Some([b0, b1])) = (cur.get(k).and_then(open_ends), lay.curves.get(j).and_then(open_ends)) {
                    let (t0, t1) = if rev { (b1, b0) } else { (b0, b1) };
                    witnessed_pts.entry(a0).or_insert(t0);
                    witnessed_pts.entry(a1).or_insert(t1);
                }
            }
            for (&k, (j, dir)) in &mut identities {
                if dir.is_some() {
                    continue;
                }
                let (Some([a0, a1]), Some([b0, b1])) = (cur.get(k).and_then(open_ends), lay.curves.get(*j).and_then(open_ends)) else {
                    continue;
                };
                let m0 = witnessed_pts.get(&a0).copied().or_else(|| id_points.get(a0).copied().flatten());
                let m1 = witnessed_pts.get(&a1).copied().or_else(|| id_points.get(a1).copied().flatten());
                match (m0, m1) {
                    (Some(x), Some(y)) if x == b0 && y == b1 => *dir = Some(false),
                    (Some(x), Some(y)) if x == b1 && y == b0 => *dir = Some(true),
                    (Some(x), None) if x == b0 => *dir = Some(false),
                    (Some(x), None) if x == b1 => *dir = Some(true),
                    (None, Some(y)) if y == b1 => *dir = Some(false),
                    (None, Some(y)) if y == b0 => *dir = Some(true),
                    _ => {}
                }
            }
        }
        // Whole-edge persistent names take precedence over geometric matches, and constraints and
        // saved curve ids use the exact same resolution.
        let to_curve = |c: usize| match old_curve.get(&c) {
            Some(k) => identities.get(k).map(|(j, _)| first_curve + j).or_else(|| curve_map.get(k).map(|(j, _)| first_curve + j)),
            None => Some(c),
        };
        for c in self.curves.iter_mut().filter(|c| c.link.as_deref() != Some(id)) {
            c.kind.map_points(&|p| to_point(p).unwrap_or(p));
        }
        let pieces: Vec<usize> = curve_map
            .iter()
            .filter(|(k, (_, piece))| *piece && !arcs_on_circles.contains_key(k))
            .filter_map(|(k, _)| curves.get(*k).copied())
            .collect();
        let arcs: Vec<usize> = arcs_on_circles.keys().filter_map(|k| curves.get(*k).copied()).collect();
        // A point of the sketch's own made coincident with such an arc end lies on the circle.
        for k in &mut self.constraints {
            if let ConstraintKind::Coincident { p, q } = k.kind {
                let on = |end: usize, other: usize| if old_point.contains_key(&other) { None } else { end_on_circle.get(&end) };
                if let Some(c) = on(q, p) {
                    k.kind = ConstraintKind::PointOnCurve { p, c: *c };
                } else if let Some(c) = on(p, q) {
                    k.kind = ConstraintKind::PointOnCurve { p: q, c: *c };
                }
            }
        }
        self.constraints.retain_mut(|k| {
            !pieces.iter().any(|c| needs_whole_line(&k.kind, *c))
                && !arcs.iter().any(|c| needs_arc_ends(&k.kind, *c))
                && k.kind.remap(&to_point, &to_curve)
        });
        for (p, c) in held_on {
            self.add_constraint(ConstraintKind::PointOnCurve { p, c }, None)?;
        }
        // A new entity that matches an old one is that entity, moved: it takes the old id, so
        // the solve that follows sees where it was (`positions_in`) and names still find it.
        let id_point = |k: usize| id_points.get(k).copied().flatten().and_then(|li| made.get(li).copied().flatten());
        let point_ids: BTreeMap<String, String> = points
            .iter()
            .enumerate()
            .filter_map(|(k, p)| Some((self.points.get(id_point(k)?)?.id.clone(), self.points.get(*p)?.id.clone())))
            .collect();
        let mut curve_ids: BTreeMap<String, String> = BTreeMap::new();
        // A new curve that is an old one keeps how the sketch used it: a projected outline set to
        // construction stays out of profiles (#17732).
        let mut curve_flags: BTreeMap<String, (bool, bool)> = BTreeMap::new();
        let mut reversed = BTreeSet::new();
        let mut unknown_direction = BTreeSet::new();
        let mut turned = Vec::new();
        for (k, (j, dir)) in &identities {
            if let (Some(new), Some(old)) = (self.curves.get(first_curve + j), curves.get(*k).and_then(|c| self.curves.get(*c))) {
                curve_ids.insert(new.id.clone(), old.id.clone());
                curve_flags.insert(new.id.clone(), (old.construction, old.centerline));
                match dir {
                    // A line read back from its other end keeps the way it ran: what turns about it
                    // (a plane at an angle, #38476) or was offset from it stays on its side.
                    Some(true) if matches!(new.kind, CurveKind::Line { .. }) => {
                        turned.push(first_curve + j);
                    }
                    Some(true) => {
                        reversed.insert(old.id.clone());
                    }
                    Some(false) => {}
                    None => {
                        unknown_direction.insert(old.id.clone());
                    }
                }
            }
        }
        for i in turned {
            if let Some(CurveKind::Line { a, b }) = self.curves.get_mut(i).map(|c| &mut c.kind) {
                std::mem::swap(a, b);
            }
        }
        // The halves of a circle that is one curve now: the first half's id names the circle.
        let matched = curve_map.iter().map(|(k, (j, _))| (k, j));
        let mut stable_ids: BTreeSet<String> = curve_ids.values().cloned().collect();
        for (k, j) in arcs_on_circles.iter().chain(matched).chain(&id_curves) {
            if let (Some(new), Some(old)) = (self.curves.get(first_curve + j), curves.get(*k).and_then(|c| self.curves.get(*c))) {
                if curve_ids.contains_key(&new.id) || !stable_ids.insert(old.id.clone()) {
                    continue;
                }
                curve_flags.insert(new.id.clone(), (old.construction, old.centerline));
                curve_ids.insert(new.id.clone(), old.id.clone());
            }
        }
        // Transfer ids before deletion. Pruning must see the retired generated ids,
        // not stable ids still named by offsets, equations, patterns or features.
        let retired: BTreeMap<String, String> = curve_ids.iter().map(|(new, old)| (old.clone(), new.clone())).collect();
        let old_curves: BTreeSet<usize> = curves.iter().copied().collect();
        for (i, curve) in self.curves.iter_mut().enumerate() {
            if old_curves.contains(&i) {
                if let Some(temporary) = retired.get(&curve.id) {
                    curve.id.clone_from(temporary);
                }
            } else {
                if let Some((construction, centerline)) = curve_flags.get(&curve.id) {
                    (curve.construction, curve.centerline) = (*construction, *centerline);
                }
                if let Some(stable) = curve_ids.get(&curve.id) {
                    curve.id.clone_from(stable);
                }
            }
        }
        for offset in &mut self.offsets {
            for (source, forward) in &mut offset.sources {
                if unknown_direction.contains(source) {
                    if let Some(temp) = retired.get(source) {
                        source.clone_from(temp);
                    }
                } else {
                    *forward ^= reversed.contains(source);
                }
            }
        }
        for offset in &mut self.freeform_offsets {
            if unknown_direction.contains(&offset.source) {
                if let Some(temp) = retired.get(&offset.source) {
                    offset.source.clone_from(temp);
                }
            } else {
                offset.forward ^= reversed.contains(&offset.source);
            }
        }
        for offset in &mut self.freeform_chain_offsets {
            for (source, forward) in &mut offset.sources {
                if unknown_direction.contains(source) {
                    if let Some(temp) = retired.get(source) {
                        source.clone_from(temp);
                    }
                } else {
                    *forward ^= reversed.contains(source);
                }
            }
        }
        // Nothing refers to the old entities any more: they go without taking anything along.
        // A rebuild of grouped text is not a user deletion: preserve its group and axis.
        // Closed groups recapture the outline; open groups keep its replacement member IDs.
        let keep_groups = (!outside_groups.is_empty() || self.groups.iter().any(|b| b.texts.iter().any(|t| t.link == id)))
            .then(|| std::mem::take(&mut self.groups));
        let keep_patterns = (keep_groups.is_some() && !self.patterns.is_empty()).then(|| std::mem::take(&mut self.patterns));
        let chain_offsets = self.freeform_chain_offsets.clone();
        self.remove_curves(curves);
        // A rebuild is not a user deletion. An unresolved source must still
        // report "offset source vanished", rather than silently break its offset.
        let remaining: BTreeSet<&str> = self.curves.iter().map(|c| c.id.as_str()).collect();
        self.freeform_chain_offsets = chain_offsets.into_iter().filter(|o| o.outputs.iter().all(|id| remaining.contains(id.as_str()))).collect();
        let rest: Vec<usize> = self.points.iter().enumerate().filter(|(_, p)| old_ids.contains(&p.id)).map(|(i, _)| i).collect();
        self.remove_points(&rest);
        for p in &mut self.points {
            if let Some(old) = point_ids.get(&p.id) {
                p.id.clone_from(old);
            }
        }
        // Removal prunes empty links; this one stays.
        self.links = keep;
        if let Some(groups) = keep_groups {
            self.groups = groups;
            if let Some(patterns) = keep_patterns {
                self.patterns = patterns;
            }
            let rebuilt: Vec<String> = self.link_curves(id).into_iter().filter_map(|i| self.curves.get(i).map(|c| c.id.clone())).collect();
            let rebuilt_points: Vec<String> = self.link_points(id).into_iter().filter_map(|i| self.points.get(i).map(|p| p.id.clone())).collect();
            let existing: BTreeSet<&str> = self.curves.iter().map(|c| c.id.as_str()).collect();
            let existing_points: BTreeSet<&str> = self.points.iter().map(|p| p.id.as_str()).collect();
            for group in self.groups.iter_mut().filter(|g| outside_groups.contains(&g.id)) {
                if let Some(open) = &mut group.open {
                    open.outside.retain(|cid| existing.contains(cid.as_str()));
                    open.points.retain(|pid| existing_points.contains(pid.as_str()));
                    for cid in &rebuilt {
                        if !open.outside.contains(cid) {
                            open.outside.push(cid.clone());
                        }
                    }
                    for pid in &rebuilt_points {
                        if !open.points.contains(pid) {
                            open.points.push(pid.clone());
                        }
                    }
                }
            }
            for group in self.groups.iter_mut().filter(|b| b.is_open() && b.texts.iter().any(|t| t.link == id)) {
                group.curves.retain(|cid| existing.contains(cid.as_str()));
                for cid in &rebuilt {
                    if !group.curves.contains(cid) {
                        group.curves.push(cid.clone());
                    }
                }
            }
            if !self.try_recapture_group_text(id) {
                return Err(crate::SketchError::Invalid("rebuilt text cannot be captured by its group".into()));
            }
            self.prune_patterns();
        }
        Ok(())
    }
}
