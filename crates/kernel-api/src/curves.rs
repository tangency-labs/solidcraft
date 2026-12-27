//! Curves and fitting ([`Curves`]): free curves queried (nearest a point or a ray, crossings, a
//! plane's section, an arc through three points, a joined pair, an imported cubic's standing),
//! fit and control splines checked and fitted, pcurves evaluated and two point lists matched. The
//! values are the record's (`solidcore_record::brep`, `solidcore_record::curve_query`,
//! `solidcore_record::projection`), so the application holds no kernel type.

use cad_values::{Plane, Seg2, Vec2, Vec3};
pub use solidcore_record::brep::Curve;
use solidcore_record::brep::Curve2;
use solidcore_record::curve_query::{
    Crossing, CubicPiece, CurvePoint, CurveRayPoint, EllipseClosest, EllipseTarget, FitSplineBounds, PlanarBsplineClosest, PlaneSection,
};
use solidcore_record::projection::PlanarSpline;

use crate::Backend;

/// A curve query or fit the kernel refuses, in its words: input not finite or past the
/// coordinate bound, a curve the record's constructors refuse, a spline it cannot fit.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CurveRefused(pub String);

/// One chain of [`Curves::join_bezier_chains`]: its pieces in order, each the index of a given
/// piece and whether it runs backwards, and the one spline they join into or why they do not.
#[derive(Clone, Debug, PartialEq)]
pub struct BezierChain {
    /// The pieces in the order they run, each with whether it runs backwards.
    pub pieces: Vec<(usize, bool)>,
    /// The pieces joined as [`Curves::join_bezier_pieces`] joins them.
    pub curve: Result<Curve, CurveRefused>,
}

/// A rational B-spline borrowed for a continuous gap query.
#[derive(Clone, Copy, Debug)]
pub struct RationalCurveRef<'a> {
    pub degree: usize,
    pub knots: &'a [f64],
    /// Homogeneous coefficients `[x*w, y*w, z*w, w]`.
    pub controls: &'a [[f64; 4]],
}

/// A fitted restriction and the interval it covers on its logical rim.
pub type RimPiece<'a> = ([f64; 2], RationalCurveRef<'a>);

/// A rim proof refused its input or exhausted the caller's work allowance.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RimError {
    #[error("invalid spline: {0}")]
    Invalid(String),
    #[error("spline too large: {0}")]
    TooLarge(String),
}

/// Point and unit tangent sampled along a free curve at a given arc length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveSample {
    /// Parameter on the record's curve (radians on a circle or ellipse).
    pub parameter: f64,
    /// Point on the curve.
    pub point: [f64; 3],
    /// Unit tangent along the curve when the derivative is non-zero and finite.
    pub tangent: Option<[f64; 3]>,
    /// `true` when the requested distance reached past the interval's end.
    pub past_end: bool,
}

/// The elliptical arc a rational quadratic conic runs on: its points are
/// `center + major cos t + major.perp() ratio sin t` for `t` from `start` to `end`, and
/// `end < start` runs clockwise. The arc's ends are the conic's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EllipseArc {
    /// The centre.
    pub center: Vec2,
    /// The major semi-axis, as a vector from the centre.
    pub major: Vec2,
    /// The minor semi-axis's length over the major's, in (0, 1].
    pub ratio: f64,
    /// The starting parameter in radians.
    pub start: f64,
    /// The ending parameter in radians, keeping the direction.
    pub end: f64,
}

/// How far [`Curves::curve_at`] differentiates a curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveOrder {
    /// The point only.
    Point,
    /// The point and the first derivative along the curve's own parameter.
    Velocity,
    /// The point, unit tangent and curvature vector ([`CurveAt::Jet`]); at a spline's knot, of
    /// the knot span that starts there.
    Jet,
    /// As [`CurveOrder::Jet`], but at a spline's knot of the knot span that ends there: the curve
    /// arriving at the parameter, for a piece of it that ends there.
    JetBelow,
}

