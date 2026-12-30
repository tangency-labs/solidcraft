//! The crossing of two cylinders whose axes lean apart by a hair, where it is one narrow hairpin.
//!
//! Not upstream (tangency-labs/solidcraft#38747). Walls of radii `r` and `q` that pass each other by
//! a depth `d` at one end and lean apart by an angle of sine `s` cross where `d - s z = K y² / 2`,
//! `z` along the axes and `y` across them, `K` the sum or the difference of `1/r` and `1/q`. For the
//! radii 10.432 and 2.948, `s = 9.2e-6` and `d = 1.6e-4` that is 17 long and at most 0.054 wide, and
//! the walls cut each other at `K y`, 0.67° at the open end and less towards the tip. Over the last
//! `t / s` of its length the walls are within a distance `t` of each other: 1.1 for `t = 1e-5`. A
//! curve traced along the walls until they part by more than the tolerance is not told where it
//! turns there: its two branches end short of the tip, or run past each other.
//!
//! The curve is known, though. A generator of the thinner cylinder at the angle `a` round it is the
//! line `X(a) + h u`. With `D` the way from the other axis to `X(a)` and `p` the part of `u`, both
//! square to that axis, it meets the other wall where
//!
//! ```text
//! |D + h p|² = q²,   s² h² + 2 (D · p) h + |D|² - q² = 0
//! ```
//!
//! and beside the hairpin the root of least size is the crossing: one height for every angle, smooth
//! through the tip ([`Crossing::at`]). [`hairpin_crossing`] fits a cubic to it that keeps its
//! points and tangents, and holds that to a hundredth of the tolerance.
//!
//! No recursion.

use super::Cone;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{det, max2, min2, EFF_ZERO, EFF_ZERO_PARAM, PI};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::math::{CPoint, NOW};
use crate::surface::surf_of_revolution::p3::Revolved;
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};

/// How far round the thinner cylinder from its tip a hairpin is followed, in radians.
const WIDEST: f64 = 1.0;

/// The first step round the cylinder in the searches from the tip, in radians; doubled each time.
const FIRST_STEP: f64 = 1.0 / 1024.0;

/// Bisections of a bracket: past them it is two neighbouring numbers.
const HALVINGS: usize = 80;

/// The most cubic spans one piece of a hairpin is fitted with.
const MOST_SPANS: u32 = 64;

/// The share of the tolerance the fitted cubic may stray from the crossing.
const FIT_SHARE: f64 = 0.01;

/// Whether two cylinders of `radii` whose axes lean apart by an angle of sine `lean` cross in a
/// hairpin too tight for the check of a curve of `size`. It turns on a radius of `lean / K`, and
/// `SmBSplineCurve` tests 13 and 14 refuse one below a ten-thousandth of the curve's size, or of
/// less; the greater `K`, of walls side by side, is taken for both.
pub(crate) fn turns_tightly(lean: f64, radii: [f64; 2], size: f64) -> bool {
    let [r, q] = radii;
    lean / (1.0 / r + 1.0 / q) < size * 1e-4
}

/// Where the generators of one cylinder meet the wall of another that leans from it by a hair.
struct Crossing {
    /// A point of the thinner cylinder's axis, between the ends of what the two faces share: heights
    /// are measured from it.
    origin: Point3,
    axis: Vec3,
    /// Square to `axis`, towards where the walls meet; angles run from it to `side`.
    out: Vec3,
    side: Vec3,
    radius: f64,
    other_origin: Point3,
    other_axis: Vec3,
    other_radius: f64,
    /// The part of `axis` square to `other_axis`, and its length squared.
    lean: Vec3,
    lean_squared: f64,
}

/// The crossing on one generator.
#[derive(Clone, Copy)]
struct Met {
    point: Point3,
    height: f64,
    /// The derivatives of `height` and `point` by the angle.
    rise: f64,
    along: Vec3,
}

