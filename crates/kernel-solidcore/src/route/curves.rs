//! The router's curves and fitting ([`solidcraft_kernel_api::Curves`]), as
//! `solidcraft_kernel::curves`: free curves queried, fit and control splines checked and fitted,
//! pcurves evaluated, point lists matched.

use solidcore_record::brep::{Curve, Curve2};
use solidcore_record::projection::PlanarSpline;
use solidcore_record::{Plane, Seg2, Vec2};
use solidcraft_geom::bspline::CurveN;
use solidcraft_kernel_api::curves::{RationalCurveRef, RimPiece};
use solidcraft_kernel_api::{Curves, OpKind};

pub use solidcore_record::curve_query::{
    Crossing, CubicPiece, CubicStanding, CurvePoint, CurveRayPoint, FitSplineBounds, PlanarBsplineClosest, PlanePart, PlaneSection,
};
pub use solidcraft_kernel_api::curves::{CurveRefused, CurveSample, RimError};

use super::{Which, which};
use crate::backend::Solidcore;

fn rim_curve(source: &CurveN<4>) -> RationalCurveRef<'_> {
    RationalCurveRef { degree: source.degree, knots: &source.knots, controls: &source.ctrl }
}

fn rim_pieces(source: &[([f64; 2], CurveN<4>)]) -> impl ExactSizeIterator<Item = RimPiece<'_>> {
    source.iter().map(|(range, source)| (*range, rim_curve(source)))
}

/// A certified upper bound on the gap between two complete fitted rims of packed Bézier spans.
/// Each flag reverses the corresponding rim. `None` means the tolerance could not be certified.
pub fn rational_rim_gap(
    first: &[([f64; 2], CurveN<4>)],
    second: &[([f64; 2], CurveN<4>)],
    reversed: [bool; 2],
    tolerance: f64,
    work: &mut usize,
) -> Result<Option<f64>, RimError> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.rational_rim_gap(&mut rim_pieces(first), &mut rim_pieces(second), reversed, tolerance, work),
    }
}

/// Certify the fitted rim against a native unit-domain B-spline, accounting for rounding
/// while inserting knots. Debits the caller's remaining work allowance.
pub fn rational_rim_to_native_gap(
    fitted: &[([f64; 2], CurveN<4>)],
    native: &CurveN<4>,
    reversed: [bool; 2],
    tolerance: f64,
    work: &mut usize,
) -> Result<Option<f64>, RimError> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.rational_rim_to_native_gap(&mut rim_pieces(fitted), rim_curve(native), reversed, tolerance, work),
    }
}

/// Where each piece (a curve over its interval) crosses `plane`, in the plane's coordinates.
pub fn piece_plane_crossings(pieces: &[(&Curve, [f64; 2])], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.piece_plane_crossings(pieces, plane),
    }
}

/// Where `curve` over `interval` meets `plane`: lying in it, or its isolated points and parts.
pub fn plane_section(curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<PlaneSection, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.plane_section(curve, interval, plane),
    }
}

/// The point of `curve` nearest `p`, within `tolerance`; `None` where the solve finds none.
pub fn closest_point(curve: &Curve, p: [f64; 3], tolerance: f64) -> Result<Option<CurvePoint>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.closest_point(curve, p, tolerance),
    }
}

/// The isolated points where `curve` over `interval` crosses `plane`.
pub fn plane_crossings(curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.plane_crossings(curve, interval, plane),
    }
}

/// Where `a` and `b` cross within `tolerance`, in space or as seen `along` a direction.
pub fn crossings(a: &Curve, b: &Curve, along: Option<[f64; 3]>, tolerance: f64) -> Result<Vec<Crossing>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.crossings(a, b, along, tolerance),
    }
}

/// `a` followed by `b` as one curve, their meeting ends within `tolerance`.
pub fn join_curves(a: &Curve, b: &Curve, tolerance: f64) -> Result<Curve, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.join_curves(a, b, tolerance),
    }
}

