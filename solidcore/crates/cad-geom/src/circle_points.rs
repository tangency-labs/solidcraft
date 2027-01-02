//! Points on one circle in the plane, and lines straight out from a circle's centre: the
//! plain-number steps a drawing's pitch circle (a centre line circle through hole centres, with a
//! radial centre line through each hole) is built from. The circle through three points is the
//! kernel's (`three_point_circle`); these choose the three and check the rest against it, or find
//! the ends of points that lie on one line instead (a centre line through hole centres). A centre
//! mark's arm or a centre line's end, dragged along its own line, is moved here too, a centre
//! mark's cross with a gap is laid out here ([`gapped_cross`]), and a cross is turned to lie along
//! a straight edge ([`cross_turn`], [`turned_about`]). How much of a turn a circle's arcs cover
//! ([`arc_cover`]) says which arcs get an automatic centre mark, and the full grid hole centres
//! make ([`hole_grid`]) where their automatic centre lines run. The rays and ends a dimension
//! between centres reads are here as well: a radius's way out from its circle's centre
//! ([`ray_out`]), two pieces of one radial line ([`same_ray`]), and a centre line's end carried
//! past its point in model space ([`moved_along_3d`]). A pitch circle's centre is carried to its
//! holes' one depth ([`common_depth`]), and a hole's centre onto the centre's plane
//! ([`onto_plane`]).

use crate::prelude::*;
use crate::profile::Seg2Geom;
use cad_values::{Plane, Seg2, Vec2, Vec3};
use std::f64::consts::TAU;

/// The distances from the projected centre of an open arc to its supporting ellipse
/// along the two axes of an orthonormal view. A closed rim or an edge-on projection
/// has no open-arc reading. The axis and view are in the same frame.
#[must_use]
pub fn projected_arc_radii(
    axis: Vec3,
    angle: f64,
    radius: f64,
    view: &Plane,
    same_angle: f64,
    edge_on: f64,
) -> Option<[f64; 2]> {
    if !(same_angle..TAU - same_angle).contains(&angle) || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let cosine = |v: Vec3| crate::affine::direction_cosine(axis.into(), v.into());
    let depth = cosine(view.normal())?.abs();
    if depth <= edge_on {
        return None;
    }
    // Lift a unit step along u back to the circle's plane along the view normal.
    // Its length there is hypot(1, (axis . u) / (axis . normal)). Scale to the
    // model radius before projecting back, keeping the denominator well scaled.
    let along = |u| Some(radius * (depth / crate::det::hypot(depth, cosine(u)?)));
    Some([along(view.x)?, along(view.y)?])
}

/// The horizontal and vertical strokes of a cross through a projected circle.
/// Each arm extends beyond its own radius by the given distance (+x, +y, -x, -y).
#[must_use]
pub fn centre_cross_ends(
    centre: Vec2,
    [rx, ry]: [f64; 2],
    [px, py, nx, ny]: [f64; 4],
    min_arm: f64,
) -> Option<[[Vec2; 2]; 2]> {
    let [px, py, nx, ny] = [rx + px, ry + py, rx + nx, ry + ny];
    if !centre.is_finite()
        || ![px, py, nx, ny]
            .iter()
            .all(|arm| arm.is_finite() && *arm > min_arm)
    {
        return None;
    }
    let ends = [
        [centre - Vec2::new(nx, 0.0), centre + Vec2::new(px, 0.0)],
        [centre - Vec2::new(0.0, ny), centre + Vec2::new(0.0, py)],
    ];
    ends.iter().flatten().all(|p| p.is_finite()).then_some(ends)
}

/// How far `p` stands off the line through `a` along the unit `along`: positive on its left.
#[must_use]
pub fn off_line(a: Vec2, along: Vec2, p: Vec2) -> f64 {
    along.cross(p - a)
}

/// How far `corner` stands off the line from `p` to `q`: positive on its right. `None` when the two
/// coincide.
#[must_use]
pub fn off_chord(p: Vec2, q: Vec2, corner: Vec2) -> Option<f64> {
    Some(-off_line(p, (q - p).normalized()?, corner))
}

/// The arc counter-clockwise from `p` to `q` round `corner`, which stands on the right of the line
/// between them: it crosses the line through the corner square to that one `reach` from it. `None`
/// when the corner does not stand between the two, or for a `reach` that is no length.
#[must_use]
pub fn arc_round(p: Vec2, q: Vec2, corner: Vec2, reach: f64) -> Option<Seg2> {
    let along = (q - p).normalized()?;
    let (before, after) = ((corner - p).dot(along), (q - corner).dot(along));
    if !(before > 0.0 && after > 0.0 && reach > 0.0 && reach.is_finite()) {
        return None;
    }
    // the chord p-q and the one square to it through the corner cut each other in parts of one
    // product, so that one runs `before * after / reach` past p-q on the other side; the centre
    // stands off p-q as its middle does
    let centre = p.lerp(q, 0.5) - along.perp() * ((reach - before * after / reach) / 2.0);
    let start = (p - centre).angle();
    Some(Seg2::Arc {
        center: centre,
        radius: p.dist(centre),
        start,
        sweep: ((q - centre).angle() - start).rem_euclid(TAU),
    })
}

/// Whether every one of `points` stands within `tol` of the line through `a` and `b`. False where
/// those two coincide or a point is not finite.
#[must_use]
pub fn on_line(a: Vec2, b: Vec2, points: &[Vec2], tol: f64) -> bool {
    (b - a)
        .normalized()
        .is_some_and(|along| points.iter().all(|&p| off_line(a, along, p).abs() <= tol))
}

/// Three of `points` spread as far apart as they go, as indices: the first, the one farthest from
/// it, and the one farthest from the line through those two (of points as far, the last listed).
/// A circle through them is the best placed of the circles through three of the points. `None` when there are no points, when the
/// first two coincide (or aren't finite), or when every point lies within `tol` of one line.
#[must_use]
#[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(off <= tol)`: a NaN never passes as within
pub fn spread_three(points: &[Vec2], tol: f64) -> Option<[usize; 3]> {
    let a = *points.first()?;
    let farthest = |key: &dyn Fn(Vec2) -> f64| {
        points
            .iter()
            .enumerate()
            .max_by(|(_, p), (_, q)| key(**p).total_cmp(&key(**q)))
            .map(|(i, _)| i)
    };
    let b = farthest(&|p| p.dist(a))?;
    let along = (*points.get(b)? - a).normalized()?;
    let c = farthest(&|p| off_line(a, along, p).abs())?;
    // A NaN `tol` never says "on one line": the points then fail the circle check instead.
    (!(off_line(a, along, *points.get(c)?).abs() <= tol)).then_some([0, b, c])
}

/// The ends of `points` that lie on one line, as indices: the point farthest from the first, then
/// the point farthest from that one (of points as far, the last listed). On one line the point
/// farthest from any of them is an end, and the point farthest from an end is the other end.
/// `None` when there are no points.
#[must_use]
pub fn line_ends(points: &[Vec2]) -> Option<[usize; 2]> {
    let farthest_from = |from: Vec2| {
        points
            .iter()
            .enumerate()
            .max_by(|(_, p), (_, q)| p.dist(from).total_cmp(&q.dist(from)))
            .map(|(i, _)| i)
    };
    let a = farthest_from(*points.first()?)?;
    let b = farthest_from(*points.get(a)?)?;
    Some([a, b])
}

/// The first of `points` farther than `tol` off the circle of `radius` about `centre`, and how far
/// off it is. A point, centre, radius or `tol` that isn't finite counts as off, so nothing hostile
/// passes as on the circle.
#[must_use]
#[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(off <= tol)`: a NaN never passes as on
pub fn first_off_circle(
    points: &[Vec2],
    centre: Vec2,
    radius: f64,
    tol: f64,
) -> Option<(usize, f64)> {
    points
        .iter()
        .map(|p| (p.dist(centre) - radius).abs())
        .enumerate()
        .find(|(_, off)| !(*off <= tol))
}

/// The line through `at` straight out from `centre`, reaching `half` either side of `at`, and the
/// angle `at` stands at about `centre` (radians from +x, as `atan2` gives it). `None` when `at` is
/// on the centre, or a value isn't finite.
#[must_use]
pub fn radial_through(centre: Vec2, at: Vec2, half: f64) -> Option<([Vec2; 2], f64)> {
    let out = at - centre;
    let len = out.len();
    if !(at.is_finite() && half.is_finite() && len.is_finite() && len > 0.0) {
        return None;
    }
    // The unit direction first, as the drawing code this came from did, so its strokes are unchanged.
    let unit = out * (1.0 / len);
    let reach = unit * half;
    Some(([at - reach, at + reach], unit.angle()))
}

/// The two sides along `way` of the circle round `centre` through `rim`: the centre a radius back
/// and a radius on along it, the ends a diameter shown as a linear dimension measures between.
/// `None` for a `way` of no length, a rim on the centre, or a value that isn't finite.
#[must_use]
pub fn sides_along(centre: Vec2, rim: Vec2, way: Vec2) -> Option<[Vec2; 2]> {
    let radius = centre.dist(rim);
    if !(centre.is_finite() && radius.is_finite() && radius > 0.0) {
        return None;
    }
    let reach = way.normalized()? * radius;
    Some([centre - reach, centre + reach])
}

