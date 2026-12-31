//! The router's curves and fitting ([`solidcraft_kernel_api::Curves`]), as
//! `solidcraft_kernel::curves`: free curves queried, fit and control splines checked and fitted,
//! pcurves evaluated, point lists matched.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Curves;
use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::curves::{RationalCurveRef, RimPiece};
use solidcraft_kernel_api::record::brep::{Curve, Curve2};
use solidcraft_kernel_api::record::projection::PlanarSpline;
use solidcraft_kernel_api::record::{Plane, Seg2, Vec2};

pub use solidcraft_kernel_api::curves::{
    BezierChain, CurveAt, CurveOrder, CurveRefused, CurveSample, EllipseArc, RebuiltSpline, RimError, SplineSource,
};
pub use solidcraft_kernel_api::record::curve_query::{
    Crossing, CubicPiece, CubicStanding, CurvePoint, CurveRayPoint, EllipseClosest, EllipseTarget, FitSplineBounds, KeptMeet, Meet, Meets,
    PlanarBsplineClosest, PlanePart, PlaneSection,
};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// A certified upper bound on the gap between two complete fitted rims, each its pieces in order:
/// a rational restriction and the interval of the rim it covers. Each flag reverses the
/// corresponding rim. `None` means the tolerance could not be certified.
pub fn rational_rim_gap(
    first: &mut dyn ExactSizeIterator<Item = RimPiece<'_>>,
    second: &mut dyn ExactSizeIterator<Item = RimPiece<'_>>,
    reversed: [bool; 2],
    tolerance: f64,
    work: &mut usize,
) -> Result<Option<f64>, RimError> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.rational_rim_gap(first, second, reversed, tolerance, work),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(RimError::Invalid(NO_KERNEL.into())),
    }
}

/// Certify the fitted rim against a native unit-domain B-spline, accounting for rounding
/// while inserting knots. Debits the caller's remaining work allowance.
pub fn rational_rim_to_native_gap(
    fitted: &mut dyn ExactSizeIterator<Item = RimPiece<'_>>,
    native: RationalCurveRef<'_>,
    reversed: [bool; 2],
    tolerance: f64,
    work: &mut usize,
) -> Result<Option<f64>, RimError> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.rational_rim_to_native_gap(fitted, native, reversed, tolerance, work),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(RimError::Invalid(NO_KERNEL.into())),
    }
}

