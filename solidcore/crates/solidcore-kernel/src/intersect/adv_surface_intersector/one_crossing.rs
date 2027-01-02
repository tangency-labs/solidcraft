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
//! crossing again. Every other pair of surfaces is left as it was, and so is a pair of cylinders
//! with two crossings (`D < |r1 - r2|`) or parallel axes.
//!
//! A trace of such a pair is not closed across the loop either (`SurfaceIntersector::crosses_once`).

use core::f64::consts::{FRAC_PI_2, TAU};

use crate::curve::curve::Curve;
use crate::error::{ignored, Result};
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{det, max2};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;

/// The least sine of the angle between two axes that are askew: the rounding of their distance
/// grows as one over it.
const LEAST_SINE: f64 = 1e-6;

/// The points of each of a curve's spans that are looked at.
const SPAN_POINTS: u32 = 4;

/// The part of the overlap that may be left at a point of a curve round the crossing.
const MOST_LEFT: f64 = 0.75;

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
        let along = (o2 - o1).dot(normal);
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
        })
    }

    /// Where `point` lies round the line of the shortest distance, the crossing's reach each way
    /// scaled to 1. `None` where the point is so near that line that over [`MOST_LEFT`] of the
    /// overlap is left there (on the line itself, between the axes, all of it is), or as far
    /// outside. A trace within 5e-6 of both walls stays inside that from an overlap of 1.34e-5 on.
    fn place(&self, point: Point3) -> Option<[f64; 2]> {
        let mut depth = 0.0;
        let place = self.walls.each_ref().map(|wall| {
            let off = point - wall.origin;
            let across = off.dot(wall.across);
            depth += wall.radius - det::hypot(across, off.dot(self.normal));
            across / wall.half_width
        });
        (depth.abs() <= MOST_LEFT * self.overlap).then_some(place)
    }

    /// Whether `curve`, traced on both cylinders, closes within `tolerance` and goes all the way
    /// round their crossing. Not where it cannot be read.
    ///
    /// # Errors
    ///
    /// A cancellation or an unported step.
    fn is_traced_by(&self, k: &Kernel, curve: &Curve, tolerance: f64) -> Result<bool> {
        let Some((knots, _)) = ignored(curve.knots(k, None))? else {
            return Ok(false);
        };
        let mut params = Vec::new();
        for (&from, &to) in knots.iter().zip(knots.iter().skip(1)) {
            for i in 0..SPAN_POINTS {
                params.push(from + (to - from) * (f64::from(i) / f64::from(SPAN_POINTS)));
            }
        }
        params.extend(knots.last());
        let mut ends: Option<[Point3; 2]> = None;
        let mut before: Option<[f64; 2]> = None;
        let mut turned = 0.0;
        for t in params {
            let Some(point) = ignored(curve.evaluate_point(k, t))? else {
                return Ok(false);
            };
            let Some([y, v]) = self.place(point) else {
                return Ok(false);
            };
            if let Some([y0, v0]) = before {
                let turn = det::atan2(y0 * v - v0 * y, y0 * y + v0 * v);
                // too far apart to tell which way round the curve went between them
                if turn.abs() > FRAC_PI_2 {
                    return Ok(false);
                }
                turned += turn;
            }
            before = Some([y, v]);
            ends = Some([ends.map_or(point, |[first, _]| first), point]);
        }
        let closed = ends.is_some_and(|[first, last]| first.distance(last) <= tolerance);
        // (a closed curve's turns add up to a whole number of rounds)
        Ok(closed && (turned.abs() - TAU).abs() < 1.0)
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
        let through = |points: &[Point3]| {
            // a cubic span along each chord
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