/// A gapped cross's segments, each from one end to the other: its four arms, then its small cross's
/// two strokes ([`gapped_cross`]).
pub type GappedCross = ([[Vec2; 2]; 4], [[Vec2; 2]; 2]);

/// A centre mark's cross with a gap between its small cross and its arms, as a drawing's centre
/// style draws it about a circle of `radius` at `centre`. First the four arms, along +x, +y, -x and
/// -y in that order, each from its inner end, `mark / 2 + gap` out from `centre`, to its outer end,
/// `radius` plus its own `overshoot` out. Then the small cross, `mark` across: from -x to +x, then
/// from -y to +y. `None` when an arm doesn't reach past the gap (a circle too small for it, so the
/// caller keeps the plain cross), or when a value isn't finite, or `mark` or `gap` is negative.
#[must_use]
pub fn gapped_cross(
    centre: Vec2,
    radius: f64,
    overshoot: [f64; 4],
    mark: f64,
    gap: f64,
) -> Option<GappedCross> {
    let half = mark / 2.0;
    let inner = half + gap;
    // Written so a NaN fails each test: an arm reaches past the gap only when its end is beyond it.
    let sound = centre.is_finite() && radius.is_finite() && half >= 0.0 && gap >= 0.0;
    if !sound
        || !inner.is_finite()
        || !overshoot
            .iter()
            .all(|o| o.is_finite() && radius + o > inner)
    {
        return None;
    }
    let ways = [
        Vec2::new(1.0, 0.0),
        Vec2::new(0.0, 1.0),
        Vec2::new(-1.0, 0.0),
        Vec2::new(0.0, -1.0),
    ];
    let mut arms = [[centre; 2]; 4];
    for ((arm, way), o) in arms.iter_mut().zip(ways).zip(overshoot) {
        *arm = [centre + way * inner, centre + way * (radius + o)];
    }
    let (across, up) = (Vec2::new(half, 0.0), Vec2::new(0.0, half));
    Some((
        arms,
        [
            [centre - across, centre + across],
            [centre - up, centre + up],
        ],
    ))
}

/// The way a centre mark's +x arm points once the mark is turned to lie along the straight edge
/// from `ends[0]` to `ends[1]`: the edge's own way or a quarter turn of it, whichever lies nearest
/// the plane's +x (from -45 degrees up to, but not including, 45 degrees), as a unit vector. An
/// edge within a billionth of 45 degrees gives -45 whichever way it is rounded, so an edge read
/// in the model and again on paper turns both the same way. A
/// cross looks the same after each quarter turn, so each arm stays nearest the axis it is named
/// for, and which way the edge runs makes no difference. `None` when the edge is no longer than
/// `tol` (it is seen end on), `tol` is negative, or a value isn't finite.
#[must_use]
pub fn cross_turn(ends: [Vec2; 2], tol: f64) -> Option<Vec2> {
    let [from, to] = ends;
    let run = to - from;
    let len = run.len();
    // Written so a NaN fails: only an edge longer than a sound `tol` has a way.
    if !(from.is_finite() && to.is_finite() && len.is_finite() && tol >= 0.0 && len > tol) {
        return None;
    }
    let u = run * (1.0 / len);
    // Below the quarter's upper limit, set a hair under 45 degrees. The lower limit is the same
    // test a quarter turn on, so whatever the rounding, exactly one of the four passes both.
    let below = |v: Vec2| v.y < v.x * (1.0 - 1e-9);
    let next = |v: Vec2| Vec2::new(-v.y, v.x);
    // The edge's way and its three quarter turns.
    [
        u,
        Vec2::new(-u.y, u.x),
        Vec2::new(-u.x, -u.y),
        Vec2::new(u.y, -u.x),
    ]
    .into_iter()
    .find(|&v| below(v) && !below(next(v)))
}

/// `basis` turned in its own plane so its x runs as the +x arm of a mark that lies along the
/// straight edge with `ends` ([`cross_turn`]); `basis` itself where the edge has no length on it.
#[must_use]
pub fn turned_plane(basis: &Plane, ends: [Vec3; 2]) -> Plane {
    let Some(way) = cross_turn(ends.map(|p| basis.to_local(p)), 0.0) else {
        return *basis;
    };
    Plane {
        origin: basis.origin,
        x: basis.x * way.x + basis.y * way.y,
        y: basis.y * way.x - basis.x * way.y,
    }
}

/// How far each arm of a centre mark at the middle of a slot has to run to reach the slot's outline:
/// `ends` are the centres of its two round ends on the mark's own axes ([`turned_plane`]), `radius`
/// is the ends' own, and `reach` is how far one end's rim is from its own centre along each of the
/// axes in the view. The mark lies along the slot, so one arm runs half the way between the ends
/// further. The other reaches the slot's straight side: in an oblique view a round end is an
/// ellipse leaning to the slot, and the side touches it further out than the rim is straight
/// across from its centre. Where a short slot leans so far that the side has ended before the
/// middle, that arm reaches the round end instead.
#[must_use]
pub fn slot_reach([a, b]: [Vec2; 2], radius: f64, reach: [f64; 2]) -> [f64; 2] {
    let half = (b - a) * 0.5;
    let upright = half.y.abs() > half.x.abs();
    let (gap, [along, across]) = if upright {
        (half.y.abs(), [reach[1], reach[0]])
    } else {
        (half.x.abs(), reach)
    };
    let side = across_slot(gap, radius, [along, across]).unwrap_or(across);
    if upright {
        [side, gap + along]
    } else {
        [gap + along, side]
    }
}

/// How far the outline of a slot seen in a view is from its middle, square to the slot's own line:
/// `gap` is from the middle to the centre of a round end, and `[along, across]` how far that end's
/// rim is from its centre along and square to the line. `None` when they are no view of a circle of
/// `radius`.
///
/// A circle of radius r whose axis is n (a unit vector, z towards the viewer) is seen as the ellipse
/// `p . M^-1 p = 1`, M = r^2 (I - n n^T). Its half widths are `wide` = r sqrt(1 - nx^2) and `high`
/// = r sqrt(1 - ny^2), and its reach along x and y from the centre is r^2 nz / high and
/// r^2 nz / wide, which gives nz.
fn across_slot(gap: f64, radius: f64, [along, across]: [f64; 2]) -> Option<f64> {
    let square = |v: f64| v * v;
    let tilt = 1.0 / (square(radius / along) + square(radius / across) - 1.0);
    // Written so a NaN fails: a tilt is above 0 (edge on) and at most 1 (face on, but for rounding).
    if !(tilt > 0.0 && tilt < 1.0 + 1e-6 && gap >= 0.0) {
        return None;
    }
    let root = square(radius) * tilt.min(1.0).sqrt();
    let (wide, high) = (root / across, root / along);
    let shear = (square(wide * high) - square(root)).max(0.0).sqrt();
    // The side touches the ellipse this far along the slot from the ellipse's centre.
    if shear / high <= gap {
        return Some(high);
    }
    let (width, left) = (square(wide), square(wide) - square(gap));
    Some((shear * gap + root * left.max(0.0).sqrt()) / width).filter(|y| y.is_finite())
}

/// `p` turned about `centre` by the turn that takes the plane's +x to the unit `x`: a centre mark
/// laid out on the sheet's axes, turned to lie along its edge ([`cross_turn`]).
#[must_use]
pub fn turned_about(centre: Vec2, x: Vec2, p: Vec2) -> Vec2 {
    let d = p - centre;
    centre + Vec2::new(x.x * d.x - x.y * d.y, x.y * d.x + x.x * d.y)
}

/// How far a pointer that went `by` takes the end of the straight stroke from `from` out through
/// `end`, along the stroke's own way: a move across the stroke takes it nowhere, one back towards
/// `from` is negative. With [`moved_along`], a centre mark's arm or a centre line's end dragged on
/// a drawing sheet. `None` when the stroke has no length or a value isn't finite.
#[must_use]
pub fn along(from: Vec2, end: Vec2, by: Vec2) -> Option<f64> {
    let way = (end - from).normalized()?;
    by.is_finite().then(|| by.dot(way))
}

/// The end of the straight stroke from `from` out through `end`, moved `by` along the stroke's own
/// way (back towards `from` when negative). `None` when the stroke has no length or a value isn't
/// finite.
#[must_use]
pub fn moved_along(from: Vec2, end: Vec2, by: f64) -> Option<Vec2> {
    let way = (end - from).normalized()?;
    by.is_finite().then(|| end + way * by)
}

/// A sheet's straight end carried on to a circle about the origin: [`end_on_circle`].
#[derive(Clone, Debug, PartialEq)]
pub struct EndOnCircle {
    /// The end and a piece of the sheet behind it, counter-clockwise: the end from the circle to
    /// its far point, the arcs through both of those about the origin, and a straight side between
    /// the arcs' ends.
    pub outline: Vec<Seg2>,
    /// Where the end's line meets the circle.
    pub root: Vec2,
    /// A point of the circle in front of the end.
    pub ahead: Vec2,
}