/// Planar Bézier `pieces` of one degree joined into one spline with the joints it does not need
/// taken out, the moves' certified bounds adding up to at most `tolerance`
/// ([`Curves::join_bezier_pieces`]).
pub fn join_bezier_pieces(pieces: &[Vec<[f64; 2]>], tolerance: f64) -> Result<Curve, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.join_bezier_pieces(pieces, tolerance),
    }
}

/// `curve` with the joints it does not need taken out ([`Curves::without_smooth_joints`]).
pub fn without_smooth_joints(curve: &Curve, tolerance: f64) -> Result<Curve, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.without_smooth_joints(curve, tolerance),
    }
}

/// The cubic Bézier through `points` as pieces a model keeps, each with its standing.
pub fn cubic_pieces(points: [[f64; 3]; 4]) -> Result<Vec<CubicPiece>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.cubic_pieces(points),
    }
}

/// The arc from `points[0]` through `points[1]` to `points[2]`.
pub fn arc_through(points: [[f64; 3]; 3]) -> Result<Curve, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.arc_through(points),
    }
}

/// The point of `curve` nearest the ray from `origin` along `direction`, within `tolerance`.
pub fn closest_to_ray(curve: &Curve, origin: [f64; 3], direction: [f64; 3], tolerance: f64) -> Result<Option<CurveRayPoint>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.closest_to_ray(curve, origin, direction, tolerance),
    }
}

/// The interval of an edge on its own curve, from its interval on its NURBS form `nurbs`: the
/// same span in `curve`'s own parameter. `None` where the two forms cannot be matched.
pub fn curve_interval(curve: &Curve, nurbs: Option<&Curve>, interval: [f64; 2]) -> Option<[f64; 2]> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.curve_interval(curve, nurbs, interval),
    }
}

/// The interval of `edge` on its own curve ([`curve_interval`] of its curve, NURBS form and
/// interval).
pub fn edge_curve_interval(edge: &solidcore_record::brep::Edge) -> Option<[f64; 2]> {
    curve_interval(&edge.curve, edge.nurbs.as_ref(), edge.interval)
}

/// The point of `curve` at parameter `t` in its own parameter, for every kind of curve (a traced
/// intersection curve too). `None` where `t` is not finite or the curve does not evaluate there.
pub fn curve_point(curve: &Curve, t: f64) -> Option<solidcore_record::Vec3> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.curve_points(curve, &[t])?.pop()?.map(solidcore_record::Vec3::from),
    }
}

/// Exact arc length of `curve` over `interval` (or its natural range when `None`).
pub fn arc_length(curve: &Curve, interval: Option<[f64; 2]>) -> Result<f64, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.arc_length(curve, interval),
    }
}

/// Sample `curve` over `interval` (or its natural range when `None`) at `distance` arc length from
/// its start (or from its end when `from_end` is `true`).
pub fn point_at_arc_length(curve: &Curve, interval: Option<[f64; 2]>, from_end: bool, distance: f64) -> Result<CurveSample, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.point_at_arc_length(curve, interval, from_end, distance),
    }
}

/// What a fit spline of cubic `pieces` certifies against the points `near` its fit points.
pub fn fit_spline_bounds(pieces: &[[[f64; 3]; 4]], near: &[(usize, [f64; 3])]) -> Result<FitSplineBounds, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.fit_spline_bounds(pieces, near),
    }
}

/// Splines through `p` (closed when `periodic`), each at most `limit` points.
pub fn fit_splines(p: &[Vec2], periodic: bool, limit: usize) -> Result<Vec<PlanarSpline>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.fit_splines(p, periodic, limit),
    }
}

/// Whether `n` control points of `degree` with explicit clamped `knots` and positive `weights`
/// make a spline, at most `limit` points.
pub fn check_control(n: usize, degree: usize, knots: &[f64], weights: &[f64], limit: usize) -> Result<(), CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.check_control(n, degree, knots, weights, limit),
    }
}

