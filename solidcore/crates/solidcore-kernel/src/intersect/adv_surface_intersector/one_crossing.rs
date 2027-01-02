//! Two cylinders that cross in one closed curve, traced twice (tangency-labs/solidcraft#38726).
//!
//! Not upstream. `FindInteriorCurves` leaves out a start point that lies on a curve found already,
//! within ten tolerances at most. A trace keeps within the tolerance of both surfaces, not of the
//! crossing: where they meet at the angle `a` it can run `tolerance / a` beside it. A rod of radius
//! 0.18 and a hole of radius 0.39 that overlap by 1.5e-5 cross at 0.014 rad beside such a start
//! point, and the first trace passed it 1.35e-4 away, 27 tolerances. So the one small loop was
//! traced again and kept twice, and the two copies crossed each other wherever they part.
//!
//! No distance tells a second trace of one crossing from another crossing as near. The number of
//! crossings does. Let the axes be askew, their shortest distance `D` along `n`, and `y`, `z` a
//! point's offset from the first axis across and along `n`, `v` its offset across `n` from the
//! second. The first cylinder is `y^2 + z^2 = r1^2`, the second `v^2 + (z - D)^2 = r2^2`, and
//! `(y, v)` tells the place along the first axis. With `max(r1, r2) < D < r1 + r2` they share the
//! points of the first circle with `z >= D - r2`, which is over 0 and under `r1`: one arc of under
//! half the circle. On it `v = +-sqrt(r2^2 - (D - z)^2)`, two values that meet at each of the arc's
//! ends and nowhere else. So the crossing is one closed curve, and it goes once round the origin of
//! `(y, v)`, which is the line of the shortest distance.
//!
//! A closed curve traced round that line, and never so near it that more than three quarters of the
//! overlap are left, goes past every part of the crossing. Any other trace of the two is then that
//! crossing again. Both are proved over the whole of a curve, not at points of it: over a piece the
//! curve stays within the hull of the piece's control points, and what is asked there holds for the
//! hull ([`OneCrossing::turn_along`]). Every other pair of surfaces is left as it was, and so is a
//! pair of cylinders with two crossings (`D < |r1 - r2|`) or parallel axes.
//!
//! A trace of such a pair is not closed across the loop either (`SurfaceIntersector::crosses_once`).

use core::f64::consts::TAU;

use crate::curve::curve::Curve;
use crate::error::{ignored, Result};
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{det, max2};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;

/// The least sine of the angle between two axes that are askew: the rounding of their distance
/// grows as one over it.
const LEAST_SINE: f64 = 1e-6;

/// The part of the overlap that may be left at a point of a curve round the crossing.
const MOST_LEFT: f64 = 0.75;

/// How often a curve's knot span is halved until the hull of a piece tells how it turns. For a
/// small overlap `o` and with the crossing's reach each way scaled to 1, a point `p` of
/// `(y, v)` has `o (1 - |p|^2)` of the overlap left and the bound of [`OneCrossing::turn_along`]
/// is `o |p - m|^2` above that, for `m` the piece's middle. The crossing itself, `|p| = 1`, passes
/// in pieces of up to 90 degrees, and a trace that has two thirds of `o` left all along in pieces
/// of up to 45: twice halved, a span of half the round passes in either.
const MOST_HALVINGS: u32 = 8;

/// The least a piece's control points lie towards its middle from the line of the shortest
/// distance, as a dot product, the crossing's reach each way scaled to 1. By the rule of
/// [`MOST_HALVINGS`] it is at least 1/8 where the piece's depth passes.
const LEAST_TOWARDS: f64 = 0.0625;

/// How much the rounding here may come to, for each unit of the lengths it is read from and over
/// the sine between the axes. Counted in units of 2^-53: the normal is a cross product over that
/// sine, off by under 8 of them over it, and a wall's other direction by under 6 more. An offset
/// from an axis is then off by under 32 over the sine, of the whole way from the axis's point, in
/// its two parts together; its length, the quotient and the sums add under 8. Twice that for the
/// two walls, and under 16 for the axes' distance in the overlap, is under 100.
const ROUNDING: f64 = 64.0 * f64::EPSILON;

/// The part of the overlap that a piece's error and rounding may come to.
const MOST_ROUNDING: f64 = 1e-3;

/// One of the two cylinders.
struct Wall {
    /// A point of its axis.
    origin: Point3,
    /// The unit direction square to its axis and to the shortest distance.
    across: Vec3,
    radius: f64,
    /// How far across the crossing reaches.
    half_width: f64,
}