/// The end of a sheet lapped on a circle of `radius` about the origin, from its `far` point through
/// its `near` one on to the circle, and the sheet behind it. The end looks along `front`; `reach`:
/// how far along the circle the piece goes back, and the point in front of the end lies. `None` for
/// an end with no length, or one whose line misses the circle beyond `near`.
#[must_use]
pub fn end_on_circle(
    [near, far]: [Vec2; 2],
    front: Vec2,
    radius: f64,
    reach: [f64; 2],
) -> Option<EndOnCircle> {
    let way = (near - far).normalized()?;
    let along = near.dot(way);
    let square = along * along + radius * radius - near.dot(near);
    if !(square >= 0.0 && radius > 0.0) {
        return None;
    }
    let half = square.sqrt();
    let by = [-along - half, half - along]
        .into_iter()
        .find(|t| *t >= 0.0)?;
    let root = near + way * by;
    let out = far.len();
    // (back: against the way the end looks)
    let turn = if root.cross(front) > 0.0 { -1.0 } else { 1.0 };
    let [back, ahead] = reach.map(|d| turn * d / radius);
    let on = |r: f64, angle: f64| Vec2::from_angle(angle) * r;
    let arc = |radius: f64, start: f64, sweep: f64| Seg2::Arc {
        center: Vec2::ZERO,
        radius,
        start,
        sweep,
    };
    let outline = vec![
        Seg2::Line { a: root, b: far },
        arc(out, far.angle(), back),
        Seg2::Line {
            a: on(out, far.angle() + back),
            b: on(radius, root.angle() + back),
        },
        arc(radius, root.angle() + back, -back),
    ];
    let outline = if (out > radius) == (back > 0.0) {
        outline
    } else {
        outline.iter().rev().map(Seg2Geom::reversed).collect()
    };
    Some(EndOnCircle {
        outline,
        root,
        ahead: on(radius, root.angle() - ahead),
    })
}

/// [`moved_along`] in model space: a centre line's end carried past its point by its overshoot,
/// as a dimension to it reaches.
#[must_use]
pub fn moved_along_3d(from: Vec3, end: Vec3, by: f64) -> Option<Vec3> {
    let way = (end - from).normalized()?;
    by.is_finite().then(|| end + way * by)
}

/// The one depth all of `points` lie at along the unit `normal`, measured from `origin`, when
/// they lie within `tol` of it: a bolt circle's holes on one face. `None` when there are no
/// points, when they lie at different depths, or when a depth isn't finite.
#[must_use]
pub fn common_depth(origin: Vec3, normal: Vec3, points: &[Vec3], tol: f64) -> Option<f64> {
    let depth = |p: &Vec3| (*p - origin).dot(normal);
    let (first, rest) = points.split_first()?;
    let at = depth(first);
    (at.is_finite() && rest.iter().all(|p| (depth(p) - at).abs() <= tol)).then_some(at)
}

/// `p` carried along the unit `normal` onto the plane through `origin`: a hole's centre brought
/// to the plane of its pitch circle's centre, so the radius between them runs in that plane.
#[must_use]
pub fn onto_plane(p: Vec3, origin: Vec3, normal: Vec3) -> Vec3 {
    p - normal * (p - origin).dot(normal)
}

/// The unit way out from `vertex` along the segment `[p, q]`, through whichever end is farther
/// from it: a radius of a pitch circle drawn from its centre to a hole, read either way round.
/// `None` when both ends sit on `vertex`.
#[must_use]
pub fn ray_out(vertex: Vec2, [p, q]: [Vec2; 2]) -> Option<Vec2> {
    let far = if p.dist(vertex) >= q.dist(vertex) {
        p
    } else {
        q
    };
    (far - vertex).normalized()
}

/// Whether the segments `a` and `b`, each read from its first point to its second, run in
/// opposite senses: the angle between them more than a right angle.
#[must_use]
pub fn run_apart(a: [Vec2; 2], b: [Vec2; 2]) -> bool {
    (a[1] - a[0]).dot(b[1] - b[0]) < 0.0
}

/// Whether the unit ways `a` and `b` lie on one ray: the sine between them at most `sine`, and
/// pointing the same way. Two pieces of one radial line, broken where a dimension crosses it.
#[must_use]
pub fn same_ray(a: Vec2, b: Vec2, sine: f64) -> bool {
    a.cross(b).abs() <= sine && a.dot(b) > 0.0
}

/// The unit way from `from` to `to`, `None` when they meet: where a radial line's piece points
/// from its circle's centre.
#[must_use]
pub fn way_to(from: Vec2, to: Vec2) -> Option<Vec2> {
    (to - from).normalized()
}

/// Whether `p` lies on the side of `vertex` the unit ways `u` and `v` open towards (on the line
/// square to their bisector counts as that side): the holes' side of two radii of a pitch circle.
#[must_use]
pub fn opens_towards(vertex: Vec2, u: Vec2, v: Vec2, p: Vec2) -> bool {
    (p - vertex).dot(u + v) >= 0.0
}

/// How much of a full turn the arcs `spans` of one circle cover together, in radians from 0 up to
/// a full turn: the union of their angles, so arcs that overlap count once. Each span is
/// `(start, sweep)` in radians, a negative sweep running clockwise. A fillet's arc seen face on
/// covers a quarter turn, a slot's end half a turn, a whole rim a full turn. `None` when there are
/// no spans or a value isn't finite; the caller bounds how many there are.
#[must_use]
pub fn arc_cover(spans: &[(f64, f64)]) -> Option<f64> {
    use std::f64::consts::TAU;
    if spans.is_empty() {
        return None;
    }
    // Each arc as a piece of [0, TAU), split in two where it runs past the start of the turn.
    let mut pieces = Vec::new();
    for &(start, sweep) in spans {
        if !(start.is_finite() && sweep.is_finite()) {
            return None;
        }
        let width = sweep.abs().min(TAU);
        let first = (if sweep < 0.0 { start - width } else { start }).rem_euclid(TAU);
        let end = first + width;
        pieces.push((first, end.min(TAU)));
        if end > TAU {
            pieces.push((0.0, end - TAU));
        }
    }
    pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut covered, mut open) = (0.0, None::<(f64, f64)>);
    for (from, to) in pieces {
        open = match open {
            Some((lo, hi)) if from <= hi => Some((lo, hi.max(to))),
            Some((lo, hi)) => {
                covered += hi - lo;
                Some((from, to))
            }
            None => Some((from, to)),
        };
    }
    if let Some((lo, hi)) = open {
        covered += hi - lo;
    }
    Some(covered.min(TAU))
}

/// A circle in space, to tell which points lie on it.
#[derive(Clone, Copy, Debug)]
pub struct SpaceCircle {
    centre: Vec3,
    normal: Vec3,
    radius: f64,
    /// How far off it a point still counts as on it: a millionth of its radius.
    pub tol: f64,
}

impl SpaceCircle {
    /// The circle through three points, `None` where they lie on one line.
    #[must_use]
    pub fn through(a: Vec3, b: Vec3, c: Vec3) -> Option<SpaceCircle> {
        let (u, v) = (b - a, c - a);
        let n = u.cross(v);
        let square = n.len2();
        // (written so that a NaN is no circle either)
        if square.is_nan() || square <= u.len2() * v.len2() * 1e-12 {
            return None;
        }
        let centre = a + (v.cross(n) * u.len2() + n.cross(u) * v.len2()) / (2.0 * n.len2());
        let radius = centre.dist(a);
        let normal = n.normalized().unwrap_or(Vec3::ZERO);
        radius.is_finite().then_some(SpaceCircle {
            centre,
            normal,
            radius,
            tol: (radius * 1e-6).max(1e-9),
        })
    }

    /// Whether `q` lies on it.
    #[must_use]
    pub fn holds(&self, q: Vec3) -> bool {
        q.is_finite()
            && (q.dist(self.centre) - self.radius).abs() <= self.tol
            && (q - self.centre).dot(self.normal).abs() <= self.tol
    }
}

/// The most points [`hole_grid`] reads; past it no grid is looked for. Its work and memory grow
/// with the count, and a caller reads the points' centre lines one by one.
pub const MAX_GRID_POINTS: usize = 1024;

/// A full rectangular grid of points ([`hole_grid`]): a point at each place `origin + along * i +
/// across * j`, for `i` below `counts[0]` and `j` below `counts[1]`, and at no other place.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleGrid {
    /// The place `[0, 0]`: a corner of the grid, or an end of a row.
    pub origin: Vec2,
    /// One step along a row.
    pub along: Vec2,
    /// One step from row to row, square to `along`; zero for a single row.
    pub across: Vec2,
    /// How many places along a row, and how many rows.
    pub counts: [usize; 2],
    /// Each point's place `[i, j]`, in the order the points were given.
    pub places: Vec<[usize; 2]>,
}