impl Crossing {
    /// The crossing on the generator at `angle` (module docs); `None` where that generator does not
    /// come near the wall.
    fn at(&self, angle: f64) -> Option<Met> {
        let (sin, cos) = det::sin_cos(angle);
        let arm = self.radius * (cos * self.out + sin * self.side);
        let turn = self.radius * (cos * self.side - sin * self.out);
        let across = |v: Vec3| v - v.dot(self.other_axis) * self.other_axis;
        let from = across(self.origin + arm - self.other_origin);
        let apart = from.length();
        let past = (apart - self.other_radius) * (apart + self.other_radius);
        let half = from.dot(self.lean);
        let under = half * half - self.lean_squared * past;
        if under.is_nan() || under <= 0.0 {
            return None;
        }
        // (the sum of two numbers of one sign loses nothing, and gives the root of least size)
        let root = sqrt(under).copysign(half);
        let height = -past / (half + root);
        let turned = across(turn);
        let rise = -(height * turned.dot(self.lean) + from.dot(turned)) / root;
        (height.is_finite() && rise.is_finite()).then(|| Met {
            point: self.origin + arm + height * self.axis,
            height,
            rise,
            along: turn + rise * self.axis,
        })
    }

    /// How far `point` is off the farther of the two walls.
    fn off_walls(&self, point: Point3) -> f64 {
        let off = |origin: Point3, axis: Vec3, radius: f64| {
            let from = point - origin;
            ((from - from.dot(axis) * axis).length() - radius).abs()
        };
        max2(
            off(self.origin, self.axis, self.radius),
            off(self.other_origin, self.other_axis, self.other_radius),
        )
    }

    /// The angle at the hairpin's tip, where the crossing's height turns back.
    fn tip(&self) -> Option<f64> {
        let mut reach = FIRST_STEP;
        while reach <= WIDEST {
            let rising = |angle: f64| self.at(angle).is_some_and(|met| met.rise > 0.0);
            let (before, after) = (self.at(-reach)?, self.at(reach)?);
            if (before.rise > 0.0) != (after.rise > 0.0) {
                let first = rising(-reach);
                return Some(last_where(-reach, reach, |angle| rising(angle) == first));
            }
            reach *= 2.0;
        }
        None
    }

    /// The crossing between the angles `from` and `to` as a cubic B-spline through its points with
    /// its tangents, and how far that is off the walls; `None` where [`MOST_SPANS`] spans stray
    /// farther than `share` from the crossing. Its parameter runs evenly with the angle, over about
    /// the curve's length.
    fn fitted(&self, from: f64, to: f64, share: f64) -> Result<Option<(BSplineCurve, f64)>> {
        let mut spans = 4_u32;
        while spans <= MOST_SPANS {
            let step = (to - from) / f64::from(spans);
            let mut met = Vec::new();
            for i in 0..=spans {
                let angle = if i == spans {
                    to
                } else {
                    from + f64::from(i) * step
                };
                let Some(here) = self.at(angle) else {
                    return Ok(None);
                };
                met.push(here);
            }
            let (strays, off) = self.strays(&met, from, step);
            if strays <= share {
                return Ok(cubic_through(&met, step)?.map(|curve| (curve, off)));
            }
            spans *= 2;
        }
        Ok(None)
    }

    /// How far the cubics between neighbours of `met`, `step` apart from the angle `from` on, stray
    /// from the crossing and from the walls, read at the quarters of each. Infinite where the
    /// crossing cannot be read.
    fn strays(&self, met: &[Met], from: f64, step: f64) -> (f64, f64) {
        let (mut strays, mut off) = (0.0, 0.0);
        let mut start = from;
        for (a, b) in met.iter().zip(met.iter().skip(1)) {
            for t in [0.25, 0.5, 0.75] {
                let s = 1.0 - t;
                let point = s * s * (1.0 + 2.0 * t) * a.point
                    + t * t * (1.0 + 2.0 * s) * b.point
                    + s * s * t * step * a.along
                    - t * t * s * step * b.along;
                let Some(there) = self.at(start + t * step) else {
                    return (f64::INFINITY, f64::INFINITY);
                };
                strays = max2(strays, point.distance(there.point));
                off = max2(off, self.off_walls(point));
            }
            start += step;
        }
        (strays, off)
    }
}