/// Two cylinders that cross in one closed curve.
pub(super) struct OneCrossing {
    walls: [Wall; 2],
    /// The unit direction of the axes' shortest distance.
    normal: Vec3,
    /// How far the cylinders overlap: their radii less that distance.
    overlap: f64,
    /// The lengths the overlap is read from: the radii and the way between the axes' points.
    reach: f64,
    /// [`ROUNDING`] over the sine between the axes.
    rounding: f64,
}

/// A point of a cylinder's axis, its unit axis and its radius; `None` for another surface.
fn cylinder(surface: &Surface) -> Option<(Point3, Vec3, f64)> {
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return None;
    };
    let radius = cone.radius(0.0);
    if !cone.is_cylinder() || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let position = cone.rev().position();
    Some((position.origin(), position.z_axis(), radius))
}

impl OneCrossing {
    /// The crossing of `surfaces`, where they are cylinders proved to have one (module doc).
    pub(super) fn of(surfaces: [&Surface; 2]) -> Option<Self> {
        let [first, second] = surfaces;
        let ((o1, a1, r1), (o2, a2, r2)) = (cylinder(first)?, cylinder(second)?);
        let cross = a1.cross(a2);
        let sine = cross.length();
        if sine.is_nan() || sine <= LEAST_SINE {
            return None;
        }
        let normal = cross / sine;
        let between = o2 - o1;
        let along = between.dot(normal);
        let (normal, distance) = if along < 0.0 {
            (-normal, -along)
        } else {
            (normal, along)
        };
        let overlap = r1 + r2 - distance;
        // (a distance that is no number is not greater than the radii)
        let one = overlap > 0.0 && distance > max2(r1, r2);
        if !one {
            return None;
        }
        // the arc's end, z = D - r2, is sqrt(r1^2 - z^2) across; the same holds the other way
        let wall = |origin, axis: Vec3, radius: f64| Wall {
            origin,
            across: normal.cross(axis),
            radius,
            half_width: sqrt(overlap * (2.0 * radius - overlap)),
        };
        Some(Self {
            walls: [wall(o1, a1, r1), wall(o2, a2, r2)],
            normal,
            overlap,
            reach: r1 + r2 + between.length(),
            rounding: ROUNDING / sine,
        })
    }

    /// How far `point` lies from each wall's axis: across, and along the shortest distance.
    fn offsets(&self, point: Point3) -> [[f64; 2]; 2] {
        self.walls.each_ref().map(|wall| {
            let off = point - wall.origin;
            [off.dot(wall.across), off.dot(self.normal)]
        })
    }

    /// A bound of the rounding in what is read at points no further than `far` from either wall's
    /// axis point ([`ROUNDING`]).
    fn rounding_within(&self, far: f64) -> f64 {
        self.rounding * (self.reach + far)
    }

    /// Whether [`MOST_LEFT`] of the overlap, less `slack`, or less is left at `point`, and it is no
    /// further outside than that. On the line of the shortest distance, between the axes, all of
    /// the overlap is left. A trace within 5e-6 of both walls stays inside from an overlap of
    /// 1.34e-5 on.
    fn is_beside(&self, point: Point3, slack: f64) -> bool {
        let left: f64 = self
            .walls
            .iter()
            .zip(self.offsets(point))
            .map(|(wall, [across, along])| wall.radius - det::hypot(across, along))
            .sum();
        left.abs() <= MOST_LEFT * self.overlap - slack
    }