impl HoleGrid {
    /// The centre lines through the grid's points: one along each row, then one across each
    /// column when there are two rows or more, each from its first place to its last, with the
    /// points on it (indices into the points given, in place order).
    #[must_use]
    pub fn lines(&self) -> Vec<([Vec2; 2], Vec<usize>)> {
        let at = |i: usize, j: usize| self.origin + self.along * i as f64 + self.across * j as f64;
        let [count, rows] = self.counts;
        let on = |keep: &dyn Fn([usize; 2]) -> bool, order: &dyn Fn([usize; 2]) -> usize| {
            let mut found: Vec<usize> = (0..self.places.len())
                .filter(|k| self.places.get(*k).is_some_and(|place| keep(*place)))
                .collect();
            found.sort_by_key(|k| self.places.get(*k).map_or(0, |place| order(*place)));
            found
        };
        let mut lines = Vec::new();
        if count >= 2 {
            for j in 0..rows {
                lines.push((
                    [at(0, j), at(count - 1, j)],
                    on(&|[_, b]| b == j, &|[a, _]| a),
                ));
            }
        }
        if rows >= 2 {
            for i in 0..count {
                lines.push((
                    [at(i, 0), at(i, rows - 1)],
                    on(&|[a, _]| a == i, &|[_, b]| b),
                ));
            }
        }
        lines
    }
}