/// A curve at one parameter ([`Curves::curve_at`]), as far as the [`CurveOrder`] asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CurveAt {
    /// The point.
    Point(Vec3),
    /// The point and the first derivative along the curve's parameter.
    Velocity {
        /// The point.
        point: Vec3,
        /// The first derivative.
        first: Vec3,
    },
    /// The curve's differential geometry.
    Jet {
        /// The point.
        point: Vec3,
        /// The unit tangent, along the curve's parameter.
        tangent: Vec3,
        /// The curvature vector `κ N`, 1/mm: towards the centre of curvature, its length the
        /// curvature; zero where the curve is straight.
        curvature: Vec3,
    },
}

impl CurveAt {
    /// The point, whatever the order.
    pub fn point(&self) -> Vec3 {
        match *self {
            CurveAt::Point(point) | CurveAt::Velocity { point, .. } | CurveAt::Jet { point, .. } => point,
        }
    }
}

/// Geometry for a search over the parameter interval of one fit spline span.
pub struct FitSplineSpanQuery<'a> {
    pub points: &'a [Vec2],
    pub tips: &'a [Vec<Vec2>],
    pub degree: usize,
    pub continuity: usize,
    pub parameters: &'a [f64],
    pub span: usize,
    pub bounds: [f64; 2],
    pub target: Vec2,
}

/// Progress through the subdivision search for interval values that can hit a point.
pub enum FitSplineSpanProgress {
    Pending,
    Complete(Vec<[f64; 2]>),
    Unresolved(Vec<[f64; 2]>),
}

pub trait FitSplineSpanHits: Send {
    fn advance(&mut self) -> FitSplineSpanProgress;
}

/// The curves and fitting of one kernel ([`crate::OpKind::Curves`]).
pub trait Curves: Backend {
    /// Certify the maximum gap across both complete fitted rims. Each flag reverses the
    /// corresponding rim. `None` means the given tolerance could not be certified.
    fn rational_rim_gap(
        &self,
        first: &mut dyn ExactSizeIterator<Item = RimPiece<'_>>,
        second: &mut dyn ExactSizeIterator<Item = RimPiece<'_>>,
        reversed: [bool; 2],
        tolerance: f64,
        work: &mut usize,
    ) -> Result<Option<f64>, RimError>;
    /// As [`Self::rational_rim_gap`], against a native unit-domain spline whose
    /// interior knots need not form Bézier spans. Both queries debit the same caller budget.
    fn rational_rim_to_native_gap(
        &self,
        fitted: &mut dyn ExactSizeIterator<Item = RimPiece<'_>>,
        native: RationalCurveRef<'_>,
        reversed: [bool; 2],
        tolerance: f64,
        work: &mut usize,
    ) -> Result<Option<f64>, RimError>;

