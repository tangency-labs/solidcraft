//! `SmEllipse`, part 2: the ellipse object ([`Ellipse`]) and its polar conversion
//! table ([`PolarConversion`]) with the table set-up and the angle to NURB parameter
//! conversion, STEP evaluation and inversion, the fast point drop, the circle/circle
//! and circle/line intersectors, transforms and the small queries.
//!
//! Upstream: `source/SMLib/src/SmEllipse.cpp`, `source/SMLib/inc/SmEllipse.h`.
//!
//! | Rust                                              | Upstream                                         |
//! |---------------------------------------------------|--------------------------------------------------|
//! | [`PolarConversion`], [`PolarConversion::new`]     | `SmPolarConversion`, `SmPolarConversion()`       |
//! | `Drop` (implicit)                                 | `~SmPolarConversion`                             |
//! | [`PolarConversion::approx_eq`]                    | `SmPolarConversion::operator==`                  |
//! | [`PolarConversion::set_context`]                  | `SmPolarConversion::SetContext`                  |
//! | [`PolarConversion::is_polar_conversion_possible`], [`PolarConversion::set_polar_conversion_possible`] | `IsPolarConversionPossible`, `SetPolarConversionPossible` |
//! | [`PolarConversion::TYPE`], [`PolarConversion::class_string`], [`PolarConversion::class_type`] | `SmPolarConversion_TYPE`, `GetClassString`, `GetClassType` |
//! | [`Ellipse::set_up_polar_conversion`]              | `SmPolarConversion::SetUpPolarConversion(this, TRUE, ..)` |
//! | [`PolarConversion::convert_to_nurbs_parameter`]   | `SmPolarConversion::ConvertToNURBSParameter`     |
//! | [`PolarConversion::angle_param_to_nurb_param`]    | `SmPolarConversion::AngleParamToNurbParam` (private) |
//! | [`Ellipse`], [`Ellipse::empty`]                   | `SmEllipse`, `SmEllipse(lDimension, cpContext)`  |
//! | `Drop` (implicit)                                 | `~SmEllipse`                                     |
//! | [`Ellipse::new`], [`EllipseOptions`]              | `SmEllipse(Center, XAxis, YAxis, AnalDomain, ..)` (co-ported from `curve.ellipse_p1`) |
//! | [`Ellipse::approx_eq`]                            | `operator==`                                     |
//! | [`Ellipse::convert_to_3d`]                        | `ConvertTo3D`                                    |
//! | [`Ellipse::convert_t_from_step_to_nurbs`]         | `ConvertTFromSTEPToNURBS`                        |
//! | [`Ellipse::step_inversion`]                       | `STEPInversion`                                  |
//! | [`Ellipse::canonical`], [`EllipseCanonical`]      | `GetCanonical`                                   |
//! | [`Ellipse::max_analytic_domain`]                  | `GetMaxAnalyticDomain`                           |
//! | [`Ellipse::transform_point_to_start_plane`], [`EllipseStartPlanePoint`] | `TransformPointToStartPlane` |
//! | [`Ellipse::drop_point_fast`]                      | `DropPointFast`                                  |
//! | [`Ellipse::evaluate_step_point`], [`Ellipse::evaluate_step`] | `EvaluateSTEPPoint`, `EvaluateSTEP`   |
//! | [`Ellipse::intersect_with_ellipse`], [`EllipseIntersection`] | `IntersectWithEllipse`                |
//! | [`Ellipse::intersect_with_line`]                  | `IntersectWithLine`                              |
//! | [`Ellipse::is_circle`], [`Ellipse::is_degenerate`] | `IsCircle`, `IsDegenerate`                      |
//! | [`Ellipse::touch_of_circles`]                     | no counterpart (the contact rule)                |
//! | [`Ellipse::transform`]                            | `Transform`                                      |
//! | [`Ellipse::is_kind_of`]                           | `IsKindOf`                                       |
//! | [`Ellipse::TYPE`], [`Ellipse::type_code`], [`Ellipse::class_type`], [`Ellipse::type_string`], [`Ellipse::class_string`] | `GetType`, `GetClassType`, `GetTypeString`, `GetClassString` (`SM_COMMON`) |
//! | [`Ellipse::step_interval`], [`Ellipse::set_step_interval`], [`Ellipse::degree`] | `GetSTEPInterval`, `SetSTEPInterval`, `GetDegree` (inline) |
//! | [`Ellipse::start_angle_deg`], [`Ellipse::end_angle_deg`], [`Ellipse::position`] | `GetStartAngleDeg`, `GetEndAngleDeg`, `GetPosition` (inline) |
//! | [`Ellipse::x_radius`], [`Ellipse::y_radius`], [`Ellipse::inside_out`] | `GetXRadius`, `GetYRadius`, `GetInsideOut` (inline) |
//! | [`Ellipse::set_out_of_bounds_enabled`]             | inherited `SmBSplineCurve::SetOutOfBoundsEnabled` |
//! | [`Ellipse::is_analytic`], [`Ellipse::is_domain_boundary`] | `IsAnalytic`, `IsDomainBoundary` (inline)  |
//! | [`MAX_PERIOD_SHIFTS`]                             | no counterpart (loop bound)                      |
//!
//! Deviations:
//! - **Derived class.** `SmEllipse` derives from `SmBSplineCurve`; the base object is
//!   the [`Ellipse::base`] field; the ellipse (and `SmCircle`, unit `curve.ellipse_p1`)
//!   joins [`crate::curve::curve::Curve`] as [`curve_base::CurveKind::Ellipse`]. The
//!   methods here act on an ellipse without owner: `GetEdge` is `NULL`, so
//!   `STEPInversion` uses the context zone tolerance (here the kernel's,
//!   [`context_zone_tol_3d`] of no context: the default `SmContext` has the system
//!   tolerance).
//! - **Polar converter.** `m_cpCurve` always points at the owning ellipse
//!   ("borrowed"), so it is not stored: [`PolarConversion`] keeps only whether it has
//!   been attached to a curve, and its methods take the curve as an argument. The
//!   non-borrowed converters of the `SmPolarConversion` copy constructor, `CopyFrom`
//!   and `ReadFromDB` (unit `curve.ellipse_p1`) are not modelled, so
//!   `operator==` never compares curves (its `bHasCurve` is always false).
//!   `SetUpPolarConversion` changes the ellipse's STEP interval, so it is
//!   [`Ellipse::set_up_polar_conversion`]; its `crIntervalDeg` and `crPlacement`
//!   arguments are `NotUsed` and dropped. The `SmCircle::IsArc` branch for a curve
//!   that is not an ellipse is unreachable (the curve is always an [`Ellipse`]).
//!   An ellipse without NURB ([`Ellipse::empty`], or one whose NURB build failed) is not set up: upstream makes
//!   the NURB lazily inside `GetKnots`, re-entering the set-up; here that is
//!   `SM_ERR`.
//!   Its two `while` loops that shift the NURB's angles by whole turns towards the
//!   STEP interval are bounded: where upstream would loop forever (a shift that no
//!   longer changes the midpoint, from STEP angles beyond about 2^61 (~2.3e18) degrees) or for more
//!   than [`MAX_PERIOD_SHIFTS`] shifts, the set-up returns
//!   [`SolidError::NotConverged`] with the converter left impossible and the saved
//!   STEP interval restored, so the temporary full-circle domain does not leak.
//!   An open arc's (WR-719, the fork's cbeb14b) end angles are its ends' own polar angles rather than
//!   `STEPInversion`'s, whose seam rule turns an end just short of 360 into 0.
//!   A NURB end angle keeps the STEP interval's end where the two are one point to the
//!   scaled zero of the end point's coordinates (`SM_EFF_ZERO * (1 + |p|)`), or where they
//!   are within upstream's 1e-9 degrees (#18461) and the STEP end point itself lies within
//!   `10 * SM_EFF_ZERO * (1 + |p|)` of the NURB end (solidcraft#27978: on a huge near-line
//!   ellipse, 1e-9 degrees is tenths of a micrometre, so an affine-angle end must not
//!   override the exact foot-angle end). A measured angle is off by the rounding of the
//!   point's coordinates over the radius, which grows with the distance from the origin, so
//!   a small arc far from it keeps its own interval through `same_point_angles`.
//!   [`PolarConversion::angle_param_to_nurb_param`] takes the span's end weights and
//!   maps the standard-form root to the span's own parameter, exact for a span whose
//!   end weights differ (an arc split off a longer arc away from its middle); upstream
//!   uses the standard-form root for every span.
//! - **Notifications.** `SmBSplineCurve::SetFromGwNurb` and `Transform` send
//!   `SM_NO_POST_EDIT`, whose `SmEllipse::Notify` override rebuilds the polar
//!   converter (status ignored); the port calls [`Ellipse::set_up_polar_conversion`]
//!   at those points. The other notifications only drop caches and are omitted.
//! - **Circles a hair less than tangent.** [`Ellipse::intersect_with_ellipse`] takes a
//!   contact tolerance apart from `tol` (WR-787, #15429): coplanar circles overlapping past
//!   touching by less than it touch at one point; zero keeps upstream's two crossings.
//!   [`Ellipse::intersect_with_line`] takes the same contact tolerance for a line in the
//!   circle's plane (#14599); a line tilted out of it keeps upstream's crossings.
//! - **Two crossings stay two.** `IntersectWithLine` and `IntersectWithEllipse` find
//!   their candidate points with `smgu_LineCoPlanarCircleIntersect` at ten times the
//!   intersection tolerance, which upstream also uses to merge the line's two
//!   crossings into one: crossings up to ten tolerances apart became a single point
//!   mid-chord, off the circle, and both were lost. The port keeps the ten-fold band for
//!   finding the line and merges the crossings only when the merged point lies on the
//!   circle within the intersection tolerance ([`line_coplanar_circle_intersect_distinct`]). Where upstream would have merged
//!   them, a solution of the second crossing that repeats one of the first (both
//!   dropped onto the end of a short arc) is not added again.
//! - **A line's touch between two flank points (#18828).**
//!   `Ellipse::touch_between_line_flanks` is not upstream: for an ellipse that is no
//!   circle `IntersectWithLine` leaves the line to the general intersector, which returns
//!   a tangent line's touch as two points on its flanks. It certifies the one touch they
//!   stand for by the circle's contact rule read on the ellipse's support function
//!   ([`line_coplanar_ellipse_touch`]), for `curve.curve_p8` to replace them with.
//! - **A point's angle is its foot** (not upstream). `STEPInversion` and the open arc's own
//!   end angles take the angle of the point's nearest point on the ellipse ([`foot_angle`]) in
//!   place of upstream's affine angle `atan2(rx / ry * y, x)`, which is off the foot along the
//!   curve by about `e (rx / ry) |sin t cos t|` for a point `e` off it: millimetres on the very
//!   eccentric section of a plane a hair off a cylinder's axis. A circle keeps upstream's angle
//!   bit for bit. For an off-curve point this redefines the inversion as the nearest point,
//!   which the classification's distance test reads (upstream's own test of the inversion,
//!   `my_test_analytic_curve`, inverts only points of the curve).
//! - **Co-port.** The geometric constructor belongs to unit `curve.ellipse_p1`; it is
//!   ported here because every method of this unit needs an ellipse with its NURB
//!   (made by `MakeNurb`, `p1`).
//! - **Arguments.** Out-params become return values; `SmContext` arguments and the
//!   arguments upstream marks `NotUsed` (`EvaluateSTEP`'s `bFromLeft` and zone
//!   tolerance, `IsDegenerate`'s interval, `ConvertToNURBSParameter`'s zone tolerance
//!   is passed through but unused) are dropped. Solutions name `this` (and the other
//!   curve) through optional caller-supplied object ids. Methods that read the
//!   context tolerance take the [`Kernel`].
//! - **Statuses.** Calls whose status upstream ignores keep upstream's values, except
//!   that [`SolidError::Unported`] is always propagated. Upstream outputs written
//!   before a failing status (partial solution arrays) are not returned.
//! - **Back-edges.** `SmCurve::LocalPropertyAnalysis` (`curve.curve_p5`) runs on the
//!   ellipse's B-spline base (the ellipse evaluates through it). `SmCurve::GlobalPointSolve` and
//!   `SmCurve::GlobalCoincidenceChecker` of the ellipse are
//!   [`curve_base::Curve::global_point_solve`] and
//!   [`curve_base::Curve::global_coincidence_checker`] on copies of the ellipses as
//!   curve kinds (taking the [`Kernel`]). These query copies preserve knots exactly,
//!   since copy-constructor cleanup can collapse a nonzero parameter interval. The
//!   line's `GlobalPointSolve(SM_SO_INTERSECT)` of `IntersectWithLine` is the line's
//!   `DropPointFast`, which handles every intersection. `SmCurve::LocalCurveSolve` (unit
//!   `curve.curve_p3`) evaluates the ellipse through its B-spline base and the line
//!   through [`curve_base::Curve`] (its Newton equations, `SmFindCCNormalENFO`, are
//!   unit `curve.curve_p5`). `ConvertToNURBSParameter` always reports an exact
//!   conversion when it succeeds, so `DropPointFast`'s refinement call is never
//!   reached.

use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p2::{self as curve_base, CIRCLE_TYPE, ELLIPSE_TYPE};
use crate::curve::curve::p3::local_curve_solve;
use crate::curve::curve::p4::is_closed_base;
use crate::curve::line::{CurveLocationType, Line};
use crate::error::curve::{CurveFailure, FastDropBlock};
use crate::error::{ignore_status, Failure, Result, SolidError};
use crate::geom::assert_array::labels::POLAR_CONVERSION_TYPE;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::{
    circle_coplanar_circle_intersect_in_contact, line_coplanar_circle_intersect_distinct,
    line_coplanar_ellipse_touch, line_plane_intersect, point_project_to_plane,
    transform_point_to_start_plane, vector_project_to_plane, CircleCircle,
};
use crate::geom::geom_utility::p2::{intersect_two_planes, PlanesIntersection};
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{ObjectKind, Solution, SolutionObject, SolutionType};
use crate::geom::tol::{
    are_same, are_same_to_tol, context_zone_tol_3d, is_zero, is_zero_to_tol, SmallTopoType,
};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{
    max2, min2, rad_to_deg, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_DEG, EFF_ZERO_SQ, EFF_ZERO_SQRT,
    HALF_PI, PI, TWO_PI,
};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::NOW;

/// Only a private query Kernel has an owner; source-frame observers do not.
pub(super) fn charge_query(k: &Kernel, amount: Option<u64>, operation: &'static str) -> Result<()> {
    crate::nurbs::crv_basic::charge_conic_work(k.context.proof_work(), amount, operation)
}

fn charge_compact_source(
    k: &Kernel,
    source: Option<&crate::nurbs::crv_basic::Curve>,
    operation: &'static str,
) -> Result<()> {
    if let Some(work) = k.context.proof_work() {
        // EXACT native-copy half: compact32N+8K, wrapper120 and N+K events.
        let cost = match source {
            Some(source) => u64::try_from(source.cpts().len())
                .ok()
                .and_then(|n| n.checked_mul(33))
                .and_then(|n| {
                    n.checked_add(u64::try_from(source.knots().len()).ok()?.checked_mul(9)?)
                })
                .and_then(|n| n.checked_add(120)),
            None => Some(0),
        };
        crate::nurbs::crv_basic::charge_conic_work(Some(work), cost, operation)?;
    }
    Ok(())
}

const OP_SET_UP: &str = "curve::ellipse::p2::Ellipse::set_up_polar_conversion";

/// Largest number of whole-turn shifts [`Ellipse::set_up_polar_conversion`] applies
/// to move the NURB's angles next to the STEP interval (upstream loops without a
/// bound).
pub const MAX_PERIOD_SHIFTS: usize = 1 << 20;
const OP_TO_NURBS: &str = "curve::ellipse::p2::PolarConversion::convert_to_nurbs_parameter";
const OP_ANGLE: &str = "curve::ellipse::p2::PolarConversion::angle_param_to_nurb_param";
const OP_EVAL_STEP: &str = "curve::ellipse::p2::Ellipse::evaluate_step";
const OP_DROP: &str = "curve::ellipse::p2::Ellipse::drop_point_fast";
const OP_TRANSFORM: &str = "curve::ellipse::p2::Ellipse::transform";
const OP_MIRROR: &str = "curve::ellipse::p2::Ellipse::create_mirror_curve";

/// `SM_SINE_10DEG`: the sine of 10 degrees (near-parallel checks).
const SINE_10DEG: f64 = 0.173_648_177_666_930_35;

/// An index into a table that upstream reads unchecked.
fn table(v: &[f64], i: usize, operation: &'static str) -> Result<f64> {
    v.get(i).copied().ok_or_else(|| {
        SolidError::invalid_input(
            operation,
            "polar conversion table is shorter than its knot list",
        )
    })
}

/// The weight of control point `i` of `curve`'s NURB, `1` for a non-rational NURB.
///
/// # Errors
///
/// `InvalidInput` when the NURB has no control point `i` (a polar table that does not
/// match its curve); those of the NURB.
fn span_weight(curve: &Ellipse, i: usize) -> Result<f64> {
    let p = curve.base.control_points()?.get(i).ok_or_else(|| {
        SolidError::invalid_input(
            OP_TO_NURBS,
            "polar conversion table has more spans than its curve",
        )
    })?;
    Ok(if p.w == NOW { 1.0 } else { p.w })
}

// ---- back-edges -----------------------------------------------------------------------

/// `SmCurve::LocalPropertyAnalysis(Interval, SM_CP_POINT_INVERSION, dGuess, NULL,
/// &Point, bFoundAnswer, sSolution)` of `curve`: whether an answer was found and its
/// parameter.
fn local_point_inversion(
    k: &Kernel,
    curve: &Ellipse,
    interval: &Extent1d,
    guess: f64,
    point: Point3,
) -> Result<(bool, f64)> {
    // (the ellipse evaluates through its NURB)
    let mut solution: Solution<()> = Solution::new();
    let found = crate::curve::curve::p5::local_property_analysis(
        k,
        curve.base(),
        interval,
        curve_base::CurvePropertyType::PointInversion,
        guess,
        None,
        &[point],
        &mut solution,
    )?;
    Ok((found, solution.start.param(0)?))
}

/// `SmCurve::GlobalPointSolve(Interval, SM_SO_INTERSECT, Point, dTol, NULL, NULL,
/// SM_SR_ALL, rSolutions)` of the ellipse `curve` ([`curve_base::Curve::global_point_solve`]
/// on a copy of the ellipse as a curve kind); only the solution parameters are used,
/// the solutions name no object.
fn ellipse_global_point_solve<O: Copy>(
    k: &Kernel,
    curve: &Ellipse,
    interval: &Extent1d,
    point: Point3,
    tol: f64,
) -> Result<Vec<Solution<O>>> {
    let c = curve_base::Curve::from(curve.clone_exact_bounded());
    let opts = GlobalPointSolveOptions {
        handle: Some(ParamHandle(curve.base.natural_interval())),
        ..GlobalPointSolveOptions::default()
    };
    let sols = c.global_point_solve(
        k,
        interval,
        SolverOperation::Intersect,
        point,
        tol,
        SolutionRequested::All,
        &opts,
    )?;
    Ok(sols
        .as_slice()
        .iter()
        .map(|s| {
            let mut r: Solution<O> = Solution::new();
            r.solution_type = s.solution_type;
            r.num_variables = s.num_variables;
            r.start = s.start;
            r.end = s.end;
            r.num_objects = s.num_objects;
            r.nodes = s.nodes;
            r
        })
        .collect())
}

/// The handle of an ellipse in its own global solve: a curve with the given natural
/// interval (the solver's duplicate test reads it).
#[derive(Debug, Clone, Copy, PartialEq)]
struct ParamHandle(Extent1d);

impl SolutionObject for ParamHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.0)
    }
}

/// `SmCurve::GlobalPointSolve(Interval, SM_SO_INTERSECT, Point, dTol, NULL, NULL,
/// SM_SR_ALL, rSolutions)` of the line `line`: for `SM_SO_INTERSECT` the solve
/// returns the line's `DropPointFast` (which never fails for that operation; its
/// solutions name no object here).
fn line_global_point_solve<O: Copy>(
    line: &Line,
    interval: &Extent1d,
    point: Point3,
    tol: f64,
) -> Result<Vec<Solution<O>>> {
    line.drop_point_fast(interval, SolverOperation::Intersect, point, tol, None, None)
}

/// `SmCurve::LocalCurveSolve(Interval, Other, OtherInterval, SM_SO_MINIMIZE, dTol,
/// &dDist, NULL, dGuess0, dGuess1, bFoundAnswer, sSol)` of `curve` with the ellipse
/// `other`: whether an answer was found and the solution.
fn local_curve_solve_ellipse<O: Copy>(
    k: &Kernel,
    curve: &Ellipse,
    interval: &Extent1d,
    other: &Ellipse,
    other_interval: &Extent1d,
    tol: f64,
    target_distance: f64,
    guesses: [f64; 2],
) -> Result<(bool, Solution<O>)> {
    // (the ellipses evaluate through their B-spline base)
    local_curve_solve(
        k,
        &curve.base,
        interval,
        &other.base,
        other_interval,
        SolverOperation::Minimize,
        tol,
        Some(target_distance),
        None,
        guesses,
        [None, None],
    )
}

/// [`local_curve_solve_ellipse`] with the line `other`.
fn local_curve_solve_line<O: Copy>(
    k: &Kernel,
    curve: &Ellipse,
    interval: &Extent1d,
    other: &Line,
    other_interval: &Extent1d,
    tol: f64,
    target_distance: f64,
    guesses: [f64; 2],
) -> Result<(bool, Solution<O>)> {
    // (the line evaluates through the curve dispatch, as its virtual Evaluate)
    let other = curve_base::Curve::from(other.clone_exact_bounded());
    local_curve_solve(
        k,
        &curve.base,
        interval,
        &other,
        other_interval,
        SolverOperation::Minimize,
        tol,
        Some(target_distance),
        None,
        guesses,
        [None, None],
    )
}

/// `SmCurve::GlobalCoincidenceChecker(Interval, Other, OtherInterval, dTol,
/// bNeedsMoreWork, rSolutions, FALSE)` of `curve` with `other`
/// ([`curve_base::Curve::global_coincidence_checker`] on copies of the ellipses as
/// curve kinds); the solutions name `objects` (`[this, other]`).
fn global_coincidence_checker<O: Copy>(
    k: &Kernel,
    curve: &Ellipse,
    interval: &Extent1d,
    other: &Ellipse,
    other_interval: &Extent1d,
    tol: f64,
    objects: [Option<O>; 2],
) -> Result<(bool, Vec<Solution<O>>)> {
    let a = curve_base::Curve::from(curve.clone_exact_bounded());
    let b = curve_base::Curve::from(other.clone_exact_bounded());
    let handles = [
        Some(IndexHandle(0, curve.base.natural_interval())),
        Some(IndexHandle(1, other.base.natural_interval())),
    ];
    let r = a.global_coincidence_checker(k, interval, &b, other_interval, tol, false, handles)?;
    let name =
        |h: Option<IndexHandle>| h.and_then(|IndexHandle(i, _)| objects.get(i).copied().flatten());
    let sols = r
        .solutions
        .iter()
        .map(|s| {
            let mut out: Solution<O> = Solution::new();
            out.solution_type = s.solution_type;
            out.num_variables = s.num_variables;
            out.start = s.start;
            out.end = s.end;
            out.num_objects = s.num_objects;
            for (d, h) in out.objects.iter_mut().zip(s.objects) {
                *d = name(h);
            }
            out.nodes = s.nodes;
            out
        })
        .collect();
    Ok((r.additional_work_needed, sols))
}

/// A curve of a two-curve solve: its index (`0` this, `1` the other) and natural
/// interval (the solvers' duplicate tests read it).
#[derive(Debug, Clone, Copy, PartialEq)]
struct IndexHandle(usize, Extent1d);