/// Where each piece (a curve over its interval) crosses `plane`, in the plane's coordinates.
pub fn piece_plane_crossings(pieces: &[(&Curve, [f64; 2])], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.piece_plane_crossings(pieces, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Where `curve` over `interval` meets `plane`: lying in it, or its isolated points and parts.
pub fn plane_section(curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<PlaneSection, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.plane_section(curve, interval, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Where the curve of the pieces `a`, end to end, crosses or touches that of `b`, with their
/// directions there and the stretches they share. One line over `[-inf, inf]` is the whole line.
pub fn curves_meet(a: &[(&Curve, [f64; 2])], b: &[(&Curve, [f64; 2])]) -> Result<Meets, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.curves_meet(a, b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// [`curves_meet`] for a plane.
pub fn curve_meets_plane(pieces: &[(&Curve, [f64; 2])], plane: &Plane) -> Result<Meets, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.curve_meets_plane(pieces, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The point of `curve` nearest `p`, within `tolerance`; `None` where the solve finds none.
pub fn closest_point(curve: &Curve, p: [f64; 3], tolerance: f64) -> Result<Option<CurvePoint>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.closest_point(curve, p, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The closest points of `ellipse` (an ellipse or circle record) over `range` of its parameter
/// and `target`, with whether they are proved closest ([`EllipseClosest::certified`]) and how
/// much lower the true distance could be ([`EllipseClosest::gap`]). The search stops once the
/// watch over this thread's work asks it to ([`crate::watch`]), refused then.
pub fn ellipse_closest(ellipse: &Curve, range: [f64; 2], target: &EllipseTarget) -> Result<EllipseClosest, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.ellipse_closest(ellipse, range, target, &crate::watch::cancelled),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The isolated points where `curve` over `interval` crosses `plane`.
pub fn plane_crossings(curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.plane_crossings(curve, interval, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Where `a` and `b` cross within `tolerance`, in space or as seen `along` a direction.
pub fn crossings(a: &Curve, b: &Curve, along: Option<[f64; 3]>, tolerance: f64) -> Result<Vec<Crossing>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.crossings(a, b, along, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// `a` followed by `b` as one curve, their meeting ends within `tolerance`.
pub fn join_curves(a: &Curve, b: &Curve, tolerance: f64) -> Result<Curve, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.join_curves(a, b, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The elliptical arc a rational quadratic conic runs on, or `None`
/// ([`Curves::conic_ellipse_arc`]).
pub fn conic_ellipse_arc(a: Vec2, apex: Vec2, b: Vec2, w: f64) -> Option<EllipseArc> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.conic_ellipse_arc(a, apex, b, w),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Planar Bézier `pieces` of one degree joined into one spline with the joints it does not need
/// taken out, the moves' certified bounds adding up to at most `tolerance`
/// ([`Curves::join_bezier_pieces`]).
pub fn join_bezier_pieces(pieces: &[Vec<[f64; 2]>], tolerance: f64) -> Result<Curve, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.join_bezier_pieces(pieces, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Loose planar Bézier `pieces` sorted into the chains that run on smoothly, each joined into
/// one spline with the joints it does not need taken out ([`Curves::join_bezier_chains`]).
pub fn join_bezier_chains(pieces: &[Vec<[f64; 2]>], tolerance: f64) -> Vec<BezierChain> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.join_bezier_chains(pieces, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            pieces.iter().enumerate().map(|(i, _)| BezierChain { pieces: vec![(i, false)], curve: Err(CurveRefused(NO_KERNEL.into())) }).collect()
        }
    }
}

/// `source` rebuilt to `degree` within `tolerance` with at most `most` control points, or with
/// `most` of them, and its certified bound ([`Curves::rebuild_spline`]).
pub fn rebuild_spline(source: SplineSource<'_>, degree: usize, tolerance: Option<f64>, most: usize) -> Result<RebuiltSpline, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.rebuild_spline(source, degree, tolerance, most),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// `curve` with the joints it does not need taken out ([`Curves::without_smooth_joints`]).
pub fn without_smooth_joints(curve: &Curve, tolerance: f64) -> Result<Curve, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.without_smooth_joints(curve, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The cubic Bézier through `points` as pieces a model keeps, each with its standing.
pub fn cubic_pieces(points: [[f64; 3]; 4]) -> Result<Vec<CubicPiece>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.cubic_pieces(points),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The arc from `points[0]` through `points[1]` to `points[2]`.
pub fn arc_through(points: [[f64; 3]; 3]) -> Result<Curve, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.arc_through(points),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The point of `curve` nearest the ray from `origin` along `direction`, within `tolerance`.
pub fn closest_to_ray(curve: &Curve, origin: [f64; 3], direction: [f64; 3], tolerance: f64) -> Result<Option<CurveRayPoint>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.closest_to_ray(curve, origin, direction, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The interval of an edge on its own curve, from its interval on its NURBS form `nurbs`: the
/// same span in `curve`'s own parameter. `None` where the two forms cannot be matched.
pub fn curve_interval(curve: &Curve, nurbs: Option<&Curve>, interval: [f64; 2]) -> Option<[f64; 2]> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.curve_interval(curve, nurbs, interval),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The interval of `edge` on its own curve ([`curve_interval`] of its curve, NURBS form and
/// interval).
pub fn edge_curve_interval(edge: &solidcraft_kernel_api::record::brep::Edge) -> Option<[f64; 2]> {
    curve_interval(&edge.curve, edge.nurbs.as_deref(), edge.interval)
}

/// The point of `curve` at parameter `t` in its own parameter, for every kind of curve (a traced
/// intersection curve too). `None` where `t` is not finite or the curve does not evaluate there.
pub fn curve_point(curve: &Curve, t: f64) -> Option<solidcraft_kernel_api::record::Vec3> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.curve_points(curve, &[t])?.pop()?.map(solidcraft_kernel_api::record::Vec3::from),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Exact arc length of `curve` over `interval` (or its natural range when `None`).
pub fn arc_length(curve: &Curve, interval: Option<[f64; 2]>) -> Result<f64, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.arc_length(curve, interval),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Exact length of the whole ellipse about `center` in the plane of unit `normal`, its major axis
/// running to `major_end` and its minor radius `minor_radius`, so a caller measures one without
/// naming the kernel's curve types.
pub fn ellipse_length_in_plane(center: [f64; 3], major_end: [f64; 3], normal: [f64; 3], minor_radius: f64) -> Result<f64, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.ellipse_length_in_plane(center, major_end, normal, minor_radius),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Sample `curve` over `interval` (or its natural range when `None`) at `distance` arc length from
/// its start (or from its end when `from_end` is `true`).
pub fn point_at_arc_length(curve: &Curve, interval: Option<[f64; 2]>, from_end: bool, distance: f64) -> Result<CurveSample, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.point_at_arc_length(curve, interval, from_end, distance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// `curve`'s arc length over `interval` (or its natural range when `None`) and the point halfway
/// along it, as [`arc_length`] and [`point_at_arc_length`] give them; `None` where either refuses,
/// the length is not finite and positive, or the point is not finite.
pub fn length_and_midpoint(curve: &Curve, interval: Option<[f64; 2]>) -> Option<(f64, [f64; 3])> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.length_and_midpoint(curve, interval),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// `curve` at the parameter `t`, differentiated as far as `order` asks; `None` where it has no
/// such value there (see [`solidcraft_kernel_api::Curves::curve_at`]).
pub fn curve_at(curve: &Curve, t: f64, order: CurveOrder) -> Result<Option<CurveAt>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.curve_at(curve, t, order),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// `curve`'s point and derivatives up to `order` at the parameter `t`; `None` where it has no
/// such value there (see [`solidcraft_kernel_api::Curves::curve_derivatives`]).
pub fn curve_derivatives(curve: &Curve, t: f64, order: usize, below: bool) -> Result<Option<Vec<solidcraft_kernel_api::record::Vec3>>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.curve_derivatives(curve, t, order, below),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// What a fit spline of cubic `pieces` certifies against the points `near` its fit points.
pub fn fit_spline_bounds(pieces: &[[[f64; 3]; 4]], near: &[(usize, [f64; 3])]) -> Result<FitSplineBounds, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.fit_spline_bounds(pieces, near),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Splines through `p` (closed when `periodic`), each at most `limit` points.
pub fn fit_splines(p: &[Vec2], periodic: bool, limit: usize) -> Result<Vec<PlanarSpline>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.fit_splines(p, periodic, limit),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Whether `n` control points of `degree` with explicit clamped `knots` and positive `weights`
/// make a spline, at most `limit` points.
pub fn check_control(n: usize, degree: usize, knots: &[f64], weights: &[f64], limit: usize) -> Result<(), CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.check_control(n, degree, knots, weights, limit),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Control points with their weights as homogeneous points, normalised by the largest weight
/// without changing the curve.
pub fn homogeneous_controls(p: &[Vec2], weights: &[f64]) -> Result<Vec<[f64; 4]>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.homogeneous_controls(p, weights),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// A spline's knots and weights for its reversed curve, its knot spacings kept exactly.
pub fn reversed_metadata(knots: &[f64], weights: &[f64]) -> (Vec<f64>, Vec<f64>) {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.reversed_metadata(knots, weights),
        #[cfg(not(feature = "solidcore"))]
        // Until solidcore-nurbs holds it (LANE 2), the stub build reverses the knots itself, as solidcore
        // does: the knots reversed and negated, the weights reversed.
        Which::Stub => (knots.iter().rev().map(|k| -k).collect(), weights.iter().rev().copied().collect()),
    }
}

/// The point or certified complete line a control spline's image is, to `roundoff`; `None`
/// for a planar curve.
pub fn linear_image(p: &[Vec2], degree: usize, knots: &[f64], weights: &[f64], roundoff: f64) -> Result<Option<[Vec2; 2]>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.linear_image(p, degree, knots, weights, roundoff),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// Whether `p` closes, with distinct samples and regular chords, as a cyclic fit needs.
pub fn check_periodic(p: &[Vec2]) -> Result<(), CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.check_periodic(p),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The cubic Bézier pieces of the spline through `p` (closed when `periodic`).
pub fn fit_beziers(p: &[Vec2], periodic: bool) -> Result<Vec<[Vec2; 4]>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.fit_beziers(p, periodic),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The natural fit's Hermite pieces through `p`, keeping its chord-length parameters.
pub fn natural_spans(p: &[Vec2]) -> Result<Vec<(Vec2, Vec2, Vec2, Vec2)>, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.natural_spans(p),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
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
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.bspline_closest(ctrl, degree, periodic, knots, weights, q),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Exact squared distance from `q` to the axis-aligned bounding box of `seg`'s control points
/// (a guaranteed lower bound on `min_t |q - seg(t)|^2` for convex-hull segments).
#[must_use]
pub fn seg_ctrl_aabb_dist2(seg: &Seg2, q: Vec2) -> f64 {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.seg_ctrl_aabb_dist2(seg, q),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => 0.0,
    }
}

/// Whether `new` are `old` in order, each within `within`, spending at most `work` steps. False
/// includes an ambiguous match and exhausted work; it never means the two are equal.
pub fn ordered_nearby_points(old: &[Vec2], new: &[Vec2], within: f64, work: usize) -> Result<bool, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.ordered_nearby_points(old, new, within, work),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The point of pcurve `c` at `t`; `None` outside its interval or for a malformed record.
pub fn pcurve_eval(c: &Curve2, t: f64) -> Option<[f64; 2]> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.pcurve_eval(c, t),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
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
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.seg_curve(seg, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// A planar B-spline (unweighted, in a plane) in the form of the kernel that holds it, for
/// repeated calls.
#[derive(Clone, Debug)]
pub struct Spline(SplineForm);

#[cfg(feature = "solidcore")]
type SplineForm = <Solidcore as Curves>::Spline;
/// The stub kernel holds no spline, so a [`Spline`] never exists in the stub build.
#[cfg(not(feature = "solidcore"))]
type SplineForm = crate::stub::Never;

/// The highest degree the kernel holds a spline of.
#[must_use]
pub fn spline_max_degree() -> usize {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.spline_max_degree(),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => 0,
    }
}

/// The planar spline of `degree`, `knots` and `control` points; the kernel's own checks only.
///
/// # Errors
/// The kernel's refusal of the degree, knots or points.
pub fn spline(degree: usize, knots: &[f64], control: &[[f64; 2]]) -> Result<Spline, CurveRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.spline(degree, knots, control).map(Spline),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(CurveRefused(NO_KERNEL.into())),
    }
}

/// The spline's degree.
#[must_use]
pub fn spline_degree(s: &Spline) -> usize {
    #[cfg(feature = "solidcore")]
    {
        Solidcore.spline_degree(&s.0)
    }
    #[cfg(not(feature = "solidcore"))]
    match s.0 {}
}

/// The spline's knots.
#[must_use]
pub fn spline_knots(s: &Spline) -> Vec<f64> {
    #[cfg(feature = "solidcore")]
    {
        Solidcore.spline_knots(&s.0)
    }
    #[cfg(not(feature = "solidcore"))]
    match s.0 {}
}

/// The spline's control points.
#[must_use]
pub fn spline_control(s: &Spline) -> Vec<[f64; 2]> {
    #[cfg(feature = "solidcore")]
    {
        Solidcore.spline_control(&s.0)
    }
    #[cfg(not(feature = "solidcore"))]
    match s.0 {}
}

/// The spline's point at `u` (`from_left`: at a knot, the span that starts there rather than the
/// one that ends there).
///
/// # Errors
/// The kernel's refusal: `u` outside the knot range.
pub fn spline_point(s: &Spline, u: f64, from_left: bool) -> Result<[f64; 2], CurveRefused> {
    #[cfg(feature = "solidcore")]
    {
        Solidcore.spline_point(&s.0, u, from_left)
    }
    #[cfg(not(feature = "solidcore"))]
    match s.0 {}
}

/// The derivatives of the spline at `u`, orders 0 (the point) to `order`.
///
/// # Errors
/// The kernel's refusal: `u` outside the knot range, or an order past its largest.
pub fn spline_derivatives(s: &Spline, u: f64, order: usize, from_left: bool) -> Result<Vec<[f64; 2]>, CurveRefused> {
    #[cfg(feature = "solidcore")]
    {
        Solidcore.spline_derivatives(&s.0, u, order, from_left)
    }
    #[cfg(not(feature = "solidcore"))]
    match s.0 {}
}

/// The knot span of `degree` that `knots` hold `u` in (the end spans for a parameter at or past an
/// end); `None` where the knots are not a knot vector or too few for the degree.
#[must_use]
pub fn knot_span(degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<usize> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.knot_span(degree, knots, u, from_left),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The knot span of `u` and the `degree + 1` basis functions not zero on it; `None` where the
/// kernel refuses.
#[must_use]
pub fn basis_functions(degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<(usize, Vec<f64>)> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.basis_functions(degree, knots, u, from_left),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// How far apart two splines of the same domain are at the same parameter, at most: a certified
/// bound, every rounding counted.
///
/// # Errors
/// The kernel's refusal: knots not clamped, different domains, a bound past the floating range.
pub fn spline_distance_bound(a: &Spline, b: &Spline) -> Result<f64, CurveRefused> {
    #[cfg(feature = "solidcore")]
    {
        Solidcore.spline_distance_bound(&a.0, &b.0)
    }
    #[cfg(not(feature = "solidcore"))]
    match a.0 {}
}

/// The spline's polynomial pieces between knots, each a Bezier spline, in order.
///
/// # Errors
/// The kernel's refusal of the decomposition.
pub fn spline_bezier_pieces(s: &Spline) -> Result<Vec<Spline>, CurveRefused> {
    #[cfg(feature = "solidcore")]
    {
        Ok(Solidcore.spline_bezier_pieces(&s.0)?.into_iter().map(Spline).collect())
    }
    #[cfg(not(feature = "solidcore"))]
    match s.0 {}
}

/// The spline over `range` only, each end held `degree + 1` times by the knots.
///
/// # Errors
/// The kernel's refusal of the bounds.
pub fn spline_clamped(s: &Spline, range: [f64; 2]) -> Result<Spline, CurveRefused> {
    #[cfg(feature = "solidcore")]
    {
        Solidcore.spline_clamped(&s.0, range).map(Spline)
    }
    #[cfg(not(feature = "solidcore"))]
    match s.0 {}
}

/// The spline cut at `u` into the part before and the part after.
///
/// # Errors
/// The kernel's refusal of `u`.
pub fn spline_split(s: &Spline, u: f64) -> Result<(Spline, Spline), CurveRefused> {
    #[cfg(feature = "solidcore")]
    {
        let (a, b) = Solidcore.spline_split(&s.0, u)?;
        Ok((Spline(a), Spline(b)))
    }
    #[cfg(not(feature = "solidcore"))]
    match s.0 {}
}

/// The spline reduced by one degree, whatever it moves; `None` where the kernel gives none.
#[must_use]
pub fn spline_degree_reduced(s: &Spline) -> Option<Spline> {
    #[cfg(feature = "solidcore")]
    {
        Solidcore.spline_degree_reduced(&s.0).map(Spline)
    }
    #[cfg(not(feature = "solidcore"))]
    match s.0 {}
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;

    #[test]
    fn an_ellipse_length_is_its_routed_arc_length() {
        use solidcraft_kernel_api::record::brep::Frame;
        let (center, normal) = ([1.0, 2.0, 3.0], [0.0, 0.0, 1.0]);
        // major axis along +Y, so the frame's y axis is the normal × it: -X
        let ellipse = Curve::Ellipse { frame: Frame { origin: center, x_axis: [0.0, 1.0, 0.0], y_axis: [-1.0, 0.0, 0.0] }, radii: [7.0, 3.0] };
        let len = ellipse_length_in_plane(center, [1.0, 9.0, 3.0], normal, 3.0).unwrap();
        assert_eq!(len, arc_length(&ellipse, Some([0.0, std::f64::consts::TAU])).unwrap());
        // equal radii make a circle, 2πr round
        assert!((ellipse_length_in_plane(center, [6.0, 2.0, 3.0], normal, 5.0).unwrap() - 10.0 * std::f64::consts::PI).abs() < 1e-9);
    }

    /// A routed spline answers through the one kernel that holds it: evaluated, split, cut into
    /// Bézier pieces, reduced and clamped.
    #[test]
    fn a_routed_spline_is_read_and_cut_by_its_kernel() {
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let control = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]];
        let s = spline(3, &knots, &control).unwrap();
        assert_eq!(spline_derivatives(&s, 0.5, 1, true).unwrap(), vec![[2.0, 1.5], [4.5, 0.0]]);
        assert_eq!((spline_degree(&s), spline_knots(&s), spline_control(&s)), (3, knots.to_vec(), control.to_vec()));
        let uniform: Vec<f64> = (0..10).map(f64::from).collect();
        assert_eq!(knot_span(3, &uniform, 4.0, true), Some(4));
        assert_eq!(knot_span(3, &uniform, 4.0, false), Some(3));
        let (a, b) = spline_split(&s, 0.5).unwrap();
        assert_eq!(spline_bezier_pieces(&a).unwrap().len(), 1);
        assert_eq!(spline_point(&b, 0.75, true).unwrap(), spline_point(&s, 0.75, true).unwrap());
        assert!(spline_distance_bound(&s, &s).unwrap() < 1e-9);
        assert_eq!(spline_degree(&spline_degree_reduced(&s).unwrap()), 2);
        assert_eq!(spline_degree(&spline_clamped(&s, [0.0, 1.0]).unwrap()), 3);
    }
}