    /// Where each piece (a curve over its interval) crosses `plane`, in the plane's coordinates.
    fn piece_plane_crossings(&self, pieces: &[(&Curve, [f64; 2])], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused>;
    /// Where `curve` over `interval` meets `plane`: lying in it, or its isolated points and parts.
    fn plane_section(&self, curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<PlaneSection, CurveRefused>;
    /// The point of `curve` nearest `p`, within `tolerance`; `None` where the solve finds none.
    fn closest_point(&self, curve: &Curve, p: [f64; 3], tolerance: f64) -> Result<Option<CurvePoint>, CurveRefused>;
    /// The closest points of `ellipse` (an ellipse or circle record) over `range` of its
    /// parameter and `target`, with whether they are proved closest and how much lower the true
    /// distance could be. The search asks `cancelled` as it goes.
    fn ellipse_closest(
        &self,
        ellipse: &Curve,
        range: [f64; 2],
        target: &EllipseTarget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<EllipseClosest, CurveRefused>;
    /// The isolated points where `curve` over `interval` crosses `plane`.
    fn plane_crossings(&self, curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused>;
    /// Where `a` and `b` cross within `tolerance`, in space or as seen `along` a direction.
    fn crossings(&self, a: &Curve, b: &Curve, along: Option<[f64; 3]>, tolerance: f64) -> Result<Vec<Crossing>, CurveRefused>;
    /// `a` followed by `b` as one curve, their meeting ends within `tolerance`.
    fn join_curves(&self, a: &Curve, b: &Curve, tolerance: f64) -> Result<Curve, CurveRefused>;
    /// The cubic Bézier through `points` as pieces a model keeps, each with its standing.
    fn cubic_pieces(&self, points: [[f64; 3]; 4]) -> Result<Vec<CubicPiece>, CurveRefused>;
    /// The arc from `points[0]` through `points[1]` to `points[2]`.
    fn arc_through(&self, points: [[f64; 3]; 3]) -> Result<Curve, CurveRefused>;
    /// The point of `curve` nearest the ray from `origin` along `direction`, within `tolerance`.
    fn closest_to_ray(&self, curve: &Curve, origin: [f64; 3], direction: [f64; 3], tolerance: f64) -> Result<Option<CurveRayPoint>, CurveRefused>;
    /// Exact arc length of `curve` over `interval` (or its natural range when `None`).
    /// The interval of an edge on its own curve: `interval` is the edge's on `nurbs`, its NURBS
    /// form, where it has one, and the answer is the same span in `curve`'s own parameter (a
    /// circle's angles, a line's fraction). `None` where the two forms cannot be matched.
    fn curve_interval(&self, curve: &Curve, nurbs: Option<&Curve>, interval: [f64; 2]) -> Option<[f64; 2]>;
    fn arc_length(&self, curve: &Curve, interval: Option<[f64; 2]>) -> Result<f64, CurveRefused>;
    /// Exact length of the whole ellipse about `center` in the plane of unit `normal`, its major
    /// axis running to `major_end` and its minor radius `minor_radius`.
    fn ellipse_length_in_plane(&self, center: [f64; 3], major_end: [f64; 3], normal: [f64; 3], minor_radius: f64) -> Result<f64, CurveRefused>;
    /// Sample `curve` over `interval` (or its natural range when `None`) at `distance` arc length
    /// from its start (or from its end when `from_end` is `true`).
    fn point_at_arc_length(&self, curve: &Curve, interval: Option<[f64; 2]>, from_end: bool, distance: f64) -> Result<CurveSample, CurveRefused>;
    /// `curve`'s arc length over `interval` (or its natural range when `None`) and the point
    /// halfway along it, as [`Curves::arc_length`] and [`Curves::point_at_arc_length`] give
    /// them. `None` where either refuses, the length is not finite and positive, or the point
    /// is not finite.
    fn length_and_midpoint(&self, curve: &Curve, interval: Option<[f64; 2]>) -> Option<(f64, [f64; 3])>;
    /// `curve` at the parameter `t`, differentiated as far as `order` asks, exactly: closed form
    /// on a line or conic, the basis functions' own on a spline (weights divided out), the
    /// segment's on a polyline. `None` where it has no such value there: `t` not finite, a
    /// vanishing tangent ([`CurveOrder::Jet`], [`CurveOrder::JetBelow`]), a traced intersection's derivative
    /// ([`CurveOrder::Velocity`]). Refused where the kernel cannot evaluate the record.
    fn curve_at(&self, curve: &Curve, t: f64, order: CurveOrder) -> Result<Option<CurveAt>, CurveRefused>;
    /// `curve`'s point and its derivatives up to `order` (at most the fourth) at the parameter `t`,
    /// in its own parameter (element `k` the `k`-th), exactly: closed form on a line or conic, the
    /// basis functions' own on a spline (weights divided out), straight on a polyline's segment.
    /// `None` where it has no such value: `t` not finite, an order above the fourth, a traced
    /// intersection past its first derivative. Where `t` is a spline's knot, `below` takes the
    /// knot span that ends there (the curve arriving at `t`: for a piece of it that ends at `t`),
    /// else the one that starts there. Refused where the kernel cannot evaluate the record.
    fn curve_derivatives(&self, curve: &Curve, t: f64, order: usize, below: bool) -> Result<Option<Vec<Vec3>>, CurveRefused>;
    /// What a fit spline of cubic `pieces` certifies against the points `near` its fit points.
    fn fit_spline_bounds(&self, pieces: &[[[f64; 3]; 4]], near: &[(usize, [f64; 3])]) -> Result<FitSplineBounds, CurveRefused>;
    /// How far apart the spline curves `a` and `b` are at the same parameter, at most, over their
    /// common domain: a certified bound, every rounding counted. For a caller that fits a curve
    /// of its own and must know it lies within a tolerance of what it fits.
    fn curve_distance(&self, a: &Curve, b: &Curve) -> Result<f64, CurveRefused>;
    /// The elliptical arc of the conic from `a` to `b` with control point `apex` and middle
    /// weight `w` (ends weighted 1), from its conjugate semi-diameters
    /// `(m - centre) / w` and `(b - m) / sin(acos w)` (`m` the chord's midpoint,
    /// `centre = m - (apex - m) w² / (1 - w²)`). `None` for a parabola or hyperbola (`w >= 1`),
    /// a weight within 1e-6 of 1, a degenerate or non-finite conic, or one whose construction the
    /// kernel cannot certify at its rounding; the caller keeps the conic then.
    fn conic_ellipse_arc(&self, a: Vec2, apex: Vec2, b: Vec2, w: f64) -> Option<EllipseArc>;
    /// Planar Bézier `pieces` of one degree (each its control points), each starting where the one
    /// before ends, as the one clamped spline they are with the joints it does not need taken out.
    /// The pieces are joined exactly, each on the knot width that keeps the speed through its
    /// joint, so pieces meeting tangentially meet with one derivative; then at each joint copies of
    /// its knot are removed one at a time while the kernel's certified bounds of the moves add up
    /// to at most `tolerance`. Where the curve runs on smoothly (a spline cut into its Bézier
    /// spans) the removals are exact but for rounding, and the spline holds as few control points
    /// as its smoothness allows; a corner's knot stays. Its ends do not move.
    fn join_bezier_pieces(&self, pieces: &[Vec<[f64; 2]>], tolerance: f64) -> Result<Curve, CurveRefused>;
    /// `curve` (a clamped spline or rational spline) with the joints it does not need taken out: at
    /// each knot held as many times as its degree, copies removed one at a time while the kernel's
    /// certified bounds of the moves (a rational curve's bounding its own points, not the
    /// homogeneous ones) add up to at most `tolerance`. On its own knots, so only
    /// joints the curve crosses with one derivative in its own parameter lose copies.
    fn without_smooth_joints(&self, curve: &Curve, tolerance: f64) -> Result<Curve, CurveRefused>;
    /// Loose planar Bézier `pieces` of one degree (each its control points, in any order, any
    /// of them backwards) sorted into the chains that run on smoothly, and each chain joined as
    /// [`Curves::join_bezier_pieces`] joins it. A piece follows another where one of its ends
    /// lies within `tolerance` of the other's end and leaves it the way the other arrives (within
    /// about a microradian), so a chain never turns a corner. The pieces one curve was cut into
    /// (a profile split into faces, a sketch spline kept as its spans) come back as that curve,
    /// with as few control points as its smoothness allows; every piece is in one chain.
    fn join_bezier_chains(&self, pieces: &[Vec<[f64; 2]>], tolerance: f64) -> Vec<BezierChain>;
    /// `curve` (a clamped spline) refitted as a clamped spline of `degree` on `[0, 1]` within
    /// `tolerance` of it at every parameter, through its ends (leaving along `start`, reaching
    /// along `end`, where given), with the certified bound of how far it is from `curve`.
    fn rebuild_within(
        &self,
        curve: &Curve,
        degree: usize,
        tolerance: f64,
        start: Option<[f64; 3]>,
        end: Option<[f64; 3]>,
    ) -> Result<(Curve, f64), CurveRefused>;
    /// Splines through `p` (closed when `periodic`), each at most `limit` points.
    fn fit_splines(&self, p: &[Vec2], periodic: bool, limit: usize) -> Result<Vec<PlanarSpline>, CurveRefused>;
    /// Whether `n` control points of `degree` with explicit clamped `knots` and positive `weights`
    /// make a spline, at most `limit` points.
    fn check_control(&self, n: usize, degree: usize, knots: &[f64], weights: &[f64], limit: usize) -> Result<(), CurveRefused>;
    /// Control points with their weights as homogeneous points, normalised by the largest weight
    /// without changing the curve.
    fn homogeneous_controls(&self, p: &[Vec2], weights: &[f64]) -> Result<Vec<[f64; 4]>, CurveRefused>;
    /// A spline's knots and weights for its reversed curve, its knot spacings kept exactly.
    fn reversed_metadata(&self, knots: &[f64], weights: &[f64]) -> (Vec<f64>, Vec<f64>);
    /// The point or certified complete line a control spline's image is, to `roundoff`; `None`
    /// for a planar curve.
    fn linear_image(&self, p: &[Vec2], degree: usize, knots: &[f64], weights: &[f64], roundoff: f64) -> Result<Option<[Vec2; 2]>, CurveRefused>;
    /// Whether `p` closes, with distinct samples and regular chords, as a cyclic fit needs.
    fn check_periodic(&self, p: &[Vec2]) -> Result<(), CurveRefused>;
    /// The cubic Bézier pieces of the spline through `p` (closed when `periodic`).
    fn fit_beziers(&self, p: &[Vec2], periodic: bool) -> Result<Vec<[Vec2; 4]>, CurveRefused>;
    /// Fit-point Hermite spans over stored fit parameters; an empty slice means unit intervals.
    fn fit_point_spline_beziers_with_parameters(
        &self,
        points: &[Vec2],
        handle_tips: &[Vec<Vec2>],
        degree: usize,
        continuity: usize,
        parameters: &[f64],
    ) -> Result<(Vec<Vec<Vec2>>, Vec<Vec<Vec2>>), CurveRefused>;
    /// Higher-order handle tips with requested continuity and minimum L1 movement of old tips.
    fn fit_point_spline_min_l1_handles(
        &self,
        points: &[Vec2],
        old_handle_tips: &[Vec<Vec2>],
        seeded_handle_tips: &[Vec<Vec2>],
        locked_higher_handles: &[Vec<bool>],
        degree: usize,
        continuity: usize,
        parameters: &[f64],
    ) -> Result<Vec<Vec<Vec2>>, CurveRefused>;
    /// Derivatives encoded by one fit-point spline endpoint's derivative-handle tips.
    fn fit_point_spline_endpoint_derivatives(&self, point: Vec2, handle_tips: &[Vec2], at_final_point: bool) -> Result<Vec<Vec2>, CurveRefused>;
    /// Prepare an incremental interval search. A singular or non-isolated case may be unresolved.
    fn fit_spline_span_hits(&self, query: FitSplineSpanQuery<'_>) -> Result<Option<Box<dyn FitSplineSpanHits>>, CurveRefused>;
    /// Natural derivative-handle tips for an odd-degree fit-point spline.
    fn default_fit_point_spline_handle_tips(&self, points: &[Vec2], degree: usize) -> Result<Vec<Vec<Vec2>>, CurveRefused>;
    /// Degree-elevate a Bezier span without changing its represented curve.
    fn elevate_bezier_control_points(&self, controls: &[Vec2], target_degree: usize) -> Result<Vec<Vec2>, CurveRefused>;
    /// Derivatives of a Bezier span at one endpoint, measured in its unit parameter interval.
    fn bezier_endpoint_derivatives(&self, controls: &[Vec2], order_count: usize, at_end: bool) -> Result<Vec<Vec2>, CurveRefused>;
    /// Derivatives of polynomial Bezier controls at a local parameter in `[0, 1]`.
    fn bezier_derivatives_at(&self, controls: &[Vec2], order_count: usize, parameter: f64) -> Result<Vec<Vec2>, CurveRefused>;
    /// Set a Bezier span's derivatives at one endpoint while preserving its other endpoint.
    fn set_bezier_endpoint_derivatives(&self, controls: &mut [Vec2], derivatives: &[Vec2], at_end: bool) -> Result<(), CurveRefused>;
    /// A fit-point derivative handle tip with offset `derivative / 3^order`, including the final
    /// endpoint's outward convention for odd derivative orders.
    fn fit_point_derivative_tip(&self, point: Vec2, derivative: Vec2, order: usize, at_final: bool) -> Result<Vec2, CurveRefused>;
    /// Whether adjacent Bezier spans can share one fit-point derivative handle row at `degree`.
    fn spans_share_fit_point_handles(&self, left: &[Vec2], right: &[Vec2], degree: usize) -> Result<bool, CurveRefused>;
    /// Whether a fit spline's points and visible derivative tips lie on one span's endpoint chord.
    fn fit_point_spline_stays_on_chord_line(&self, points: &[Vec2], tips: &[Vec<Vec2>], degree: usize, continuity: usize, span: usize) -> bool;
    /// Whether polynomial Bezier controls stay on their endpoint chord and travel forward.
    fn bezier_is_forward_on_chord(&self, controls: &[Vec2]) -> bool;
    /// One bounded Newton refinement for a fit-spline interval and local Bezier parameter.
    fn fit_point_spline_cursor_refinement_step(
        &self,
        point: Vec2,
        nearby_point: Vec2,
        tangent: Vec2,
        interval: f64,
        nearby_interval: f64,
        parameter: f64,
        target: Vec2,
        bounds: [f64; 2],
    ) -> Option<(f64, f64)>;
    /// Distance between two finite planar points.
    fn point_distance(&self, a: Vec2, b: Vec2) -> Option<f64>;
    /// Whether two finite vectors point to opposite sides of a line through their origin.
    fn vectors_have_negative_dot(&self, a: Vec2, b: Vec2) -> Option<bool>;
    /// Rotate `vector` from `from` toward `to` around `center`, preserving its length.
    fn rotate_point_between(&self, center: Vec2, from: Vec2, to: Vec2, vector: Vec2) -> Option<Vec2>;
    /// Map a sketch pointer to the dragged point under the mirrored tangent scale and offset.
    fn fit_point_drag_apply(&self, pointer: Vec2, offset: Vec2, scale: Vec2) -> Option<Vec2>;
    /// Map a dragged point back to the sketch pointer under the mirrored tangent scale and offset.
    fn fit_point_drag_pointer(&self, point: Vec2, offset: Vec2, scale: Vec2) -> Option<Vec2>;
    /// Offset that maps a pointer to an existing point under an axis-aligned mirror scale.
    fn fit_point_drag_offset(&self, point: Vec2, pointer: Vec2, scale: Vec2) -> Option<Vec2>;
    /// Move a dragged handle by a scaled pointer delta.
    fn fit_point_drag_delta(&self, handle: Vec2, pointer_start: Vec2, pointer_now: Vec2, scale: Vec2) -> Option<Vec2>;
    /// The centre and radius of the osculating circle from a point and its first two derivatives.
    fn osculating_circle_from_derivatives(&self, point: Vec2, tangent: Vec2, acceleration: Vec2) -> Option<(Vec2, f64)>;
    /// The curvature vector towards the centre of curvature from first and second derivatives.
    fn curvature_from_derivatives(&self, tangent: Vec2, acceleration: Vec2) -> Option<Vec2>;
    /// Acceleration at `fit` for the osculating circle through `pointer`, keeping its tangential
    /// component from `current_acceleration`.
    fn osculating_circle_acceleration(&self, fit: Vec2, pointer: Vec2, tangent: Vec2, current_acceleration: Vec2) -> Option<Vec2>;
    /// The natural fit's Hermite pieces through `p`, keeping its chord-length parameters.
    fn natural_spans(&self, p: &[Vec2]) -> Result<Vec<(Vec2, Vec2, Vec2, Vec2)>, CurveRefused>;
    /// Exact closest point on a non-rational planar B-spline, including active basis weights and
    /// unit left normal; `None` for rational splines or invalid inputs.
    fn bspline_closest(
        &self,
        ctrl: &[Vec2],
        degree: u8,
        periodic: bool,
        knots: Option<&[f64]>,
        weights: Option<&[f64]>,
        q: Vec2,
    ) -> Option<PlanarBsplineClosest>;
    /// Exact squared distance from `q` to the axis-aligned bounding box of `seg`'s control points
    /// (a guaranteed lower bound on `min_t |q - seg(t)|^2` for convex-hull segments).
    fn seg_ctrl_aabb_dist2(&self, seg: &Seg2, q: Vec2) -> f64;
    /// Whether `new` are `old` in order, each within `within`, spending at most `work` steps. False
    /// includes an ambiguous match and exhausted work; it never means the two are equal.
    fn ordered_nearby_points(&self, old: &[Vec2], new: &[Vec2], within: f64, work: usize) -> Result<bool, CurveRefused>;
    /// The point of pcurve `c` at `t`; `None` outside its interval or for a malformed record.
    fn pcurve_eval(&self, c: &Curve2, t: f64) -> Option<[f64; 2]>;
    /// The points of `curve` at each of the parameters `ts`, exactly, on the curve's own
    /// parameter (a traced intersection curve's included); `None` in a place whose parameter is
    /// not finite or where the curve gives no point, and `None` altogether for a curve the kernel
    /// cannot evaluate.
    fn curve_points(&self, curve: &Curve, ts: &[f64]) -> Option<Vec<Option<[f64; 3]>>>;
    /// Sketch segment `seg` placed in space on `plane` (sketch x, y and zero) as the record's
    /// curve; `None` for a zero-sweep arc, a conic whose weight is not finite and positive, or a
    /// Bézier of a degree the record does not hold.
    fn seg_curve(&self, seg: &Seg2, plane: &Plane) -> Result<Option<Curve>, CurveRefused>;

    /// A planar B-spline in the kernel's own form, held for repeated calls.
    type Spline: Clone + std::fmt::Debug;
    /// The highest degree the kernel holds a spline of.
    fn spline_max_degree(&self) -> usize;
    /// The planar spline of `degree`, `knots` and `control` points (unweighted); the kernel's own
    /// checks only.
    fn spline(&self, degree: usize, knots: &[f64], control: &[[f64; 2]]) -> Result<Self::Spline, CurveRefused>;
    /// The spline's degree.
    fn spline_degree(&self, spline: &Self::Spline) -> usize;
    /// The spline's knots.
    fn spline_knots(&self, spline: &Self::Spline) -> Vec<f64>;
    /// The spline's control points.
    fn spline_control(&self, spline: &Self::Spline) -> Vec<[f64; 2]>;
    /// The spline's point at `u` (`from_left`: at a knot, the span that starts there rather than
    /// the one that ends there); refused for `u` outside the knot range.
    fn spline_point(&self, spline: &Self::Spline, u: f64, from_left: bool) -> Result<[f64; 2], CurveRefused>;
    /// The derivatives of the spline at `u`, orders 0 (the point) to `order`.
    fn spline_derivatives(&self, spline: &Self::Spline, u: f64, order: usize, from_left: bool) -> Result<Vec<[f64; 2]>, CurveRefused>;
    /// The knot span of `degree` that `knots` hold `u` in (the end spans for a parameter at or
    /// past an end); `None` where the knots are not a knot vector or too few for the degree.
    fn knot_span(&self, degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<usize>;
    /// The knot span of `u` and the `degree + 1` basis functions not zero on it; `None` where the
    /// kernel refuses.
    fn basis_functions(&self, degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<(usize, Vec<f64>)>;
    /// How far apart two splines of the same domain are at the same parameter, at most: a
    /// certified bound, every rounding counted.
    fn spline_distance_bound(&self, a: &Self::Spline, b: &Self::Spline) -> Result<f64, CurveRefused>;
    /// The spline's polynomial pieces between knots, each a Bezier spline, in order.
    fn spline_bezier_pieces(&self, spline: &Self::Spline) -> Result<Vec<Self::Spline>, CurveRefused>;
    /// The spline over `range` only, each end held `degree + 1` times by the knots.
    fn spline_clamped(&self, spline: &Self::Spline, range: [f64; 2]) -> Result<Self::Spline, CurveRefused>;
    /// The spline cut at `u` into the part before and the part after.
    fn spline_split(&self, spline: &Self::Spline, u: f64) -> Result<(Self::Spline, Self::Spline), CurveRefused>;
    /// The spline reduced by one degree, whatever it moves; `None` where the kernel gives none.
    fn spline_degree_reduced(&self, spline: &Self::Spline) -> Option<Self::Spline>;
}