/// The full rectangular grid `points` make, each within `tol` of its place ([`HoleGrid`]): a row
/// of three or more evenly spaced points, or two rows or more of two or more, the rows square to
/// the step along them, every place taken once. Holes laid out by a rectangular pattern.
///
/// A corner is a point farthest from the points' middle (of a row, an end). Its nearest point is
/// one step along a row, and its nearest point off that row one step across; each point is then
/// placed by those steps. `None` for anything else: fewer than three points or more than
/// [`MAX_GRID_POINTS`], a place missing or taken twice, steps not square, a point between places,
/// two points within `tol` of each other, or a value that isn't finite.
#[must_use]
pub fn hole_grid(points: &[Vec2], tol: f64) -> Option<HoleGrid> {
    let total = points.len();
    let sound = (3..=MAX_GRID_POINTS).contains(&total) && tol.is_finite() && tol >= 0.0;
    if !sound || !points.iter().all(|p| p.is_finite()) {
        return None;
    }
    let middle = points.iter().fold(Vec2::ZERO, |sum, p| sum + *p) * (1.0 / total as f64);
    let origin = *points
        .iter()
        .max_by(|p, q| p.dist(middle).total_cmp(&q.dist(middle)))?;
    // The point nearest the corner, of those `skip` leaves, other than the corner itself.
    let nearest = |skip: &dyn Fn(Vec2) -> bool| {
        points
            .iter()
            .filter(|p| p.dist(origin) > tol && !skip(**p))
            .min_by(|p, q| p.dist(origin).total_cmp(&q.dist(origin)))
            .map(|p| *p - origin)
    };
    let along = nearest(&|_| false)?;
    let way = along.normalized()?;
    let across = nearest(&|p| off_line(origin, way, p).abs() <= tol).unwrap_or(Vec2::ZERO);
    // A rectangular pattern's rows are square to their step.
    if across.dot(way).abs() > tol {
        return None;
    }
    // The whole number of steps `step` nearest the corner's offset `d`, within the grid's size.
    let steps = |d: Vec2, step: Vec2| -> Option<usize> {
        let length = step.len();
        if length <= tol {
            return Some(0);
        }
        let whole = (d.dot(step) / (length * length)).round();
        (0.0..total as f64)
            .contains(&whole)
            .then_some(whole as usize)
    };
    let mut places = Vec::new();
    for p in points {
        let d = *p - origin;
        let (i, j) = (steps(d, along)?, steps(d, across)?);
        // A point is on the grid only within `tol` of its nearest place.
        if (along * i as f64 + across * j as f64).dist(d) > tol {
            return None;
        }
        places.push([i, j]);
    }
    let count = places.iter().map(|[i, _]| *i).max()? + 1;
    let rows = places.iter().map(|[_, j]| *j).max()? + 1;
    // Every place taken once: as many points as places, none twice. A row has `total`, three or
    // more, places; the nearest point makes a step, so a single column is never read.
    if count.checked_mul(rows)? != total {
        return None;
    }
    let mut taken = vec![false; total];
    for [i, j] in &places {
        let slot = taken.get_mut(j * count + i)?;
        if *slot {
            return None;
        }
        *slot = true;
    }
    Some(HoleGrid {
        origin,
        along,
        across,
        counts: [count, rows],
        places,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A circle's sides along x, along y and along a slant, each a radius from the centre; no sides
    /// for a way of no length, a rim on the centre, or a value that isn't finite.
    #[test]
    fn a_circles_sides_lie_a_radius_either_way_along_the_way() {
        let centre = Vec2::new(10.0, 20.0);
        let rim = Vec2::new(10.0, 23.0);
        assert_eq!(
            sides_along(centre, rim, Vec2::new(5.0, 0.0)),
            Some([Vec2::new(7.0, 20.0), Vec2::new(13.0, 20.0)])
        );
        assert_eq!(
            sides_along(centre, rim, Vec2::new(0.0, -1.0)),
            Some([Vec2::new(10.0, 23.0), Vec2::new(10.0, 17.0)])
        );
        let [a, b] = sides_along(centre, Vec2::new(15.0, 20.0), Vec2::new(3.0, 4.0)).unwrap();
        assert!(
            a.dist(Vec2::new(7.0, 16.0)) < TOL && b.dist(Vec2::new(13.0, 24.0)) < TOL,
            "{a:?} {b:?}"
        );
        assert_eq!(
            sides_along(centre, rim, Vec2::ZERO),
            None,
            "a way of no length"
        );
        assert_eq!(
            sides_along(centre, centre, Vec2::new(1.0, 0.0)),
            None,
            "a rim on the centre"
        );
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(
                sides_along(centre, Vec2::new(bad, 0.0), Vec2::new(1.0, 0.0)),
                None,
                "rim {bad}"
            );
            assert_eq!(
                sides_along(Vec2::new(bad, 0.0), rim, Vec2::new(1.0, 0.0)),
                None,
                "centre {bad}"
            );
        }
    }

    const TOL: f64 = 1e-6;

    fn on_circle(centre: Vec2, radius: f64, degrees: &[f64]) -> Vec<Vec2> {
        degrees
            .iter()
            .map(|d| centre + Vec2::from_angle(d.to_radians()) * radius)
            .collect()
    }

    #[test]
    fn a_slots_mark_reaches_its_ends_and_its_sides() {
        let up = [Vec2::new(30.0, 40.0), Vec2::new(30.0, 20.0)];
        assert_eq!(slot_reach(up, 4.0, [4.0, 4.0]), [4.0, 14.0]);
        // Whichever end is first.
        let across = [Vec2::new(-5.0, 1.0), Vec2::new(7.0, 1.0)];
        assert_eq!(slot_reach(across, 3.0, [3.0, 3.0]), [9.0, 3.0]);
    }

    /// In an oblique view a slot's round end is an ellipse that leans to the slot, and the slot's
    /// side is further from its middle than that ellipse is straight across from its own centre
    /// (review of #43529). The outline itself, walked in small steps, says how far.
    #[test]
    fn a_slots_mark_reaches_its_sides_in_an_oblique_view() {
        let square = |v: Vec3| v.normalized().unwrap();
        let eye = |x: f64, y: f64, z: f64| {
            let n = square(Vec3::new(x, y, z));
            let x = square(Vec3::Z.cross(n));
            Plane {
                origin: Vec3::ZERO,
                x,
                y: n.cross(x),
            }
        };
        let radius = 30.0;
        // a long slot in an isometric view, others, and one so short that its end is in the way
        for (basis, gap, turn) in [
            (eye(1.0, 1.0, 1.0), 50.0, 0.0_f64),
            (eye(1.0, -1.0, 1.0), 50.0, 90.0),
            (eye(0.3, 2.0, 0.6), 80.0, 35.0),
            (eye(1.0, 1.0, 0.4), 2.0, 0.0),
            (eye(0.2, 1.5, 0.5), 5.0, 60.0),
        ] {
            let way = Vec2::from_angle(turn.to_radians());
            let u = Vec3::new(way.x, way.y, 0.0);
            let v = Vec3::new(-way.y, way.x, 0.0);
            let ends = [u * -gap, u * gap];
            let arms = turned_plane(&basis, ends);
            // the rim round one end, and the whole outline, on the mark's axes
            let steps = 40_000;
            let rim = |from: f64, sweep: f64, centre: Vec3| {
                (0..=steps).map(move |i| {
                    let at = Vec2::from_angle(from + sweep * f64::from(i) / f64::from(steps));
                    arms.to_local(centre + (u * at.x + v * at.y) * radius)
                })
            };
            let crossing = |line: Vec<Vec2>, axis: fn(Vec2) -> [f64; 2]| {
                let pairs = line.windows(2).filter_map(|w| {
                    let ([a, off_a], [b, off_b]) = (axis(w[0]), axis(w[1]));
                    (off_a * off_b <= 0.0 && off_a != off_b)
                        .then(|| a + (b - a) * off_a / (off_a - off_b))
                });
                pairs.fold(0.0, f64::max)
            };
            let axes: [fn(Vec2) -> [f64; 2]; 2] = [|p| [p.x, p.y], |p| [p.y, p.x]];
            let tau = TAU;
            let reach = axes.map(|axis| crossing(rim(0.0, tau, Vec3::ZERO).collect(), axis));
            let half = tau / 4.0;
            let mut outline: Vec<Vec2> = rim(-half, 2.0 * half, ends[1]).collect();
            outline.extend(rim(half, 2.0 * half, ends[0]));
            outline.push(outline[0]);
            let want = axes.map(|axis| crossing(outline.clone(), axis));
            let got = slot_reach(ends.map(|p| arms.to_local(p)), radius, reach);
            for (got, want) in got.into_iter().zip(want) {
                assert!(
                    (got - want).abs() < 1e-5 * radius,
                    "{turn}: {got}, not {want}"
                );
            }
        }
        // the numbers of the review: 21.213 mm to the side, where the rim is 18.974 mm
        let basis = eye(1.0, 1.0, 1.0);
        let arms = turned_plane(&basis, [Vec3::ZERO, Vec3::X]);
        let reach = projected_arc_radii(Vec3::Z, 1.0, radius, &arms, 1e-9, 1e-9).unwrap();
        let ends = [Vec3::X * -50.0, Vec3::X * 50.0].map(|p| arms.to_local(p));
        let side = slot_reach(ends, radius, reach)[1];
        assert!((side - 21.213_203_435_596_43).abs() < 1e-9, "{side}");
    }

    #[test]
    fn open_arc_radii_follow_the_view_and_exclude_full_or_edge_on_rims() {
        let plane = Plane {
            origin: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Y,
        };
        let read =
            |axis, angle, view: &Plane| projected_arc_radii(axis, angle, 5.0, view, 1e-9, 1e-6);
        let half = std::f64::consts::PI;
        let axis = Vec3::new(4.0, 0.0, 3.0);
        let [rx, ry] = read(axis, half, &plane).unwrap();
        assert!((rx - 3.0).abs() < 1e-12 && (ry - 5.0).abs() < 1e-12);
        let turned = Plane {
            x: Vec3::Y,
            y: -Vec3::X,
            ..plane
        };
        assert_eq!(read(-axis, half, &turned), Some([ry, rx]));
        assert_eq!(read(Vec3::Z, half, &plane), Some([5.0; 2]));
        assert_eq!(read(Vec3::X, half, &plane), None);
        assert_eq!(read(Vec3::new(1.0, 0.0, 5e-7), half, &plane), None);
        assert!(read(Vec3::new(1.0, 0.0, 2e-6), half, &plane).is_some());
        assert_eq!(read(axis, TAU, &plane), None);
        assert_eq!(read(axis, 1e-10, &plane), None);
    }

    #[test]
    fn projected_cross_extends_each_arm_from_its_own_rim() {
        let ends = centre_cross_ends(Vec2::ZERO, [3.0, 5.0], [1.0, 2.0, 3.0, 4.0], 0.0);
        assert_eq!(
            ends,
            Some([
                [Vec2::new(-6.0, 0.0), Vec2::new(4.0, 0.0)],
                [Vec2::new(0.0, -9.0), Vec2::new(0.0, 7.0)],
            ])
        );
    }

    /// An edge rising 3 for 4 along the plane turns x onto it, about the plane's own origin and
    /// normal, however far the edge stands off the plane; an edge seen end on turns nothing.
    #[test]
    fn a_plane_turns_its_x_along_an_edge() {
        let basis = Plane {
            origin: Vec3::new(1.0, 2.0, 3.0),
            x: Vec3::Y,
            y: Vec3::Z,
        };
        let from = Vec3::new(7.0, 2.0, 3.0);
        let turned = turned_plane(&basis, [from, from + Vec3::new(5.0, 8.0, 6.0)]);
        let near = |a: Vec3, b: Vec3| (a - b).len() < 1e-12;
        assert_eq!(turned.origin, basis.origin);
        assert!(near(turned.x, Vec3::new(0.0, 0.8, 0.6)), "{turned:?}");
        assert!(near(turned.y, Vec3::new(0.0, -0.6, 0.8)), "{turned:?}");
        assert!(near(turned.normal(), basis.normal()), "{turned:?}");
        let end_on = turned_plane(&basis, [from, from + Vec3::X]);
        assert_eq!([end_on.x, end_on.y], [basis.x, basis.y]);
    }

    /// The left of a line is positive, its right negative, and a point on it is nothing.
    #[test]
    fn off_line_is_signed_by_side() {
        let (a, along) = (Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0));
        assert_eq!(off_line(a, along, Vec2::new(5.0, 3.0)), 2.0);
        assert_eq!(off_line(a, along, Vec2::new(-5.0, -2.0)), -3.0);
        assert_eq!(off_line(a, along, Vec2::new(9.0, 1.0)), 0.0);
    }

    /// Toes 4 out from a square corner, the arc 4 from the line between them (the corner stands
    /// 4/√2 from it, half that line is as long): radius (4² + 8) / (2·4) = 3, the centre 1 from the
    /// line towards the corner, the farthest point 1/√2 + 3/√2 the same way from its middle (2, 2).
    #[test]
    fn an_arc_round_a_corner_runs_through_both_toes_and_its_depth() {
        let (p, q, corner) = (Vec2::new(0.0, 4.0), Vec2::new(4.0, 0.0), Vec2::ZERO);
        assert!((off_chord(p, q, corner).unwrap() - 8.0_f64.sqrt()).abs() < TOL);
        let arc = arc_round(p, q, corner, 4.0).unwrap();
        assert!(arc.start().dist(p) < TOL && arc.end().dist(q) < TOL);
        let deepest = 2.0 - 8.0_f64.sqrt();
        assert!(arc.mid().dist(Vec2::new(deepest, deepest)) < TOL);
        assert!(arc_round(p, q, Vec2::new(9.0, -9.0), 4.0).is_none());
    }

    /// A square of four: the first, the opposite one, then the one farthest from the line between
    /// them (of two as far, the last listed, as `max_by` keeps).
    #[test]
    fn the_three_spread_farthest_are_chosen() {
        let mut square = on_circle(Vec2::ZERO, 25.0, &[0.0, 90.0, 180.0, 270.0]);
        assert_eq!(spread_three(&square, TOL), Some([0, 2, 3]));
        square[1] += Vec2::new(0.0, 0.1);
        assert_eq!(
            spread_three(&square, TOL),
            Some([0, 2, 1]),
            "the one moved farther out"
        );
        let fan = on_circle(Vec2::new(40.0, -12.5), 25.0, &[0.0, 5.0, 10.0]);
        assert_eq!(spread_three(&fan, TOL), Some([0, 2, 1]));
    }

    /// A sheet from r 100.1 to 101.6 ending at angle 0 and looking up, on a circle of 100: its root
    /// is (100, 0), and the piece behind it goes back below the x axis. A sheet inside a circle of
    /// 100.1 alike, and an upright end from (3, 6) to (3, 5), which meets the circle of 5 at (3, 4).
    #[test]
    fn a_sheet_s_end_is_carried_on_to_a_circle() {
        let up = Vec2::new(0.0, 1.0);
        let at = |x: f64| Vec2::new(x, 0.0);
        for (near, far, radius) in [(100.1, 101.6, 100.0), (100.0, 98.5, 100.1)] {
            let made = end_on_circle([at(near), at(far)], up, radius, [10.0, 1.0]).unwrap();
            assert!(made.root.dist(at(radius)) < TOL, "{:?}", made.root);
            assert!((made.ahead.len() - radius).abs() < TOL && (made.ahead.y - 1.0).abs() < 1e-3);
            let corners: Vec<Vec2> = made.outline.iter().map(Seg2Geom::start).collect();
            for (k, seg) in made.outline.iter().enumerate() {
                assert!(
                    seg.end().dist(corners[(k + 1) % 4]) < TOL,
                    "{:?}",
                    made.outline
                );
            }
            let turned: f64 = (0..4).map(|k| corners[k].cross(corners[(k + 1) % 4])).sum();
            assert!(turned > 0.0, "counter-clockwise");
            assert!(corners.iter().all(|p| p.y < TOL) && corners.iter().any(|p| p.y < -9.0));
        }
        let upright = [Vec2::new(3.0, 5.0), Vec2::new(3.0, 6.0)];
        let made = end_on_circle(upright, Vec2::new(1.0, 0.0), 5.0, [1.0, 1.0]).unwrap();
        assert!(made.root.dist(Vec2::new(3.0, 4.0)) < TOL && made.ahead.x > 3.0);
        let beside = [Vec2::new(6.0, 5.0), Vec2::new(6.0, 6.0)];
        assert!(end_on_circle(beside, up, 5.0, [1.0, 1.0]).is_none());
    }

    /// Points on one line, or all on one point, or none, have no three to make a circle.
    #[test]
    fn points_on_one_line_or_one_point_have_no_three() {
        let line = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(20.0, TOL / 2.0),
            Vec2::new(30.0, 0.0),
        ];
        assert_eq!(spread_three(&line, TOL), None);
        assert_eq!(spread_three(&[Vec2::new(3.0, 4.0); 3], TOL), None);
        assert_eq!(spread_three(&[], TOL), None);
        let bent = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(20.0, 2.0 * TOL),
            Vec2::new(30.0, 0.0),
        ];
        assert_eq!(
            spread_three(&bent, TOL),
            Some([0, 3, 2]),
            "just past the tolerance"
        );
    }

    /// The ends of points on one line are found whatever order they come in, a middle point
    /// first included; one point is both ends, and no points have none.
    #[test]
    fn the_ends_of_points_on_one_line_are_found() {
        let line = [
            Vec2::new(20.0, 10.0),
            Vec2::new(40.0, 20.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(30.0, 15.0),
        ];
        assert_eq!(
            line_ends(&line),
            Some([2, 1]),
            "a middle point listed first"
        );
        assert_eq!(line_ends(&line[1..]), Some([1, 0]));
        assert_eq!(line_ends(&[Vec2::new(3.0, 4.0)]), Some([0, 0]));
        assert_eq!(line_ends(&[]), None);
    }

    /// Each point is checked; the first one off is named with how far off it is, and the boundary
    /// (exactly `tol` off) is on.
    #[test]
    fn the_first_point_off_the_circle_is_named() {
        let mut points = on_circle(Vec2::ZERO, 25.0, &[0.0, 90.0, 180.0, 270.0]);
        assert_eq!(first_off_circle(&points, Vec2::ZERO, 25.0, TOL), None);
        points[3] = Vec2::new(0.0, -25.5);
        points[2] = Vec2::new(-25.25, 0.0);
        assert_eq!(
            first_off_circle(&points, Vec2::ZERO, 25.0, TOL),
            Some((2, 0.25))
        );
        assert_eq!(
            first_off_circle(&[Vec2::new(26.0, 0.0)], Vec2::ZERO, 25.0, 1.0),
            None,
            "exactly tol off is on"
        );
    }

    /// Nothing hostile passes: a point, centre, radius or tolerance that isn't finite is off, and a
    /// point that isn't finite has no three.
    #[test]
    fn hostile_values_are_never_on_a_circle() {
        let points = on_circle(Vec2::ZERO, 25.0, &[0.0, 120.0, 240.0]);
        for bad in [f64::NAN, f64::INFINITY, -f64::INFINITY] {
            for i in 0..points.len() {
                let mut moved = points.clone();
                moved[i] = Vec2::new(bad, moved[i].y);
                assert!(
                    first_off_circle(&moved, Vec2::ZERO, 25.0, TOL).is_some(),
                    "{bad} at {i}"
                );
            }
            assert!(
                first_off_circle(&points, Vec2::new(bad, 0.0), 25.0, TOL).is_some(),
                "centre {bad}"
            );
            assert!(
                first_off_circle(&points, Vec2::ZERO, bad, TOL).is_some(),
                "radius {bad}"
            );
            let mut first = points.clone();
            first[1] = Vec2::new(bad, 0.0);
            assert_eq!(
                spread_three(&[points[0], first[1], points[2]], TOL),
                None,
                "far point {bad}"
            );
        }
        assert!(
            first_off_circle(&points, Vec2::ZERO, 25.0, f64::NAN).is_some(),
            "a NaN tolerance accepts nothing"
        );
        assert!(
            spread_three(&points, f64::NAN).is_some(),
            "a NaN tolerance never calls points a line"
        );
    }

    /// The radial line runs through the point along the radius, `half` each way, and its angle is
    /// the point's about the centre; a point on the centre, or not finite, has none.
    #[test]
    fn a_radial_line_runs_straight_out_through_its_point() {
        let centre = Vec2::new(10.0, 5.0);
        let ([a, b], angle) = radial_through(centre, Vec2::new(10.0, 25.0), 3.0).unwrap();
        assert!(
            a.dist(Vec2::new(10.0, 22.0)) < 1e-12 && b.dist(Vec2::new(10.0, 28.0)) < 1e-12,
            "{a:?} {b:?}"
        );
        assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        let ([a, b], angle) = radial_through(centre, Vec2::new(7.0, 1.0), 2.5).unwrap();
        assert!(
            a.dist(Vec2::new(8.5, 3.0)) < 1e-12 && b.dist(Vec2::new(5.5, -1.0)) < 1e-12,
            "{a:?} {b:?}"
        );
        assert!((angle - crate::det::atan2(-4.0, -3.0)).abs() < 1e-12);
        assert_eq!(radial_through(centre, centre, 1.0), None);
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(radial_through(centre, Vec2::new(bad, 0.0), 1.0), None);
            assert_eq!(radial_through(Vec2::new(bad, 0.0), Vec2::ZERO, 1.0), None);
            assert_eq!(radial_through(centre, Vec2::ZERO, bad), None);
        }
    }

    /// A cross with a gap about a circle of radius 3 at (10, 20): each arm starts the half mark plus
    /// the gap out (1 + 0.5) and ends its own overshoot past the circle, in +x, +y, -x, -y order,
    /// inner end first; the small cross is 2 across. An arm that ends at the gap or short of it, a
    /// negative mark or gap, and a value that isn't finite give none.
    #[test]
    fn a_gapped_cross_starts_its_arms_past_the_small_cross_and_the_gap() {
        let centre = Vec2::new(10.0, 20.0);
        let (arms, small) = gapped_cross(centre, 3.0, [2.0, 1.0, 4.0, 0.0], 2.0, 0.5).unwrap();
        let want = [
            [(11.5, 20.0), (15.0, 20.0)],
            [(10.0, 21.5), (10.0, 24.0)],
            [(8.5, 20.0), (3.0, 20.0)],
            [(10.0, 18.5), (10.0, 17.0)],
        ];
        for (arm, [inner, outer]) in arms.iter().zip(want) {
            assert!(
                arm[0].dist(Vec2::new(inner.0, inner.1)) < 1e-12
                    && arm[1].dist(Vec2::new(outer.0, outer.1)) < 1e-12,
                "{arm:?}"
            );
        }
        let [across, up] = small;
        assert!(
            across[0].dist(Vec2::new(9.0, 20.0)) < 1e-12
                && across[1].dist(Vec2::new(11.0, 20.0)) < 1e-12
        );
        assert!(
            up[0].dist(Vec2::new(10.0, 19.0)) < 1e-12 && up[1].dist(Vec2::new(10.0, 21.0)) < 1e-12
        );
        // No small cross: the arms start at the gap.
        let (arms, _) = gapped_cross(centre, 3.0, [2.0; 4], 0.0, 1.0).unwrap();
        assert!(arms[0][0].dist(Vec2::new(11.0, 20.0)) < 1e-12, "{arms:?}");

        assert_eq!(
            gapped_cross(centre, 1.0, [0.5, 2.0, 2.0, 2.0], 2.0, 0.5),
            None,
            "+x ends at the gap"
        );
        assert_eq!(
            gapped_cross(centre, 1.0, [0.4, 2.0, 2.0, 2.0], 2.0, 0.5),
            None,
            "+x ends short of it"
        );
        assert!(
            gapped_cross(centre, 1.0, [0.6, 2.0, 2.0, 2.0], 2.0, 0.5).is_some(),
            "just past it"
        );
        assert_eq!(gapped_cross(centre, 3.0, [2.0; 4], -1.0, 0.5), None);
        assert_eq!(gapped_cross(centre, 3.0, [2.0; 4], 2.0, -0.5), None);
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(
                gapped_cross(Vec2::new(bad, 0.0), 3.0, [2.0; 4], 2.0, 0.5),
                None
            );
            assert_eq!(gapped_cross(centre, bad, [2.0; 4], 2.0, 0.5), None);
            assert_eq!(
                gapped_cross(centre, 3.0, [2.0, bad, 2.0, 2.0], 2.0, 0.5),
                None
            );
            assert_eq!(gapped_cross(centre, 3.0, [2.0; 4], bad, 0.5), None);
            assert_eq!(gapped_cross(centre, 3.0, [2.0; 4], 2.0, bad), None);
        }
    }

    /// A cross turned to lie along an edge takes the edge's way, or a quarter turn of it, nearest
    /// +x: a slope of minus a half gives that slope whichever way the edge runs, and an edge square
    /// to it gives the same cross. An edge along either axis leaves the cross on the axes, and an
    /// edge at exactly 45 degrees gives -45 (the quarter is half open). An edge no longer than the
    /// tolerance is seen end on and gives none, and so does a value that isn't finite or a negative
    /// tolerance.
    #[test]
    fn a_turned_cross_lies_along_its_edge_nearest_the_axes() {
        let near = |got: Option<Vec2>, want: Vec2| got.is_some_and(|got| got.dist(want) < 1e-12);
        let slope = Vec2::new(2.0, -1.0) * (1.0 / 5f64.sqrt());
        let (a, b) = (Vec2::new(70.0, 30.0), Vec2::new(80.0, 25.0));
        assert!(
            near(cross_turn([a, b], TOL), slope),
            "{:?}",
            cross_turn([a, b], TOL)
        );
        assert!(near(cross_turn([b, a], TOL), slope), "either way round");
        let square = [Vec2::new(0.0, 0.0), Vec2::new(5.0, 10.0)];
        assert!(
            near(cross_turn(square, TOL), slope),
            "an edge square to it: the same cross"
        );
        let across = [Vec2::new(3.0, 4.0), Vec2::new(-9.0, 4.0)];
        assert!(
            near(cross_turn(across, TOL), Vec2::new(1.0, 0.0)),
            "along x"
        );
        let up = [Vec2::new(3.0, 4.0), Vec2::new(3.0, 11.0)];
        assert!(near(cross_turn(up, TOL), Vec2::new(1.0, 0.0)), "along y");
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let diagonal = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0)];
        assert!(
            near(cross_turn(diagonal, TOL), Vec2::new(half, -half)),
            "45 degrees: -45"
        );

        let point = Vec2::new(3.0, 4.0);
        assert_eq!(cross_turn([point, point], TOL), None, "end on");
        // From the origin, so the edge is exactly `tol` long: from `point`, (3 + TOL) - 3 rounds
        // to a hair over it.
        assert_eq!(
            cross_turn([Vec2::ZERO, Vec2::new(TOL, 0.0)], TOL),
            None,
            "tol long"
        );
        assert!(cross_turn([point, point + Vec2::new(2.0 * TOL, 0.0)], TOL).is_some());
        assert_eq!(cross_turn([a, b], -1.0), None, "a negative tolerance");
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(cross_turn([Vec2::new(bad, 0.0), b], TOL), None, "{bad}");
            assert_eq!(cross_turn([a, Vec2::new(0.0, bad)], TOL), None, "{bad}");
            assert_eq!(cross_turn([a, b], bad), None, "tolerance {bad}");
        }
        let huge = [Vec2::new(-1.0e308, 0.0), Vec2::new(1.0e308, 0.0)];
        assert_eq!(cross_turn(huge, TOL), None, "longer than an f64 holds");
    }

    /// An edge along either diagonal turns a cross to -45 degrees, and so does one a rounding
    /// step off it to either side; a thousandth of a degree off, the nearest quarter decides.
    #[test]
    fn a_cross_on_a_diagonal_turns_one_way_whatever_the_rounding() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let near = |end: Vec2, want: Vec2| {
            let got = cross_turn([Vec2::ZERO, end], TOL);
            assert!(
                got.is_some_and(|got| got.dist(want) < 1e-12),
                "{end:?}: {got:?}"
            );
        };
        for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
            for long in [0.1_f64, 1.0, 8.93, 1234.5] {
                for off in [long.next_down(), long, long.next_up()] {
                    near(Vec2::new(sx * long, sy * off), Vec2::new(half, -half));
                    near(Vec2::new(sx * off, sy * long), Vec2::new(half, -half));
                }
            }
        }
        let hair = 0.001_f64.to_radians();
        for quarter in 0..4 {
            let turn = f64::from(quarter) * std::f64::consts::FRAC_PI_2;
            let diagonal = turn + std::f64::consts::FRAC_PI_4;
            near(
                Vec2::from_angle(diagonal - hair),
                Vec2::from_angle(std::f64::consts::FRAC_PI_4 - hair),
            );
            near(
                Vec2::from_angle(diagonal + hair),
                Vec2::from_angle(hair - std::f64::consts::FRAC_PI_4),
            );
        }
    }

    /// A point turned about a centre keeps its distance from it: +x turned to +y goes a quarter
    /// turn, and turned along a slope it goes along the slope.
    #[test]
    fn a_point_turns_about_the_centre() {
        let centre = Vec2::new(10.0, 20.0);
        let p = centre + Vec2::new(3.0, 0.0);
        let up = turned_about(centre, Vec2::new(0.0, 1.0), p);
        assert!(up.dist(centre + Vec2::new(0.0, 3.0)) < 1e-12, "{up:?}");
        let slope = Vec2::new(0.8, -0.6);
        let along = turned_about(centre, slope, p);
        assert!(along.dist(centre + slope * 3.0) < 1e-12, "{along:?}");
        let q = turned_about(centre, slope, centre + Vec2::new(0.0, 5.0));
        assert!(
            q.dist(centre + Vec2::new(3.0, 4.0)) < 1e-12,
            "+y goes square to it: {q:?}"
        );
        assert!(
            turned_about(centre, Vec2::new(1.0, 0.0), p).dist(p) < 1e-12,
            "no turn"
        );
    }

    /// A dragged end follows the pointer only along its own stroke: across it, nowhere; back
    /// towards the far end, negative. It moves along the stroke by what it is given. A stroke
    /// with no length, or a value that isn't finite, gives neither.
    #[test]
    fn an_end_moves_only_along_its_own_stroke() {
        // A stroke 5 long, its way (0.6, 0.8).
        let (from, end) = (Vec2::new(1.0, 1.0), Vec2::new(4.0, 5.0));
        assert!((along(from, end, Vec2::new(3.0, 4.0)).unwrap() - 5.0).abs() < 1e-12);
        assert!(
            along(from, end, Vec2::new(4.0, -3.0)).unwrap().abs() < 1e-12,
            "across"
        );
        assert!(
            (along(from, end, Vec2::new(-0.6, -0.8)).unwrap() + 1.0).abs() < 1e-12,
            "back"
        );
        let moved = moved_along(from, end, 10.0).unwrap();
        assert!(moved.dist(Vec2::new(10.0, 13.0)) < 1e-12, "{moved:?}");
        let back = moved_along(from, end, -5.0).unwrap();
        assert!(back.dist(from) < 1e-12, "{back:?}");
        assert_eq!(along(from, from, Vec2::new(1.0, 0.0)), None);
        assert_eq!(moved_along(from, from, 1.0), None);
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(along(from, end, Vec2::new(bad, 0.0)), None);
            assert_eq!(along(Vec2::new(bad, 0.0), end, Vec2::ZERO), None);
            assert_eq!(moved_along(from, end, bad), None);
            assert_eq!(moved_along(from, Vec2::new(0.0, bad), 1.0), None);
        }
    }

    /// Fuzz (#32741): for circles from tiny to huge anywhere, and any way, both sides lie a radius
    /// from the centre on a line along the way, either side of it; no sides only for a way of no
    /// length or a rim on the centre, and none for a value that isn't a number.
    #[test]
    fn a_circles_sides_lie_a_radius_either_way_for_any_circle_and_way() {
        let mut rng = crate::test_rng::Rng::new(0x3274_1002);
        for case in 0..4000 {
            let centre = rng.point(1e4);
            let size = rng.wide();
            let rim = centre + rng.point(size);
            let wide = rng.wide();
            let way = rng.point(wide);
            let radius = centre.dist(rim);
            match sides_along(centre, rim, way) {
                Some([back, on]) => {
                    let tol = 1e-9 * (1.0 + centre.len() + radius);
                    assert!(
                        (back.dist(centre) - radius).abs() <= tol,
                        "case {case}: back side"
                    );
                    assert!(
                        (on.dist(centre) - radius).abs() <= tol,
                        "case {case}: on side"
                    );
                    let unit = way.normalized().unwrap();
                    assert!(
                        (on - back).dot(unit) > 0.0,
                        "case {case}: sides along the way"
                    );
                    assert!(
                        (on - back).cross(unit).abs() <= tol,
                        "case {case}: sides off the way"
                    );
                }
                None => assert!(
                    radius == 0.0 || way.normalized().is_none(),
                    "case {case}: no sides"
                ),
            }
        }
        let nan = Vec2::new(f64::NAN, 0.0);
        let one = Vec2::new(1.0, 0.0);
        assert_eq!(sides_along(nan, one, one), None);
        assert_eq!(sides_along(Vec2::ZERO, nan, one), None);
        assert_eq!(sides_along(Vec2::ZERO, one, nan), None);
        assert_eq!(
            sides_along(Vec2::ZERO, Vec2::new(f64::INFINITY, 0.0), one),
            None
        );
    }

    #[test]
    fn a_centre_line_end_moves_past_its_point_in_model_space() {
        // A stroke 3 long along z from (1, 2, 0): 2 more past its end, 1 back from it.
        let (from, end) = (Vec3::new(1.0, 2.0, 0.0), Vec3::new(1.0, 2.0, 3.0));
        let past = moved_along_3d(from, end, 2.0).unwrap();
        assert!(past.dist(Vec3::new(1.0, 2.0, 5.0)) < 1e-12, "{past:?}");
        let back = moved_along_3d(from, end, -1.0).unwrap();
        assert!(back.dist(Vec3::new(1.0, 2.0, 2.0)) < 1e-12, "{back:?}");
        assert_eq!(moved_along_3d(from, from, 1.0), None, "no length");
        assert_eq!(moved_along_3d(from, end, f64::NAN), None);
        assert_eq!(
            moved_along_3d(from, Vec3::new(f64::INFINITY, 0.0, 0.0), 1.0),
            None
        );
    }

    #[test]
    fn holes_at_one_depth_share_it_and_others_have_none() {
        let (origin, normal) = (Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let face = [
            Vec3::new(30.0, 10.0, 0.0),
            Vec3::new(5.0, 10.0, 25.0),
            Vec3::new(-20.0, 10.0, 0.0),
        ];
        assert_eq!(common_depth(origin, normal, &face, 1e-9), Some(10.0));
        let stepped = [face[0], Vec3::new(5.0, 12.0, 25.0)];
        assert_eq!(
            common_depth(origin, normal, &stepped, 1e-9),
            None,
            "two depths"
        );
        assert_eq!(
            common_depth(origin, normal, &stepped, 2.0),
            Some(10.0),
            "within tol"
        );
        assert_eq!(common_depth(origin, normal, &[], 1e-9), None, "no holes");
        let lost = [Vec3::new(0.0, f64::NAN, 0.0)];
        assert_eq!(
            common_depth(origin, normal, &lost, 1e-9),
            None,
            "not finite"
        );
    }

    #[test]
    fn a_point_drops_onto_the_plane_through_the_origin() {
        let (origin, normal) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.0, 1.0));
        let p = onto_plane(Vec3::new(7.0, -4.0, 9.0), origin, normal);
        assert!(p.dist(Vec3::new(7.0, -4.0, 3.0)) < 1e-12, "{p:?}");
        let on = Vec3::new(-2.0, 5.0, 3.0);
        assert!(
            onto_plane(on, origin, normal).dist(on) < 1e-12,
            "already on it"
        );
    }

    #[test]
    fn rays_from_a_vertex_read_either_way_round() {
        let vertex = Vec2::new(1.0, 1.0);
        // A radius from the centre out to (4, 5), its way (0.6, 0.8), whichever end comes first.
        for radius in [[vertex, Vec2::new(4.0, 5.0)], [Vec2::new(4.0, 5.0), vertex]] {
            let out = ray_out(vertex, radius).unwrap();
            assert!(out.dist(Vec2::new(0.6, 0.8)) < 1e-12, "{out:?}");
        }
        assert_eq!(
            ray_out(vertex, [vertex, vertex]),
            None,
            "both ends on the vertex"
        );
        let way = way_to(vertex, Vec2::new(1.0, 4.0)).unwrap();
        assert!(way.dist(Vec2::new(0.0, 1.0)) < 1e-12, "{way:?}");
        assert_eq!(way_to(vertex, vertex), None);

        // Two pieces of one ray, the same ray the other way, and a ray just off it.
        let x = Vec2::new(1.0, 0.0);
        assert!(same_ray(x, x, 1e-6));
        assert!(!same_ray(x, -x, 1e-6), "opposite ways are two rays");
        assert!(!same_ray(
            x,
            Vec2::new(1e-3, 1.0).normalized().unwrap(),
            1e-6
        ));
        assert!(!same_ray(x, Vec2::new(f64::NAN, 0.0), 1e-6));

        // Segments at more than a right angle run apart; square ones, or less, don't.
        let a = [Vec2::ZERO, x];
        assert!(run_apart(a, [Vec2::ZERO, Vec2::new(-1.0, 0.1)]));
        assert!(!run_apart(a, [Vec2::ZERO, Vec2::new(0.0, 1.0)]), "square");
        assert!(!run_apart(a, [Vec2::ZERO, Vec2::new(1.0, 1.0)]));

        // Two radii opening up and right: a point up and right is on their side, one down and
        // left isn't, and one on the line square to their bisector counts as their side.
        let (u, v) = (x, Vec2::new(0.0, 1.0));
        assert!(opens_towards(vertex, u, v, Vec2::new(2.0, 2.0)));
        assert!(!opens_towards(vertex, u, v, Vec2::new(0.0, 0.0)));
        assert!(
            opens_towards(vertex, u, v, Vec2::new(2.0, 0.0)),
            "on the square line"
        );
    }

    /// The arcs of one circle cover the union of their angles: a fillet's quarter turn either
    /// way round, two halves a whole rim, overlapping arcs once, an arc across the start of the
    /// turn its own width, and never more than a full turn. No arcs, or a value that isn't
    /// finite, give none.
    #[test]
    fn arc_cover_measures_the_union_of_arcs() {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        let near = |got: Option<f64>, want: f64| got.is_some_and(|g| (g - want).abs() < TOL);
        assert!(
            near(arc_cover(&[(0.0, FRAC_PI_2)]), FRAC_PI_2),
            "a quarter turn"
        );
        assert!(near(arc_cover(&[(PI, -FRAC_PI_2)]), FRAC_PI_2), "clockwise");
        assert!(near(arc_cover(&[(0.0, PI), (PI, PI)]), TAU), "two halves");
        assert!(
            near(arc_cover(&[(0.0, PI), (FRAC_PI_2, PI)]), 1.5 * PI),
            "overlapping arcs count once"
        );
        assert!(near(arc_cover(&[(1.5 * PI, PI)]), PI), "across the start");
        assert!(near(arc_cover(&[(0.0, 3.0 * TAU)]), TAU), "at most a turn");
        assert!(near(arc_cover(&[(0.0, 0.0)]), 0.0));
        assert_eq!(arc_cover(&[]), None);
        assert_eq!(arc_cover(&[(f64::NAN, 1.0)]), None);
        assert_eq!(arc_cover(&[(0.0, f64::INFINITY)]), None);
    }

    /// A rectangular pattern's holes make a full grid, however it is turned and in whatever order:
    /// its steps, each point's place and its centre lines, one along each row and one across each
    /// column. A row of three or more is a grid of one row. A place missing or taken twice, a point
    /// between places, a slanted lattice, too few points, a bad tolerance or a value that isn't
    /// finite make none.
    #[test]
    fn hole_grid_finds_full_rectangular_patterns() {
        let turn = |p: Vec2| turned_about(Vec2::new(5.0, -3.0), Vec2::new(0.6, 0.8), p);
        let place = |i: u32, j: u32| {
            turn(Vec2::new(
                10.0 + 20.0 * f64::from(i),
                7.0 + 12.0 * f64::from(j),
            ))
        };
        let grid: Vec<Vec2> = [(2, 1), (0, 0), (1, 0), (2, 0), (0, 1), (1, 1)]
            .iter()
            .map(|&(i, j)| place(i, j))
            .collect();
        let found = hole_grid(&grid, TOL).unwrap();
        let mut counts = found.counts;
        counts.sort_unstable();
        assert_eq!(counts, [2, 3], "rows of three, two rows, either way round");
        let mut steps = [found.along.len(), found.across.len()];
        steps.sort_by(f64::total_cmp);
        assert!(
            (steps[0] - 12.0).abs() < TOL && (steps[1] - 20.0).abs() < TOL,
            "{steps:?}"
        );
        assert!(found.along.dot(found.across).abs() < TOL);
        for (p, [i, j]) in grid.iter().zip(&found.places) {
            let node = found.origin + found.along * *i as f64 + found.across * *j as f64;
            assert!(node.dist(*p) < TOL, "{p:?} at {i}, {j}");
        }
        let lines = found.lines();
        assert_eq!(lines.len(), 5, "two rows and three columns");
        let on: usize = lines.iter().map(|(_, on)| on.len()).sum();
        assert_eq!(on, 12, "each point on one row and one column");
        for ([a, b], on) in &lines {
            let ends = [on.first().unwrap(), on.last().unwrap()].map(|k| grid[*k]);
            assert!(
                ends[0].dist(*a) < TOL && ends[1].dist(*b) < TOL,
                "a line runs from its first point to its last"
            );
        }

        let row = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(5.0, 0.0),
        ];
        let found = hole_grid(&row, TOL).unwrap();
        assert_eq!((found.counts, found.across), ([3, 1], Vec2::ZERO));
        let lines = found.lines();
        assert_eq!(lines.len(), 1, "a row is one line");
        let mut on = lines[0].1.clone();
        on.sort_unstable();
        assert_eq!(on, vec![0, 1, 2]);
        assert!(
            (lines[0].0[0].dist(lines[0].0[1]) - 10.0).abs() < TOL,
            "end to end"
        );

        let none = |points: &[Vec2]| hole_grid(points, TOL).is_none();
        assert!(none(&grid[1..]), "a place missing");
        assert!(
            none(&[grid.clone(), vec![grid[0]]].concat()),
            "a place taken twice"
        );
        let between = [0.0, 10.0, 15.0, 20.0].map(|x| Vec2::new(x, 0.0));
        assert!(none(&between), "a point between places");
        assert!(
            none(&[0.0, 10.0, 25.0].map(|x| Vec2::new(x, 0.0))),
            "uneven gaps: 25 is 5 from its nearest place"
        );
        let slanted =
            [(0.0, 0.0), (10.0, 0.0), (5.0, 8.0), (15.0, 8.0)].map(|(x, y)| Vec2::new(x, y));
        assert!(none(&slanted), "rows not square to their step");
        assert!(none(&row[..2]), "two points");
        assert!(none(&[row[0], row[1], Vec2::new(f64::NAN, 0.0)]));
        assert!(hole_grid(&row, -1.0).is_none() && hole_grid(&row, f64::NAN).is_none());
    }
}