    /// The angle by which a piece of a curve turns about the line of the shortest distance, the
    /// crossing's reach each way scaled to 1, where the hull of `hull` holds the piece, `hull`'s
    /// first and last are its ends, and each comes with the bound of its coordinates' error.
    /// `None` where the hull does not tell it, or not that the whole piece is beside the crossing
    /// ([`Self::is_beside`]).
    ///
    /// All that is asked holds for the hull once it holds for its points:
    ///
    /// - What is left of the overlap, the radii less the distances from the axes, is a concave
    ///   function of the point. So it is least at one of `hull`.
    /// - A distance from an axis is at least the offset's part along any unit direction square to
    ///   the axis. With each wall's direction to the middle of `hull`, the radii less those parts
    ///   are a bound from above, and an affine function of the point: greatest at one of `hull`.
    /// - `(y, v)` is affine in the point too. Where every one of `hull` is on the middle's side of
    ///   the origin, so is the piece, which then does not go round it: its turn is the angle
    ///   between its ends, under half a round.
    fn turn_along(&self, hull: &[(Point3, f64)]) -> Option<f64> {
        let (&(first, _), &(last, _)) = (hull.first()?, hull.last()?);
        let count = f64::from(u32::try_from(hull.len()).ok()?);
        let (mut sum, mut error, mut farthest) = (Vec3::ZERO, 0.0, 0.0);
        for &(point, e) in hull {
            sum += point;
            error = max2(error, e);
            for wall in &self.walls {
                farthest = max2(farthest, point.distance(wall.origin));
            }
        }
        // a point is off by sqrt(3) of its coordinates' error at most, and so is each of the two
        // distances. What the overlap and the offsets are off by through the rounding here comes
        // on top. Under the next line's limit both move `(y, v)`, scaled, by less than a
        // thousandth: far less than `LEAST_TOWARDS`
        let slack = 8.0 * error + self.rounding_within(farthest);
        let precise = slack <= MOST_ROUNDING * self.overlap;
        if !precise {
            return None;
        }
        let middle = self.offsets(sum / count);
        let far = middle.map(|[across, along]| det::hypot(across, along));
        if !far.iter().all(|&far| far > 0.0) {
            return None;
        }
        for &(point, _) in hull {
            let (mut left, mut towards) = (0.0, 0.0);
            let offsets = self.offsets(point);
            for (((wall, [a, b]), [am, bm]), far) in
                self.walls.iter().zip(offsets).zip(middle).zip(far)
            {
                left += wall.radius - (a * am + b * bm) / far;
                towards += (a / wall.half_width) * (am / wall.half_width);
            }
            let passes = left <= MOST_LEFT * self.overlap - slack
                && towards >= LEAST_TOWARDS
                && self.is_beside(point, slack);
            if !passes {
                return None;
            }
        }
        let place = |point| {
            let [[y, _], [v, _]] = self.offsets(point);
            let [first, second] = &self.walls;
            [y / first.half_width, v / second.half_width]
        };
        let ([y0, v0], [y, v]) = (place(first), place(last));
        Some(det::atan2(y0 * v - v0 * y, y0 * y + v0 * v))
    }

    /// The angle by which `curve`, traced on both cylinders, turns about the line of the shortest
    /// distance from its start to its end, where it closes within `tolerance`. `None` where it does
    /// not, or where that angle is not proved over every piece of it ([`Self::turn_along`]).
    ///
    /// A trace is a B-spline (`flush_crv`). A line, an ellipse, a hyperbola and a parabola are read
    /// by the same exact control points. No other kind has any, and none is told.
    ///
    /// # Errors
    ///
    /// A cancellation or an unported step.
    fn turn_of(&self, k: &Kernel, curve: &Curve, tolerance: f64) -> Result<Option<f64>> {
        let Some((knots, _)) = ignored(curve.knots(k, None))? else {
            return Ok(None);
        };
        let Some(pieces) = curve.pieces() else {
            return Ok(None);
        };
        // the pieces still to read and how often each was halved, the next one last
        let mut ahead: Vec<(f64, f64, u32)> = knots
            .iter()
            .zip(knots.iter().skip(1))
            .rev()
            .map(|(&from, &to)| (from, to, 0))
            .collect();
        let mut ends: Option<[Point3; 2]> = None;
        let mut turned = 0.0;
        while let Some((from, to, halved)) = ahead.pop() {
            let Some(hull) = pieces.hull_points(&Extent1d::from_min_max(from, to)) else {
                return Ok(None);
            };
            let (Some(&(first, _)), Some(&(last, _))) = (hull.first(), hull.last()) else {
                return Ok(None);
            };
            // (points of the curve itself: no halving helps)
            if !(self.is_beside(first, 0.0) && self.is_beside(last, 0.0)) {
                return Ok(None);
            }
            if let Some(turn) = self.turn_along(&hull) {
                turned += turn;
                ends = Some([ends.map_or(first, |[start, _]| start), last]);
            } else if halved < MOST_HALVINGS {
                let mid = from + 0.5 * (to - from);
                ahead.push((mid, to, halved + 1));
                ahead.push((from, mid, halved + 1));
            } else {
                return Ok(None);
            }
        }
        let closed = ends.is_some_and(|[start, end]| start.distance(end) <= tolerance);
        Ok(closed.then_some(turned))
    }