/// Control points with their weights as homogeneous points, normalised by the largest weight
/// without changing the curve.
pub fn homogeneous_controls(p: &[Vec2], weights: &[f64]) -> Result<Vec<[f64; 4]>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.homogeneous_controls(p, weights),
    }
}

/// A spline's knots and weights for its reversed curve, its knot spacings kept exactly.
pub fn reversed_metadata(knots: &[f64], weights: &[f64]) -> (Vec<f64>, Vec<f64>) {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.reversed_metadata(knots, weights),
    }
}

/// The point or certified complete line a control spline's image is, to `roundoff`; `None`
/// for a planar curve.
pub fn linear_image(p: &[Vec2], degree: usize, knots: &[f64], weights: &[f64], roundoff: f64) -> Result<Option<[Vec2; 2]>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.linear_image(p, degree, knots, weights, roundoff),
    }
}

/// Whether `p` closes, with distinct samples and regular chords, as a cyclic fit needs.
pub fn check_periodic(p: &[Vec2]) -> Result<(), CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.check_periodic(p),
    }
}

/// The cubic Bézier pieces of the spline through `p` (closed when `periodic`).
pub fn fit_beziers(p: &[Vec2], periodic: bool) -> Result<Vec<[Vec2; 4]>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.fit_beziers(p, periodic),
    }
}

/// The natural fit's Hermite pieces through `p`, keeping its chord-length parameters.
pub fn natural_spans(p: &[Vec2]) -> Result<Vec<(Vec2, Vec2, Vec2, Vec2)>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.natural_spans(p),
    }
}

/// Exact closest point on a non-rational planar B-spline, including active basis weights and unit
/// left normal; `None` for rational splines or invalid inputs.
#[must_use]
pub fn bspline_closest(
    ctrl: &[Vec2],
    degree: u8,
    periodic: bool,
    knots: Option<&[f64]>,
    weights: Option<&[f64]>,
    q: Vec2,
) -> Option<PlanarBsplineClosest> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.bspline_closest(ctrl, degree, periodic, knots, weights, q),
    }
}

/// Exact squared distance from `q` to the axis-aligned bounding box of `seg`'s control points
/// (a guaranteed lower bound on `min_t |q - seg(t)|^2` for convex-hull segments).
#[must_use]
pub fn seg_ctrl_aabb_dist2(seg: &Seg2, q: Vec2) -> f64 {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.seg_ctrl_aabb_dist2(seg, q),
    }
}

/// Whether `new` are `old` in order, each within `within`, spending at most `work` steps. False
/// includes an ambiguous match and exhausted work; it never means the two are equal.
pub fn ordered_nearby_points(old: &[Vec2], new: &[Vec2], within: f64, work: usize) -> Result<bool, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.ordered_nearby_points(old, new, within, work),
    }
}

/// The point of pcurve `c` at `t`; `None` outside its interval or for a malformed record.
pub fn pcurve_eval(c: &Curve2, t: f64) -> Option<[f64; 2]> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.pcurve_eval(c, t),
    }
}

/// Sketch segment `seg` placed in space on `plane` (sketch x, y and zero) as the record's curve;
/// `None` for a zero-sweep arc, a conic whose weight is not finite and positive, or a Bézier of a
/// degree the record does not hold.
///
/// # Errors
/// The kernel's refusal of the placed curve, in its words.
pub fn seg_curve(seg: &Seg2, plane: &Plane) -> Result<Option<Curve>, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.seg_curve(seg, plane),
    }
}

/// A planar B-spline (unweighted, in a plane) in the form of the kernel that holds it, for
/// repeated calls.
#[derive(Clone, Debug)]
pub struct Spline(<Solidcore as Curves>::Spline);

/// The highest degree the kernel holds a spline of.
#[must_use]
pub fn spline_max_degree() -> usize {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.spline_max_degree(),
    }
}