impl SolutionObject for IndexHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.1)
    }
}

// ---- the polar conversion table -------------------------------------------------------

/// The table converting between the polar (STEP) angles of a circular degree 2
/// B-spline and its NURB parameters (`SmPolarConversion`): matching lists of the
/// natural knots and their angles in degrees, and per span whether the conversion is
/// exact (constant span weights).
///
/// Conversion within a span uses (CAGD, Hoschek/Lasser, p. 157)
/// `cos(angle) = ((1-t)^2 + 2t(1-t)cos(theta) + t^2 cos(2 theta)) / ((1-t)^2 +
/// 2t(1-t)cos(theta) + t^2)` with `theta` half the span angle.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PolarConversion {
    /// `m_bPolarConversionPossible`: the tables are set up.
    pub(crate) possible: bool,
    /// `m_vNaturalKnots`.
    pub(crate) natural_knots: Vec<f64>,
    /// `m_vAngles`: the angle (degrees) of every natural knot.
    pub(crate) angles: Vec<f64>,
    /// `m_vExactConversion`: per span, `TRUE` when the span weights are constant.
    pub(crate) exact_conversion: Vec<bool>,
    /// `m_cpCurve != NULL` (the curve is always the owning ellipse, borrowed).
    pub(crate) has_curve: bool,
}

impl PolarConversion {
    /// `SmPolarConversion_TYPE` (`CONT_BASE_TYPE + 84`).
    pub const TYPE: i64 = POLAR_CONVERSION_TYPE;

    /// An empty table without curve; conversion not possible (`SmPolarConversion()`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            possible: false,
            natural_knots: Vec::new(),
            angles: Vec::new(),
            exact_conversion: Vec::new(),
            has_curve: false,
        }
    }

    /// Whether the tables are set up (`IsPolarConversionPossible`).
    #[must_use]
    pub const fn is_polar_conversion_possible(&self) -> bool {
        self.possible
    }

    /// Sets the "tables are set up" flag (`SetPolarConversionPossible`).
    pub fn set_polar_conversion_possible(&mut self, possible: bool) {
        self.possible = possible;
    }

    /// `SetContext`: only a non-borrowed curve takes the context; the curve here is
    /// always borrowed and contexts are not modelled, so nothing changes.
    pub fn set_context(&mut self) {}

    /// `"SmPolarConversion"` (`GetClassString`).
    #[must_use]
    pub const fn class_string(&self) -> &'static str {
        "SmPolarConversion"
    }

    /// `SmPolarConversion_TYPE` (`GetClassType`).
    #[must_use]
    pub const fn class_type(&self) -> i64 {
        Self::TYPE
    }

    /// The natural knots (`m_vNaturalKnots`).
    #[must_use]
    pub fn natural_knots(&self) -> &[f64] {
        &self.natural_knots
    }

    /// The angle in degrees of every natural knot (`m_vAngles`).
    #[must_use]
    pub fn angles(&self) -> &[f64] {
        &self.angles
    }

    /// Per span, whether the conversion is exact (`m_vExactConversion`).
    #[must_use]
    pub fn exact_conversion(&self) -> &[bool] {
        &self.exact_conversion
    }

    /// Whether the table has been attached to a curve (`m_cpCurve != NULL`).
    #[must_use]
    pub const fn has_curve(&self) -> bool {
        self.has_curve
    }

    /// `operator==`: same flag and table sizes, knots and angles equal within
    /// `SM_EFF_ZERO` (the exactness flags are only counted, as upstream).
    #[must_use]
    pub fn approx_eq(&self, other: &Self) -> bool {
        // low work
        if core::ptr::eq(self, other) {
            return true;
        }

        // check equivalence of these objects (bHasCurve is FALSE: the curve is borrowed)
        let mut rtn = self.possible == other.possible
            && self.natural_knots.len() == other.natural_knots.len()
            && self.angles.len() == other.angles.len()
            && self.exact_conversion.len() == other.exact_conversion.len();

        // check real array values
        if rtn {
            for (a, b) in self.natural_knots.iter().zip(&other.natural_knots) {
                if !rtn {
                    break;
                }
                rtn &= is_zero(a - b);
            }
            for (a, b) in self.angles.iter().zip(&other.angles) {
                if !rtn {
                    break;
                }
                rtn &= is_zero(a - b);
            }
        }
        rtn
    }

    /// The NURB parameter of the angle `angle_deg` in the span from
    /// `start_nurb`/`start_angle_deg` to `end_nurb`/`end_angle_deg` whose first and last
    /// weights are `end_weights` (`AngleParamToNurbParam`): the root `s` in `[0, 1]` of
    /// the span's quadratic, taken to the span's own weights and scaled to the span.
    /// Angles within `SM_EFF_ZERO_DEG` of an end give that end.
    ///
    /// The quadratic is that of a span in standard form, its end weights equal
    /// (Hoschek/Lasser; see [`PolarConversion`]). Not upstream, which uses `s` for every
    /// span: an arc split off a longer arc away from its middle has end weights
    /// `w0 != w2`. The rational quadratic `(B0 w0 P0 + B1 w1 P1 + B2 w2 P2) / (B0 w0 + B1
    /// w1 + B2 w2)`, `B = ((1 - u)^2, 2 u (1 - u), u^2)`, is unchanged as a point set
    /// under `u = l s / ((1 - s) + l s)`, `l > 0`: then `1 - u = (1 - s) / ((1 - s) + l
    /// s)`, so `B(u)` is `((1 - s)^2, 2 l s (1 - s), l^2 s^2)` over the common factor
    /// `((1 - s) + l s)^2`, which cancels, and in `s` the weights are `(w0, l w1, l^2
    /// w2)`. With `l = sqrt(w0 / w2)` the end weights are equal: the span in `s` is in
    /// standard form. Equal end weights give `l = 1` and `u = s`.
    ///
    /// On short spans (`|theta| < 0.1` rad, `< ~11.5` deg) or angles close to the span
    /// start (`|angle - start| < 0.01` rad, `< ~0.57` deg) on any valid arc span
    /// (`|theta| < pi / 2`), the quadratic's `1 - cos(theta)` and `cos(a) - 1` terms suffer
    /// catastrophic cancellation (on a `0.0018` deg seam span of a large sphere, losing ~10
    /// digits and leaving point inversion off beyond Ellipse test 1's tolerance). In that
    /// regime the equivalent half-angle identity `tan(a / 2) = s sin(theta) / ((1 - s) + s
    /// cos(theta))` rearranges to `s / (1 - s) = sin(a / 2) / sin(theta - a / 2)` and
    /// combines with the end-weight reparameterization into
    /// `u = l sin(a / 2) / (sin(theta - a / 2) + l sin(a / 2))`, written directly from
    /// `(angle - start) / 2` and `(end - angle) / 2` with no cancellation. Outside that
    /// regime the quadratic keeps at least ~14 digits of angular accuracy (distance error
    /// `< 2e-14 * R`, well inside `EFF_ZERO * (1 + R)`) and preserves existing rounding.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the angle is outside the span, the quadratic has no real root in
    /// `[0, 1]`, or the half-angle ratio does not land in `[0, 1]`; `InvalidInput` when an
    /// end weight is not positive and finite (not an arc).
    pub fn angle_param_to_nurb_param(
        start_nurb: f64,
        end_nurb: f64,
        start_angle_deg: f64,
        end_angle_deg: f64,
        angle_deg: f64,
        end_weights: (f64, f64),
    ) -> Result<f64> {
        // locals
        let theta = (end_angle_deg - start_angle_deg) / 2.0 * PI / 180.0;
        let angle_tol = EFF_ZERO_DEG;

        // watch out for periodicity
        let ivl = Extent1d::from_min_max(
            min2(start_angle_deg, end_angle_deg),
            max2(start_angle_deg, end_angle_deg),
        );
        let inside = ivl.contains_value(angle_deg, 0.0); // Note, don't check 'periodic'. [B90]
        let unclamped = angle_deg;
        let angle_deg = ivl.clamp_value(angle_deg);

        if !inside {
            return Err(SolidError::curve(
                OP_ANGLE,
                CurveFailure::AngleOutsideArc {
                    angle_deg: unclamped,
                    start_deg: start_angle_deg,
                    end_deg: end_angle_deg,
                },
            ));
        }

        // take the standard form's T to the span's own weights (see above)
        let (w0, w2) = end_weights;
        let lambda = (w0 / w2).sqrt();
        if !(w0 > 0.0 && w2 > 0.0 && lambda.is_normal()) {
            return Err(SolidError::invalid_input(
                OP_ANGLE,
                "the span's end weights are not positive and finite",
            ));
        }

        // quick convert end parameters
        if (angle_deg - start_angle_deg).abs() < angle_tol {
            return Ok(start_nurb);
        } else if (angle_deg - end_angle_deg).abs() < angle_tol {
            return Ok(end_nurb);
        }

        // Convert to radians relative to the start of the span.
        let angle_rad = (angle_deg - start_angle_deg) * PI / 180.0;

        // Where `1 - cos(theta)` or `cos(angle_rad) - 1` would cancel in the quadratic
        // (short spans or angles near `start_angle_deg` on a valid `< 180` deg span), use
        // the exact cancellation-free half-angle form.
        if theta.abs() < HALF_PI && (theta.abs() < 0.1 || angle_rad.abs() < 1e-2) {
            let half_deg_to_rad = 0.5 * PI / 180.0;
            let s_start = det::sin((angle_deg - start_angle_deg) * half_deg_to_rad);
            let s_end = det::sin((end_angle_deg - angle_deg) * half_deg_to_rad);
            let num = lambda * s_start;
            let denom = s_end + num;
            let t = num / denom;
            if !denom.is_finite() || denom == 0.0 || !(0.0..=1.0).contains(&t) {
                return Err(SolidError::curve(
                    OP_ANGLE,
                    CurveFailure::AngleHasNoNurbParameter { angle_deg },
                ));
            }
            return Ok((end_nurb - start_nurb) * t + start_nurb);
        }

        let cos_angle = det::cos(angle_rad);
        let cos_theta = det::cos(theta);
        let a = 2.0 * cos_angle * (1.0 - cos_theta) - 1.0 + 2.0 * cos_theta - det::cos(2.0 * theta);
        let b = 2.0 * cos_angle * (-1.0 + cos_theta) + 2.0 - 2.0 * cos_theta;
        let c = cos_angle - 1.0;

        let mut d = b * b - 4.0 * a * c;
        if d < 0.0 {
            return Err(SolidError::curve(
                OP_ANGLE,
                CurveFailure::AngleHasNoNurbParameter { angle_deg },
            ));
        }

        d = d.sqrt();
        let mut t = (-b + d) / (2.0 * a);
        if !(0.0..=1.0).contains(&t) {
            t = (-b - d) / (2.0 * a);
            if !(0.0..=1.0).contains(&t) {
                return Err(SolidError::curve(
                    OP_ANGLE,
                    CurveFailure::AngleHasNoNurbParameter { angle_deg },
                ));
            }
        }

        let t = lambda * t / ((1.0 - t) + lambda * t);
        Ok((end_nurb - start_nurb) * t + start_nurb)
    }

    /// The NURB parameter of the polar (STEP) angle `polar_param_deg` of `curve` (the
    /// ellipse owning this table) and whether the conversion is exact
    /// (`ConvertToNURBSParameter`). The first guess maps the STEP interval linearly
    /// onto the knot range; with the tables set up, the angle (clamped to their range)
    /// is converted in its span. The guess is kept when its point is within
    /// `SM_EFF_ZERO` of the STEP point, otherwise refined by point inversion. The zone
    /// tolerance is not used.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a table without curve or knots (upstream dereferences
    /// them); the errors of [`Self::angle_param_to_nurb_param`] and of the
    /// evaluations and of the point inversion (`SmCurve::LocalPropertyAnalysis`).
    pub fn convert_to_nurbs_parameter(
        &self,
        k: &Kernel,
        curve: &Ellipse,
        polar_param_deg: f64,
        zone_tol: f64,
    ) -> Result<(f64, bool)> {
        let mut written = None;
        self.convert_to_nurbs_parameter_into(k, curve, polar_param_deg, zone_tol, &mut written)
    }

    /// [`Self::convert_to_nurbs_parameter`] for a caller that ignores its status: the
    /// parameter, or after a failure the value upstream had already written to
    /// `rdNurbsParameter` (the polar table's guess; `None` when nothing was written,
    /// an uninitialised value upstream).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] only.
    pub fn convert_to_nurbs_parameter_or_written(
        &self,
        k: &Kernel,
        curve: &Ellipse,
        polar_param_deg: f64,
        zone_tol: f64,
    ) -> Result<Option<f64>> {
        let mut written = None;
        let result =
            self.convert_to_nurbs_parameter_into(k, curve, polar_param_deg, zone_tol, &mut written);
        charge_query(k, Some(0), OP_TO_NURBS)?;
        match result {
            Ok((t, _)) => Ok(Some(t)),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(written),
        }
    }

    /// The body of [`Self::convert_to_nurbs_parameter`]; `written` follows upstream's
    /// writes to the out-parameter `rdNurbsParameter`.
    fn convert_to_nurbs_parameter_into(
        &self,
        k: &Kernel,
        curve: &Ellipse,
        polar_param_deg: f64,
        _zone_tol: f64,
        written: &mut Option<f64>,
    ) -> Result<(f64, bool)> {
        charge_query(k, Some(64), OP_TO_NURBS)?;
        if !self.has_curve {
            return Err(SolidError::InvalidInput {
                operation: OP_TO_NURBS,
                reason: "polar converter has no curve",
            });
        }

        // init output (rbExactConversion = FALSE; every successful path below ends
        // with an exact conversion)
        let mut polar_deg = polar_param_deg;

        // locals
        let step_ivl = curve.step_interval();
        let inside_out = curve.inside_out();
        let angle_tol = EFF_ZERO_DEG;
        let first_knot = table(&self.natural_knots, 0, OP_TO_NURBS)?;
        let last_knot = table(
            &self.natural_knots,
            self.natural_knots.len().saturating_sub(1),
            OP_TO_NURBS,
        )?;

        // when bInsideOut the NurbDomain is opposite to the StepDomain
        let mut nurbs_guess = if inside_out {
            last_knot
                + (polar_deg - step_ivl.min()) / (step_ivl.max() - step_ivl.min())
                    * (first_knot - last_knot)
        } else {
            first_knot
                + (polar_deg - step_ivl.min()) / (step_ivl.max() - step_ivl.min())
                    * (last_knot - first_knot)
        };

        // when exact conversions tables are initialized - get a translation or a better
        // guess (rdNurbsParameter and the exactness found here are overwritten below)
        if self.possible {
            let first_angle = table(&self.angles, 0, OP_TO_NURBS)?;
            let last_angle = table(
                &self.angles,
                self.angles.len().saturating_sub(1),
                OP_TO_NURBS,
            )?;
            let mut angle_range = Extent1d::from_value(first_angle);
            angle_range.add_value(last_angle);
            let inside = angle_range.contains_value(polar_deg, angle_tol);
            if !inside {
                // Note, don't clamp 'periodic'. [B90]
                polar_deg = angle_range.clamp_value(polar_deg);
            }

            // check first angle boundary
            if are_same_to_tol(polar_deg, first_angle, angle_tol) {
                nurbs_guess = first_knot;
                *written = Some(nurbs_guess);
            } else {
                // for every arc interval
                for ii in 1..self.angles.len() {
                    charge_query(k, Some(1), OP_TO_NURBS)?;
                    let angle = table(&self.angles, ii, OP_TO_NURBS)?;

                    // check interval other bound
                    if are_same_to_tol(polar_deg, angle, angle_tol) {
                        nurbs_guess = table(&self.natural_knots, ii, OP_TO_NURBS)?;
                        *written = Some(nurbs_guess);
                        break;
                    }

                    // check interval interior
                    if (!inside_out && polar_deg <= angle) || (inside_out && polar_deg >= angle) {
                        // Try cheap exact conversion when possible (the span's control
                        // points are 2 ii - 2 to 2 ii, the knots inside being double)
                        charge_query(k, Some(32), OP_TO_NURBS)?;
                        nurbs_guess = Self::angle_param_to_nurb_param(
                            table(&self.natural_knots, ii - 1, OP_TO_NURBS)?,
                            table(&self.natural_knots, ii, OP_TO_NURBS)?,
                            table(&self.angles, ii - 1, OP_TO_NURBS)?,
                            angle,
                            polar_deg,
                            (span_weight(curve, ii * 2 - 2)?, span_weight(curve, ii * 2)?),
                        )?;
                        *written = Some(nurbs_guess);
                        break;
                    }
                }
            }
        }

        // for tolerance purposes - always refine the current guess with a NewtonRaphson
        // solution: get Target 3DPoint and see if current guess is good enough
        charge_query(k, Some(48 + 16), OP_TO_NURBS)?;
        let step_pnt = curve.step_point(polar_deg);
        curve.base.charge_query_point(k, OP_TO_NURBS)?;
        let nurb_pnt = curve.base.evaluate_point(nurbs_guess)?;
        let dist = (nurb_pnt - step_pnt).length();

        let nurbs_param = if dist < EFF_ZERO * (1.0 + nurb_pnt.max_dimension()) {
            // current guess is good enough
            nurbs_guess
        } else {
            // Find closest point on Curve to GuessPoint
            let (found, param) = local_point_inversion(
                k,
                curve,
                &curve.base.natural_interval(),
                nurbs_guess,
                step_pnt,
            )?;
            if !found && !step_ivl.contains_value(polar_deg, angle_tol) {
                // the caller's angle off the arc (the tables, which clamp it, are not set
                // up): its point is on the full ellipse, not on the bounded NURB
                return Err(SolidError::curve(
                    OP_TO_NURBS,
                    CurveFailure::AngleOutsideArc {
                        angle_deg: polar_deg,
                        start_deg: step_ivl.min(),
                        end_deg: step_ivl.max(),
                    },
                ));
            }
            if !found {
                return Err(SolidError::curve(
                    OP_TO_NURBS,
                    CurveFailure::Defect {
                        why: "the point inversion found no NURB parameter for a point the \
                              ellipse's own analytic form puts on it, started from the \
                              conversion's guess within the same curve",
                    },
                ));
            }
            // (not upstream, #32811) The inversion asks for more digits than it can get. Along an
            // ellipse of a large radius the curve and the analytic form lie a rounding of the
            // radius apart, more than the test above allows, and the inversion can stop short of the
            // foot or farther off than the guess was. Where its point is farther off than
            // `Ellipse::assert_valid` lets it be (its test 1), the nearest is taken of it, the guess
            // and one plain Newton step from the nearer of the two.
            let read = |t: f64| -> Result<(f64, [Vec3; 2])> {
                curve.base.charge_query_native(k, 1, false, OP_TO_NURBS)?;
                let mut at = [Vec3::ZERO; 2];
                curve.base.evaluate_into(t, true, false, &mut at)?;
                let [p, along] = at;
                Ok(((p - step_pnt).length(), [p - step_pnt, along]))
            };
            let (refined, _) = read(param)?;
            let allowed = EFF_ZERO * 100.0 * (1.0 + nurb_pnt.max_dimension());
            if refined < allowed {
                param
            } else {
                let mut near = if refined <= dist {
                    (refined, param)
                } else {
                    (dist, nurbs_guess)
                };
                let (_, [way, along]) = read(near.1)?;
                let stepped = near.1 - way.dot(along) / along.dot(along);
                if stepped.is_finite() {
                    let stepped = curve.base.natural_interval().clamp_value(stepped);
                    let (left, _) = read(stepped)?;
                    if left < near.0 {
                        near = (left, stepped);
                    }
                }
                near.1
            }
        };
        charge_query(k, Some(0), OP_TO_NURBS)?;
        *written = Some(nurbs_param);
        Ok((nurbs_param, true))
    }
}

// ---- the ellipse ----------------------------------------------------------------------

/// The optional inputs of [`Ellipse::new`] (the defaulted constructor arguments).
#[derive(Debug, Clone, Copy)]
pub struct EllipseOptions<'a> {
    /// Image-space dimension, 2 or 3 (default `3`).
    pub dim: u64,
    /// A B-spline whose NURB is copied instead of making one (`pOptNurb`): its ends
    /// are the ellipse's ends, it lies in the ellipse plane. It is kept only when its
    /// polar conversion can be set up.
    pub nurb: Option<&'a BSplineCurve>,
    /// `TRUE`: the NURB tangent is the negated STEP tangent (sphere and torus
    /// generating curves).
    pub inside_out: bool,
}

impl Default for EllipseOptions<'_> {
    fn default() -> Self {
        Self {
            dim: 3,
            nurb: None,
            inside_out: false,
        }
    }
}

/// The canonical data of an ellipse ([`Ellipse::canonical`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EllipseCanonical {
    /// Center, unit X axis (to the 0 degree point) and unit Y axis (to the 90 degree
    /// point).
    pub position: Axis2Placement,
    /// Radius at the 0 degree point.
    pub radius_x: f64,
    /// Radius at the 90 degree point.
    pub radius_y: f64,
    /// The STEP (angular) domain in degrees.
    pub domain: Extent1d,
    /// Whether the NURB and STEP parameterisations run in opposite directions.
    pub inside_out: bool,
}

/// Result of [`Ellipse::transform_point_to_start_plane`].
#[derive(Debug, Clone, PartialEq)]
pub struct EllipseStartPlanePoint {
    /// The point rotated about the ellipse's Z axis onto its X/Z half plane.
    pub point: Point3,
    /// `rlNumAngles`: `0` for a point on the Z axis, `1` off the seam, `2` on the seam
    /// of a closed ellipse.
    pub num_angles: usize,
    /// The angle(s) in degrees rotating the plane point back to the point (as
    /// `smgu_TransformPointToStartPlane` wrote them; two for a point on the axis).
    pub angles_deg: Vec<f64>,
    /// The angle is inside the STEP domain.
    pub inside: bool,
}

/// Result of [`Ellipse::intersect_with_ellipse`] and [`Ellipse::intersect_with_line`].
#[derive(Debug, Clone, PartialEq)]
pub struct EllipseIntersection<O> {
    /// Intersections found (`start.parameters`: `[this param, other param]`, both NURB
    /// parameters).
    pub solutions: Vec<Solution<O>>,
    /// Whether the general curve/curve intersector must be called.
    pub needs_more_intersections: bool,
}

/// An ellipse or circle (`SmEllipse`): `E(s) = O + rx cos(s) X + ry sin(s) Y` for the
/// angle `s` (degrees) in the STEP domain (`-360 <= min <= max <= 360`, at most 360
/// long), plus its rational quadratic B-spline and the polar conversion table between
/// the two parameterisations. `inside_out` ellipses (sphere and torus generating
/// curves) run their NURB opposite to the STEP domain.
#[derive(Debug, Clone)]
pub struct Ellipse {
    /// The `SmBSplineCurve` base object.
    pub base: BSplineCurve,
    /// `m_vPosition`: origin, X axis and Y axis.
    pub position: Axis2Placement,
    /// `m_vAnalDomain`: the angular domain in degrees.
    pub anal_domain: Extent1d,
    /// `m_dRadiusAtXAxis`.
    pub radius_x: f64,
    /// `m_dRadiusAtYAxis`.
    pub radius_y: f64,
    /// `m_vPolarConverter`.
    pub(crate) polar: PolarConversion,
    /// `m_bInsideOut`.
    pub(crate) inside_out: bool,
    /// The object is an `SmCircle` (the derived class; unit `curve.ellipse_p1`).
    pub(crate) circle: bool,
}