    /// Whether `curve`, traced on both cylinders, closes within `tolerance` and goes all the way
    /// round their crossing, once. Not where that is not proved.
    ///
    /// # Errors
    ///
    /// Those of [`Self::turn_of`].
    fn is_traced_by(&self, k: &Kernel, curve: &Curve, tolerance: f64) -> Result<bool> {
        let turned = self.turn_of(k, curve, tolerance)?;
        // (a closed curve's turns add up to a whole number of rounds)
        Ok(turned.is_some_and(|turned| (turned.abs() - TAU).abs() < 1.0))
    }

    /// Whether one of `curves`, traced on both cylinders, is the whole of their crossing: any other
    /// trace of them is then the same curve again.
    ///
    /// # Errors
    ///
    /// Those of [`Self::is_traced_by`].
    pub(super) fn is_among(&self, k: &Kernel, curves: &[Curve], tolerance: f64) -> Result<bool> {
        for curve in curves {
            if self.is_traced_by(k, curve, tolerance)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::intersect::surface_intersector::p1::{
        flush_crv, IntersectionPointType, SurfaceIntersector, TsectPnt,
    };
    use crate::intersect::surface_intersector::p2::TsectCurves;
    use crate::intersect::surface_intersector::p5::do_intersection;
    use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
    use crate::surface::cone::Cone;
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;

    /// The tolerance the crossing of #38726 is traced at.
    const TOLERANCE: f64 = 5e-6;

    /// A cylinder of `radius`, 4 long, its axis along `axis` with its middle at `middle`, and its
    /// seam on the side `seam`.
    fn rod(k: &Kernel, middle: Vec3, axis: Vec3, seam: Vec3, radius: f64) -> (Surface, Extent2d) {
        let mut c = Cone::new_cylinder_bounded(
            middle - 2.0 * axis,
            seam,
            axis.cross(seam),
            radius,
            0.0,
            360.0,
            4.0,
            false,
            false,
            true,
        );
        c.make_nurb(k).unwrap();
        let surface = Surface::from(c);
        let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
        (surface, domain)
    }

    /// The curve traced from `at`, a point of both surfaces, one way or the other, and whether the
    /// trace closed.
    fn trace(
        k: &Kernel,
        [a, b]: [&(Surface, Extent2d); 2],
        at: Point3,
        way: f64,
    ) -> (TsectCurves, bool) {
        let mut si = SurfaceIntersector::new(k, &a.0, &a.1, &b.0, &b.1, false).unwrap();
        si.this_approx_tol_3d = TOLERANCE;
        si.curve_trace_direction = way;
        si.crosses_once = true;
        let uv = [a, b].map(|(surface, domain)| {
            let drop = surface
                .drop_point::<NoObject>(k, at, domain, &DropPointOptions::default())
                .unwrap();
            assert!(drop.success && drop.gap < 1e-9, "{at:?}");
            drop.result_uv
        });
        let mut p = TsectPnt::zeroed();
        si.compute_point_values(k, uv, &mut p, None, None).unwrap();
        assert_eq!(p.point_type, IntersectionPointType::Crossing);
        let start = si.alloc_point(p);
        si.start_point = Some(start);
        si.trace_curve(k, start, &[]).unwrap();
        let mut out = TsectCurves::default();
        si.flush_curve(k, &mut out).unwrap();
        assert_eq!(out.curves_3d.len(), 1);
        (out, si.curve_is_closed)
    }

    /// #38726: its rod and hole, and their mirror image, each traced both ways from the first start
    /// point of the reported cut. The second start point lies on the same loop, more than ten
    /// tolerances from the traces that run the first way, so the distance test lets it through; the
    /// loop is known to be traced whole.
    ///
    /// A trace from any point of the loop goes all the way round it too, from the second start
    /// point as from 36 places round it: its length is the loop's, less what spans of up to 20
    /// degrees cut off, and it is not closed across the loop, as the reported cut's second was.
    #[test]
    fn a_second_start_on_a_loop_traced_whole_is_the_same_loop() {
        let k = &Kernel::default();
        let (r, q, overlap) = (
            0.179_626_681_753_330_66,
            0.391_487_322_444_693_5,
            1.5e-5_f64,
        );
        let height = r + q - overlap;
        let mut failed = Vec::new();
        for side in [1.0, -1.0] {
            let axis = Vec3::new(0.956_462_191, side * 0.291_856_261, 0.0)
                .unitize()
                .unwrap();
            // each seam on the side away from the other
            let a = &rod(k, Vec3::ZERO, Vec3::X, -Vec3::Z, r);
            let b = &rod(k, height * Vec3::Z, axis, Vec3::Z, q);
            let one = OneCrossing::of([&a.0, &b.0]).unwrap();
            assert!((one.overlap - overlap).abs() < 1e-14);
            let at = |x: f64, y: f64| Vec3::new(side * x, y, sqrt(r * r - y * y));
            let first = at(0.0010125158868912187, 0.002034441571516821);
            let second = at(-0.005547698991813732, -0.002288976726293927);

            // the loop itself: y = b sin t, and v by the module doc's rule
            let on_loop = |t: f64| {
                let y = one.walls[0].half_width * det::sin(t);
                let under = height - sqrt(r * r - y * y);
                let v = sqrt(((q - under) * (q + under)).max(0.0)) * det::cos(t).signum();
                // v = -sin x + cos y
                Vec3::new((axis.x * y - v) / axis.y, y, sqrt(r * r - y * y))
            };
            let round = |i: u32, n: u32| on_loop(TAU * (f64::from(i) + 0.37) / f64::from(n));
            let length: f64 = (0..3600)
                .map(|i| round(i, 3600).distance(round(i + 1, 3600)))
                .sum();

            let mut si = SurfaceIntersector::new(k, &a.0, &a.1, &b.0, &b.1, false).unwrap();
            si.this_approx_tol_3d = TOLERANCE;
            for way in [1.0, -1.0] {
                let (found, closed) = trace(k, [a, b], first, way);
                assert!(closed);
                let known = si.is_point_on_curve(k, second, &found.curves_3d, None);
                if way > 0.0 {
                    assert_eq!(known, Ok(false), "{side}");
                }
                assert_eq!(one.is_among(k, &found.curves_3d, TOLERANCE), Ok(true));

                for start in core::iter::once(second).chain((0..36).map(|i| round(i, 36))) {
                    let (again, closed) = trace(k, [a, b], start, way);
                    let ivl = again.curves_3d[0].natural_interval();
                    let point = |i: u32| {
                        again.curves_3d[0]
                            .evaluate_point(k, ivl.evaluate(f64::from(i) / 1000.0))
                            .unwrap()
                    };
                    let traced: f64 = (0..1000).map(|i| point(i).distance(point(i + 1))).sum();
                    let whole = one.is_among(k, &again.curves_3d, TOLERANCE).unwrap();
                    if !(closed && whole && (traced / length - 1.0).abs() < 0.05) {
                        failed.push(format!(
                            "{side}, {way}, {start:?}: closed {closed}, whole {whole}, {traced} of {length}"
                        ));
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    /// The curve along the chords between `points`, a cubic span for each, as a trace makes one.
    fn through(points: &[Point3]) -> Vec<Curve> {
        let mut controls = vec![points[0]];
        for w in points.windows(2) {
            let third = (w[1] - w[0]) / 3.0;
            controls.extend([w[0] + third, w[1] - third, w[1]]);
        }
        let knots: Vec<f64> = (0..points.len()).map(|i| i as f64).collect();
        let mut curves = Vec::new();
        flush_crv(3, &controls, &knots, &mut curves).unwrap();
        assert_eq!(curves.len(), 1);
        curves
    }

    /// A rod along x and a hole along y that overlap by 1.5e-5, and the point `degrees` round their
    /// crossing at `reach` of its reach each way.
    fn square_pair(k: &Kernel) -> (OneCrossing, impl Fn(f64, f64) -> Point3) {
        let (r, q, overlap) = (0.25, 0.5, 1.5e-5);
        let a = rod(k, Vec3::ZERO, Vec3::X, -Vec3::Z, r);
        let b = rod(k, (r + q - overlap) * Vec3::Z, Vec3::Y, Vec3::Z, q);
        let one = OneCrossing::of([&a.0, &b.0]).unwrap();
        let [across, along] = one.walls.each_ref().map(|wall| wall.half_width);
        let at = move |degrees: f64, reach: f64| {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            Vec3::new(along * reach * cos, across * reach * sin, r)
        };
        (one, at)
    }

    /// What a piece's hull tells. A chord of 2 h degrees comes within cos h of the middle, and has
    /// 1 - cos^2 h of the overlap left there: 0.59 for 100 degrees, 0.82 for 130, though both
    /// chords' ends lie on the crossing.
    #[test]
    fn a_piece_is_told_only_where_its_whole_hull_is_beside_the_crossing() {
        let k = &Kernel::default();
        let (one, at) = square_pair(k);
        let hull = |points: &[Point3], error: f64| {
            let hull: Vec<(Point3, f64)> = points.iter().map(|&p| (p, error)).collect();
            one.turn_along(&hull)
        };
        let chord = [at(-50.0, 1.0), at(50.0, 1.0)];
        let turn = hull(&chord, 0.0).unwrap();
        assert!((turn.abs() - 100.0_f64.to_radians()).abs() < 1e-3, "{turn}");
        let back = hull(&[chord[1], chord[0]], 0.0).unwrap();
        assert!((turn + back).abs() < 1e-12, "{turn}, {back}");

        let deep = [at(-65.0, 1.0), at(65.0, 1.0)];
        assert!(deep.iter().all(|&p| one.is_beside(p, 0.0)));
        assert_eq!(hull(&deep, 0.0), None);
        // a control point on the far side, though the ends are near each other
        let past = [at(-20.0, 1.0), at(180.0, 1.0), at(20.0, 1.0)];
        assert_eq!(hull(&past, 0.0), None);
        // points known no better than a part of the overlap, and no points
        assert_eq!(hull(&chord, 1e-8), None);
        assert_eq!(hull(&[], 0.0), None);
    }

    /// The same chord on walls of 2^27 and 2^28, where the numbers lie 1.5e-8 and more apart: the
    /// rounding of what is left is no longer small beside an overlap of 1.5e-5, so nothing is
    /// told. With the overlap as many times larger as the walls it is told as before.
    #[test]
    fn a_piece_is_not_told_where_rounding_is_large_beside_the_overlap() {
        let (r, q) = (134_217_728.0, 268_435_456.0);
        let turn = |overlap: f64| {
            let wall = |middle: Vec3, axis: Vec3, seam: Vec3, radius: f64| {
                let to = axis.cross(seam);
                let from = middle - 2.0 * axis;
                Surface::from(Cone::new_cylinder_bounded(
                    from, seam, to, radius, 0.0, 360.0, 4.0, false, false, true,
                ))
            };
            let a = wall(Vec3::ZERO, Vec3::X, -Vec3::Z, r);
            let b = wall((r + q - overlap) * Vec3::Z, Vec3::Y, Vec3::Z, q);
            let one = OneCrossing::of([&a, &b]).unwrap();
            let [across, along] = one.walls.each_ref().map(|wall| wall.half_width);
            let (sin, cos) = det::sin_cos(50.0_f64.to_radians());
            let hull = [-sin, sin].map(|sin| (Vec3::new(along * cos, across * sin, r), 0.0));
            one.turn_along(&hull)
        };
        assert_eq!(turn(1.5e-5), None);
        let told = turn(1.5e-5 * r / 0.25).unwrap();
        assert!((told.abs() - 100.0_f64.to_radians()).abs() < 1e-3, "{told}");
    }

    /// A loop of long chords is told by halving them, whichever way it runs. One with a chord that
    /// goes too near the middle is not, nor is one that goes round twice.
    #[test]
    fn a_loop_counts_only_once_round_and_never_near_the_middle() {
        let k = &Kernel::default();
        let (one, at) = square_pair(k);
        let is_whole = |degrees: &[f64]| {
            let points: Vec<Point3> = degrees.iter().map(|&d| at(d, 1.0)).collect();
            one.is_among(k, &through(&points), TOLERANCE)
        };
        assert_eq!(is_whole(&[0.0, 100.0, 200.0, 300.0, 360.0]), Ok(true));
        assert_eq!(is_whole(&[360.0, 300.0, 200.0, 100.0, 0.0]), Ok(true));
        assert_eq!(is_whole(&[0.0, 130.0, 240.0, 360.0]), Ok(false));
        let twice: Vec<f64> = (0..=72).map(|i| 10.0 * f64::from(i)).collect();
        assert_eq!(is_whole(&twice[..37]), Ok(true));
        assert_eq!(is_whole(&twice), Ok(false));
    }

    /// Half of the loop closed across it is not the crossing traced whole, on either side of the
    /// line of the shortest distance, nor is the loop without its last piece.
    #[test]
    fn a_part_of_the_loop_is_not_the_whole() {
        let k = &Kernel::default();
        let (r, q, overlap) = (0.25, 0.5, 1.5e-5);
        // square to each other: x = -v
        let a = rod(k, Vec3::ZERO, Vec3::X, -Vec3::Z, r);
        let b = rod(k, (r + q - overlap) * Vec3::Z, Vec3::Y, Vec3::Z, q);
        let one = OneCrossing::of([&a.0, &b.0]).unwrap();
        let at = |i: u32| {
            let (sin, cos) = det::sin_cos(TAU * f64::from(i) / 72.0);
            let y = one.walls[0].half_width * sin;
            let z = sqrt(r * r - y * y);
            let under = r + q - overlap - z;
            let v = sqrt(((q - under) * (q + under)).max(0.0)) * cos.signum();
            Vec3::new(-v, y, z)
        };
        let whole: Vec<Point3> = (0..=72).map(|i| at(i % 72)).collect();
        assert_eq!(one.is_among(k, &through(&whole), TOLERANCE), Ok(true));
        assert_eq!(
            one.is_among(k, &through(&whole[..72]), TOLERANCE),
            Ok(false)
        );
        for from in [0, 18, 36, 54] {
            // (a half round, and back to where it began)
            let mut half: Vec<Point3> = (from..=from + 36).map(|i| at(i % 72)).collect();
            half.push(at(from));
            assert_eq!(
                one.is_among(k, &through(&half), TOLERANCE),
                Ok(false),
                "{from}"
            );
        }
    }

    /// A curve whose points at each quarter of its knot spans go once round the crossing, but which
    /// goes back round the other way between two of them, is not the crossing traced whole: over
    /// all it goes round it not at all.
    ///
    /// With the crossing's reach scaled to 1 its first span is an arc of the unit circle, 328
    /// degrees clockwise from (1, 0) to 32 degrees. It is `q^4 / |q|^4` for `q = (1 - t) + 16 t e^(-82 i)`,
    /// whose control points are `e^(-82 i j)` over 1, c, (1 + 2 c^2) / 3, c and 1, c = cos 82, and
    /// whose weights are those times `16^j` (and 0.0012, for a spline's weights are kept within 0.001
    /// and 100). At the first quarter `q` has turned by
    /// atan(16 sin 82 / (3 + 16 cos 82)) = 71.75 of its 82 degrees and the arc by 287, which reads
    /// as 73 the other way. Then chords of 8 degrees go on from 32 to 360.
    #[test]
    fn a_turn_back_between_two_points_is_not_taken_for_the_whole() {
        let k = &Kernel::default();
        let (r, q, overlap) = (0.25, 0.5, 1.5e-5);
        let a = rod(k, Vec3::ZERO, Vec3::X, -Vec3::Z, r);
        let b = rod(k, (r + q - overlap) * Vec3::Z, Vec3::Y, Vec3::Z, q);
        let one = OneCrossing::of([&a.0, &b.0]).unwrap();
        let [along, across] = [one.walls[1].half_width, one.walls[0].half_width];
        let at = |degrees: f64, reach: f64| {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            Vec3::new(along * reach * cos, across * reach * sin, r)
        };
        let step = 16.0_f64;
        let c = det::cos(82.0_f64.to_radians());
        let (mut controls, mut weights, mut weight) = (Vec::new(), Vec::new(), 0.0012);
        for (j, part) in (0..5).zip([1.0, c, (1.0 + 2.0 * c * c) / 3.0, c, 1.0]) {
            controls.push(at(-82.0 * f64::from(j), 1.0 / part));
            weights.push(part * weight);
            weight *= step;
        }
        let last = weights[4];
        for i in 0..41 {
            let (from, to) = (32.0 + 8.0 * f64::from(i), 40.0 + 8.0 * f64::from(i));
            for j in 1..=4 {
                let part = f64::from(j) / 4.0;
                controls.push(at(from, 1.0) * (1.0 - part) + at(to, 1.0) * part);
                weights.push(last);
            }
        }
        let knots: Vec<f64> = (0..=42).map(f64::from).collect();
        let mut multiplicities = [4_usize; 43];
        multiplicities[0] = 5;
        multiplicities[42] = 5;
        let curve = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 4,
                control_points: &controls,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &multiplicities,
                knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                trim: None,
            })
            .unwrap(),
        );

        // the quarters, read as one point after another, go once round
        let place = |i: u32| {
            let p = curve.evaluate_point(k, f64::from(i) / 4.0).unwrap();
            [p.x / along, p.y / across]
        };
        let read: f64 = (0..42 * 4)
            .map(|i| {
                let ([x0, y0], [x, y]) = (place(i), place(i + 1));
                let turn = det::atan2(x0 * y - y0 * x, x0 * x + y0 * y);
                assert!(turn.abs() < 80.0_f64.to_radians(), "{i}: {turn}");
                turn
            })
            .sum();
        assert!((read - TAU).abs() < 1e-6, "{read}");

        let turned = one.turn_of(k, &curve, TOLERANCE).unwrap();
        assert!(turned.is_some_and(|t| t.abs() < 1e-6), "{turned:?}");
        assert_eq!(one.is_among(k, &[curve], TOLERANCE), Ok(false));
    }

    /// #38726: the same two walls met as a boolean meets them, their seams turned and the rod moved
    /// along itself, so that the search starts its traces at other points of the loop. Where it
    /// starts one at all, the one curve found goes all the way round: no second round is kept beside
    /// it, nor a part (without the module's rule the fourth place gives a part). At the other places
    /// the search finds no start point it can trace from, with the rule or without.
    #[test]
    fn a_loop_traced_whole_is_the_only_curve_of_its_walls() {
        let k = &Kernel::default();
        let (r, q, overlap) = (0.18, 0.39, 1.5e-5);
        let edges = [true, true];
        for (side, traced) in [(1.0, [0, 1, 3, 5, 6].as_slice()), (-1.0, &[0, 1, 2, 5])] {
            let axis = Vec3::new(0.956_462_191, side * 0.291_856_261, 0.0)
                .unitize()
                .unwrap();
            for i in 0..12 {
                // up to 1.1 rad off the side away from the other wall
                let (sin, cos) = det::sin_cos(0.1 * f64::from(i));
                let (along, seam) = (0.07 * f64::from(i), -cos * Vec3::Z + sin * Vec3::Y);
                let (a, da) = rod(k, along * Vec3::X, Vec3::X, seam, r);
                let (b, db) = rod(k, (r + q - overlap) * Vec3::Z, axis, Vec3::Z, q);
                let one = OneCrossing::of([&a, &b]).unwrap();
                let found = do_intersection(k, &a, &da, &b, &db, edges, Some(TOLERANCE), None)
                    .unwrap()
                    .curves_3d;
                if found.is_empty() && !traced.contains(&i) {
                    continue;
                }
                assert_eq!(found.len(), 1, "{side}, {i}");
                assert_eq!(one.is_among(k, &found, TOLERANCE), Ok(true), "{side}, {i}");
            }
        }
    }

    /// Two crossings nearer each other than ten tolerances are not taken for one. A cylinder of
    /// radius r goes through one of radius q, square to it, its axis 5e-10 less than q - r off the
    /// other's: it goes in through one loop and out through another, which are nearest each other
    /// at y = 0 and z = -r, at v = +-sqrt(q^2 - (q - 5e-10)^2) = +-2.2e-5. And two parallel
    /// cylinders of radius r that overlap by 1e-9 cross in two lines, at y = +-sqrt(1e-9 r) =
    /// +-1.6e-5.
    #[test]
    fn two_crossings_within_ten_tolerances_stay_two() {
        let k = &Kernel::default();
        let (r, q) = (0.25, 0.5);
        let near = 10.0 * TOLERANCE;

        let off = q - r - 5e-10;
        let inner = rod(k, Vec3::ZERO, Vec3::X, Vec3::Z, r);
        let outer = rod(k, off * Vec3::Z, Vec3::Y, Vec3::Z, q);
        let v = sqrt((q - (off + r)) * (q + (off + r)));
        assert!(2.0 * v < near && 2.0 * v > 4.0 * TOLERANCE);
        assert!(OneCrossing::of([&inner.0, &outer.0]).is_none());

        let beside = rod(k, (2.0 * r - 1e-9) * Vec3::Z, Vec3::X, Vec3::Z, r);
        let y = sqrt(1e-9 * r);
        assert!(2.0 * y < near && 2.0 * y > 4.0 * TOLERANCE);
        assert!(OneCrossing::of([&inner.0, &beside.0]).is_none());

        // clear of each other, and one that is
        let clear = rod(k, (r + q + 1e-9) * Vec3::Z, Vec3::Y, Vec3::Z, q);
        assert!(OneCrossing::of([&inner.0, &clear.0]).is_none());
        let dips = rod(k, (r + q - 1e-9) * Vec3::Z, Vec3::Y, Vec3::Z, q);
        assert!(OneCrossing::of([&inner.0, &dips.0]).is_some());
    }
}