/// The planar spline of `degree`, `knots` and `control` points; the kernel's own checks only.
///
/// # Errors
/// The kernel's refusal of the degree, knots or points.
pub fn spline(degree: usize, knots: &[f64], control: &[[f64; 2]]) -> Result<Spline, CurveRefused> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.spline(degree, knots, control).map(Spline),
    }
}

/// The spline's degree.
#[must_use]
pub fn spline_degree(s: &Spline) -> usize {
    Solidcore.spline_degree(&s.0)
}

/// The spline's knots.
#[must_use]
pub fn spline_knots(s: &Spline) -> Vec<f64> {
    Solidcore.spline_knots(&s.0)
}

/// The spline's control points.
#[must_use]
pub fn spline_control(s: &Spline) -> Vec<[f64; 2]> {
    Solidcore.spline_control(&s.0)
}

/// The spline's point at `u` (`from_left`: at a knot, the span that starts there rather than the
/// one that ends there).
///
/// # Errors
/// The kernel's refusal: `u` outside the knot range.
pub fn spline_point(s: &Spline, u: f64, from_left: bool) -> Result<[f64; 2], CurveRefused> {
    Solidcore.spline_point(&s.0, u, from_left)
}

/// The derivatives of the spline at `u`, orders 0 (the point) to `order`.
///
/// # Errors
/// The kernel's refusal: `u` outside the knot range, or an order past its largest.
pub fn spline_derivatives(s: &Spline, u: f64, order: usize, from_left: bool) -> Result<Vec<[f64; 2]>, CurveRefused> {
    Solidcore.spline_derivatives(&s.0, u, order, from_left)
}

/// The knot span of `degree` that `knots` hold `u` in (the end spans for a parameter at or past an
/// end); `None` where the knots are not a knot vector or too few for the degree.
#[must_use]
pub fn knot_span(degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<usize> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.knot_span(degree, knots, u, from_left),
    }
}