impl Ellipse {
    /// Not upstream: the same ellipse by definition, exactly (IEEE `==`; a NaN
    /// refuses): the same B-spline part ([`BSplineCurve::same_definition`]), and
    /// placement, domain, radii, polar conversion table, `inside_out` and the circle
    /// marker equal.
    #[must_use]
    pub fn same_definition(&self, other: &Self) -> bool {
        self.base.same_definition(&other.base)
            && self.position == other.position
            && self.anal_domain == other.anal_domain
            && self.radius_x == other.radius_x
            && self.radius_y == other.radius_y
            && self.polar == other.polar
            && self.inside_out == other.inside_out
            && self.circle == other.circle
    }

    /// Exact evaluation copy without the B-spline copy constructor's knot fix-up.
    pub(crate) fn clone_exact_bounded(&self) -> Self {
        Self {
            base: self.base.clone_exact(),
            position: self.position,
            anal_domain: self.anal_domain,
            radius_x: self.radius_x,
            radius_y: self.radius_y,
            polar: self.polar.clone(),
            inside_out: self.inside_out,
            circle: self.circle,
        }
    }

    /// `SmEllipse_TYPE` (`CURV_BASE_TYPE + 22`).
    pub const TYPE: i64 = ELLIPSE_TYPE;

    // ---- construction -----------------------------------------------------------------

    /// The empty ellipse of dimension `dim` that `ReadFromDB` fills (`SmEllipse(lDim,
    /// cpContext)`): no NURB, the identity placement, the "inside out" domain, zero
    /// radii, an empty polar table; `m_bInsideOut`, uninitialised upstream, is
    /// `false`.
    #[must_use]
    pub const fn empty(dim: u64) -> Self {
        Self {
            base: BSplineCurve::new(dim),
            position: Axis2Placement::IDENTITY,
            anal_domain: Extent1d::new(),
            radius_x: 0.0,
            radius_y: 0.0,
            polar: PolarConversion::new(),
            inside_out: false,
            circle: false,
        }
    }

    /// The ellipse centred at `center` with radius `radius_x` along `x_axis` and
    /// `radius_y` along `y_axis` (axes made orthonormal by `SetCanonical`, status
    /// ignored) over the angular domain `domain` (degrees) (constructor, co-ported
    /// from unit `curve.ellipse_p1`). The NURB is copied from `opts.nurb` when its
    /// polar conversion can be set up, else made by [`Self::make_nurb`] (status
    /// ignored: a failure leaves no NURB); the form is `SM_CF_ELLIPTIC_ARC`.
    ///
    /// # Errors
    ///
    /// None but [`SolidError::Unported`] (never produced for an ellipse without
    /// owner).
    pub fn new(
        k: &Kernel,
        center: Point3,
        x_axis: Vec3,
        y_axis: Vec3,
        domain: Extent1d,
        radius_x: f64,
        radius_y: f64,
        opts: &EllipseOptions<'_>,
    ) -> Result<Self> {
        let mut e = Self {
            base: BSplineCurve::new(opts.dim),
            position: Axis2Placement::new(center, x_axis, y_axis),
            anal_domain: domain,
            radius_x,
            radius_y,
            polar: PolarConversion::new(),
            inside_out: opts.inside_out,
            circle: false,
        };

        // make the associated NURB curve
        let mut call_make_nurb = true;
        if let Some(nurb) = opts.nurb {
            // copy and save the gw_CURVE
            let stat = e.set_from_gw_nurb(k, nurb.gw_nurb());
            charge_query(k, Some(0), OP_SET_UP)?;

            // If problems there, call MakeNurb().
            if stat.is_ok() && e.polar.is_polar_conversion_possible() {
                call_make_nurb = false;
            }
        }

        if call_make_nurb {
            ignore_status(e.make_nurb(k))?;
            charge_query(k, Some(0), OP_SET_UP)?;
        }

        // set form factor
        charge_query(k, Some(0), OP_SET_UP)?;
        e.base.form = BSplineCurveForm::EllipticArc;
        Ok(e)
    }

    /// `SmBSplineCurve::SetFromGwNurb` followed by the `SM_NO_POST_EDIT` notification,
    /// which rebuilds the polar converter (status ignored).
    pub(crate) fn set_from_gw_nurb(
        &mut self,
        k: &Kernel,
        gw_nurb: Option<&crate::nurbs::crv_basic::Curve>,
    ) -> Result<()> {
        charge_compact_source(k, gw_nurb, OP_SET_UP)?;
        self.base.set_from_gw_nurb(gw_nurb)?;
        self.notify_post_edit(k)
    }

    /// `Notify(SM_NO_POST_EDIT, ..)`: recompute the polar converter (status ignored).
    pub(crate) fn notify_post_edit(&mut self, k: &Kernel) -> Result<()> {
        let result = ignore_status(self.set_up_polar_conversion(k));
        charge_query(k, Some(0), OP_SET_UP)?;
        result
    }

    // ---- access -----------------------------------------------------------------------

    /// The `SmBSplineCurve` base object.
    #[must_use]
    pub const fn base(&self) -> &BSplineCurve {
        &self.base
    }

    /// Enables evaluation beyond the natural interval, without changing the NURB
    /// or STEP domain (inherited `SmBSplineCurve::SetOutOfBoundsEnabled`).
    pub fn set_out_of_bounds_enabled(&mut self, enabled: bool) {
        self.base.set_out_of_bounds_enabled(enabled);
    }

    /// The `SmBSplineCurve` base object, mutable (for the base-class edits).
    pub fn base_mut(&mut self) -> &mut BSplineCurve {
        &mut self.base
    }

    /// The polar conversion table (`m_vPolarConverter`).
    #[must_use]
    pub const fn polar_converter(&self) -> &PolarConversion {
        &self.polar
    }

    /// The STEP (angular) domain in degrees (`GetSTEPInterval`).
    #[must_use]
    pub const fn step_interval(&self) -> Extent1d {
        self.anal_domain
    }

    /// Replaces the STEP domain without touching the NURB (`SetSTEPInterval`; can
    /// make the curve inconsistent, meant for very temporary changes).
    pub fn set_step_interval(&mut self, domain: Extent1d) {
        self.anal_domain = domain;
    }

    /// Always `2` (`GetDegree`).
    #[must_use]
    pub const fn degree(&self) -> usize {
        2
    }

    /// The start of the STEP domain in degrees (`GetStartAngleDeg`).
    #[must_use]
    pub const fn start_angle_deg(&self) -> f64 {
        self.anal_domain.min()
    }

    /// The end of the STEP domain in degrees (`GetEndAngleDeg`).
    #[must_use]
    pub const fn end_angle_deg(&self) -> f64 {
        self.anal_domain.max()
    }

    /// The placement: center, X axis and Y axis (`GetPosition`).
    #[must_use]
    pub const fn position(&self) -> &Axis2Placement {
        &self.position
    }

    /// The radius at the 0 degree point (`GetXRadius`).
    #[must_use]
    pub const fn x_radius(&self) -> f64 {
        self.radius_x
    }

    /// The radius at the 90 degree point (`GetYRadius`).
    #[must_use]
    pub const fn y_radius(&self) -> f64 {
        self.radius_y
    }

    /// Whether the NURB runs opposite to the STEP domain (`GetInsideOut`).
    #[must_use]
    pub const fn inside_out(&self) -> bool {
        self.inside_out
    }

    /// Always `true` (`IsAnalytic`).
    #[must_use]
    pub const fn is_analytic(&self) -> bool {
        true
    }

    /// Always [`SurfParamType::Neither`]: an ellipse is never a domain boundary
    /// (`IsDomainBoundary`).
    #[must_use]
    pub const fn is_domain_boundary(&self) -> SurfParamType {
        SurfParamType::Neither
    }