/// The cubic B-spline through the points of `met`, `step` apart in angle, with their tangents: each
/// inner knot twice, its control points a third of a span before and after each point.
fn cubic_through(met: &[Met], step: f64) -> Result<Option<BSplineCurve>> {
    let length: f64 = met
        .iter()
        .zip(met.iter().skip(1))
        .map(|(a, b)| a.point.distance(b.point))
        .sum();
    let Some(last) = met.len().checked_sub(1) else {
        return Ok(None);
    };
    let span = length / last as f64;
    if !span.is_finite() || span <= 0.0 {
        return Ok(None);
    }
    let control = |p: Point3| CPoint::new(p.x, p.y, p.z, NOW);
    let (mut points, mut knots) = (Vec::new(), Vec::new());
    for (i, here) in met.iter().enumerate() {
        let arm = step / 3.0 * here.along;
        let knot = i as f64 * span;
        let ends = i == 0 || i == last;
        points.push(control(if i == 0 { here.point } else { here.point - arm }));
        points.push(control(if i == last {
            here.point
        } else {
            here.point + arm
        }));
        knots.extend(std::iter::repeat_n(knot, if ends { 4 } else { 2 }));
    }
    Ok(Some(BSplineCurve::from_nurb(
        NlCurve::new(points, 3, knots)?,
        3,
        false,
    )))
}

/// The last number from `from` towards `to` where `holds` does, which holds at `from` and not at
/// `to` and changes once between.
fn last_where(from: f64, to: f64, holds: impl Fn(f64) -> bool) -> f64 {
    let (mut held, mut not) = (from, to);
    for _ in 0..HALVINGS {
        let middle = 0.5 * (held + not);
        if holds(middle) {
            held = middle;
        } else {
            not = middle;
        }
    }
    held
}