/// The knot span of `u` and the `degree + 1` basis functions not zero on it; `None` where the
/// kernel refuses.
#[must_use]
pub fn basis_functions(degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<(usize, Vec<f64>)> {
    match which(OpKind::Curves) {
        Which::Solidcore => Solidcore.basis_functions(degree, knots, u, from_left),
    }
}

/// How far apart two splines of the same domain are at the same parameter, at most: a certified
/// bound, every rounding counted.
///
/// # Errors
/// The kernel's refusal: knots not clamped, different domains, a bound past the floating range.
pub fn spline_distance_bound(a: &Spline, b: &Spline) -> Result<f64, CurveRefused> {
    Solidcore.spline_distance_bound(&a.0, &b.0)
}

/// The spline's polynomial pieces between knots, each a Bezier spline, in order.
///
/// # Errors
/// The kernel's refusal of the decomposition.
pub fn spline_bezier_pieces(s: &Spline) -> Result<Vec<Spline>, CurveRefused> {
    Ok(Solidcore.spline_bezier_pieces(&s.0)?.into_iter().map(Spline).collect())
}

/// The spline over `range` only, each end held `degree + 1` times by the knots.
///
/// # Errors
/// The kernel's refusal of the bounds.
pub fn spline_clamped(s: &Spline, range: [f64; 2]) -> Result<Spline, CurveRefused> {
    Solidcore.spline_clamped(&s.0, range).map(Spline)
}

/// The spline cut at `u` into the part before and the part after.
///
/// # Errors
/// The kernel's refusal of `u`.
pub fn spline_split(s: &Spline, u: f64) -> Result<(Spline, Spline), CurveRefused> {
    let (a, b) = Solidcore.spline_split(&s.0, u)?;
    Ok((Spline(a), Spline(b)))
}

/// The spline reduced by one degree, whatever it moves; `None` where the kernel gives none.
#[must_use]
pub fn spline_degree_reduced(s: &Spline) -> Option<Spline> {
    Solidcore.spline_degree_reduced(&s.0).map(Spline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::bspline::{HPoint, bezier_segment};
    use solidcraft_kernel_api::Vec3;

    fn packed_rim_piece(controls: &[HPoint], range: [f64; 2], cuts: &[f64], reverse: bool, elevate: bool) -> ([f64; 2], CurveN<4>) {
        let degree = controls.len() - 1 + usize::from(elevate);
        let mut knots = vec![0.0; degree + 1];
        let mut ctrl = Vec::new();
        for pair in cuts.windows(2) {
            let span = [pair[0], pair[1]].map(|t| range[0] * (1.0 - t) + range[1] * t);
            let [a, b] = if reverse { [1.0 - span[1], 1.0 - span[0]] } else { span };
            let mut piece = bezier_segment(controls, a, b).unwrap();
            if reverse {
                piece.reverse();
            }
            if elevate {
                piece = (0..=degree)
                    .map(|i| {
                        if i == 0 {
                            piece[0]
                        } else if i == degree {
                            piece[degree - 1]
                        } else {
                            let t = i as f64 / degree as f64;
                            piece[i - 1] * t + piece[i] * (1.0 - t)
                        }
                    })
                    .collect();
            }
            let skip = usize::from(!ctrl.is_empty());
            ctrl.extend(piece.into_iter().skip(skip).map(|point| [point.x, point.y, point.z, point.w]));
            knots.extend(std::iter::repeat_n(pair[1], degree + usize::from(pair[1] == 1.0)));
        }
        (range, CurveN { degree, knots, ctrl })
    }

    #[test]
    fn rational_native_rim_encloses_non_bezier_knot_insertion() {
        // One cubic interior knot has multiplicity one. Inserting it twice
        // yields these seven independently derived dyadic homogeneous controls.
        let [a, b, c, d, e] = [[0.0, 0.0, 0.0, 1.0], [1.0, 2.0, 0.0, 0.5], [3.0, 4.0, 0.0, 1.0], [5.0, 2.0, 0.0, 0.5], [6.0, 0.0, 0.0, 1.0]];
        let midpoint = |x: [f64; 4], y: [f64; 4]| std::array::from_fn(|axis| 0.5 * (x[axis] + y[axis]));
        let l = midpoint(b, c);
        let r = midpoint(c, d);
        let fitted = [(
            [0.0, 1.0],
            CurveN { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0], ctrl: vec![a, b, l, midpoint(l, r), r, d, e] },
        )];
        let mut native = CurveN { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0], ctrl: vec![a, b, c, d, e] };
        let mut work = 100_000;
        let upper = rational_rim_to_native_gap(&fitted, &native, [true, true], 1e-8, &mut work).unwrap().unwrap();
        assert!(upper < 1e-10, "{upper}");
        native.ctrl[2][1] += 0.01;
        assert_eq!(rational_rim_to_native_gap(&fitted, &native, [false, false], 1e-4, &mut work).unwrap(), None);
        assert!(matches!(rational_rim_to_native_gap(&fitted, &native, [false, false], 1e-4, &mut 0), Err(RimError::TooLarge(_))));
    }

    #[test]
    fn opposite_rational_rims_qualify_across_mixed_piece_and_knot_partitions() {
        let radius = 10.0;
        let controls = [
            HPoint::weighted(Vec3::new(radius, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(radius, radius, 0.0), 0.5_f64.sqrt()),
            HPoint::weighted(Vec3::new(0.0, radius, 0.0), 1.0),
        ];
        let first = [
            packed_rim_piece(&controls, [0.625, 1.0], &[0.0, 1.0], false, false),
            packed_rim_piece(&controls, [0.0, 0.625], &[0.0, 0.4, 1.0], false, false),
        ];
        let shifted = |offset: [f64; 3]| {
            let moved = controls.map(|point| HPoint {
                x: point.x + offset[0] * point.w,
                y: point.y + offset[1] * point.w,
                z: point.z + offset[2] * point.w,
                ..point
            });
            [
                packed_rim_piece(&moved, [0.0, 0.3], &[0.0, 0.45, 1.0], true, true),
                packed_rim_piece(&moved, [0.3, 0.75], &[0.0, 1.0], true, true),
                packed_rim_piece(&moved, [0.75, 1.0], &[0.0, 1.0], true, true),
            ]
        };
        let same = shifted([0.0; 3]);
        let mut work = 2_000_000;
        let exact = rational_rim_gap(&first, &same, [false, true], 1e-7, &mut work).unwrap().unwrap();
        assert!(exact < 1e-8);
        solidcraft_geom::note!("mixed partitions and degrees: upper bound {exact:e} mm, work {}", 2_000_000 - work);
        assert!(rational_rim_gap(&first, &same, [true, false], 1e-7, &mut 2_000_000).unwrap().unwrap() < 1e-8);
        assert_eq!(rational_rim_gap(&first, &same, [false, false], 1e-7, &mut 2_000_000).unwrap(), None);

        let offset = [0.0002, 0.0003, 0.0004];
        let moved = shifted(offset);
        let expected = offset.into_iter().map(|x| x * x).sum::<f64>().sqrt();
        let gap = rational_rim_gap(&first, &moved, [false, true], 0.0006, &mut 2_000_000).unwrap().unwrap();
        assert!(gap >= expected - 1e-12 && gap < expected + 1e-8, "gap={gap}");
        solidcraft_geom::note!("known translated rim: exact {expected:e} mm, certified upper {gap:e} mm");
        assert_eq!(rational_rim_gap(&first, &moved, [false, true], 0.0005, &mut 2_000_000).unwrap(), None);
    }

    #[test]
    fn rim_coincidence_refuses_interior_deviations_and_incomplete_or_unbounded_input() {
        let line = (0..4).map(|i| HPoint::weighted(Vec3::new(f64::from(i) / 3.0, 0.0, 0.0), 1.0)).collect::<Vec<_>>();
        let mut bowed = line.clone();
        bowed[1].z = 0.01;
        bowed[2].z = -0.01;
        let first = [packed_rim_piece(&line, [0.0, 1.0], &[0.0, 1.0], false, false)];
        let second = [packed_rim_piece(&bowed, [0.0, 1.0], &[0.0, 1.0], true, false)];
        // The ends and midpoint agree. Their restriction interiors do not.
        assert_eq!(rational_rim_gap(&first, &second, [false, true], 0.001, &mut 2_000_000).unwrap(), None);
        assert!(rational_rim_gap(&first, &second, [false, true], 0.01, &mut 2_000_000).unwrap().is_some());
        assert!(matches!(rational_rim_gap(&first, &second, [false, true], 0.01, &mut 0), Err(RimError::TooLarge(_))));
        let missing = [([0.125, 1.0], second[0].1.clone())];
        assert!(matches!(rational_rim_gap(&first, &missing, [false, true], 0.01, &mut 2_000_000), Err(RimError::Invalid(_))));
        let mut invalid = second;
        invalid[0].1.ctrl[0][3] = 0.0;
        assert!(matches!(rational_rim_gap(&first, &invalid, [false, true], 0.01, &mut 2_000_000), Err(RimError::Invalid(_))));
    }

    #[test]
    fn a_routed_seg_curve_is_solidcores() {
        use solidcore_ops::sweep::Curve as Placed;
        let p = Vec2::new;
        let segs = [
            Seg2::Line { a: p(0.0, 0.0), b: p(3.0, 4.0) },
            Seg2::Arc { center: p(0.0, 0.0), radius: 2.0, start: 0.0, sweep: 1.0 },
            Seg2::Arc { center: p(0.0, 0.0), radius: 2.0, start: 0.0, sweep: 0.0 },
        ];
        for seg in &segs {
            let direct = Placed::from_seg2(seg, &Plane::XY).map(|c| c.to_record().map(|r| r.curve).map_err(|e| CurveRefused(e.to_string())));
            assert_eq!(seg_curve(seg, &Plane::XY), direct.transpose());
        }
    }
    use solidcore_ops::{curve, fit_projection};

    #[test]
    fn routed_curves_are_solidcores() {
        let arc = arc_through([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]).unwrap();
        assert_eq!(arc, curve::arc_through([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]).unwrap());
        let near = closest_point(&arc, [0.0, 2.0, 0.0], 1e-9).unwrap();
        assert_eq!(near, curve::closest_point(&arc, [0.0, 2.0, 0.0], 1e-9).unwrap());
        let len = arc_length(&arc, None).unwrap();
        assert_eq!(len, curve::arc_length(&arc, None).unwrap());
        let sample = point_at_arc_length(&arc, None, false, len * 0.5).unwrap();
        assert_eq!(sample.point, curve::point_at_arc_length(&arc, None, false, len * 0.5).unwrap().point);
        let cubic = [[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [3.0, 2.0, 0.0], [4.0, 0.0, 0.0]];
        assert_eq!(cubic_pieces(cubic).unwrap(), curve::cubic_pieces(cubic).unwrap());
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(2.0, 0.0), Vec2::new(3.0, 1.0)];
        assert_eq!(fit_beziers(&pts, false).unwrap(), fit_projection::fit_beziers(&pts, false).unwrap());
        assert_eq!(fit_splines(&pts, false, 100).unwrap(), fit_projection::fit_splines(&pts, false, 100).unwrap());
        // a refusal carries solidcore's words whole
        let words = curve::arc_through([[0.0; 3], [0.0; 3], [0.0; 3]]).unwrap_err().to_string();
        assert_eq!(arc_through([[0.0; 3], [0.0; 3], [0.0; 3]]), Err(CurveRefused(words)));
    }

    #[test]
    fn routed_splines_are_solidcores() {
        use solidcore_ops::spline as direct;
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let control = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]];
        let s = spline(3, &knots, &control).unwrap();
        let d = direct::spline(3, &knots, &control).unwrap();
        assert_eq!(spline_derivatives(&s, 0.5, 1, true).unwrap(), direct::derivatives(&d, 0.5, 1, true).unwrap());
        assert_eq!(spline_derivatives(&s, 0.5, 1, true).unwrap(), vec![[2.0, 1.5], [4.5, 0.0]]);
        assert_eq!((spline_degree(&s), spline_knots(&s), spline_control(&s)), (3, knots.to_vec(), control.to_vec()));
        assert_eq!(spline_max_degree(), direct::MAX_DEGREE);
        let uniform: Vec<f64> = (0..10).map(f64::from).collect();
        assert_eq!(knot_span(3, &uniform, 4.0, true), Some(4));
        assert_eq!(knot_span(3, &uniform, 4.0, false), Some(3));
        assert_eq!(basis_functions(3, &uniform, 4.0, true), direct::basis_functions(3, &uniform, 4.0, true));
        let (a, b) = spline_split(&s, 0.5).unwrap();
        assert_eq!(spline_bezier_pieces(&a).unwrap().len(), 1);
        assert_eq!(spline_point(&b, 0.75, true).unwrap(), spline_point(&s, 0.75, true).unwrap());
        assert!(spline_distance_bound(&s, &s).unwrap() < 1e-9);
        assert_eq!(spline_degree(&spline_degree_reduced(&s).unwrap()), 2);
        assert_eq!(spline_degree(&spline_clamped(&s, [0.0, 1.0]).unwrap()), 3);
        assert_eq!(spline(3, &knots, &[]).unwrap_err().0, direct::spline(3, &knots, &[]).unwrap_err().to_string());
    }
}