    /// `SmEllipse_TYPE`, or `SmCircle_TYPE` for a circle (`GetType`).
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        if self.circle {
            CIRCLE_TYPE
        } else {
            Self::TYPE
        }
    }

    /// `SmEllipse_TYPE` (`GetClassType`).
    #[must_use]
    pub const fn class_type() -> i64 {
        Self::TYPE
    }

    /// `"SmEllipse_TYPE"`, or `"SmCircle_TYPE"` for a circle (`GetTypeString`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        if self.circle {
            "SmCircle_TYPE"
        } else {
            "SmEllipse_TYPE"
        }
    }

    /// `"SmEllipse"`, or `"SmCircle"` for a circle (`GetClassString`).
    #[must_use]
    pub const fn class_string(&self) -> &'static str {
        if self.circle {
            "SmCircle"
        } else {
            "SmEllipse"
        }
    }

    /// True for `SmEllipse_TYPE` and the types of its bases (`IsKindOf`).
    #[must_use]
    pub const fn is_kind_of(t: i64) -> bool {
        t == Self::TYPE || t == BSplineCurve::TYPE || curve_base::is_kind_of(t)
    }

    /// The canonical data: placement, radii, STEP domain and inside-out flag
    /// (`GetCanonical`).
    #[must_use]
    pub const fn canonical(&self) -> EllipseCanonical {
        EllipseCanonical {
            position: self.position,
            radius_x: self.radius_x,
            radius_y: self.radius_y,
            domain: self.anal_domain,
            inside_out: self.inside_out,
        }
    }

    /// The largest analytic domain (`GetMaxAnalyticDomain`): the domain when it spans
    /// 360 degrees, `[0, 360]` when it starts at or after 0, `[-360, 0]` when it ends at
    /// or before 0, else `[min, min + 360]`.
    #[must_use]
    pub fn max_analytic_domain(&self) -> Extent1d {
        let ivl = self.anal_domain;

        if ivl.length() > 360.0 - EFF_ZERO {
            return ivl;
        }

        if ivl.min() > 0.0 - EFF_ZERO {
            return Extent1d::from_min_max(0.0, 360.0);
        }

        if ivl.max() < 0.0 + EFF_ZERO {
            return Extent1d::from_min_max(-360.0, 0.0);
        }

        let min = ivl.min();
        Extent1d::from_min_max(min, min + 360.0)
    }

    /// True when the radii agree within the scaled zero (`IsCircle`).
    #[must_use]
    pub fn is_circle(&self) -> bool {
        let scaled_zero = EFF_ZERO * (1.0 + max2(self.x_radius().abs(), self.y_radius().abs()));

        // TRUE when radii are equal
        (self.x_radius() - self.y_radius()).abs() < scaled_zero
    }

    /// Not upstream: where this ellipse and `other` are circles in one plane (normals parallel
    /// within the angle of the circles' own intersection, the second centre on the first plane
    /// within `tol`) that the contact rule takes for touching, their touching point
    /// ([`circle_coplanar_circle_intersect_in_contact`] with the near-miss band `tol` and the
    /// contact tolerance `contact`); `None` for any other pair.
    ///
    /// # Errors
    ///
    /// Those of the circles' intersection.
    pub fn touch_of_circles(&self, other: &Self, tol: f64, contact: f64) -> Result<Option<Point3>> {
        if !self.is_circle() || !other.is_circle() {
            return Ok(None);
        }
        let (c1, n1, r1) = (
            self.position.origin(),
            self.position.z_axis(),
            self.x_radius(),
        );
        let (c2, n2) = (other.position.origin(), other.position.z_axis());
        if n1.cross(n2).length() > EFF_ZERO_SQRT || (c2 - c1).dot(n1).abs() > tol {
            return Ok(None);
        }
        Ok(
            match circle_coplanar_circle_intersect_in_contact(
                n1,
                c1,
                r1,
                c2,
                other.x_radius(),
                tol,
                contact,
            )? {
                CircleCircle::Tangent(touch) => Some(touch),
                _ => None,
            },
        )
    }

    /// True when the larger radius is below half of `tol` or the arc (larger radius
    /// times the swept angle) is shorter than `tol`, with `tol` at least `SM_EFF_ZERO`
    /// (`IsDegenerate`; the interval argument is not used upstream).
    #[must_use]
    pub fn is_degenerate(&self, tol: f64) -> bool {
        let tol = max2(tol, EFF_ZERO);

        // characterize the arc radius and length
        let max_radius = max2(self.radius_x, self.radius_y);
        let arc_length = max_radius * self.anal_domain.length() * PI / 180.0;

        // check for small radius or short interval
        (max_radius < tol / 2.0) || (arc_length < tol)
    }

    /// Interval-aware degeneracy check for [`crate::curve::curve::Curve::is_degenerate`].
    ///
    /// - For `None` or the full natural interval, delegates to [`Self::is_degenerate`].
    /// - For a proper sub-interval `[u0, u1]` inside the underlying NURBS domain, extracts
    ///   the exact rational B-spline segment over `[u0, u1]` by knot insertion and proves
    ///   degeneracy from its control-polygon convex-hull enclosure: every control point must
    ///   have finite positive weight (guaranteeing convex-hull containment of the entire
    ///   sub-arc) and the Euclidean control-polygon bounding-box diagonal must be strictly
    ///   below `max(tol3d, SM_EFF_ZERO * (1 + max |coord|))`.
    /// - Returns `Ok(false)` conservatively when no valid NURB enclosure is available or the
    ///   interval is invalid or outside the curve's natural domain.
    ///
    /// # Errors
    ///
    /// Propagates cancellation or [`SolidError::Unported`] from the NURB operations.
    pub fn is_degenerate_on_interval(
        &self,
        tol3d: f64,
        interval: Option<&Extent1d>,
    ) -> Result<bool> {
        if self.is_degenerate(tol3d) {
            return Ok(true);
        }
        let Some(ivl) = interval else {
            return Ok(false);
        };
        if ivl.are_equal(&self.base.natural_interval(), 0.0) {
            return Ok(false);
        }
        let cur = match self.base.nurb_ref() {
            Err(e) if !e.is_unported_or_cancelled() => return Ok(false),
            r => r?,
        };
        let (u_min, u_max) = cur.param_bounds();
        let (u0, u1) = (ivl.min(), ivl.max());
        if !u0.is_finite() || !u1.is_finite() || u0 > u1 || u0 < u_min || u1 > u_max {
            return Ok(false);
        }
        if u0 == u1 {
            return Ok(true);
        }
        // Fast O(1) lower-bound reject without allocating a trimmed NURB: the chord between
        // the sub-arc's endpoints cannot exceed its diameter, so endpoints separated by at
        // least `tol_hi` prove the sub-arc is not degenerate.
        if let (Ok(p0), Ok(p1)) = (cur.eval(u0, Side::Left), cur.eval(u1, Side::Left)) {
            let scaled_zero = EFF_ZERO * (1.0 + max2(p0.max_dimension(), p1.max_dimension())) * 2.0;
            let tol_hi = max2(tol3d, scaled_zero);
            if p0.distance_squared(p1) >= tol_hi * tol_hi {
                return Ok(false);
            }
        }
        let seg = match cur.extract_seg(u0, u1) {
            Err(e) if !e.is_unported_or_cancelled() => return Ok(false),
            r => r?,
        };
        if seg.cpts().is_empty() {
            return Ok(false);
        }
        for cp in seg.cpts() {
            if cp.w != NOW && !(cp.w.is_finite() && cp.w > 0.0) {
                return Ok(false);
            }
            let p = cp.to_euclid();
            if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
                return Ok(false);
            }
        }
        let b = match seg.bbox() {
            Err(e) if !e.is_unported_or_cancelled() => return Ok(false),
            r => r?,
        };
        let bx = Extent3d::from_bounds(b.xl, b.yb, b.zn, b.xr, b.yt, b.zf);
        let scaled_zero = EFF_ZERO * (1.0 + bx.max_dimension());
        let tol = max2(tol3d, scaled_zero);
        let diag = b.diagonal();
        Ok(diag.is_finite() && diag < tol)
    }

    // ---- comparison -------------------------------------------------------------------

    /// `operator==`: equal B-spline bases, placements equal within the scaled zero,
    /// equal domains, radii equal within `SM_EFF_ZERO`, equal polar tables and the same
    /// inside-out flag.
    #[must_use]
    pub fn approx_eq(&self, other: &Self) -> bool {
        // low work
        if core::ptr::eq(self, other) {
            return true;
        }

        // first check the base
        if !self.base.approx_eq(&other.base) {
            return false;
        }

        // check equivalence of these objects
        self.position.approx_eq(&other.position)
            && self.anal_domain.are_same(&other.anal_domain)
            && is_zero(self.radius_x - other.radius_x)
            && is_zero(self.radius_y - other.radius_y)
            && self.polar.approx_eq(&other.polar)
            && self.inside_out == other.inside_out
    }

    // ---- polar conversion -------------------------------------------------------------

    /// Sets up the polar conversion table from the NURB (`m_vPolarConverter
    /// .SetUpPolarConversion(this, TRUE, ..)`), assuming the zero angle is the start
    /// of the curve. The table is attached and marked impossible; it stays so when the
    /// interior knots are not all double. Otherwise, for a domain shorter than 360
    /// degrees, the STEP domain is re-derived from the NURB end points (moved to the
    /// period overlapping the old domain most, ends within `1000 SM_EFF_ZERO` snapped
    /// back); then every natural knot gets its angle (ends mapped to the domain ends,
    /// others snapped to -360, 0 or 360 within `SM_EFF_ZERO_DEG`) and every span its
    /// exactness flag, and the STEP domain becomes the range of the first and last
    /// angles.
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB or when the end knots are not triple; the errors of the
    /// evaluations (the STEP domain may already be changed, as upstream).
    pub fn set_up_polar_conversion(&mut self, k: &Kernel) -> Result<()> {
        let mut pc = core::mem::take(&mut self.polar);
        let r = set_up_polar_conversion(&mut pc, self, k);
        self.polar = pc;
        r
    }

    /// The NURB parameter of the STEP angle `step_param` in degrees
    /// (`ConvertTFromSTEPToNURBS`: the polar converter's
    /// [`PolarConversion::convert_to_nurbs_parameter`]).
    ///
    /// # Errors
    ///
    /// As [`PolarConversion::convert_to_nurbs_parameter`].
    pub fn convert_t_from_step_to_nurbs(&self, k: &Kernel, step_param: f64) -> Result<f64> {
        Ok(self
            .polar
            .convert_to_nurbs_parameter(k, self, step_param, 0.0)?
            .0)
    }

    // ---- evaluation -------------------------------------------------------------------

    /// The point and derivatives `1..=num_derivs` (at most 3) at the STEP angle
    /// `step_param` (degrees), mapped into the domain periodically or else clamped to
    /// it; derivatives are per degree (`EvaluateSTEP`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for more than 3 derivatives.
    pub fn evaluate_step(&self, step_param: f64, num_derivs: usize) -> Result<Vec<Vec3>> {
        if num_derivs > 3 {
            return Err(SolidError::curve(
                OP_EVAL_STEP,
                CurveFailure::TooManyDerivatives {
                    asked: num_derivs,
                    most: 3,
                },
            ));
        }
        Ok(self.eval_step(step_param, num_derivs))
    }

    /// The point at the STEP angle `step_param` (degrees) (`EvaluateSTEPPoint`).
    ///
    /// # Errors
    ///
    /// None (the status of [`Self::evaluate_step`] with no derivatives).
    pub fn evaluate_step_point(&self, step_param: f64) -> Result<Point3> {
        Ok(self.step_point(step_param))
    }

    /// [`Self::evaluate_step`] without derivatives.
    pub(crate) fn step_point(&self, step_param: f64) -> Point3 {
        self.eval_step(step_param, 0)
            .first()
            .copied()
            .unwrap_or(Vec3::UNDEF)
    }

    /// The body of `EvaluateSTEP` for `num_derivs <= 3`.
    fn eval_step(&self, step_param: f64, num_derivs: usize) -> Vec<Vec3> {
        let mut t = step_param;
        let c = self.anal_domain.contains_periodic_value(t, 360.0, -1.0);
        t = c.periodic_value;
        if !c.contained {
            t = self.anal_domain.clamp_periodic_value(t, 360.0, -1.0);
        }

        // get input in radians
        let angle_rad = t * PI / 180.0;
        let cos_u = det::cos(angle_rad);
        let sin_u = det::sin(angle_rad);
        let o = self.position.origin();
        let x = self.position.x_axis();
        let y = self.position.y_axis();
        let rx = self.radius_x;
        let ry = self.radius_y;

        let mut out = Vec::with_capacity(num_derivs + 1);

        // eval position
        out.push(o + rx * cos_u * x + ry * sin_u * y);

        if num_derivs > 0 {
            let un_scaled = -rx * sin_u * x + ry * cos_u * y;
            out.push(un_scaled * PI / 180.0);
        }

        if num_derivs > 1 {
            let un_scaled = -rx * cos_u * x - ry * sin_u * y;
            out.push(un_scaled * PI / 180.0 * PI / 180.0);
        }

        if num_derivs > 2 {
            let un_scaled = rx * sin_u * x - ry * cos_u * y;
            out.push(un_scaled * PI / 180.0 * PI / 180.0 * PI / 180.0);
        }
        out
    }

    /// The ellipse angle in degrees of `point` (in the ellipse plane) and, when
    /// `classify`, its location (`STEPInversion`). The angle is that of the point's foot on
    /// the ellipse ([`foot_angle`], from upstream's `atan2(rx / ry * y, x)` of the point's
    /// local coordinates; not upstream, which returns that affine angle itself, off the foot
    /// along the curve by about `e (rx / ry) |sin t cos t|` for a point `e` off it), in
    /// `[0, 360)`, mapped periodically into the domain; on a closed ellipse a point within the
    /// approximation tolerance (`zone_tol / 100`; `zone_tol == 0` uses the context
    /// zone tolerance) of the end point at the domain end returns the domain start.
    /// The location is exterior outside the arc or farther than the scaled zero from
    /// the ellipse, the seam at the start of a closed ellipse, else interior.
    #[must_use]
    pub fn step_inversion(
        &self,
        k: &Kernel,
        point: Point3,
        classify: bool,
        zone_tol: f64,
    ) -> (f64, Option<CurveLocationType>) {
        let center = self.position.origin();
        let x_axis = self.position.x_axis();
        let y_axis = self.position.y_axis();

        // First, find its local coordinates with respect to axes of ellipse
        let vec = point - center;
        let dx = vec.dot(x_axis);
        let dy = vec.dot(y_axis);

        // get dAngleParam in radians [-Pi, +Pi]
        let mut angle_param = 0.0;
        if self.radius_y != 0.0 {
            angle_param = foot_angle(
                dx,
                dy,
                self.radius_x,
                self.radius_y,
                det::atan2(self.radius_x / self.radius_y * dy, dx),
            );
        }

        // convert to degrees, in [ 0, 360 ) strictly positive result [B630]
        if angle_param < 0.0 {
            angle_param += TWO_PI;
        }
        let mut angular_param = angle_param * (180.0 / PI);

        // watch out for periodicity - map output to proper period
        let c = self
            .anal_domain
            .contains_periodic_value(angular_param, 360.0, -1.0);
        let in_arc = c.contained;
        angular_param = c.periodic_value;

        // return min seam values for closed ellipses (only when min and max actually coincide
        // in 3D, not on an open near-full arc such as [0, 359.9999] deg where the slit is
        // wider than scaled zero, #30054). Test the cheap angle condition first so interior
        // points skip the seam endpoint `cos`/`sin` and context tolerance lookup.
        if are_same_to_tol(self.anal_domain.max(), angular_param, EFF_ZERO_DEG) {
            // Get 3d tolerance [B630] (no edge)
            let mut z_tol = 0.0;
            if zone_tol != 0.0 {
                z_tol = zone_tol;
            }
            if z_tol == 0.0 {
                // Because sometimes an edge has 0.0 tol
                z_tol = context_zone_tol_3d(k, None, SmallTopoType::NormalSize);
            }
            let approx_tol = z_tol / 100.;

            // Calculate end point on Ellipse
            let angle_rad = self.anal_domain.max() * PI / 180.0;
            let cos_u = det::cos(angle_rad);
            let sin_u = det::sin(angle_rad);
            let end = self.position.origin()
                + self.radius_x * cos_u * self.position.x_axis()
                + self.radius_y * sin_u * self.position.y_axis();

            let scale = self.position.origin().max_dimension()
                + max2(self.radius_x.abs(), self.radius_y.abs());
            if is_zero_to_tol(end.distance(point), approx_tol)
                && same_point_angles(self, self.anal_domain.length(), 360.0, scale)
            {
                angular_param = self.anal_domain.min();
            }
        }

        // when asked - classify the point
        let loc = classify.then(|| {
            // 1st check point is in angular sweep
            let mut loc = if in_arc {
                // then check point/curve distance
                let ellipse_point = self.step_point(angular_param);
                let dist = ellipse_point.distance(point);
                let scaled_zero = EFF_ZERO * (1.0 + ellipse_point.max_dimension());
                if dist > scaled_zero {
                    CurveLocationType::Exterior
                } else {
                    CurveLocationType::Interior
                }
            } else {
                CurveLocationType::Exterior
            };

            // check for seam values
            if are_same(self.anal_domain.min(), angular_param)
                && are_same(self.anal_domain.length(), 360.0)
            {
                loc = CurveLocationType::Seam;
            }
            loc
        });

        (angular_param, loc)
    }

    /// Rotates `point` about the ellipse's Z axis onto its X/Z half plane
    /// (`TransformPointToStartPlane`: `smgu_TransformPointToStartPlane` over the
    /// placement and STEP domain); a point within the scaled zero of the axis has no
    /// angle (`num_angles` 0).
    ///
    /// # Errors
    ///
    /// The errors of `smgu_TransformPointToStartPlane`.
    pub fn transform_point_to_start_plane(
        &self,
        point: Point3,
        dist_tol_3d: f64,
        snap_to_seams: bool,
    ) -> Result<EllipseStartPlanePoint> {
        // pass the call along
        let sp = transform_point_to_start_plane(
            point,
            &self.position,
            &self.anal_domain,
            dist_tol_3d,
            snap_to_seams,
        )?;
        let mut num_angles = sp.angles_deg.len();

        // low work - point is on the axis to within tolerance - e.g. an ambiguous center point
        let scaled_zero = EFF_ZERO * (1.0 + point.max_dimension());
        if sp.dist_to_z_axis < scaled_zero {
            // Point is on the axis of revolution - no unique solutions
            num_angles = 0;
        }

        Ok(EllipseStartPlanePoint {
            point: sp.point,
            num_angles,
            angles_deg: sp.angles_deg,
            inside: sp.inside,
        })
    }

    // ---- solvers ----------------------------------------------------------------------

    /// The closest point(s) of a circle or circular arc over `interval` (NURB domain)
    /// to `test_point` (`DropPointFast`): the point's angle about the axis converted to
    /// a NURB parameter and clamped to `interval` (both seam angles on a closed circle
    /// unless `in_pointing` picks one; both domain ends for a point on the axis). For
    /// [`SolverOperation::Minimize`] a solution farther than `target_distance + tol`
    /// (when given) is dropped, for [`SolverOperation::Intersect`] one farther than
    /// `tol`; [`SolutionRequested::Single`] keeps the nearer of two (the first on a
    /// tie). The solutions name `this`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the polar conversion is not set up, the ellipse is not a circle or
    /// the operation is neither (callers then run the general point solver); the
    /// errors of the conversions and evaluations.
    pub fn drop_point_fast<O: Copy>(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        operation: SolverOperation,
        test_point: Point3,
        in_pointing: Option<Vec3>,
        tol: f64,
        target_distance: Option<f64>,
        requested: SolutionRequested,
        this: Option<O>,
    ) -> Result<Vec<Solution<O>>> {
        // init outputs
        let mut solutions = Vec::new();
        let mut solution_capacity = 0;

        // no work - no polar conversion
        if !self.polar.is_polar_conversion_possible() {
            return Err(SolidError::curve(
                OP_DROP,
                CurveFailure::FastDropUnavailable {
                    reason: FastDropBlock::NoPolarConversion,
                },
            ));
        }

        // no work - not a circle or circular arc
        if !self.is_circle() {
            return Err(SolidError::curve(
                OP_DROP,
                CurveFailure::FastDropUnavailable {
                    reason: FastDropBlock::NotACircle,
                },
            ));
        }

        // no work - operation not minimize or intersect
        if operation != SolverOperation::Minimize && operation != SolverOperation::Intersect {
            return Err(SolidError::curve(
                OP_DROP,
                CurveFailure::FastDropUnavailable {
                    reason: FastDropBlock::Operation,
                },
            ));
        }

        // get angle of TestPoint in ellipse coordinate system as a side effect of
        // rotating TestPoint about ellipse's Z-Axis to the X/Z Plane
        charge_query(k, Some(40 + 16), OP_DROP)?;
        let sp = self.transform_point_to_start_plane(test_point, tol, false)?;
        let mut num_angles = sp.num_angles;
        let mut angles_deg = [
            sp.angles_deg.first().copied().unwrap_or(0.0),
            sp.angles_deg.get(1).copied().unwrap_or(0.0),
        ];

        // lNumAngles == 2 TestPoint is on seam of closed ellipse
        // and we are given an cpOptInPointingVector
        if num_angles == 2 {
            // when Optional Interior Pointing Vector is given - use it to select desired solution
            if let Some(v) = in_pointing {
                let dot = v.dot(self.position.y_axis());
                if dot > EFF_ZERO_SQRT {
                    // Keep start parameter of periodic surface
                    num_angles = 1;
                } else if dot < -EFF_ZERO_SQRT {
                    // Keep end parameter of periodic surface
                    num_angles = 1;
                    angles_deg[0] = angles_deg[1];
                }
            }
        }

        // Check for case where point is on Z_AXIS of the ellipse
        if num_angles == 0 {
            angles_deg = [self.start_angle_deg(), self.end_angle_deg()];
            num_angles = 2;
        }

        // initialize solution object
        charge_query(k, Some(512 + 64), OP_DROP)?;
        let mut sol = Solution::new();
        sol.solution_type = SolutionType::SingleValue;
        sol.num_objects = 1;
        sol.objects[0] = this;
        sol.nodes[0] = None;
        sol.num_variables = 1;

        // Parameter-space tolerance for inside-domain checks
        let param_tol = EFF_ZERO_DEG;

        // In case of two solutions, if one is better, use it: compare solution values. [220629]
        let mut dists = [0.0; 2];

        // For every angle, convert the angle to curve parameter and set up the Solutions.
        for (angle, dist) in angles_deg.iter().zip(dists.iter_mut()).take(num_angles) {
            charge_query(k, Some(16), OP_DROP)?;
            // clamp angle to full curve analytic extent - so convert angle will work
            let clamped_angle = if num_angles == 1 {
                self.anal_domain
                    .clamp_periodic_value(*angle, 360.0, param_tol)
            } else {
                self.anal_domain.clamp_value(*angle)
            };

            // convert angle to curve parameter value
            let (mut t, exact) =
                self.polar
                    .convert_to_nurbs_parameter(k, self, clamped_angle, tol)?;

            // clamp parameter to given Nurb interval - which may be a subset of the full curve interval
            t = interval.clamp_value(t);

            // when the conversion is not exact
            if !exact {
                charge_query(k, Some(48 + 16), OP_DROP)?;
                let pnt = self.step_point(clamped_angle);

                // refine parameter value with NewtonRaphson iteration
                let (found, refined) = local_point_inversion(k, self, interval, t, pnt)?;
                if found {
                    t = refined;
                }
            }

            // reclamp point and get 3DPoint
            t = interval.clamp_value(t);
            self.base.charge_query_point(k, OP_DROP)?;
            let pnt = self.base.evaluate_point(t)?;

            // get testPoint/ProjectedPoint gap
            *dist = pnt.distance(test_point);

            // skip points too far away
            if (operation == SolverOperation::Minimize
                && target_distance.is_some_and(|d| *dist > d + tol))
                || (operation == SolverOperation::Intersect && *dist > tol)
            {
                continue;
            }

            // save the solution
            sol.start.solution_value = *dist;
            sol.start.parameters[0] = t;
            curve_base::proof_vec_capacity(
                k.context.proof_work(),
                &mut solutions,
                &mut solution_capacity,
                1,
                512,
                OP_DROP,
            )?;
            solutions.push(sol);
        }

        // Chose the value to use when only one solution is requested
        if requested == SolutionRequested::Single && solutions.len() > 1 {
            charge_query(k, Some(512 + 8), OP_DROP)?;
            // Note: if the two values are equal, use the first.
            if dists[1] < dists[0] {
                solutions.remove(0);
            } else {
                solutions.truncate(1);
            }
        }
        charge_query(k, Some(0), OP_DROP)?;
        Ok(solutions)
    }

    /// Intersections of this ellipse over `interval` with `other` over
    /// `other_interval` (NURB domains) within `tol` (`IntersectWithEllipse`; circles
    /// only). Non-circles, and circles in planes less than 10 degrees apart but not
    /// parallel, need the general intersector; the same curve has no intersections.
    /// Parallel planes farther apart than `tol` and circles that miss give none.
    /// Coplanar circles that overlap past touching by less than `contact_tol` touch at
    /// one point (WR-787, #15429; zero keeps upstream's two crossings).
    /// Otherwise each candidate point is dropped onto both curves and refined with the
    /// local curve solver. Solutions name `this_obj` and `other_obj`.
    ///
    /// # Errors
    ///
    /// The errors of the plane and circle intersections; [`SolidError::Unported`]
    /// from the general point solver and the local curve solver (their Newton equations,
    /// `curve.curve_p5`) and the coincidence checker (`curve.curve_p6`).
    pub fn intersect_with_ellipse<O: Copy>(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        other: &Self,
        other_interval: &Extent1d,
        tol: f64,
        contact_tol: f64,
        this_obj: Option<O>,
        other_obj: Option<O>,
    ) -> Result<EllipseIntersection<O>> {
        // init output
        let mut out = EllipseIntersection {
            solutions: Vec::new(),
            needs_more_intersections: true,
        };

        // Right now this method only works with two circles.
        if !self.is_circle() || !other.is_circle() {
            return Ok(out);
        }

        // no work - the same curve does not self intersect
        if core::ptr::eq(self, other) {
            out.needs_more_intersections = false;
            return Ok(out);
        }

        // locals
        let this_normal = self.position.z_axis();
        let this_center = self.position.origin();
        let other_normal = other.position.z_axis();
        let other_center = other.position.origin();

        let mut intersection_points: Vec<Point3> = Vec::new();
        // Two crossings upstream would have merged into one (see the module docs):
        // the second one may not add a solution the first already gave.
        let mut merged_upstream = false;

        // Check for coplanar circles: use the sine of the angle, not the cosine.
        let cross = this_normal.cross(other_normal);
        let sine_ang = cross.length();

        let exactly_parallel = sine_ang <= EFF_ZERO_SQRT; // about 0.0000573 degrees
        let nearly_parallel = sine_ang < SINE_10DEG;

        if exactly_parallel {
            // Circles are on the same or parallel planes

            // Check whether it's the same plane.  Project OtherCenter to ThisPlane.
            let proj_pnt = point_project_to_plane(other_center, this_center, this_normal);
            let dist_from_plane = proj_pnt.distance(other_center);

            // no work - no intersections
            if dist_from_plane > tol {
                out.needs_more_intersections = false;
                return Ok(out);
            }

            // intersect two coplanar circles
            match circle_coplanar_circle_intersect_in_contact(
                this_normal,
                this_center,
                self.x_radius(),
                other_center,
                other.x_radius(),
                tol,
                contact_tol,
            )? {
                // no intersections - all done
                CircleCircle::None => {
                    out.needs_more_intersections = false;
                    return Ok(out);
                }
                CircleCircle::Tangent(p) => intersection_points.push(p),
                CircleCircle::Crossing(p0, p1) => {
                    intersection_points.push(p0);
                    intersection_points.push(p1);
                }
                // check for coincident circles
                CircleCircle::Coincident => {
                    let (_needs_more_work, sols) = global_coincidence_checker(
                        k,
                        self,
                        interval,
                        other,
                        other_interval,
                        tol,
                        [this_obj, other_obj],
                    )?;
                    out.solutions = sols;
                    out.needs_more_intersections = false;
                    return Ok(out);
                }
            }
        } else {
            if nearly_parallel {
                // Don't use analytical intersection because the angle is too small
                // between the planes.
                return Ok(out);
            }

            // Get the line of intersection of the two planes and see if it intersects
            // this ellipse.
            let (line_pnt, line_vec) =
                match intersect_two_planes(this_center, this_normal, other_center, other_normal)? {
                    PlanesIntersection::Line { point, direction } => (point, direction),
                    // Unreachable: here the sine of the planes' angle is at least that of
                    // 10 degrees (`nearly_parallel` returned above), and the planes'
                    // intersection calls them parallel only below `SM_EFF_ZERO`. Planes that do
                    // not cross take the nearly parallel exit. Kept an error, so no path
                    // returns an empty answer as if it were checked.
                    PlanesIntersection::Parallel { .. } => {
                        return Err(SolidError::curve(
                            "curve::ellipse::p2::Ellipse::intersect_with_ellipse",
                            CurveFailure::Defect {
                                why: "the planes' intersection called the ellipses' planes \
                                      parallel after the nearly parallel exit, which takes \
                                      every pair whose angle is below 10 degrees",
                            },
                        ));
                    }
                };

            // intersect circle with line of intersections
            let line_params = line_coplanar_circle_intersect_distinct(
                line_pnt,
                line_vec,
                this_center,
                this_normal,
                self.x_radius(),
                tol * 10.0,
                tol,
                0.0,
            )?;

            // no intersections
            if line_params.is_empty() {
                out.needs_more_intersections = false;
                return Ok(out);
            }

            // Use each line intersection as a guess point for iteration.
            for p in &line_params {
                // get the 3d intersection point
                intersection_points.push(line_pnt + *p * line_vec);
            }
            merged_upstream = crossings_merged_upstream(&intersection_points, tol);
        }

        // Drop point onto each curve to get the intersection point.
        let mut sol = Solution::new();
        sol.num_objects = 2;
        sol.objects[0] = this_obj;
        sol.objects[1] = other_obj;
        sol.num_variables = 2;
        sol.solution_type = SolutionType::SingleValue;

        let mut first_candidate_end = 0;
        for (candidate, ip) in intersection_points.iter().enumerate() {
            if candidate == 1 {
                first_candidate_end = out.solutions.len();
            }
            let solutions1: Vec<Solution<O>> =
                ellipse_global_point_solve(k, self, interval, *ip, tol * 10.0)?;

            if solutions1.is_empty() {
                continue;
            }

            let solutions2: Vec<Solution<O>> =
                ellipse_global_point_solve(k, other, other_interval, *ip, tol * 10.0)?;

            // Check every combination
            for s1 in &solutions1 {
                for s2 in &solutions2 {
                    sol.start.parameters[0] = s1.start.parameters[0];
                    sol.start.parameters[1] = s2.start.parameters[0];

                    let mut p1 = self.base.evaluate_point(sol.start.parameters[0])?;
                    let mut p2 = other.base.evaluate_point(sol.start.parameters[1])?;

                    let mut dist = p1.distance(p2);

                    let scaled_zero = EFF_ZERO * (1.0 + p1.max_dimension());

                    // Do refinement in any case.
                    if dist < tol * 100.0 // close enough to be a contender
                        && dist > tol / 100.0
                    // far enough to need refinement
                    {
                        let (_found, sol2): (bool, Solution<O>) = local_curve_solve_ellipse(
                            k,
                            self,
                            interval,
                            other,
                            other_interval,
                            tol,
                            dist,
                            [sol.start.parameters[0], sol.start.parameters[1]],
                        )?;

                        // If the result of the refinement is better than the original
                        // point-drops, use it when the parameters are within range.
                        let t1 = sol2.start.parameters[0];
                        let t2 = sol2.start.parameters[1];
                        if interval.contains_value(t1, EFF_ZERO)
                            && other_interval.contains_value(t2, EFF_ZERO)
                        {
                            p1 = self.base.evaluate_point(t1)?;
                            p2 = other.base.evaluate_point(t2)?;

                            let dist2 = p1.distance(p2);

                            if dist2 < dist {
                                dist = dist2;
                                sol.start.parameters[0] = sol2.start.parameters[0];
                                sol.start.parameters[1] = sol2.start.parameters[1];
                            }
                        }
                    }

                    // All refined if necessary; see about using this result.
                    if dist <= tol + scaled_zero
                        && !(merged_upstream
                            && candidate == 1
                            && self.repeats_solution(
                                out.solutions.get(..first_candidate_end).unwrap_or(&[]),
                                sol.start.parameters[0],
                                tol,
                            )?)
                    {
                        sol.start.solution_value = dist;
                        out.solutions.push(sol);
                    }
                }
            }
        }

        out.needs_more_intersections = false;
        Ok(out)
    }

    /// Intersections of this ellipse over `interval` with `line` over
    /// `other_interval` (NURB domains) within `tol` (`IntersectWithLine`; circles
    /// only). A line more than 10 degrees out of the circle's plane is tried at its
    /// plane crossing; otherwise the line projected into the plane is intersected with
    /// the circle (a line perpendicular to the plane needs the general intersector,
    /// one that misses gives none). Each candidate point is dropped onto both curves
    /// and, when the line is not exactly in the plane, refined with the local curve
    /// solver. A line in the circle's plane (up to `SM_EFF_ZERO_SQRT`) that overlaps the
    /// circle past touching by less than `contact_tol` touches it at one point (WR-787,
    /// #14599; zero keeps upstream's two crossings): at an end of the arc or the line that
    /// lies on the stretch between the two crossings, else at the chord's midpoint.
    /// Solutions name `this_obj` and `line_obj`; `start.parameters` holds
    /// `[ellipse param, line param]`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` from the plane intersection of a line parallel to the plane or a zero
    /// line vector; [`SolidError::Unported`] from the general point solver and the
    /// local curve solver (their Newton equations, `curve.curve_p5`).
    pub fn intersect_with_line<O: Copy>(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        line: &Line,
        other_interval: &Extent1d,
        tol: f64,
        contact_tol: f64,
        this_obj: Option<O>,
        line_obj: Option<O>,
    ) -> Result<EllipseIntersection<O>> {
        // init output
        let mut out = EllipseIntersection {
            solutions: Vec::new(),
            needs_more_intersections: true,
        };

        // Right now this method works only with circles.
        if !self.is_circle() {
            return Ok(out);
        }

        let this_normal = self.position.z_axis();
        let this_center = self.position.origin();

        let start = line.line_point();
        let line_vec = line.line_vector() * line.line_scale();

        let mut intersection_points: Vec<Point3> = Vec::new();
        // Two crossings upstream would have merged into one (see the module docs):
        // the second one may not add a solution the first already gave.
        let mut merged_upstream = false;
        let mut may_need_refinement = false;

        // Check to see if circles and line are somewhat on the same plane.
        let d_tol = EFF_ZERO * (1.0 + start.max_dimension());
        let dot = if line_vec.length_squared() < d_tol * d_tol {
            BIG_DOUBLE
        } else {
            let tmp_lv = line_vec.unitize()?;
            this_normal.dot(tmp_lv)
        };

        if dot.abs() > SINE_10DEG {
            // Line is not within 10 degrees of this ellipse's plane: only one
            // intersection possible, where the line intersects the plane.
            let line_param = line_plane_intersect(start, line_vec, this_center, this_normal)?;
            intersection_points.push(start + line_param * line_vec);
            may_need_refinement = true;
        } else {
            if dot.abs() > EFF_ZERO_SQRT {
                may_need_refinement = true; // not exactly in plane.
            }

            // Project the line to the plane of the ellipse.
            let line_plane_pnt = point_project_to_plane(start, this_center, this_normal);
            let line_plane_vec = vector_project_to_plane(line_vec, this_normal);

            if line_plane_vec.length_squared() < EFF_ZERO_SQ {
                out.needs_more_intersections = true; // Line is perp to plane.
                return Ok(out);
            }

            // Intersect the projected line with the ellipse. Only a line in the plane can
            // touch the circle: a tilted one meets it where it pierces the plane, at one of
            // the crossings, and the chord's midpoint lies off the line (#14599).
            let contact = if may_need_refinement {
                0.0
            } else {
                contact_tol
            };
            let intersect = |contact: f64| {
                line_coplanar_circle_intersect_distinct(
                    line_plane_pnt,
                    line_plane_vec,
                    this_center,
                    this_normal,
                    self.x_radius(),
                    tol * 10.0,
                    tol,
                    contact,
                )
            };
            let mut line_params = intersect(contact)?;
            if let ([touch], [t0, t1]) = (&mut line_params[..], &intersect(0.0)?[..]) {
                // a touch where upstream crosses twice: at a curve's end on that stretch
                *touch = self.touch_at_an_end(
                    k,
                    interval,
                    line,
                    other_interval,
                    (line_plane_pnt, line_plane_vec),
                    [*t0, *t1],
                    *touch,
                    contact + tol,
                )?;
            }
            if line_params.is_empty() {
                out.needs_more_intersections = false;
                return Ok(out);
            }
            for p in &line_params {
                intersection_points.push(line_plane_pnt + *p * line_plane_vec);
            }
            merged_upstream = crossings_merged_upstream(&intersection_points, tol);
        }

        // Drop point onto each curve to get the intersection point.
        let mut sol = Solution::new();
        sol.num_objects = 2;
        sol.objects[0] = this_obj;
        sol.objects[1] = line_obj;
        sol.num_variables = 2;
        sol.solution_type = SolutionType::SingleValue;

        let mut first_candidate_end = 0;
        for (candidate, ip) in intersection_points.iter().enumerate() {
            if candidate == 1 {
                first_candidate_end = out.solutions.len();
            }
            // (a failing status returns SM_SUCCESS upstream; Unported propagates)
            let solutions2: Vec<Solution<O>> =
                match line_global_point_solve(line, other_interval, *ip, tol * 10.0) {
                    Ok(s) => s,
                    Err(
                        e @ (SolidError::Unported { .. }
                        | SolidError::Cancelled { .. }
                        | SolidError::OutOfFuel { .. }),
                    ) => return Err(e),
                    Err(_) => return Ok(out),
                };

            if solutions2.is_empty() {
                continue;
            }

            let solutions1: Vec<Solution<O>> =
                match ellipse_global_point_solve(k, self, interval, *ip, tol * 10.0) {
                    Ok(s) => s,
                    Err(
                        e @ (SolidError::Unported { .. }
                        | SolidError::Cancelled { .. }
                        | SolidError::OutOfFuel { .. }),
                    ) => return Err(e),
                    Err(_) => return Ok(out),
                };

            // Check every combination
            for s1 in &solutions1 {
                for s2 in &solutions2 {
                    sol.start.parameters[0] = s1.start.parameters[0]; // ellipse
                    sol.start.parameters[1] = s2.start.parameters[0]; // line

                    let p1 = self.base.evaluate_point(sol.start.parameters[0])?;
                    let p2 = line.evaluate_point(sol.start.parameters[1]);

                    let mut dist = p1.distance(p2);

                    let scaled_zero = EFF_ZERO * (1.0 + p1.max_dimension());

                    if may_need_refinement
                        && dist < tol * 10.0 // close enough to be a contender
                        && dist > tol / 100.0
                    // far enough to need refinement
                    {
                        let (found, sol2): (bool, Solution<O>) = local_curve_solve_line(
                            k,
                            self,
                            interval,
                            line,
                            other_interval,
                            tol,
                            dist,
                            [sol.start.parameters[0], sol.start.parameters[1]],
                        )?;

                        // note: sSol2.m_vStart.m_dSolutionValue is positive definite
                        if found && sol2.start.solution_value <= tol + scaled_zero {
                            dist = sol2.start.solution_value;
                            sol.start.parameters[0] = sol2.start.parameters[0];
                            sol.start.parameters[1] = sol2.start.parameters[1];
                        }
                    }

                    if dist <= tol + scaled_zero
                        && !(merged_upstream
                            && candidate == 1
                            && self.repeats_solution(
                                out.solutions.get(..first_candidate_end).unwrap_or(&[]),
                                sol.start.parameters[0],
                                tol,
                            )?)
                    {
                        sol.start.solution_value = dist;
                        out.solutions.push(sol);
                    }
                }
            }
        }

        out.needs_more_intersections = false;
        Ok(out)
    }

    /// Not upstream (#18828): the touch of `line` with this ellipse (no circle) that two
    /// point solutions of the general curve/curve intersector, `flanks` (`[ellipse
    /// parameter, line parameter]` each), stand for, as `[ellipse parameter, line
    /// parameter, distance]`.
    ///
    /// The general intersector meets a line tangent to an ellipse at a double root, where
    /// its local solves stop on either side of the touch, as far out as the curves stay
    /// within its zero of each other (2.4e-5 to 2.7e-5 from the touch on an ellipse of
    /// in-plane radius of curvature 11), so the touch comes back as two points on its
    /// flanks. Two such points are one touch when the line lies in the ellipse's plane (to
    /// `SM_EFF_ZERO_SQRT`) and touches the ellipse by the circle's contact rule
    /// ([`line_coplanar_ellipse_touch`] with `contact_tol`): then the line stays outside
    /// the ellipse, or enters it by no more than the contact tolerance, which the contact
    /// rule reads as one touch, as it does for a circle; either way the two points are not
    /// two crossings to keep. The touch is the support point's drop onto the line, dropped onto
    /// both curves as [`Ellipse::intersect_with_line`] drops its candidates; it must lie
    /// between the two flank points on both curves (or at one of them) and within `tol` of
    /// both (the scaled zero added). `None` when any of that fails, for a circle (which
    /// the analytic intersector already decides), or for a line out of the plane. `None`
    /// too when the touch rule or a point solve fails: the two points were a valid answer
    /// before this was asked, so they stand, as [`Ellipse::intersect_with_line`] keeps
    /// what it has when a point solve fails.
    ///
    /// # Errors
    ///
    /// Those of the evaluations; an unported path or a cancellation of a point solve.
    pub(crate) fn touch_between_line_flanks(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        line: &Line,
        line_interval: &Extent1d,
        tol: f64,
        contact_tol: f64,
        flanks: [[f64; 2]; 2],
    ) -> Result<Option<[f64; 3]>> {
        if self.is_circle() {
            return Ok(None);
        }
        let normal = self.position.z_axis();
        let start = line.line_point();
        let line_vec = line.line_vector() * line.line_scale();
        let length = line_vec.length();
        if length <= EFF_ZERO * (1.0 + start.max_dimension()) {
            return Ok(None);
        }
        if normal.dot(line_vec).abs() > EFF_ZERO_SQRT * length {
            return Ok(None);
        }
        // (a line too short against the radii to have a direction certifies nothing)
        let Ok(Some(t)) = line_coplanar_ellipse_touch(
            start,
            line_vec,
            self.position.origin(),
            self.position.x_axis(),
            self.position.y_axis(),
            [self.x_radius(), self.y_radius()],
            contact_tol,
        ) else {
            return Ok(None);
        };
        let candidate =
            point_project_to_plane(start, self.position.origin(), normal) + t * line_vec;
        let between = |v: f64, a: f64, b: f64| min2(a, b) <= v && v <= max2(a, b);
        let on_line: Vec<Solution<()>> =
            match line_global_point_solve(line, line_interval, candidate, tol * 10.0) {
                Ok(s) => s,
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }),
                ) => return Err(e),
                Err(_) => return Ok(None),
            };
        let on_ellipse: Vec<Solution<()>> =
            match ellipse_global_point_solve(k, self, interval, candidate, tol * 10.0) {
                Ok(s) => s,
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }),
                ) => return Err(e),
                Err(_) => return Ok(None),
            };
        let mut best: Option<[f64; 3]> = None;
        for s1 in &on_ellipse {
            for s2 in &on_line {
                let (u, w) = (s1.start.parameters[0], s2.start.parameters[0]);
                if !(between(u, flanks[0][0], flanks[1][0])
                    && between(w, flanks[0][1], flanks[1][1]))
                {
                    continue;
                }
                let p1 = self.base.evaluate_point(u)?;
                let dist = p1.distance(line.evaluate_point(w));
                let scaled_zero = EFF_ZERO * (1.0 + p1.max_dimension());
                if dist <= tol + scaled_zero && best.is_none_or(|b| dist < b[2]) {
                    best = Some([u, w, dist]);
                }
            }
        }
        Ok(best)
    }

    /// Where a line in this circle's plane that overlaps it by less than the contact
    /// tolerance touches it (not upstream, #14599): the line `(point, vector)` crosses the
    /// circle at the line parameters `crossings` and stays within `near` of it between
    /// them, so the curves touch along that whole stretch. Where an end of the arc
    /// (`interval`) within `near` of the line, or an end of the line (`line_interval`),
    /// lies on the stretch (to `near` along it), they touch at that end, the one nearest
    /// `midpoint`, as the line parameter of its projection; otherwise at `midpoint`. An arc
    /// that starts on the line inside the stretch then touches it at its start, not a
    /// point further along it.
    ///
    /// The touch is a point of both curves, so a line end counts only where the arc over
    /// `interval` passes within `near` of it. A face's circle can be cut where it crosses
    /// the line, and the arc from that crossing then leaves the stretch at once: its end is
    /// the one point the two share. The line's own end on the stretch (a corner of the face)
    /// lies off that arc, and the arc's drop found no point of it there, so the touch, and
    /// with it the arc's meeting with the line, was lost.
    ///
    /// # Errors
    ///
    /// The arc's evaluation; an unported path or a stop of the arc's point solve.
    fn touch_at_an_end(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        line: &Line,
        line_interval: &Extent1d,
        (point, vector): (Point3, Vec3),
        crossings: [f64; 2],
        midpoint: f64,
        near: f64,
    ) -> Result<f64> {
        let length_sq = vector.length_squared();
        let length = vector.length();
        let [lo, hi] = crossings;
        let along = |p: Point3| (p - point).dot(vector) / length_sq;
        // `s` lies within `near` of the parameters from `a` to `b`, along the line
        let within = |s: f64, a: f64, b: f64| (a - s) * length <= near && (s - b) * length <= near;
        let line_ends = [line_interval.min(), line_interval.max()].map(|t| line.evaluate_point(t));
        let [l0, l1] = line_ends.map(along);
        let mut ends = Vec::with_capacity(4);
        for t in [interval.min(), interval.max()] {
            let p = self.base.evaluate_point(t)?;
            let s = along(p);
            if p.distance(point + s * vector) <= near {
                ends.push(s);
            }
        }
        for (q, s) in line_ends.into_iter().zip([l0, l1]) {
            if within(s, lo, hi) && self.passes_within(k, interval, q, near)? {
                ends.push(s);
            }
        }
        Ok(ends
            .into_iter()
            .filter(|&s| within(s, lo, hi))
            .min_by(|a, b| (a - midpoint).abs().total_cmp(&(b - midpoint).abs()))
            .unwrap_or(midpoint))
    }

    /// Whether this ellipse over `interval` passes within `tol` of `point`, by the point
    /// solve [`Ellipse::intersect_with_line`] drops its candidates with. A solve that fails
    /// otherwise than by an unported path or a stop proves nothing, and reads as yes: the
    /// caller's own drop of the point then decides, as it did.
    ///
    /// # Errors
    ///
    /// An unported path or a stop of the point solve.
    fn passes_within(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        point: Point3,
        tol: f64,
    ) -> Result<bool> {
        match ellipse_global_point_solve::<()>(k, self, interval, point, tol) {
            Ok(found) => Ok(!found.is_empty()),
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }),
            ) => Err(e),
            Err(_) => Ok(true),
        }
    }

    /// Whether the point at `t` on this ellipse lies within `tol` of the ellipse point
    /// of one of the `earlier` solutions (not upstream: see the module docs, "Two
    /// crossings stay two").
    fn repeats_solution<O>(&self, earlier: &[Solution<O>], t: f64, tol: f64) -> Result<bool> {
        let p = self.base.evaluate_point(t)?;
        for s in earlier {
            if self.base.evaluate_point(s.start.parameters[0])?.distance(p) <= tol {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // ---- edits ------------------------------------------------------------------------

    /// Makes the ellipse 3D (`ConvertTo3D`): nothing for a 3D ellipse; else the
    /// dimension becomes 3 and the NURB's `z` values `0` (`SmBSplineCurve::ConvertTo3D`,
    /// whose status is ignored: an ellipse without NURB only changes its dimension).
    pub fn convert_to_3d(&mut self) {
        if self.base.dim == 3 {
            return;
        }
        self.base.dim = 3;

        // convert the underlying Nurb
        let _ = self.base.convert_to_3d();
    }

    /// Scales the ellipse uniformly by `scale` about the global origin (optional),
    /// then rotates and moves it by `rotate_n_move` (`Transform`): the placement and
    /// radii change, and the NURB (if any) is transformed, rebuilding the polar
    /// converter. The identity placement with no or unit scale changes nothing.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a non-uniform or zero scale, or when the scaled placement or the
    /// NURB transform fails.
    pub fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
    ) -> Result<()> {
        let identity_scale = Vec3::new(1.0, 1.0, 1.0);

        // no work - identity transform
        if rotate_n_move.is_identity(EFF_ZERO) && scale.is_none_or(|s| s.approx_eq(identity_scale))
        {
            return Ok(());
        }
        self.transform_non_identity(k, rotate_n_move, scale)
    }

    /// Carry the analytic ellipse and its net by the same known nonidentity map.
    pub(crate) fn transform_non_identity(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
    ) -> Result<()> {
        // check input and get scaling value - only allow uniform scaling
        let mut d_scale = 1.0;
        if let Some(s) = scale {
            if !are_same(s.x, s.y) || !are_same(s.x, s.z) {
                return Err(SolidError::curve(
                    OP_TRANSFORM,
                    CurveFailure::NonUniformScale { scale: s },
                ));
            }
            if s.x.abs() < EFF_ZERO {
                return Err(SolidError::curve(
                    OP_TRANSFORM,
                    CurveFailure::ZeroScale { scale: s.x },
                ));
            }
            d_scale = s.x;
        }

        // scale current ellipse placement
        let mut ell_place = Axis2Placement::IDENTITY;
        ell_place
            .set_canonical(
                self.position.origin() * d_scale,
                self.position.x_axis(),
                self.position.y_axis(),
            )
            .map_err(|e| {
                Failure::new(OP_TRANSFORM, CurveFailure::PlacementNotSet)
                    .caused_by(e)
                    .into_error()
            })?;

        // apply rotation to scaled placement
        let tmp = ell_place.transform_axis2_placement(rotate_n_move);

        // update ellipse placement
        self.position = tmp;

        // update ellipse size
        self.radius_x *= d_scale;
        self.radius_y *= d_scale;

        // apply transformation to underlying Nurb, which notifies the polar converter
        if self.base.nurb.is_some() {
            self.base
                .transform_non_identity(rotate_n_move, scale)
                .map_err(|e| {
                    Failure::new(OP_TRANSFORM, CurveFailure::NurbNotTransformed)
                        .caused_by(e)
                        .into_error()
                })?;
            self.notify_post_edit(k)?;
        }
        Ok(())
    }

    /// A copy mirrored about the XY plane of `mirror_plane`, still an ellipse (a circle
    /// stays a circle): its origin, X axis and Y axis mirrored, its radii, angular domain
    /// and `inside_out` as they were, an existing NURB mirrored with it, a missing one
    /// made from the mirrored placement (so the copy can be evaluated). The mirrored axes
    /// are a right-handed placement whose normal `X × Y` is the reverse of the mirrored
    /// normal, so each angle (and each NURB parameter) is the mirror of the same point and
    /// the edge intervals stay valid. Not upstream (WR-21139, after WR-784 for lines):
    /// `SmBSplineCurve::CreateMirrorCurve`, which an ellipse inherits, gives the plain
    /// rational B-spline of the ellipse's NURB.
    ///
    /// # Errors
    ///
    /// [`CurveFailure::Defect`] (`SM_ERR`) when the mirrored placement cannot be set; those of
    /// [`Ellipse::copy`], [`BSplineCurve::create_mirror_curve`] and [`Ellipse::make_nurb`].
    pub fn create_mirror_curve(&self, k: &Kernel, mirror_plane: &Axis2Placement) -> Result<Self> {
        let mut ellipse = self.copy(k)?;
        let mut position = Axis2Placement::IDENTITY;
        position
            .set_canonical(
                mirror_plane.mirror_point(self.position.origin()),
                mirror_plane.mirror_vector(self.position.x_axis()),
                mirror_plane.mirror_vector(self.position.y_axis()),
            )
            .map_err(|e| {
                Failure::new(
                    OP_MIRROR,
                    CurveFailure::Defect {
                        why: "the mirror of the ellipse's placement was refused as a placement, \
                              though a reflection keeps its axes unit and perpendicular",
                    },
                )
                .caused_by(e)
                .into_error()
            })?;
        ellipse.position = position;
        if self.base.nurb.is_some() {
            ellipse.base = self.base.create_mirror_curve(mirror_plane)?;
            ellipse.notify_post_edit(k)?;
        } else {
            // the B-spline mirror made the NURB first, so its result could be evaluated:
            // keep that, from the mirrored placement
            ellipse.make_nurb(k)?;
        }
        Ok(ellipse)
    }
}

/// Not upstream (#18461): whether the angles `a_deg` and `b_deg` of `e` are one point to the
/// scaled zero of coordinates as large as `scale`, `SM_EFF_ZERO * (1 + scale)`: the chord
/// between them, at most the larger radius times the angle between them, is within it. An
/// angle measured from a point is off by the rounding of its coordinates over the radius, so
/// a small ellipse far from the origin cannot tell such angles apart. The angles are never
/// more than `SM_EFF_ZERO_DEG` apart, the angle within which the table set-up takes a knot's
/// angle as an interval end: an ellipse no larger than the zero has every angle at one point.
#[must_use]
pub(crate) fn same_point_angles(e: &Ellipse, a_deg: f64, b_deg: f64, scale: f64) -> bool {
    // (a radius may be signed)
    let radius = max2(e.radius_x.abs(), e.radius_y.abs());
    let apart_deg = (a_deg - b_deg).abs();
    apart_deg <= EFF_ZERO_DEG && radius * (apart_deg * PI / 180.0) <= EFF_ZERO * (1.0 + scale)
}

/// `SmPolarConversion::SetUpPolarConversion(cpQuadCircle, .., ..)` of `pc` for the
/// ellipse `e`: the ellipse's own table (taken out for the call), or the table of a
/// surface of revolution that owns the circle
/// ([`crate::surface::surf_of_revolution::SurfOfRevolution`]).
pub(crate) fn set_up_polar_conversion(
    pc: &mut PolarConversion,
    e: &mut Ellipse,
    k: &Kernel,
) -> Result<()> {
    set_up_polar_conversion_to_scale(pc, e, k, 0.0)
}

/// [`set_up_polar_conversion`], a measured end and a STEP end being one point to the scaled
/// zero of coordinates as large as `scale` where that is more than the end's own (not upstream,
/// #32353): a surface of revolution holds its circle's ends to its sweep interval by the centre
/// and the radius ([`same_point_angles`]), and an end nearer the origin than the centre, held
/// more tightly here, was measured apart again from the end the surface had just taken.
pub(crate) fn set_up_polar_conversion_to_scale(
    pc: &mut PolarConversion,
    e: &mut Ellipse,
    k: &Kernel,
    scale: f64,
) -> Result<()> {
    charge_query(k, Some(64), OP_SET_UP)?;
    // init state
    pc.possible = false;

    // store the curve
    pc.has_curve = true;

    // no work - not a degree 2 curve (GetDegree is always 2)

    // get curve knots (a NURB-less ellipse would make its NURB here, re-entering)
    if e.base.nurb.is_none() {
        return Err(SolidError::curve(
            OP_SET_UP,
            CurveFailure::EllipseWithoutNurb,
        ));
    }
    if let Some(work) = k.context.proof_work() {
        let count = e.base.nurb.as_ref().map_or(0, |n| n.knots().len());
        // Two output Vec growth/copy envelopes and actual knot scans.
        let cost = u64::try_from(count)
            .ok()
            .and_then(|n| n.checked_mul(98))
            .and_then(|n| n.checked_add(432));
        crate::nurbs::crv_basic::charge_conic_work(Some(work), cost, OP_SET_UP)?;
    }
    let (knots, multiplicities) = e.base.knots(None)?;
    pc.natural_knots = knots;

    // no work - start/end knots are not full multiplicities
    if multiplicities.first().copied() != Some(3) || multiplicities.last().copied() != Some(3) {
        return Err(SolidError::curve(
            OP_SET_UP,
            CurveFailure::EndKnotsNotClamped,
        ));
    }

    let cnt = pc.natural_knots.len();

    // no work - internal knots not double - no conversion possible
    for m in multiplicities.iter().take(cnt.saturating_sub(1)).skip(1) {
        charge_query(k, Some(1), OP_SET_UP)?;
        if *m != 2 {
            return Ok(());
        }
    }

    // locals
    let inside_out = e.inside_out();
    let mut span_start_angle;
    let mut span_end_angle = 0.0;

    // We have to make sure that the interval contains all of the angles that the
    // Nurbs curve requires. If it's already a full circle, then there's no problem.
    let mut anal_ivl = e.step_interval();

    if anal_ivl.length() < 360.0 - EFF_ZERO {
        charge_query(k, Some(64), OP_SET_UP)?;
        let idx = if inside_out { cnt.saturating_sub(1) } else { 0 };
        let lowest_angle_param = table(&pc.natural_knots, idx, OP_SET_UP)?;
        let idx = if inside_out { 0 } else { cnt.saturating_sub(1) };
        let highest_angle_param = table(&pc.natural_knots, idx, OP_SET_UP)?;

        // Temporarily set the curve's domain to a full circle, so that STEPInversion()
        // won't bump into the limits.
        e.set_step_interval(Extent1d::from_min_max(0.0, 360.0));

        let adjusted = (|| -> Result<Extent1d> {
            // Get Polar angle about ZAxis from XAxis in degrees.
            e.base.charge_query_point(k, OP_SET_UP)?;
            let pnt1 = e.base.evaluate_point(lowest_angle_param)?;
            e.base.charge_query_point(k, OP_SET_UP)?;
            let pnt2 = e.base.evaluate_point(highest_angle_param)?;

            // WR-719 (the fork's cbeb14b): STEPInversion() on the full
            // circle set above takes a point at its seam's end (360, to its zone tolerance /
            // 100 and 1e-4 deg) as the seam's start (0): right for a closed curve, whose end
            // is its start, but an open arc ending that near the seam (an ellipse trimmed
            // 1.2e-6 deg short of 360) had its end angle made 360, its analytic domain then
            // disagreeing with its NURB by the gap. An open arc's ends are their own polar
            // angles, as STEPInversion() computes them before that rule.
            let (mut lowest_deg, mut highest_deg);
            if is_closed_base(k, &e.base, &e.base.natural_interval(), 0.0)? {
                charge_query(k, Some(32), OP_SET_UP)?;
                lowest_deg = e.step_inversion(k, pnt1, false, 0.0).0;
                charge_query(k, Some(32), OP_SET_UP)?;
                highest_deg = e.step_inversion(k, pnt2, false, 0.0).0;
            } else {
                let own_angle = |pnt: Point3| {
                    let vec = pnt - e.position.origin();
                    let (dx, dy) = (vec.dot(e.position.x_axis()), vec.dot(e.position.y_axis()));
                    let mut angle = foot_angle(
                        dx,
                        dy,
                        e.radius_x,
                        e.radius_y,
                        det::atan2(e.radius_x / e.radius_y * dy, dx),
                    );
                    if angle < 0.0 {
                        angle += TWO_PI;
                    }
                    rad_to_deg(angle)
                };
                lowest_deg = own_angle(pnt1);
                highest_deg = own_angle(pnt2);
            }

            // STEPInversion will snap dHighestDeg to Min param according to tolerance.
            // Only account for noise here. [B630]
            if highest_deg <= lowest_deg + EFF_ZERO {
                highest_deg += 360.0; // closed curve.
            }
            let whole_turn = highest_deg - lowest_deg >= 360.0 - EFF_ZERO;

            // Move to period of greatest overlap with input sAnalIvl.
            let input_mid = anal_ivl.mid();
            let mut this_mid = (lowest_deg + highest_deg) / 2.0;

            // Upstream loops without a bound; a shift that no longer changes the midpoint
            // (beyond about 2^61 degrees) would never end.
            let stuck = || SolidError::NotConverged {
                operation: OP_SET_UP,
                iterations: u32::try_from(MAX_PERIOD_SHIFTS).unwrap_or(u32::MAX),
            };
            let mut shifts = 0usize;
            while this_mid > input_mid + 180.0 + EFF_ZERO {
                charge_query(k, Some(8), OP_SET_UP)?;
                let next_mid = this_mid - 360.0;
                shifts += 1;
                if next_mid == this_mid || shifts > MAX_PERIOD_SHIFTS {
                    return Err(stuck());
                }
                lowest_deg -= 360.0;
                highest_deg -= 360.0;
                this_mid = next_mid;
            }
            while this_mid < input_mid - 180.0 - EFF_ZERO {
                charge_query(k, Some(8), OP_SET_UP)?;
                let next_mid = this_mid + 360.0;
                shifts += 1;
                if next_mid == this_mid || shifts > MAX_PERIOD_SHIFTS {
                    return Err(stuck());
                }
                lowest_deg += 360.0;
                highest_deg += 360.0;
                this_mid = next_mid;
            }

            // watch out for tolerance creep: a measured end that is the STEP end to rounding
            // keeps the STEP end, by its angle (upstream, guarded so a tiny angle change on
            // a huge near-line ellipse does not keep an end point farther off the NURB end
            // than scaled point zero, solidcraft#27978) or, not upstream (#18461), where the
            // two are one point to the scaled zero of the measured point's coordinates. A NURB
            // of a whole turn keeps its own ends there: the STEP interval is short of a turn
            // here, by the rounding of the coordinates over a small radius, and taking an end
            // of it opened the circle, so its seam was no longer closed (solidcraft#29879)
            let same_end = |measured_deg: f64, step_deg: f64, pnt: Point3| {
                let change_deg = measured_deg - step_deg;
                let within_angle = change_deg < EFF_ZERO * 1000.0
                    && change_deg > -EFF_ZERO * 1000.0
                    && (e.step_point(step_deg) - pnt).length()
                        <= EFF_ZERO * 10.0 * (1.0 + pnt.max_dimension());
                within_angle
                    || !whole_turn
                        && same_point_angles(
                            e,
                            measured_deg,
                            step_deg,
                            max2(pnt.max_dimension(), scale),
                        )
            };
            if same_end(lowest_deg, anal_ivl.min(), pnt1) {
                lowest_deg = anal_ivl.min();
            }
            if same_end(highest_deg, anal_ivl.max(), pnt2) {
                highest_deg = anal_ivl.max();
            }

            // (SetMinMax's status is ignored upstream)
            let _ = anal_ivl.set_min_max(lowest_deg, highest_deg);
            Ok(anal_ivl)
        })();
        match adjusted {
            Ok(interval) => anal_ivl = interval,
            Err(error) => {
                e.set_step_interval(anal_ivl);
                return Err(error);
            }
        }
        e.set_step_interval(anal_ivl);
    }

    // Tolerance is around 6 decimal places of accuracy (unused for an ellipse: the
    // placement and radius come from the curve).
    let nurb_ivl = e.base.natural_interval();
    e.base.charge_query_point(k, OP_SET_UP)?;
    let _pnt1 = e.base.evaluate_point(nurb_ivl.min())?;
    e.base.charge_query_point(k, OP_SET_UP)?;
    let _pnt2 = e.base.evaluate_point(nurb_ivl.evaluate(0.4567))?;

    // get curve control points and weights
    if let Some(work) = k.context.proof_work() {
        let count = e.base.nurb.as_ref().map_or(0, |n| n.cpts().len());
        // Points24N +retained weights8N +nonrational shadow8N, headers72,
        // and three actual map/initialization events per point.
        let cost = u64::try_from(count)
            .ok()
            .and_then(|n| n.checked_mul(43))
            .and_then(|n| n.checked_add(72));
        crate::nurbs::crv_basic::charge_conic_work(Some(work), cost, OP_SET_UP)?;
    }
    let (control_polygon, weights) = e.base.control_polygon()?;

    // UPSTREAM QUIRK: for a non-rational NURB, SmBSplineCurve::GetControlPolygon sizes the
    // weights array and then resets it, which zeroes the buffer and sets its size to 0;
    // the loop below still reads the buffer, so it sees weights of 0.0 (a constant span,
    // an exact conversion).
    let weights = if weights.is_empty() {
        vec![0.0; control_polygon.len()]
    } else {
        weights
    };

    // Clear cached array values
    pc.angles.clear();
    pc.exact_conversion.clear();
    let mut angle_capacity = 0;
    let mut exact_capacity = 0;
    curve_base::proof_vec_capacity(
        k.context.proof_work(),
        &mut pc.angles,
        &mut angle_capacity,
        cnt,
        8,
        OP_SET_UP,
    )?;
    curve_base::proof_vec_capacity(
        k.context.proof_work(),
        &mut pc.exact_conversion,
        &mut exact_capacity,
        cnt.saturating_sub(1),
        8,
        OP_SET_UP,
    )?;

    let angle_tol = EFF_ZERO_DEG;

    // for every span boundary
    for ii in 0..cnt {
        charge_query(k, Some(16), OP_SET_UP)?;
        e.base.charge_query_point(k, OP_SET_UP)?;
        // get Polar angle about ZAxis from XAxis in degrees watching out for periodicity
        let pnt2 = e
            .base
            .evaluate_point(table(&pc.natural_knots, ii, OP_SET_UP)?)?;
        charge_query(k, Some(32), OP_SET_UP)?;
        let (mut angle_deg, _) = e.step_inversion(k, pnt2, false, 0.0);

        // when knots match up with Interval endPoints - use the sAnalIvl end value when appropriate
        let mut end_pt = false;
        if ii == 0
            && ((angle_deg - anal_ivl.min()).abs() < angle_tol
                || (angle_deg - anal_ivl.max()).abs() < angle_tol)
        {
            // bInsideOut: the Nurb and Step parameterizations are switched
            angle_deg = if inside_out {
                anal_ivl.max()
            } else {
                anal_ivl.min()
            };
            end_pt = true;
        }
        if ii + 1 == cnt
            && ((angle_deg - anal_ivl.max()).abs() < angle_tol
                || (angle_deg - anal_ivl.min()).abs() < angle_tol)
        {
            angle_deg = if inside_out {
                anal_ivl.min()
            } else {
                anal_ivl.max()
            };
            end_pt = true;
        }

        if !end_pt {
            // snap values to -360, 0, and 360
            if (angle_deg + 360.0).abs() < angle_tol {
                angle_deg = -360.0;
            } else if angle_deg.abs() < angle_tol {
                angle_deg = 0.0;
            } else if (angle_deg - 360.0).abs() < angle_tol {
                angle_deg = 360.0;
            }
        }

        // save the angle value in the angle array
        span_start_angle = span_end_angle;
        span_end_angle = angle_deg;
        pc.angles.push(angle_deg);

        // skip interval classification for 1st boundary
        if ii == 0 {
            continue;
        }

        // set the exactConversion status for each interval (not Boundary)
        // to TRUE when weights are constant - FALSE otherwise
        let weight_a = table(&weights, ii * 2 - 2, OP_SET_UP)?;
        let weight_b = table(&weights, ii * 2 - 1, OP_SET_UP)?;
        let weight_c = table(&weights, ii * 2, OP_SET_UP)?;
        let cos_half_ang = det::cos((span_end_angle - span_start_angle) / 2.0 * PI / 180.0);
        pc.exact_conversion
            .push(are_same(weight_a, weight_c) && are_same(weight_b / weight_c, cos_half_ang));
    }

    // (upstream's "something went wrong" check of the table sizes is gone: the loop above
    // writes one angle per knot and, from the second knot on, one exactness flag per span,
    // and the full-multiplicity check gives at least one knot)

    // Reset the curve's analytic interval to what we've calculated.
    anal_ivl.init();
    anal_ivl.add_value(table(&pc.angles, 0, OP_SET_UP)?);
    anal_ivl.add_value(table(&pc.angles, cnt.saturating_sub(1), OP_SET_UP)?);
    e.set_step_interval(anal_ivl);

    // all done - conversion tables are set up
    charge_query(k, Some(16), OP_SET_UP)?;
    pc.possible = true;
    Ok(())
}

/// Whether the two candidate crossings are close enough that upstream's merge (ten
/// times the intersection tolerance) would have made them one point.
fn crossings_merged_upstream(points: &[Point3], tol: f64) -> bool {
    match points {
        [a, b] => a.distance(*b) <= tol * 10.0,
        _ => false,
    }
}

/// Not upstream: the content digest ([`crate::geom::content`]).
impl crate::geom::content::Content for Ellipse {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            base,
            position,
            anal_domain,
            radius_x,
            radius_y,
            polar,
            inside_out,
            circle,
        } = self;
        d.tag(0xE11);
        base.content(d)?;
        position.content(d)?;
        anal_domain.content(d)?;
        d.f64(*radius_x);
        d.f64(*radius_y);
        polar.content(d)?;
        d.bool(*inside_out);
        d.bool(*circle);
        Some(())
    }
}