/// `degrees` less whole turns, from -180 on and below 180.
fn within_half_a_turn(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// Whether the angles of a face on the cylinder about `cone`'s axis, from `start` to `end` degrees,
/// have those of the crossing between the angles `feet`, which lie well within half a turn of each
/// other: `None` where they do not. Else the crossing's angle at the seam of a face all the way
/// round, where the crossing passes it.
fn seam_between(
    crossing: &Crossing,
    cone: &Cone,
    [start, end]: [f64; 2],
    feet: [f64; 2],
    tol: f64,
) -> Option<Vec<f64>> {
    let frame = cone.rev().position();
    let (x, y) = (frame.x_axis(), frame.y_axis());
    let turned = |angle: f64, from: f64| {
        let way = crossing.at(angle)?.point - frame.origin();
        let degrees = det::atan2(way.dot(y), way.dot(x)) * 180.0 / PI;
        Some(within_half_a_turn(degrees - from))
    };
    let [first, last] = feet;
    if end - start < 360.0 * (1.0 - EFF_ZERO_PARAM) {
        let (middle, half) = (0.5 * (start + end), 0.5 * (end - start));
        let slack = tol / cone.bot_radius() * 180.0 / PI;
        let (before, after) = (turned(first, middle)?, turned(last, middle)?);
        // (more than half a turn apart they lie on both sides of what the face leaves out)
        let held = max2(before.abs(), after.abs()) <= half + slack;
        return (held && (after - before).abs() < 180.0).then(Vec::new);
    }
    let (before, after) = (turned(first, start)?, turned(last, start)?);
    if (before < 0.0) == (after < 0.0) || max2(before.abs(), after.abs()) > 90.0 {
        return Some(Vec::new());
    }
    Some(vec![last_where(first, last, |angle| {
        turned(angle, start).is_some_and(|t| (t < 0.0) == (before < 0.0))
    })])
}

/// The crossing of the walls of the cylinders `walls` over their faces' `domains`, added to `out`
/// where it is one tight hairpin ([`turns_tightly`]) with its tip between the ends the faces share
/// and both its feet on one of them: a single curve from foot to foot, parted only at the faces'
/// seams, once where both pass it at one point. The feet lie on the end the crossing reaches, to
/// rounding.
///
/// Returns whether it was: `false`, `out` as it was, for every other pair, which is left to the
/// general intersection. So is a hairpin narrower at its feet than the tolerance, one a face holds
/// only a part of, and one that is not fitted within [`FIT_SHARE`] of the tolerance.
///
/// # Errors
///
/// Those of the domains' conversion and of the curve.
pub(super) fn hairpin_crossing(
    k: &Kernel,
    walls: [&Cone; 2],
    domains: [&Extent2d; 2],
    boxes: [&Extent3d; 2],
    tol: f64,
    out: &mut SurfaceIntersection,
) -> Result<bool> {
    let ([thin, thick], [thin_domain, thick_domain]) =
        if walls[0].bot_radius() <= walls[1].bot_radius() {
            (walls, domains)
        } else {
            ([walls[1], walls[0]], [domains[1], domains[0]])
        };
    let (r, q) = (thin.bot_radius(), thick.bot_radius());
    let (frame, other_frame) = (thin.rev().position(), thick.rev().position());
    let (axis, other_axis) = (frame.z_axis(), other_frame.z_axis());
    let Ok(both) = boxes[0].intersect(boxes[1]) else {
        return Ok(false);
    };
    let sine = axis.cross(other_axis).length();
    if r <= EFF_ZERO || sine <= EFF_ZERO || !turns_tightly(sine, [r, q], both.size().length()) {
        return Ok(false);
    }

    // the heights the two faces share, along the thinner one's axis
    let trim = thin.convert_domain_from_nurbs_to_step(k, thin_domain)?;
    let other_trim = thick.convert_domain_from_nurbs_to_step(k, thick_domain)?;
    let on_thin = |v: f64| {
        let point = other_frame.origin() + v * other_axis;
        (point - frame.origin()).dot(axis)
    };
    let ends = [on_thin(other_trim.v_min()), on_thin(other_trim.v_max())];
    let low = max2(trim.v_min(), min2(ends[0], ends[1]));
    let high = min2(trim.v_max(), max2(ends[0], ends[1]));
    if low.is_nan() || high.is_nan() || high - low <= tol {
        return Ok(false);
    }

    // where the walls come nearest halfway up: on the far side of the thinner one inside the other
    let middle = 0.5 * (low + high);
    let origin = frame.origin() + middle * axis;
    let foot = other_frame.origin() + (origin - other_frame.origin()).dot(other_axis) * other_axis;
    let way = foot - origin;
    let way = way - way.dot(axis) * axis;
    let apart = way.length();
    if apart.is_nan() || apart <= EFF_ZERO {
        return Ok(false);
    }
    let beside = (apart - (q + r)).abs() <= (apart - (q - r)).abs();
    let towards = if beside { way / apart } else { -way / apart };
    let lean = axis - axis.dot(other_axis) * other_axis;
    let crossing = Crossing {
        origin,
        axis,
        out: towards,
        side: axis.cross(towards),
        radius: r,
        other_origin: other_frame.origin(),
        other_axis,
        other_radius: q,
        lean,
        lean_squared: lean.length_squared(),
    };

    // how far a point of the crossing lies past the nearer end of what the faces share
    let past_an_end = |met: &Met| {
        let height = met.height + middle;
        let other_height = (met.point - other_frame.origin()).dot(other_axis);
        max2(
            max2(trim.v_min() - height, height - trim.v_max()),
            max2(
                other_trim.v_min() - other_height,
                other_height - other_trim.v_max(),
            ),
        )
    };
    let Some(tip) = crossing.tip() else {
        return Ok(false);
    };
    let Some(turn) = crossing.at(tip) else {
        return Ok(false);
    };
    if past_an_end(&turn) >= -tol {
        return Ok(false);
    }
    let inside = |angle: f64| crossing.at(angle).is_some_and(|m| past_an_end(&m) <= 0.0);
    let foot_towards = |direction: f64| -> Option<f64> {
        let (mut held, mut step) = (tip, FIRST_STEP);
        while step <= WIDEST {
            let angle = tip + direction * step;
            if past_an_end(&crossing.at(angle)?) > 0.0 {
                return Some(last_where(held, angle, inside));
            }
            held = angle;
            step *= 2.0;
        }
        None
    };
    let (Some(first), Some(last)) = (foot_towards(-1.0), foot_towards(1.0)) else {
        return Ok(false);
    };

    // from foot to foot, parted at the seams
    let mut seams = Vec::new();
    for (cone, span) in [(thin, &trim), (thick, &other_trim)] {
        let turn = [span.u_min(), span.u_max()];
        match seam_between(&crossing, cone, turn, [first, last], tol) {
            Some(seam) => seams.extend(seam),
            None => return Ok(false),
        }
    }
    seams.sort_by(f64::total_cmp);
    // (two cylinders drawn along one axis have both seams at the tip: one stop, on both to the
    // tolerance)
    seams.dedup_by(|next, kept| {
        crossing
            .at(*next)
            .zip(crossing.at(*kept))
            .is_some_and(|(a, b)| a.point.distance(b.point) <= tol)
    });
    let mut stops = vec![first];
    stops.extend(seams);
    stops.push(last);
    let mut pieces = Vec::new();
    for (&from, &to) in stops.iter().zip(stops.iter().skip(1)) {
        // (the two ends of the whole hairpin are its width apart)
        if r * (to - from) <= tol {
            return Ok(false);
        }
        let Some(piece) = crossing.fitted(from, to, FIT_SHARE * tol)? else {
            return Ok(false);
        };
        pieces.push(piece);
    }
    for (curve, off) in pieces {
        out.curves_3d.push(Curve::from(curve));
        out.surface1_uv_curves.push(None);
        out.surface2_uv_curves.push(None);
        out.curve_types.push(TsectCurveType::Crossing);
        out.deviations.push(off);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_surface::BoundingBoxRequest;

    const TOL: f64 = 1e-5;

    /// A cylinder about z from 0 to `height` and one of radius `thin` whose axis leans by `lean` in
    /// the plane y = 0, starts at (`at`, 0, -1) and passes both ends of the first.
    struct Pair {
        radius: f64,
        height: f64,
        thin: f64,
        lean: f64,
        at: f64,
        /// -1 where the walls meet side by side, 1 where the thinner one is inside the other.
        side: f64,
    }

    impl Pair {
        /// The walls whose seams lie `turns` degrees round their axes from the plane y = 0.
        fn walls(&self, k: &Kernel, turns: [f64; 2]) -> [Cone; 2] {
            let c = sqrt(1.0 - self.lean * self.lean);
            let made = |origin: Vec3, x: Vec3, radius: f64, height: f64, turn: f64| {
                let (sin, cos) = det::sin_cos(turn * PI / 180.0);
                let (from, across) = (cos * x + sin * Vec3::Y, cos * Vec3::Y - sin * x);
                let mut wall = Cone::new_cylinder_bounded(
                    origin, from, across, radius, 0.0, 360.0, height, false, false, false,
                );
                wall.make_nurb(k).unwrap();
                wall
            };
            let leaning = Vec3::new(c, 0.0, -self.lean);
            let start = Vec3::new(self.at, 0.0, -1.0);
            [
                made(Vec3::ZERO, Vec3::X, self.radius, self.height, turns[0]),
                made(start, leaning, self.thin, self.height + 2.0, turns[1]),
            ]
        }

        /// How far the point is off the farther of the two walls.
        fn off(&self, p: Vec3) -> f64 {
            let c = sqrt(1.0 - self.lean * self.lean);
            let axis = Vec3::new(self.lean, 0.0, c);
            let from = p - Vec3::new(self.at, 0.0, -1.0);
            let first = (det::hypot(p.x, p.y) - self.radius).abs();
            let second = ((from - from.dot(axis) * axis).length() - self.thin).abs();
            first.max(second)
        }
    }

    /// What [`hairpin_crossing`] finds of two walls over all their surfaces.
    fn crossed(k: &Kernel, [a, b]: [&Cone; 2]) -> (bool, SurfaceIntersection) {
        let mut out = SurfaceIntersection::default();
        let domains = [a, b].map(|w| w.rev().base().natural_uv_domain());
        let extent = |wall: &Cone, domain: &Extent2d| {
            let request = BoundingBoxRequest {
                normal: true,
                ..BoundingBoxRequest::default()
            };
            let base = wall.rev().base();
            let found = base.calculate_bounding_box(k, domain, &request).unwrap();
            found.normal.unwrap()
        };
        let boxes = [extent(a, &domains[0]), extent(b, &domains[1])];
        let found = hairpin_crossing(
            k,
            [a, b],
            [&domains[0], &domains[1]],
            [&boxes[0], &boxes[1]],
            TOL,
            &mut out,
        )
        .unwrap();
        (found, out)
    }

    /// tangency-labs/solidcraft#38747: the two pairs of the issue, and two of our own that pass each
    /// other by 1.5e-4 at z = 0 and lean by 1e-5.
    ///
    /// In the plane y = 0 the leaning wall's generator beside the first wall is
    /// `x = at + s (z + 1) / c ∓ thin / c`, which is `radius` at the tip: `z = (radius - at ± thin / c)
    /// c / s - 1`. The feet are on the end face z = 0, `y = ± sqrt(2 d / K)` to first order, with
    /// `d` the depth there and `K` the sum or the difference of the curvatures; the next order is a
    /// share of `y² / thin²`, 3e-4 at most.
    #[test]
    fn a_hairpin_is_one_curve_from_foot_to_foot_through_its_tip() {
        let k = Kernel::default();
        let pair = |[radius, height, thin]: [f64; 3], lean: f64, at: f64, side: f64| Pair {
            radius,
            height,
            thin,
            lean,
            at,
            side,
        };
        let own = [10.0, 20.0, 3.0];
        let pairs = [
            pair(
                [10.432, 19.783, 2.948],
                9.172114295293407e-6,
                13.379833192971471,
                -1.0,
            ),
            pair(
                [11.399, 25.783, 1.797],
                -1.162977230864645e-5,
                9.602235843046417,
                1.0,
            ),
            pair(own, 1e-5, 13.0 - 1e-5 - 1.5e-4, -1.0),
            pair(own, -1e-5, 7.0 + 1e-5 + 1.5e-4, 1.0),
        ];
        for (i, pair) in pairs.iter().enumerate() {
            let c = sqrt(1.0 - pair.lean * pair.lean);
            let reach = pair.at + pair.side * pair.thin / c;
            let tip = (pair.radius - reach) * c / pair.lean - 1.0;
            let depth = (reach + pair.lean / c - pair.radius).abs();
            let bend = 1.0 / pair.thin - pair.side / pair.radius;
            let wide = sqrt(2.0 * depth / bend);
            // (the seams clear of the hairpin, the first wall's at its tip, one across a branch, both
            // walls' at the tip, and one of each: side by side, the leaning wall faces the first
            // half a turn from its own x)
            let branch = 0.5 * wide / pair.radius * 180.0 / PI;
            let facing = if pair.side < 0.0 { 180.0 } else { 0.0 };
            for (turns, pieces) in [
                ([35.0, 35.0], 1),
                ([0.0, 35.0], 2),
                ([branch, 35.0], 2),
                ([0.0, facing], 2),
                ([branch, facing], 3),
            ] {
                let [a, b] = pair.walls(&k, turns);
                for walls in [[&a, &b], [&b, &a]] {
                    let at = format!("pair {i}, seams {turns:?}");
                    let (found, out) = crossed(&k, walls);
                    assert!(found, "{at}");
                    assert_eq!(out.curves_3d.len(), pieces, "{at}");
                    assert_eq!(out.curve_types, vec![TsectCurveType::Crossing; pieces]);
                    let mut ends: Vec<Vec3> = Vec::new();
                    let mut top = 0.0_f64;
                    for (curve, off) in out.curves_3d.iter().zip(&out.deviations) {
                        assert!(*off <= FIT_SHARE * TOL, "{at}: {off}");
                        let over = curve.natural_interval();
                        for j in 0..=400_u32 {
                            let t = over.evaluate(f64::from(j) / 400.0);
                            let p = curve.evaluate_point(&k, t).unwrap();
                            assert!(pair.off(p) < FIT_SHARE * TOL, "{at}: {p:?}");
                            top = top.max(p.z);
                            if j == 0 || j == 400 {
                                ends.push(p);
                            }
                        }
                    }
                    assert!((top - tip).abs() < 1e-3, "{at}: {top}, not {tip}");
                    // the pieces run on from one another, and the whole from foot to foot
                    for joint in ends[1..ends.len() - 1].chunks(2) {
                        assert!(joint[0].distance(joint[1]) < 1e-9, "{at}: {joint:?}");
                    }
                    let feet = [ends[0], ends[ends.len() - 1]];
                    for foot in feet {
                        assert!(foot.z.abs() < 1e-8, "{at}: {foot:?}");
                        assert!((foot.y.abs() - wide).abs() < 1e-3 * wide, "{at}: {foot:?}");
                    }
                    assert!(feet[0].y * feet[1].y < 0.0, "{at}: {feet:?}");
                }
            }
        }
    }

    /// Walls that cross in a wide bend, that pass each other all the way up (the tip would be 50 up)
    /// and that pass each other nowhere are left to the general intersection.
    #[test]
    fn other_pairs_of_leaning_walls_are_left() {
        let k = Kernel::default();
        for (lean, depth) in [(1.8e-3, 1.44e-2), (1e-5, 5e-4), (1e-5, -1e-4)] {
            let pair = Pair {
                radius: 10.0,
                height: 20.0,
                thin: 3.0,
                lean,
                at: 13.0 - lean - depth,
                side: -1.0,
            };
            let [a, b] = pair.walls(&k, [35.0, 35.0]);
            let (found, out) = crossed(&k, [&a, &b]);
            assert!(!found && out.curves_3d.is_empty(), "{lean} {depth}");
        }
    }
}