/// Not upstream: the content digest ([`crate::geom::content`]).
impl crate::geom::content::Content for PolarConversion {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            possible,
            natural_knots,
            angles,
            exact_conversion,
            has_curve,
        } = self;
        d.tag(0x9C);
        d.bool(*possible);
        d.f64s(natural_knots);
        d.f64s(angles);
        d.usize(exact_conversion.len());
        for &x in exact_conversion {
            d.bool(x);
        }
        d.bool(*has_curve);
        Some(())
    }
}

/// The most halvings [`foot_in_first_quadrant`]'s bracket can take before its ends are adjacent
/// doubles: each halves its width, which starts below `2^1025` and is under the smallest double
/// spacing, `2^-1074`, after 2100 (the ends are positive doubles, so then the midpoint is one). The bracket stops earlier when it no longer changes the
/// foot, so the bound is never what ends the search.
const FOOT_HALVINGS: usize = 2100;

/// The angle (radians, in atan2's range `[-π, π]`) of the point of the ellipse
/// `(rx cos t, ry sin t)` nearest the point of local coordinates `(dx, dy)` in the ellipse's
/// frame: the orthogonal foot point. `start` is the caller's affine angle,
/// `atan2(dy / ry, dx / rx)`, and is returned for a circle (`rx == ry`, bit for bit: there the
/// affine angle is the foot exactly) and for radii or a point that are not finite and positive.
///
/// The affine angle is the foot point only for a point exactly on the curve. For a point a
/// distance `e` off it, it lies along the curve by about `e (rx / ry) |sin t cos t|` from the
/// foot: on the very eccentric section of a plane nearly parallel to a cylinder's axis (radii
/// `R / sin φ` and `R`) a rounding-level `e` puts it millimetres away.
///
/// The foot is found as in Eberly's "Distance from a Point to an Ellipse, an Ellipsoid, or a
/// Hyperellipsoid" (Geometric Tools): by symmetry it lies in the point's quadrant, so the point is
/// folded into the first and the axes are swapped to make the first radius the larger; there the
/// foot is the one root of a strictly decreasing function, found by halving a bracket
/// ([`foot_in_first_quadrant`]), and the point's signs are put back. So the search ends by
/// construction, its result is the global nearest point to rounding (also inside the evolute,
/// where Newton's method from the affine angle can stop at another foot), and the angle stays in
/// the point's quadrant: its sine takes the sign of `dy`, so the vertex on the negative x axis is
/// `-π` for a `dy` below zero or `-0`, as atan2 gives it.
#[must_use]
pub(crate) fn foot_angle(dx: f64, dy: f64, rx: f64, ry: f64, start: f64) -> f64 {
    #[allow(clippy::float_cmp)] // an identity, not a tolerance: a circle's affine angle is its foot
    if rx == ry {
        return start;
    }
    if !(rx > 0.0
        && ry > 0.0
        && rx.is_finite()
        && ry.is_finite()
        && dx.is_finite()
        && dy.is_finite())
    {
        return start;
    }
    let (c, s) = if rx > ry {
        foot_in_first_quadrant(dx.abs(), dy.abs(), rx, ry)
    } else {
        let (s, c) = foot_in_first_quadrant(dy.abs(), dx.abs(), ry, rx);
        (c, s)
    };
    let t = det::atan2(s.copysign(dy), c.copysign(dx));
    if t.is_finite() {
        t
    } else {
        start
    }
}

/// The foot of the point `(y0, y1)`, `y0, y1 ≥ 0`, on the ellipse of radii `e0 > e1 > 0`, as
/// `(x0 / e0, x1 / e1)` (its cosine and sine): Eberly's construction (see [`foot_angle`]).
///
/// Off the axes the foot is `x_i = e_i² y_i / (λ + e_i²)` for the Lagrange multiplier `λ` with
/// `Σ (x_i / e_i)² = 1`. In `u = λ / e1² + 1`, with `z_i = y_i / e_i`, `r0 = (e0 / e1)²` and
/// `q = r0 − 1` (computed as `((e0 − e1) / e1) ((e0 + e1) / e1)`), that is
/// `G(u) = (r0 z0 / (u + q))² + (z1 / u)² − 1 = 0`, and `G` falls strictly for `u > 0`, where
/// the foot's coordinates keep the point's signs. `G(z1) ≥ 0`; `G(1)` has the sign of
/// `z0² + z1² − 1` (outside or inside); and `G(|(r0 z0, z1)|) ≤ 0` because `q ≥ 0`. So the root
/// lies in `[z1, 1]` for a point inside and in `[1, |(r0 z0, z1)|]` outside, and halving keeps it
/// bracketed by the sign of `G` at the midpoint. (In `u` rather than Eberly's `u − 1` the root
/// keeps its relative precision near 0, for a point just off the major axis inside the evolute's
/// cusps.) The halving stops when the midpoint is an end (the ends are adjacent doubles), or when
/// the ends give the same `u + q` and `z1 / u`: correctly rounded `+` and `/` are monotone, so
/// every `u` between them then gives the same foot.
///
/// On an axis the foot is closed form: on the minor axis (`y0 = 0`) the minor vertex; on the
/// major axis (`y1 = 0`) the major vertex, unless the point is inside the evolute's cusps
/// (`e0 y0 < e0² − e1²`), where the two nearest points are off the axis at
/// `x0 = e0² y0 / (e0² − e1²)`; this returns the one with `x1 > 0`, and [`foot_angle`] gives it
/// the sign of `dy` (so of `-0`). Radii whose squared ratio overflows make an ellipse flat to
/// doubles, solved in units of `e0` ([`flat_foot`]); a point so far out that
/// `|(r0 z0, z1)|` overflows takes the foot whose normal is along it; and a point whose `z0` or
/// `z1` overflows returns NaN, for [`foot_angle`] to keep its start.
fn foot_in_first_quadrant(y0: f64, y1: f64, e0: f64, e1: f64) -> (f64, f64) {
    if y1 > 0.0 {
        if y0 <= 0.0 {
            return (0.0, 1.0);
        }
        let (z0, z1) = (y0 / e0, y1 / e1);
        let g = z0 * z0 + z1 * z1 - 1.0;
        if g == 0.0 {
            return (z0, z1);
        }
        let r0 = (e0 / e1) * (e0 / e1);
        let q = ((e0 - e1) / e1) * ((e0 + e1) / e1);
        if !(r0.is_finite() && q.is_finite()) {
            return flat_foot(z0, y1 / e0 * (e1 / e0));
        }
        let n0 = r0 * z0;
        let top = det::hypot(n0, z1);
        if !top.is_finite() {
            // so far out that the bracket's top overflows: the foot's normal is along the
            // point (the limit of the root as the point recedes); NaN if `z0` or `z1` itself
            // overflowed, for `foot_angle` to keep its start
            let (fc, fs) = (z0, z1 / r0);
            let h = det::hypot(fc, fs);
            return (fc / h, fs / h);
        }
        let (mut lo, mut hi) = if g < 0.0 { (z1, 1.0) } else { (1.0, top) };
        for _ in 0..FOOT_HALVINGS {
            #[allow(clippy::float_cmp)] // exact: every u in the bracket rounds to the same foot
            if lo + q == hi + q && z1 / lo == z1 / hi {
                break;
            }
            let mid = 0.5 * lo + 0.5 * hi;
            #[allow(clippy::float_cmp)] // exact: the bracket's ends are adjacent doubles
            if mid == lo || mid == hi {
                break;
            }
            let (a, b) = (n0 / (mid + q), z1 / mid);
            let gm = a * a + b * b - 1.0;
            if gm > 0.0 {
                lo = mid;
            } else if gm < 0.0 {
                hi = mid;
            } else {
                return (a, b);
            }
        }
        let u = 0.5 * lo + 0.5 * hi;
        return (n0 / (u + q), z1 / u);
    }
    // on the major axis, in units of `e0` so that no product leaves the doubles: inside the
    // cusp, `y0 / e0 < 1 - (e1 / e0)²`, the foot is off the axis at `c = (y0 / e0) / (1 - k²)`
    let (z0, k) = (y0 / e0, e1 / e0);
    let den = (1.0 - k) * (1.0 + k);
    if z0 < den {
        let c = z0 / den;
        return (c, (1.0 - c * c).max(0.0).sqrt());
    }
    (1.0, 0.0)
}

/// [`foot_in_first_quadrant`] for an ellipse flat to doubles (`(e0 / e1)²` overflows), in units of
/// `e0`: the curve is `(cos t, k sin t)` with `k = e1 / e0` below about 1e-154, and the point is
/// `(z0, v)`, `z0 = y0 / e0 > 0`, `v = y1 / e0 > 0`, given as `z0` and `w = k v`. Its squared
/// distance is `cos² t - 2 z0 cos t - 2 w sin t + k² sin² t` plus a constant, and `k² sin² t`
/// (below 1e-308) is dropped. On the unit circle the minimum of what is left is at
/// `(c, s) = (z0 / (λ + 1), w / λ)` for the one `λ > 0` with `c² + s² = 1` (Lagrange), and
/// `G(λ) = (z0 / (λ + 1))² + (w / λ)² - 1` falls strictly there: `G(w) ≥ 0` and
/// `G(|(z0, w)|) ≤ 0`, so it is bracketed and halved as the main case is. The minor-axis term
/// `w` matters only for a point about `e0² / e1` from the curve; where it underflows to 0 the
/// foot is the point's projection onto the major axis, `c = min(z0, 1)`. A `w` or bracket that
/// overflows takes the limit of the point receding along its own direction.
fn flat_foot(z0: f64, w: f64) -> (f64, f64) {
    if w <= 0.0 {
        let c = z0.min(1.0);
        return (c, (1.0 - c * c).max(0.0).sqrt());
    }
    let m = z0.max(w);
    let top = det::hypot(z0, w);
    if !top.is_finite() {
        if !m.is_finite() {
            return (0.0, 1.0);
        }
        let h = det::hypot(z0 / m, w / m);
        return (z0 / m / h, w / m / h);
    }
    let (mut lo, mut hi) = (w, top);
    for _ in 0..FOOT_HALVINGS {
        #[allow(clippy::float_cmp)] // exact: every λ in the bracket rounds to the same foot
        if lo + 1.0 == hi + 1.0 && w / lo == w / hi {
            break;
        }
        let mid = 0.5 * lo + 0.5 * hi;
        #[allow(clippy::float_cmp)] // exact: the bracket's ends are adjacent doubles
        if mid == lo || mid == hi {
            break;
        }
        let (a, b) = (z0 / (mid + 1.0), w / mid);
        let gm = a * a + b * b - 1.0;
        if gm > 0.0 {
            lo = mid;
        } else if gm < 0.0 {
            hi = mid;
        } else {
            return (a, b);
        }
    }
    let l = 0.5 * lo + 0.5 * hi;
    (z0 / (l + 1.0), w / l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kernel() -> Kernel {
        Kernel::default()
    }

    fn circle(k: &Kernel, d0: f64, d1: f64, r: f64, inside_out: bool) -> Ellipse {
        let opts = EllipseOptions {
            inside_out,
            ..EllipseOptions::default()
        };
        Ellipse::new(
            k,
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::X,
            Vec3::Y,
            Extent1d::from_min_max(d0, d1),
            r,
            r,
            &opts,
        )
        .expect("circle")
    }

    /// A circle of radius 2 at (1, 2, 3) mirrored in the plane x = 0, with its NURB and with
    /// the NURB dropped: both copies are circles of radius 2 that evaluate, at each parameter,
    /// to the mirror `(-x, y, z)` of the source's point (WR-21139). Without a NURB the copy
    /// gets one from the mirrored placement, as the B-spline mirror made one before.
    #[test]
    fn a_mirrored_circle_evaluates_with_or_without_a_nurb() {
        let k = kernel();
        let plane = Axis2Placement::new(Vec3::ZERO, Vec3::Y, Vec3::Z);
        let source = circle(&k, 0.0, 360.0, 2.0, false);
        let mut bare = source.copy(&k).expect("copy");
        bare.base_mut().nurb = None;
        let d = source.base().natural_interval();
        for mirrored in [
            source.create_mirror_curve(&k, &plane).expect("mirror"),
            bare.create_mirror_curve(&k, &plane)
                .expect("mirror without a NURB"),
        ] {
            assert!(mirrored.is_circle() && (mirrored.radius() - 2.0).abs() < 1e-12);
            for i in 0..=8 {
                let t = d.evaluate(f64::from(i) / 8.0);
                let p = source.base().evaluate_point(t).expect("source point");
                let q = mirrored.base().evaluate_point(t).expect("mirrored point");
                let want = Vec3::new(-p.x, p.y, p.z);
                assert!((q - want).length() < 1e-12, "{q:?}, expected {want:?}");
            }
        }
    }

    #[test]
    fn full_circle_has_polar_tables() {
        let k = kernel();
        let c = circle(&k, 0.0, 360.0, 2.0, false);
        assert!(c.base().gw_nurb().is_some());
        let pc = c.polar_converter();
        assert!(pc.is_polar_conversion_possible());
        assert_eq!(pc.angles().len(), pc.natural_knots().len());
        assert_eq!(pc.exact_conversion().len() + 1, pc.angles().len());
        assert_eq!(pc.angles().first().copied(), Some(0.0));
        assert_eq!(pc.angles().last().copied(), Some(360.0));
        assert!(pc.exact_conversion().iter().all(|&b| b));
        assert!(c.is_circle());
        assert_eq!(c.base().form(), BSplineCurveForm::EllipticArc);
    }

    #[test]
    fn issue_1518_short_arc_inverts_each_point_to_itself() {
        // The 70.9232 x 16 ellipse of #1518 on an arc 7e-5 degrees long, shorter than
        // the angular tolerance (1e-4 degrees); atan2 puts its points a period up.
        let k = kernel();
        let (d0, d1) = (-10.0, -10.0 + 7.0e-5);
        let e = Ellipse::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent1d::from_min_max(d0, d1),
            70.9232,
            16.0,
            &EllipseOptions::default(),
        )
        .expect("ellipse");
        let fractions = [0.25, 0.5, 0.75, 1.0];
        let points: Vec<(f64, Point3)> = fractions
            .iter()
            .map(|f| {
                let a = d0 + f * (d1 - d0);
                (a, e.evaluate_step_point(a).expect("step point"))
            })
            .collect();

        // each point inverts to its own angle, not to the arc's start (the pinned C++
        // returns -10 for all four)
        for &(a, p) in &points {
            let t = e.step_inversion(&k, p, false, 0.0).0;
            assert!((t - a).abs() <= 1e-9 * a.abs(), "{a}: {t}");
        }
    }

    #[test]
    fn step_and_nurb_parameters_agree() {
        let k = kernel();
        for io in [false, true] {
            let c = circle(&k, -30.0, 200.0, 1.5, io);
            for a in [-30.0, 0.0, 45.0, 90.0, 133.3, 200.0] {
                let t = c.convert_t_from_step_to_nurbs(&k, a).expect("convert");
                let p = c.base().evaluate_point(t).expect("eval");
                let q = c.evaluate_step_point(a).expect("step");
                assert!(p.distance(q) < 1e-9, "{a} {io}: {p:?} {q:?}");
            }
        }
    }

    #[test]
    fn polar_set_up_bounds_period_shifts() {
        let k = kernel();
        // A quarter circle whose STEP interval is moved far away after its NURB is
        // made, as the cone's iso-curves are.
        let arc = |start: f64| {
            let mut e = Ellipse::new_circle(
                &k,
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent1d::from_min_max(0.0, 90.0),
                1.0,
                &EllipseOptions::default(),
            )
            .expect("circle");
            e.set_step_interval(Extent1d::from_min_max(start, start + 90.0));
            e
        };
        // Far but reachable: the angles shift into place as upstream.
        let mut e = arc(1e8);
        e.set_up_polar_conversion(&k).expect("set-up");
        assert!(e.polar.is_polar_conversion_possible());
        assert!((e.step_interval().mid() - (1e8 + 45.0)).abs() <= 180.0);
        // The largest angles that shift within the bound.
        let edge = 360.0 * (MAX_PERIOD_SHIFTS - 3) as f64;
        for (lo, hi) in [(edge - 90.0, edge), (-edge, 90.0 - edge)] {
            let mut e = arc(lo);
            e.set_step_interval(Extent1d::from_min_max(lo, hi));
            e.set_up_polar_conversion(&k)
                .expect("largest angles that shift within MAX_PERIOD_SHIFTS");
            assert!(e.polar.is_polar_conversion_possible());
        }
        // Upstream never ends: adding a turn no longer changes the midpoint.
        // Representable shifts beyond the bound stop as well.
        for start in [
            9.223_372_036_854_776e18,
            -9.223_372_036_854_776e18,
            1e12,
            -1e12,
        ] {
            let mut e = arc(start);
            let original = e.step_interval();
            for _ in 0..2 {
                let err = e.set_up_polar_conversion(&k).unwrap_err();
                assert!(matches!(err, SolidError::NotConverged { .. }), "{err:?}");
                assert!(!e.polar.is_polar_conversion_possible());
                assert_eq!(e.step_interval().min(), original.min());
                assert_eq!(e.step_interval().max(), original.max());
            }
        }
    }

    /// The section of a plane 7.1e-8 rad from a radius-7 cylinder's axis: radii 9.84e7 and 7.
    /// A point 1e-9 off the curve, across it, has its affine angle about 5.4e-3 along the curve
    /// from its foot (the lateral error times `(rx / ry) sin t cos t`); its foot angle puts the
    /// curve's point within that 1e-9 (and rounding) of it.
    #[test]
    fn foot_angle_of_a_point_beside_a_very_long_ellipse_is_its_foot() {
        let (rx, ry) = (9.839_544_383_656_32e7, 7.0);
        let t = 244.985_259_f64.to_radians();
        let (c, s) = (det::cos(t), det::sin(t));
        // the outward normal of (rx cos t, ry sin t) is along (ry cos t, rx sin t)
        let n = {
            let (nx, ny) = (ry * c, rx * s);
            let l = (nx * nx + ny * ny).sqrt();
            (nx / l, ny / l)
        };
        let (dx, dy) = (rx * c + 1e-9 * n.0, ry * s + 1e-9 * n.1);
        let affine = det::atan2(rx / ry * dy, dx);
        let foot = foot_angle(dx, dy, rx, ry, affine);
        let gap = |a: f64| {
            ((rx * det::cos(a) - dx) * (rx * det::cos(a) - dx)
                + (ry * det::sin(a) - dy) * (ry * det::sin(a) - dy))
                .sqrt()
        };
        assert!(
            gap(affine) > 1e-4,
            "the affine angle is {} off",
            gap(affine)
        );
        // rounding of points 4e7 from the centre: a few ulps of 4e7
        assert!(gap(foot) < 1e-7, "the foot angle is {} off", gap(foot));
        assert!(gap(foot) <= gap(affine));
    }

    /// On a circle the affine angle is the foot point: returned bit for bit.
    #[test]
    fn foot_angle_on_a_circle_is_the_affine_angle() {
        for (dx, dy) in [(3.0, 4.0), (-1e-9, 2.0), (0.0, 0.0), (7.0, -1e-300)] {
            let a = det::atan2(dy, dx);
            assert_eq!(foot_angle(dx, dy, 5.0, 5.0, a).to_bits(), a.to_bits());
        }
    }

    /// The distance from `(dx, dy)` to the ellipse point at angle `a`.
    fn foot_gap(a: f64, dx: f64, dy: f64, rx: f64, ry: f64) -> f64 {
        let (ex, ey) = (rx * det::cos(a) - dx, ry * det::sin(a) - dy);
        (ex * ex + ey * ey).sqrt()
    }

    /// Points inside the ellipse, also inside the evolute and at the centre: the angle is in
    /// atan2's range and its point is the nearest, to rounding, of 200,000 even samples refined
    /// by golden-section search. The first two are the review's points where Newton's method
    /// from the affine angle left the range (7.81 rad, and 64.8 rad on a point 1.7 times as far
    /// as the foot); the points a hair off the major axis inside the evolute's cusps are where
    /// a bracket on `λ / e1²` rather than `λ / e1² + 1` loses the root.
    #[test]
    fn foot_angle_inside_is_in_range_and_the_nearest_point() {
        for (dx, dy, rx, ry) in [
            (0.12, 0.04, 3.0, 1.0),
            (-6.9, -1.7, 20.0, 7.0),
            (0.0, 0.0, 3.0, 1.0),
            (0.5, 0.1, 3.0, 1.0),
            (-1.0, -0.2, 3.0, 1.0),
            (2.0, 0.0, 3.0, 1.0),
            (1e-300, 0.0, 3.0, 1.0),
            (0.0, -0.3, 1.0, 3.0),
            (2.9, -0.01, 3.0, 1.0),
            (1.0, 3e-16, 3.0, 1.0),
            (1.0, 1e-20, 3.0, 1.0),
            (2.5, 1e-18, 3.0, 1.0),
            (1e-20, 1e-20, 3.0, 1.0),
            (-5.0, -0.0, 3.0, 1.0),
        ] {
            let t = foot_angle(dx, dy, rx, ry, det::atan2(rx / ry * dy, dx));
            assert!((-PI..=PI).contains(&t), "({dx}, {dy}): {t}");
            let n = 200_000;
            let mut best = (f64::MAX, 0.0);
            for i in 0..n {
                let a = -PI + TWO_PI * f64::from(i) / f64::from(n);
                let g = foot_gap(a, dx, dy, rx, ry);
                if g < best.0 {
                    best = (g, a);
                }
            }
            let (mut lo, mut hi) = (
                best.1 - TWO_PI / f64::from(n),
                best.1 + TWO_PI / f64::from(n),
            );
            for _ in 0..200 {
                let (m1, m2) = (lo + (hi - lo) * 0.382, lo + (hi - lo) * 0.618);
                if foot_gap(m1, dx, dy, rx, ry) < foot_gap(m2, dx, dy, rx, ry) {
                    hi = m2;
                } else {
                    lo = m1;
                }
            }
            let nearest = foot_gap(0.5 * (lo + hi), dx, dy, rx, ry);
            let got = foot_gap(t, dx, dy, rx, ry);
            assert!(
                got <= nearest + 1e-12 * rx.max(ry),
                "({dx}, {dy}): {got} > {nearest}"
            );
        }
    }

    /// An ellipse flat to doubles (radii 1 and 5e-324, so `(rx / ry)²` overflows and the affine
    /// angle is `atan2(inf * 0, x)`, NaN): a point near it (its `dy ry` underflows) takes the
    /// angle of its projection onto the major axis. And a point 1e300 out on a 3 x 1 ellipse: the foot whose normal is along it.
    #[test]
    fn foot_angle_on_a_flat_ellipse_and_from_far_away() {
        let (rx, ry) = (1.0, 5e-324);
        for (dx, dy, want) in [
            (1.0, 0.0, 0.0),
            (-1.0, 0.0, PI),
            (
                0.955_863_246_106_974_3,
                0.0,
                det::acos(0.955_863_246_106_974_3),
            ),
            (0.5, 0.3, det::acos(0.5)),
            (0.5, -1e-300, -det::acos(0.5)),
            (2.0, 0.1, 0.0),
        ] {
            let t = foot_angle(dx, dy, rx, ry, det::atan2(rx / ry * dy, dx));
            assert!((t - want).abs() < 1e-15, "({dx}, {dy}): {t} against {want}");
        }
        let t = foot_angle(1e300, 1e300, 3.0, 1.0, 0.0);
        // the normal (cos t / 3, sin t) is along (1, 1): tan t = 1 / 3
        assert!((t - det::atan(1.0 / 3.0)).abs() < 1e-15, "{t}");
    }

    /// On a flat ellipse a point about `rx² / ry` from the curve feels the minor axis: radii 1 and
    /// 1e-160, point (0.5, 1e160), so `dy ry = 1`. The nearest point is at t = 1.3221463754715161
    /// (cos t = 0.2461), found at 50 digits by minimising the full squared distance, not at the
    /// projection's pi / 3 (objective -2.1240 against -1.9821, with `dx² + dy²` taken off).
    #[test]
    fn foot_angle_on_a_flat_ellipse_keeps_the_minor_axis_term() {
        let t = foot_angle(0.5, 1e160, 1.0, 1e-160, 0.0);
        assert!((t - 1.322_146_375_471_516_1).abs() < 1e-14, "{t}");
        // and the same ellipse and point scaled by 1e100 and 1e-100: rx 1e100, ry 1e-60
        let t = foot_angle(0.5e100, 1e260, 1e100, 1e-60, 0.0);
        assert!((t - 1.322_146_375_471_516_1).abs() < 1e-14, "{t}");
        let t = foot_angle(0.5e-100, 1e60, 1e-100, 1e-260, 0.0);
        assert!((t - 1.322_146_375_471_516_1).abs() < 1e-14, "{t}");
    }

    /// A point on the major axis inside the evolute's cusp, at three scales: radii 3 and 1 and
    /// point (1, 0) times 1, 1e200 and 1e-200, and the same with the axes swapped. The two nearest points are off the axis at
    /// `cos t = (x / rx) / (1 - (ry / rx)²) = 3 / 8`, whatever the scale (the products of the
    /// closed form would overflow at 1e200 and underflow at 1e-200).
    #[test]
    fn foot_angle_on_the_major_axis_is_scale_free() {
        for scale in [1.0, 1e200, 1e-200] {
            let t = foot_angle(scale, 0.0, 3.0 * scale, scale, 0.0);
            assert!((t - det::acos(0.375)).abs() < 1e-15, "scale {scale}: {t}");
            // the same with the axes swapped and the point below: sin t = -3 / 8, cos t > 0
            let t = foot_angle(0.0, -scale, scale, 3.0 * scale, 0.0);
            assert!((t + det::asin(0.375)).abs() < 1e-15, "scale {scale}: {t}");
        }
    }

    /// The review's point 4.61e-12 outside the 3 x 1 ellipse at t = 0.313738, where Newton's
    /// method cycled between adjacent doubles until its step cap: the foot is found, at the
    /// point's distance to rounding, and the start is not read.
    #[test]
    fn foot_angle_near_the_curve_is_the_foot_whatever_the_start() {
        let (rx, ry, t0) = (3.0_f64, 1.0_f64, 0.313_738_f64);
        let (c, s) = (det::cos(t0), det::sin(t0));
        let l = det::hypot(ry * c, rx * s);
        let (dx, dy) = (
            rx * c + 4.61e-12 * ry * c / l,
            ry * s + 4.61e-12 * rx * s / l,
        );
        let t = foot_angle(dx, dy, rx, ry, det::atan2(rx / ry * dy, dx));
        assert!((t - t0).abs() < 1e-14, "{t} against {t0}");
        assert!((foot_gap(t, dx, dy, rx, ry) - 4.61e-12).abs() < 2e-15);
        for start in [0.0, 1.0, -2.0, 3.0] {
            assert_eq!(foot_angle(dx, dy, rx, ry, start).to_bits(), t.to_bits());
        }
    }

    /// The review's point 9.1e-6 inside a 1e7 x 1 ellipse near its vertex (t = -3.46e-5, outside
    /// the evolute): Newton's first step overshot and the affine angle came back 2.7e-3 from the
    /// point. The foot is at the point's distance.
    #[test]
    fn foot_angle_beside_a_needle_vertex_is_the_foot() {
        let (rx, ry, t0) = (1e7_f64, 1.0_f64, -3.46e-5_f64);
        let (c, s) = (det::cos(t0), det::sin(t0));
        let l = det::hypot(ry * c, rx * s);
        let (dx, dy) = (rx * c - 9.1e-6 * ry * c / l, ry * s - 9.1e-6 * rx * s / l);
        let t = foot_angle(dx, dy, rx, ry, det::atan2(rx / ry * dy, dx));
        let got = foot_gap(t, dx, dy, rx, ry);
        // rounding of points 1e7 from the centre: a few ulps of 1e7
        assert!((got - 9.1e-6).abs() < 1e-8, "{got}");
    }

    /// A NURB of a whole turn keeps its whole turn where the interval it is given is short of
    /// one by the rounding of its coordinates (solidcraft#29879). On the rim of a hole 1e-4
    /// across its radius, 2e5 from the origin, 5.8e-11 of rounding is 3.3e-5 degrees: the
    /// interval's end and the NURB's are one point to rounding, and taking the interval's end
    /// opened the circle.
    #[test]
    fn a_whole_turn_keeps_its_ends_beside_an_interval_short_by_rounding() {
        let k = kernel();
        let rounding = 5.8e-11_f64;
        for centre in [
            Vec3::new(12_345.6, -789.0, 4_321.0),
            Vec3::new(1.0e5, -2.0e5, 5.0e4),
        ] {
            for radius in [1.0e-4, 3.0e-4] {
                let make = |end: f64, nurb: Option<&BSplineCurve>| {
                    Ellipse::new(
                        &k,
                        centre,
                        Vec3::X,
                        Vec3::Y,
                        Extent1d::from_min_max(0.0, end),
                        radius,
                        radius,
                        &EllipseOptions {
                            nurb,
                            ..EllipseOptions::default()
                        },
                    )
                    .expect("circle")
                };
                let whole = make(360.0, None);
                let short = 360.0 - rad_to_deg(rounding / radius);
                let step = make(short, Some(whole.base())).step_interval();
                assert!(
                    (step.length() - 360.0).abs() < 1e-9,
                    "at {centre:?}, radius {radius}: [{}, {}] from [0, {short}]",
                    step.min(),
                    step.max()
                );
            }
        }
    }

    /// An arc of the very long section ellipse trimmed inside its interval: its STEP domain,
    /// set from its NURB ends' own angles, puts its STEP points on its NURB points. With the
    /// affine angle those ends were taken micrometres along the curve from where they are.
    #[test]
    fn a_trimmed_arc_of_a_very_long_ellipse_keeps_its_step_and_nurb_ends_together() {
        let k = kernel();
        let (rx, ry) = (9.839_544_383_656_32e7, 7.0);
        let o = Vec3::new(6_776_715.169_531_312, 980.5, -41_051_470.944_352_06);
        let x = Vec3::new(-0.162_814_632_920_642_13, 0.0, -0.986_656_675_499_09).unitize_or_z();
        let y = Vec3::Y;
        let arc = Extent1d::from_min_max(244.985_167, 244.985_351);
        let mut e =
            Ellipse::new(&k, o, x, y, arc, rx, ry, &EllipseOptions::default()).expect("ellipse");
        let nat = e.base.natural_interval();
        let mut piece = Extent1d::from_min_max(nat.evaluate(0.25), nat.evaluate(0.75));
        e.trim(
            &k,
            &mut piece,
            crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
        )
        .expect("trim");
        let step = e.step_interval();
        let mut off = 0.0_f64;
        for i in 0..=16 {
            let deg = step.evaluate(f64::from(i) / 16.0);
            let t = e.convert_t_from_step_to_nurbs(&k, deg).expect("t");
            let a = e.base.evaluate_point(t).expect("a");
            let b = e.evaluate_step_point(deg).expect("b");
            off = off.max((a - b).length());
        }
        assert!(off < 1e-6, "STEP and NURB points {off} apart");
    }

    /// solidcraft#27978: an eccentric near-line ellipse (`rx ≈ 1.67e7`, `ry ≈ 4.5`) constructed
    /// from an exact quadratic NURB with affine-angle input domain endpoints (`~7e-13°` off,
    /// which is `~9.8e-8 mm` along the major axis) must keep the `foot_angle`-measured NURB ends
    /// rather than letting the `1e-9°` tolerance-creep guard preserve the stale STEP ends.
    #[test]
    fn eccentric_ellipse_with_affine_end_angles_re_derives_exact_ends_from_nurb() {
        use crate::geom::assert_array::ObjectKey;
        use crate::nurbs::math::CPoint;

        let k = kernel();
        let w = |x: f64, y: f64, z: f64, wt: f64| CPoint::new(x * wt, y * wt, z * wt, wt);
        let p0 = Point3::new(4.000_000_000_000_001, -16.282_48, 177.070_841_176_063_17);
        let p2 = Point3::new(4.000_000_344_917_808, -15.0, 177.070_840_514_685_22);
        let pw = [
            w(p0.x, p0.y, p0.z, 1.0),
            w(
                4.000_000_172_458_889,
                -15.641_240_000_931_274,
                177.070_840_845_373_65,
                0.999_999_999_999_996_4,
            ),
            w(p2.x, p2.y, p2.z, 1.0),
        ];
        let t0 = -1.774_456_497_133_454_2e-9;
        let t1 = 1.000_000_001_452_377_6;
        let nurb = BSplineCurve::from_data(3, 2, 5, 2, &pw, &[t0, t0, t0, t1, t1, t1]).unwrap();
        let mut e = Ellipse::new(
            &k,
            Point3::new(
                0.009_999_999_999_976_694,
                -14_835_710.776_332_758,
                174.990_000_000_000_04,
            ),
            Vec3::new(2.689_459_533_999_675_5e-7, 0.999_999_999_999_963_8, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
            Extent1d::from_min_max(-27.542_675_154_458_117, -27.542_665_657_174_176),
            16_731_986.271_262_897,
            4.499_999_999_999_968,
            &EllipseOptions {
                nurb: Some(&nurb),
                ..EllipseOptions::default()
            },
        )
        .expect("ellipse");
        assert!(
            e.assert_valid(&k, None, false, ObjectKey(0), ObjectKey(0))
                .unwrap(),
            "SmEllipse::assert_valid must accept re-derived near-line ellipse ends"
        );
        let step = e.step_interval();
        assert!(
            (e.step_point(step.min()) - p0).length() < 1e-8,
            "start mismatch: {}",
            (e.step_point(step.min()) - p0).length()
        );
        assert!(
            (e.step_point(step.max()) - p2).length() < 1e-8,
            "end mismatch: {}",
            (e.step_point(step.max()) - p2).length()
        );
    }

    #[test]
    fn step_inversion_round_trips() {
        let k = kernel();
        let e = Ellipse::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent1d::from_min_max(0.0, 360.0),
            3.0,
            1.0,
            &EllipseOptions::default(),
        )
        .expect("ellipse");
        assert!(!e.is_circle());
        for a in [10.0, 100.0, 250.0] {
            let p = e.evaluate_step_point(a).expect("p");
            let (b, loc) = e.step_inversion(&k, p, true, 0.0);
            assert!((a - b).abs() < 1e-9);
            assert_eq!(loc, Some(CurveLocationType::Interior));
        }
        // the seam returns the domain start
        let p = e.evaluate_step_point(360.0).expect("p");
        let (b, loc) = e.step_inversion(&k, p, true, 0.0);
        assert_eq!(b, 0.0);
        assert_eq!(loc, Some(CurveLocationType::Seam));
    }

    #[test]
    fn max_analytic_domain_cases() {
        let mut e = Ellipse::empty(3);
        for (d, m) in [
            ((0.0, 360.0), (0.0, 360.0)),
            ((10.0, 20.0), (0.0, 360.0)),
            ((-50.0, -20.0), (-360.0, 0.0)),
            ((-50.0, 20.0), (-50.0, 310.0)),
        ] {
            e.set_step_interval(Extent1d::from_min_max(d.0, d.1));
            let r = e.max_analytic_domain();
            assert_eq!((r.min(), r.max()), m);
        }
    }

    #[test]
    fn drop_point_on_circle() {
        let k = kernel();
        let c = circle(&k, 0.0, 360.0, 2.0, false);
        let ivl = c.base().natural_interval();
        let p = Vec3::new(1.0, 2.0, 3.0) + Vec3::new(0.0, 5.0, 1.0);
        let sols = c
            .drop_point_fast::<i64>(
                &k,
                &ivl,
                SolverOperation::Minimize,
                p,
                None,
                1e-6,
                None,
                SolutionRequested::All,
                Some(7),
            )
            .expect("drop");
        assert_eq!(sols.len(), 1);
        let s = sols.first().expect("sol");
        let q = c.base().evaluate_point(s.start.parameters[0]).expect("q");
        assert!(q.distance(Vec3::new(1.0, 4.0, 3.0)) < 1e-9);
        assert_eq!(s.objects[0], Some(7));

        // a point on the axis gives both ends
        let sols = c
            .drop_point_fast::<i64>(
                &k,
                &ivl,
                SolverOperation::Minimize,
                Vec3::new(1.0, 2.0, 9.0),
                None,
                1e-6,
                None,
                SolutionRequested::All,
                None,
            )
            .expect("drop");
        assert_eq!(sols.len(), 2);

        // ellipses are not supported
        let e = Ellipse::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent1d::from_min_max(0.0, 360.0),
            3.0,
            1.0,
            &EllipseOptions::default(),
        )
        .expect("ellipse");
        let err = e
            .drop_point_fast::<i64>(
                &k,
                &ivl,
                SolverOperation::Minimize,
                p,
                None,
                1e-6,
                None,
                SolutionRequested::All,
                None,
            )
            .unwrap_err();
        assert!(
            matches!(
                err.curve_failure(),
                Some(CurveFailure::FastDropUnavailable {
                    reason: FastDropBlock::NoPolarConversion | FastDropBlock::NotACircle
                })
            ),
            "{err:?}"
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
        // a circle, but a solve that is neither a minimisation nor an intersection
        let full = circle(&k, 0.0, 360.0, 1.0, false);
        let err = full
            .drop_point_fast::<i64>(
                &k,
                &ivl,
                SolverOperation::Maximize,
                p,
                None,
                1e-6,
                None,
                SolutionRequested::All,
                None,
            )
            .unwrap_err();
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::FastDropUnavailable {
                reason: FastDropBlock::Operation
            })
        );
        // more derivatives than the analytic form gives
        assert_eq!(
            full.evaluate_step(0.0, 4).unwrap_err().curve_failure(),
            Some(&CurveFailure::TooManyDerivatives { asked: 4, most: 3 })
        );
        // an empty ellipse has no NURB to set its polar conversion up from
        let mut empty = Ellipse::empty(3);
        let err = empty.set_up_polar_conversion(&k).unwrap_err();
        assert_eq!(err.curve_failure(), Some(&CurveFailure::EllipseWithoutNurb));
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
    }

    /// A quarter circle whose start lies nearer the origin than its centre, its NURB
    /// 1.51e-9 degrees past its STEP start (#32353): one point to the scaled zero of the centre
    /// and the radius (388 mm: 1.56e-9 degrees), not to that of the start itself (359 mm:
    /// 1.45e-9). The table keeps the STEP start where it is told the first scale.
    #[test]
    fn a_table_set_up_to_a_scale_keeps_an_end_within_it() {
        let k = kernel();
        let (centre, r, off) = (Vec3::new(-373.07, 25.76, 33.56), 14.21, 1.51e-9);
        let set_up = |scale: f64| {
            let mut arc = Ellipse::new_circle(
                &k,
                centre,
                Vec3::X,
                Vec3::Y,
                Extent1d::from_min_max(off, 90.0),
                r,
                &EllipseOptions::default(),
            )
            .unwrap();
            arc.set_step_interval(Extent1d::from_min_max(0.0, 90.0));
            let mut table = PolarConversion::default();
            set_up_polar_conversion_to_scale(&mut table, &mut arc, &k, scale).unwrap();
            (arc.step_interval(), table.angles)
        };
        let (kept, angles) = set_up(centre.max_dimension() + r);
        assert_eq!((kept.min(), kept.max()), (0.0, 90.0));
        assert_eq!(angles.first().copied(), Some(0.0));
        let (measured, _) = set_up(0.0);
        assert!((measured.min() - off).abs() < 1e-11, "{}", measured.min());
    }

    #[test]
    fn point_solve_keeps_a_nonzero_arc_parameter_domain() {
        let k = kernel();
        let interval = Extent1d::from_min_max(0.999_999_999_998_075_2, 1.0);
        let mut arc = circle(&k, 0.0, 90.0, 2.0, false);
        // The same quarter circle on a short parameter interval is still a
        // quarter circle. Query wrappers must not clean up its knots on copying.
        arc.base.edit_parameterization(&interval).unwrap();
        arc.set_up_polar_conversion(&k).unwrap();
        let original = arc.base.gw_nurb().unwrap().clone();
        let point = arc.base.evaluate_point(interval.mid()).unwrap();
        let solutions = ellipse_global_point_solve::<()>(&k, &arc, &interval, point, 1e-8)
            .expect("a known point on the quarter circle is found");
        assert!(!solutions.is_empty());
        assert!(solutions.iter().any(|s| {
            interval.contains_value(s.start.parameters[0], 0.0)
                && arc
                    .base
                    .evaluate_point(s.start.parameters[0])
                    .unwrap()
                    .distance(point)
                    <= 1e-8
        }));
        assert_eq!(arc.base.gw_nurb(), Some(&original));
    }

    #[test]
    fn angle_param_conversion() {
        let t = PolarConversion::angle_param_to_nurb_param(0.0, 1.0, 0.0, 90.0, 45.0, (1.0, 1.0))
            .expect("t");
        assert!((t - 0.5).abs() < 1e-12);
        assert_eq!(
            PolarConversion::angle_param_to_nurb_param(0.0, 1.0, 0.0, 90.0, 0.0, (1.0, 1.0))
                .expect("t"),
            0.0
        );
        let err =
            PolarConversion::angle_param_to_nurb_param(0.0, 1.0, 0.0, 90.0, 120.0, (1.0, 1.0))
                .unwrap_err();
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::AngleOutsideArc {
                angle_deg: 120.0,
                start_deg: 0.0,
                end_deg: 90.0
            })
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
    }

    /// The left part of a quarter of the unit circle split at `f` by de Casteljau, in
    /// homogeneous coordinates `(w x, w y, w)`: a span whose end weights differ
    /// (`1` and `(1 - f)^2 + 2 f (1 - f) cos 45 + f^2`), as an arc split off a longer arc
    /// away from its middle has them. The NURB parameter converted from a polar angle
    /// must give the circle's point at that angle, `(cos a, sin a)`, to rounding: the
    /// evaluation below is the span's Bernstein form, a handful of roundings of 1.
    #[test]
    fn angle_param_conversion_is_exact_on_a_span_with_unequal_end_weights() {
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let quarter = [[1.0, 0.0, 1.0], [c, c, c], [0.0, 1.0, 1.0]];
        let lerp =
            |a: [f64; 3], b: [f64; 3], t: f64| [0, 1, 2].map(|i| (1.0 - t) * a[i] + t * b[i]);
        let f = 0.8;
        let q1 = lerp(quarter[0], quarter[1], f);
        let q2 = lerp(q1, lerp(quarter[1], quarter[2], f), f);
        let span = [quarter[0], q1, q2];
        let (w0, w2) = (span[0][2], span[2][2]);
        assert!((w0 - w2).abs() > 0.09, "end weights {w0}, {w2}");
        let end_deg = det::atan2(q2[1], q2[0]).to_degrees();
        let point = |u: f64| {
            let b = [(1.0 - u) * (1.0 - u), 2.0 * u * (1.0 - u), u * u];
            let h = [0, 1, 2].map(|i| b[0] * span[0][i] + b[1] * span[1][i] + b[2] * span[2][i]);
            (h[0] / h[2], h[1] / h[2])
        };
        let mut worst = 0.0_f64;
        for i in 1..20 {
            let angle_deg = end_deg * f64::from(i) / 20.0;
            let u = PolarConversion::angle_param_to_nurb_param(
                0.0,
                1.0,
                0.0,
                end_deg,
                angle_deg,
                (w0, w2),
            )
            .expect("u");
            let (x, y) = point(u);
            let a = angle_deg.to_radians();
            worst = worst.max(det::hypot(x - det::cos(a), y - det::sin(a)));
        }
        assert!(worst < 1e-14, "worst distance {worst}");
    }

    /// An end weight must be positive and finite even when the angle is at an end, which
    /// otherwise answers that end before the weights are looked at. A non-arc span is refused
    /// for every angle in it.
    #[test]
    fn angle_param_conversion_refuses_end_weights_that_are_not_an_arc() {
        let bad = [
            (0.0, 1.0),
            (-1.0, 1.0),
            (f64::NAN, 1.0),
            (f64::INFINITY, 1.0),
            (1.0, f64::NAN),
            (1.0, 0.0),
        ];
        for weights in bad {
            for angle_deg in [0.0, 45.0, 90.0] {
                let got = PolarConversion::angle_param_to_nurb_param(
                    0.0, 1.0, 0.0, 90.0, angle_deg, weights,
                );
                assert!(
                    got.is_err(),
                    "weights {weights:?} at {angle_deg} gave {got:?}"
                );
            }
        }
    }

    /// Regression for #31839: a short rational quadratic arc split off a larger circle
    /// (e.g. a ~0.0018 deg seam meridian on a sphere of radius `40_000`, with unequal end
    /// weights), as well as angles very close to a normal span's start, must convert polar
    /// angles to NURB parameters without `1 - cos(...)` cancellation in both forward and
    /// reversed orientations.
    #[test]
    fn angle_param_conversion_is_exact_on_tiny_arc_with_unequal_end_weights() {
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let quarter = [[1.0, 0.0, 1.0], [c, c, c], [0.0, 1.0, 1.0]];
        let lerp =
            |a: [f64; 3], b: [f64; 3], t: f64| [0, 1, 2].map(|i| (1.0 - t) * a[i] + t * b[i]);
        // Split a tiny prefix (f ~ 2.24e-5 -> ~0.00181 deg, matching #31839's sphere seam
        // arc) off the quarter circle and test interior angles outside the EFF_ZERO_DEG
        // endpoint snap in both forward and reversed orientations.
        let f = 2.236_067_98e-5_f64;
        let q1 = lerp(quarter[0], quarter[1], f);
        let q2 = lerp(q1, lerp(quarter[1], quarter[2], f), f);
        let span = [quarter[0], q1, q2];
        let (w0, w2) = (span[0][2], span[2][2]);
        let end_deg = det::atan2(q2[1], q2[0]).to_degrees();
        let point = |u: f64, rev: bool| {
            let s = if rev { 1.0 - u } else { u };
            let b = [(1.0 - s) * (1.0 - s), 2.0 * s * (1.0 - s), s * s];
            let h = [0, 1, 2].map(|i| b[0] * span[0][i] + b[1] * span[1][i] + b[2] * span[2][i]);
            (h[0] / h[2], h[1] / h[2])
        };

        for rev in [false, true] {
            let (a0, a1, weights) = if rev {
                (end_deg, 0.0, (w2, w0))
            } else {
                (0.0, end_deg, (w0, w2))
            };
            let mut worst_unit = 0.0_f64;
            for i in 2..=18 {
                let angle_deg = end_deg * f64::from(i) / 20.0;
                let u = PolarConversion::angle_param_to_nurb_param(
                    0.0, 1.0, a0, a1, angle_deg, weights,
                )
                .expect("u");
                let (x, y) = point(u, rev);
                let a = angle_deg.to_radians();
                worst_unit = worst_unit.max(det::hypot(x - det::cos(a), y - det::sin(a)));
            }
            // On R = 40_000 this keeps 3D error well below 1e-10 (Ellipse test 1).
            assert!(
                worst_unit < 1e-15,
                "f={f}, rev={rev}: worst unit-circle distance {worst_unit}"
            );
        }

        // Angles very close to the start of a normal 90-degree span (where `cos(a) - 1`
        // would otherwise lose digits) also convert to machine precision.
        let quarter_point = |u: f64, rev: bool| {
            let s = if rev { 1.0 - u } else { u };
            let b = [(1.0 - s) * (1.0 - s), 2.0 * s * (1.0 - s), s * s];
            let h = [0, 1, 2]
                .map(|i| b[0] * quarter[0][i] + b[1] * quarter[1][i] + b[2] * quarter[2][i]);
            (h[0] / h[2], h[1] / h[2])
        };
        for rev in [false, true] {
            let (a0, a1) = if rev { (90.0, 0.0) } else { (0.0, 90.0) };
            for offset_deg in [2e-4_f64, 1e-3, 1e-2, 0.1, 0.5] {
                let angle_deg = if rev { 90.0 - offset_deg } else { offset_deg };
                let u = PolarConversion::angle_param_to_nurb_param(
                    0.0,
                    1.0,
                    a0,
                    a1,
                    angle_deg,
                    (1.0, 1.0),
                )
                .expect("u");
                let (x, y) = quarter_point(u, rev);
                let a = angle_deg.to_radians();
                let err = det::hypot(x - det::cos(a), y - det::sin(a));
                assert!(
                    err < 1e-15,
                    "90-deg span offset={offset_deg} rev={rev}: unit-circle error {err}"
                );
            }
        }

        // A short large-radius arc (0.00181 deg on R = 40_000.00002, matching #31839's
        // trimmed sphere seam) must pass Ellipse::assert_valid (Test #1 and #2).
        let k = kernel();
        let mut tiny_large = circle(&k, 0.0, 0.001_811_851_581, 40_000.000_02, false);
        assert!(
            tiny_large
                .assert_valid(
                    &k,
                    None,
                    false,
                    crate::geom::assert_array::ObjectKey(0),
                    crate::geom::assert_array::ObjectKey(0),
                )
                .expect("valid"),
            "tiny large-radius arc must pass Ellipse::assert_valid (Test #1 and #2)"
        );
    }

    #[test]
    fn intersections_early_outs() {
        let k = kernel();
        let a = circle(&k, 0.0, 360.0, 1.0, false);
        let ivl = a.base().natural_interval();
        // same object
        let r = a
            .intersect_with_ellipse::<i64>(&k, &ivl, &a, &ivl, 1e-6, 0.0, None, None)
            .expect("same");
        assert!(!r.needs_more_intersections);
        // parallel planes far apart
        let b = Ellipse::new(
            &k,
            Vec3::new(1.0, 2.0, 10.0),
            Vec3::X,
            Vec3::Y,
            Extent1d::from_min_max(0.0, 360.0),
            1.0,
            1.0,
            &EllipseOptions::default(),
        )
        .expect("b");
        let r = a
            .intersect_with_ellipse::<i64>(&k, &ivl, &b, &ivl, 1e-6, 0.0, None, None)
            .expect("far");
        assert!(!r.needs_more_intersections);
        assert!(r.solutions.is_empty());
        // crossing circles: two intersections through the point solver
        let c = Ellipse::new(
            &k,
            Vec3::new(2.0, 2.0, 3.0),
            Vec3::X,
            Vec3::Y,
            Extent1d::from_min_max(0.0, 360.0),
            1.5,
            1.5,
            &EllipseOptions::default(),
        )
        .expect("c");
        let r = a
            .intersect_with_ellipse::<i64>(&k, &ivl, &c, &ivl, 1e-6, 0.0, None, None)
            .expect("crossing");
        assert_eq!(r.solutions.len(), 2);
    }

    #[test]
    fn transform_moves_and_scales() {
        let k = kernel();
        let mut c = circle(&k, 0.0, 180.0, 1.0, false);
        let mv = Axis2Placement::new(Vec3::new(5.0, 0.0, 0.0), Vec3::X, Vec3::Y);
        c.transform(&k, &mv, Some(Vec3::new(2.0, 2.0, 2.0)))
            .expect("transform");
        assert_eq!(c.x_radius(), 2.0);
        let p = c.evaluate_step_point(0.0).expect("p");
        let t = c.base().natural_interval().min();
        let q = c.base().evaluate_point(t).expect("q");
        assert!(p.distance(q) < 1e-9);
        let err = c
            .transform(&k, &mv, Some(Vec3::new(1.0, 2.0, 1.0)))
            .unwrap_err();
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::NonUniformScale {
                scale: Vec3::new(1.0, 2.0, 1.0)
            })
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
        let err = c.transform(&k, &mv, Some(Vec3::ZERO)).unwrap_err();
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::ZeroScale { scale: 0.0 })
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
    }

    #[test]
    fn degenerate_and_types() {
        let k = kernel();
        let c = circle(&k, 0.0, 1e-3, 1.0, false);
        assert!(c.is_degenerate(1e-3));
        assert!(!c.is_degenerate(1e-6));
        assert!(Ellipse::is_kind_of(Ellipse::TYPE));
        assert!(Ellipse::is_kind_of(BSplineCurve::TYPE));
        assert_eq!(c.type_string(), "SmEllipse_TYPE");
        assert_eq!(c.class_string(), "SmEllipse");
        assert_eq!(c.is_domain_boundary(), SurfParamType::Neither);
        assert!(c.approx_eq(&c.clone()));
    }

    #[test]
    fn out_of_bounds_flag_controls_evaluation_without_editing_geometry() {
        let k = kernel();
        let mut c = circle(&k, 15.0, 225.0, 2.0, false);
        let nurb = c.base().gw_nurb().unwrap().clone();
        let interval = c.step_interval();
        let clamped = c.base().evaluate_point(-0.1).unwrap();
        c.set_out_of_bounds_enabled(true);
        let extended = c.base().evaluate_point(-0.1).unwrap();
        assert_ne!(clamped, extended);
        assert_eq!(c.base().gw_nurb(), Some(&nurb));
        assert_eq!(c.step_interval(), interval);
        c.set_out_of_bounds_enabled(false);
        assert_eq!(c.base().evaluate_point(-0.1).unwrap(), clamped);
    }

    /// WR-787 for a line (#14599): a line in the circle's plane 5e-6 inside a circle of
    /// radius 10 touches it once below a contact tolerance of 1e-5 (through
    /// `Line::intersect_with_ellipse` too) and crosses it twice, 0.02 apart, without one. A
    /// line tilted 3° out of the plane through a point of the circle, whose projection is
    /// 5e-6 inside it, still meets it at that point: its chord's midpoint lies 5e-4 off the
    /// line. An arc that starts on the line at a crossing touches it at its start.
    #[test]
    fn a_line_a_hair_inside_a_circle_touches_it_only_in_its_plane() {
        let k = kernel();
        let a = circle(&k, 0.0, 360.0, 10.0, false);
        let ivl = a.base().natural_interval();
        let (c, delta) = (Vec3::new(1.0, 2.0, 3.0), 5e-6);
        let flat = Line::from_points(
            c + Vec3::new(-20.0, 10.0 - delta, 0.0),
            c + Vec3::new(20.0, 10.0 - delta, 0.0),
            3,
        );
        let flat_ivl = flat.natural_interval();
        for (contact, want) in [(1e-5, 1), (0.0, 2)] {
            let r = flat
                .intersect_with_ellipse::<i64>(&k, &flat_ivl, &a, &ivl, 1e-5, contact, None, None)
                .expect("flat");
            assert_eq!(r.solutions.len(), want, "contact {contact}");
        }
        let s = (2.0 * 10.0 * delta - delta * delta).sqrt();
        let x = c + Vec3::new(s, 10.0 - delta, 0.0);
        // an arc that starts on the line at the right crossing touches it at its start, not
        // at the chord's midpoint further along it
        let theta = 90.0 - det::asin(s / 10.0).to_degrees();
        let arc = circle(&k, theta, 180.0, 10.0, false);
        let r = flat
            .intersect_with_ellipse::<i64>(
                &k,
                &flat_ivl,
                &arc,
                &arc.base().natural_interval(),
                1e-5,
                1e-5,
                None,
                None,
            )
            .expect("arc");
        let [sol] = r.solutions.as_slice() else {
            panic!("arc: one solution expected, {}", r.solutions.len());
        };
        let p = arc.base().evaluate_point(sol.start.parameters[1]).unwrap();
        assert!(p.distance(x) < 1e-6, "arc: {p:?} vs {x:?}");
        let d = Vec3::new(
            det::cos(3_f64.to_radians()),
            0.0,
            det::sin(3_f64.to_radians()),
        );
        let tilted = Line::from_points(x - 20.0 * d, x + 20.0 * d, 3);
        let r = a
            .intersect_with_line::<i64>(
                &k,
                &ivl,
                &tilted,
                &tilted.natural_interval(),
                1e-5,
                1e-5,
                None,
                None,
            )
            .expect("tilted");
        let [sol] = r.solutions.as_slice() else {
            panic!("one solution expected, {}", r.solutions.len());
        };
        let p = a.base().evaluate_point(sol.start.parameters[0]).unwrap();
        assert!(p.distance(x) < 1e-6, "{p:?} vs {x:?}");
    }

    /// #40411: a circle of radius 10 cut at a crossing with a line in its plane δ = 5e-6
    /// inside it (crossings at `±s`, `s = √(20δ − δ²)`, 0.01 either side of the chord's
    /// midpoint), and a line that ends at that midpoint. The arc from the right crossing away
    /// from the stretch (0° to the crossing) and the line from the midpoint to x = 20 both
    /// have an end on the stretch, the line's at its middle; the only point the two share is
    /// the arc's end, the crossing, so they touch there. At the line's end, 0.01 from the
    /// arc, the touch was no point of the arc, and the two met nowhere. The same mirrored:
    /// the arc from the left crossing to 180°, and the line from x = -20 to the midpoint.
    #[test]
    fn an_arc_cut_at_a_crossing_touches_a_line_that_ends_on_the_stretch_at_the_crossing() {
        let k = kernel();
        let (c, delta) = (Vec3::new(1.0, 2.0, 3.0), 5e-6_f64);
        let s = (2.0 * 10.0 * delta - delta * delta).sqrt();
        let off = det::asin(s / 10.0).to_degrees();
        let at = |x: f64| c + Vec3::new(x, 10.0 - delta, 0.0);
        for (arc, line, x) in [
            (
                circle(&k, 0.0, 90.0 - off, 10.0, false),
                Line::from_points(at(0.0), at(20.0), 3),
                at(s),
            ),
            (
                circle(&k, 90.0 + off, 180.0, 10.0, false),
                Line::from_points(at(-20.0), at(0.0), 3),
                at(-s),
            ),
        ] {
            let r = arc
                .intersect_with_line::<i64>(
                    &k,
                    &arc.base().natural_interval(),
                    &line,
                    &line.natural_interval(),
                    1e-5,
                    1e-5,
                    None,
                    None,
                )
                .expect("arc");
            let [sol] = r.solutions.as_slice() else {
                panic!("{x:?}: one solution expected, {}", r.solutions.len());
            };
            let p = arc.base().evaluate_point(sol.start.parameters[0]).unwrap();
            let q = line.evaluate_point(sol.start.parameters[1]);
            assert!(
                p.distance(x) < 1e-6 && q.distance(x) < 1e-6,
                "{p:?} {q:?} vs {x:?}"
            );
        }
    }

    #[test]
    fn optional_proof_circle_preserves_tables_and_fast_drop_below_a_period_bound() {
        use crate::geom::context::ProofWork;
        let ordinary_kernel = kernel();
        let ordinary = circle(&ordinary_kernel, 0.0, 360.0, 2.0, false);
        let mut query = kernel();
        // Less than MAX_PERIOD_SHIFTS: a normal circle must not prepay that cap.
        let work = ProofWork::new(250_000);
        query.context.set_proof_work(Some(work.clone()));
        let observed = circle(&query, 0.0, 360.0, 2.0, false);
        assert!(ordinary
            .base()
            .gw_nurb()
            .unwrap()
            .same_definition(observed.base().gw_nurb().unwrap()));
        assert_eq!(
            ordinary.polar_converter().angles(),
            observed.polar_converter().angles()
        );
        assert_eq!(
            ordinary.polar_converter().natural_knots(),
            observed.polar_converter().natural_knots()
        );
        assert_eq!(
            ordinary.polar_converter().exact_conversion(),
            observed.polar_converter().exact_conversion()
        );
        let interval = ordinary.base().natural_interval();
        let point = Point3::new(5.0, 2.0, 3.0);
        let plain = ordinary
            .drop_point_fast(
                &ordinary_kernel,
                &interval,
                SolverOperation::Minimize,
                point,
                None,
                1.0e-9,
                None,
                SolutionRequested::Single,
                None::<u64>,
            )
            .unwrap();
        let metered = observed
            .drop_point_fast(
                &query,
                &interval,
                SolverOperation::Minimize,
                point,
                None,
                1.0e-9,
                None,
                SolutionRequested::Single,
                None::<u64>,
            )
            .unwrap();
        assert_eq!(format!("{plain:?}"), format!("{metered:?}"));
        assert!(!work.is_disabled());
    }

    #[test]
    fn optional_proof_written_guess_is_not_returned_after_native_budget_declines() {
        use crate::geom::context::ProofWork;
        let ordinary = circle(&kernel(), 0.0, 360.0, 2.0, false);
        let query = || {
            let mut k = kernel();
            let work = ProofWork::new(192);
            k.context.set_proof_work(Some(work.clone()));
            (k, work)
        };
        let (first, work) = query();
        let mut written = None;
        let result = ordinary.polar.convert_to_nurbs_parameter_into(
            &first,
            &ordinary,
            0.0,
            0.0,
            &mut written,
        );
        assert!(matches!(result, Err(SolidError::OutOfFuel { .. })));
        assert!(
            written.is_some(),
            "the table wrote its seam guess before native evaluation declined"
        );
        assert!(work.is_disabled());
        let (second, work) = query();
        assert!(matches!(
            ordinary
                .polar
                .convert_to_nurbs_parameter_or_written(&second, &ordinary, 0.0, 0.0),
            Err(SolidError::OutOfFuel { .. })
        ));
        assert!(work.is_disabled());
    }

    #[test]
    fn optional_proof_soft_setup_errors_do_not_continue_to_success_or_fallback() {
        use crate::geom::context::ProofWork;
        let source = circle(&kernel(), 0.0, 360.0, 2.0, false);
        let mut observed = source.clone_exact_bounded();
        let mut query = kernel();
        let work = ProofWork::new(100);
        query.context.set_proof_work(Some(work.clone()));
        assert!(matches!(
            observed.notify_post_edit(&query),
            Err(SolidError::OutOfFuel { .. })
        ));
        assert!(work.is_disabled());
        let mut other = kernel();
        let work = ProofWork::new(100);
        other.context.set_proof_work(Some(work.clone()));
        let result = Ellipse::new(
            &other,
            source.position.origin(),
            source.position.x_axis(),
            source.position.y_axis(),
            source.step_interval(),
            source.radius_x,
            source.radius_y,
            &EllipseOptions {
                nurb: Some(source.base()),
                ..EllipseOptions::default()
            },
        );
        assert!(matches!(result, Err(SolidError::OutOfFuel { .. })));
        assert!(work.is_disabled());
        assert!(source.polar_converter().is_polar_conversion_possible());
    }

    #[test]
    fn a_declined_endpoint_restores_the_short_arc_step_domain_before_retry() {
        use crate::geom::context::ProofWork;
        let ordinary = kernel();
        let source = circle(&ordinary, -360.0, -270.0, 2.0, false);
        assert_eq!(source.base().gw_nurb().unwrap().knots().len(), 6);
        let original_domain = source.step_interval();
        let mut observed = source.clone_exact_bounded();
        let mut limited = kernel();
        // Owner64, quarter-circle setup64, six-knot scan/storage98*6+432, no
        // internal knot, then64 for the temporary-domain records. The first
        // Point header needs32 more, so it declines after full-turn installation.
        let work = ProofWork::new(64 + 64 + 98 * 6 + 432 + 64);
        limited.context.set_proof_work(Some(work.clone()));
        let mut actual = PolarConversion::default();
        let error = set_up_polar_conversion(&mut actual, &mut observed, &limited).unwrap_err();
        assert!(matches!(error, SolidError::OutOfFuel { .. }));
        assert!(work.is_disabled());
        assert_eq!(observed.step_interval(), original_domain);
        set_up_polar_conversion(&mut actual, &mut observed, &ordinary).unwrap();
        let mut reference = source.clone_exact_bounded();
        let mut expected = PolarConversion::default();
        set_up_polar_conversion(&mut expected, &mut reference, &ordinary).unwrap();
        assert_eq!(observed.step_interval(), original_domain);
        assert_eq!(actual.natural_knots, expected.natural_knots);
        assert_eq!(actual.angles, expected.angles);
        assert_eq!(actual.exact_conversion, expected.exact_conversion);
    }

    /// Regression for #30054: `step_inversion` at the end of an open `[0, 359.9999]` deg arc
    /// (radius 38 -> slit 6.63e-5 mm) must NOT wrap `angular_param` to `0.0`, while a genuinely
    /// closed `[0, 360]` deg circle still wraps to `0.0`.
    #[test]
    fn step_inversion_does_not_wrap_open_near_full_arc_to_start() {
        let k = kernel();
        let open = circle(&k, 0.0, 359.9999, 38.0, false);
        let end_pt = open.step_point(359.9999);
        let (ang, _) = open.step_inversion(&k, end_pt, false, 0.0);
        assert!(
            (ang - 359.9999).abs() < 1e-9,
            "open near-full arc end must invert to 359.9999, got {ang}"
        );
        let round_trip = open.step_point(ang);
        assert!(
            round_trip.distance(end_pt) < 1e-11,
            "round-trip gap {} at angle {ang}",
            round_trip.distance(end_pt)
        );

        let closed = circle(&k, 0.0, 360.0, 38.0, false);
        let seam_pt = closed.step_point(360.0);
        let (seam_ang, loc) = closed.step_inversion(&k, seam_pt, true, 0.0);
        assert_eq!(seam_ang, 0.0, "closed circle end must wrap to 0.0");
        assert_eq!(loc, Some(CurveLocationType::Seam));
    }
}
