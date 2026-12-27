//! `SmBSplineCurve` methods implemented with NLib: arc, rational-curve and helix
//! approximation, curve extension, interpolation, knot insertion and spacing, degree
//! reduction, evenly spaced points, compatible knot vectors, end point deformation,
//! arc-length reparametrisation, scaling, the intersection-curve through-point edit and
//! trimming.
//!
//! Upstream: `source/SMLib/src/SmBSplineCurveNLib.cpp`, `source/SMLib/inc/SmBSplineCurve.h`.
//!
//! | Rust                                                   | Upstream                                       |
//! |--------------------------------------------------------|------------------------------------------------|
//! | (none: Rust owns memory)                               | `SmNLibStackHandler` (constructor, destructor) |
//! | `nlib_curve` (private)                                 | `sm_CreateNlibCurve` (static)                  |
//! | [`approx_circ_arc`], [`CircArcSpec`]                   | `sm_ApproxCircArc`                             |
//! | [`BSplineCurve::approximate_arc`]                      | `SmBSplineCurve::ApproximateArc`               |
//! | [`BSplineCurve::approximate_rational_curve`]           | `SmBSplineCurve::ApproximateRationalCurve`     |
//! | [`BSplineCurve::create_helix_segment`], [`HelixSpec`]  | `SmBSplineCurve::CreateHelixSegment`           |
//! | [`BSplineCurve::create_extended_curve`]                | `SmBSplineCurve::CreateExtendedCurve` (parameter) |
//! | [`BSplineCurve::create_extended_curve_by_distance`]    | `SmBSplineCurve::CreateExtendedCurve` (distance) |
//! | [`BSplineCurve::create_continued_curve`]               | (solidcore's: `CreateExtendedCurve`, C-infinity, never closed) |
//! | [`BSplineCurve::create_interpolating_curve`]           | `SmBSplineCurve::CreateInterpolatingCurve`     |
//! | [`BSplineCurve::create_interpolating_curve_with_params`] | `SmBSplineCurve::CreateInterpolatingCurve` (fork `cpOptParams`) |
//! | [`BSplineCurve::create_approximating_curve`]           | `SmBSplineCurve::CreateApproximatingCurve` (unit `nlib.crv_fit_p4`) |
//! | [`BSplineCurve::dampen_knot_spacing`]                  | `SmBSplineCurve::DampenKnotSpacing`            |
//! | [`BSplineCurve::degree_reduction`]                     | `SmBSplineCurve::DegreeReduction`              |
//! | [`BSplineCurve::insert_one_knot`]                      | `SmBSplineCurve::InsertOneKnot`                |
//! | [`control_point_spacing`]                              | `sm_GetControlPointSpacing` (static)           |
//! | [`BSplineCurve::set_intersection_curve_through_point`] | `SmBSplineCurve::SetIntersectionCurveThroughPoint` |
//! | [`BSplineCurve::equally_spaced_points`]                | `SmBSplineCurve::EquallySpacedPoints`          |
//! | [`BSplineCurve::insert_knots`]                         | `SmBSplineCurve::InsertKnots(SmTArray<double>&)` |
//! | [`BSplineCurve::interpolate_points`]                   | `SmBSplineCurve::InterpolatePoints`            |
//! | [`BSplineCurve::make_curves_compatible`]               | `SmBSplineCurve::MakeCurvesCompatible`         |
//! | [`BSplineCurve::deform_to_end_point_targets`], [`InValueType`] | `SmBSplineCurve::DeformToEndPointTargets`, `SmInValueType` |
//! | [`BSplineCurve::remove_knots`]                         | `SmBSplineCurve::RemoveKnots`                  |
//! | [`BSplineCurve::remove_knot_certified`]                | (solidcore's: `N_CrvRemoveKnot` with a certified bound) |
//! | [`BSplineCurve::reparametrize_with_arc_length`]        | `SmBSplineCurve::ReparametrizeWithArcLength`   |
//! | [`BSplineCurve::make_non_rational`]                    | `SmBSplineCurve::MakeNonRational`              |
//! | [`BSplineCurve::scale`]                                | `SmBSplineCurve::Scale(double)`                |
//! | [`BSplineCurve::scale_knot_vector`]                    | `SmBSplineCurve::ScaleKnotVector`              |
//! | [`BSplineCurve::synchronize_knots_of_curves`]          | `SmBSplineCurve::SyncronizeKnotsOfCurves`      |
//! | [`BSplineCurve::trim`], [`TrimMode`]                   | `SmBSplineCurve::Trim`                         |
//!
//! The other functions of the file (`ApproximatePoints`,
//! `CreateFromHermiteCurve`, `C1NonRationalCubicInterpolate`, `ForceThroughPoint`,
//! `Multiply*`, `SmoothJoin`, `InsertKnotsByDistance`, `RefineCurve`,
//! `Scale(SmVector3d&, SmPoint3d&)`, `TestDegenerate`, ...) belong to other units.
//!
//! Deviations:
//! - **Memory.** `SmNLibStackHandler` and the `NL_STACKS` arguments only manage NLib
//!   memory and have no counterpart. The "swap `m_pNurb` with a temporary
//!   `SmBSplineCurve(GetDim(), &curNew)`" idiom becomes "the NURB is replaced by a
//!   compact copy of the new curve with fixed-up knots"
//!   ([`BSplineCurve::from_gw_nurb`]); the borrowed flag stays as it was, as upstream.
//!   `Notify` calls only drop caches and notify owners, which a curve here does not
//!   have; they are omitted (see `nurbs::b_spline_curve::p1`).
//! - **Out-params and contexts.** New curves are return values (`Option` where upstream
//!   may hand back `NULL`); the `SmContext` arguments only choose where upstream
//!   allocates and are dropped. Unused arguments (`DeformToEndPointTargets`'
//!   `ppOptNewCurve`, `pOptSurfCrvOnSurf`, `pOptCrvOrientation`; `Trim`'s debug-only
//!   `bSkipDebugCheck`) are dropped. `Trim`'s tri-state `bNotify` is [`TrimMode`].
//! - **Enums.** `SmCurveParameterizationType` / `SmInterpolationType` are
//!   [`ParamMethod`]; the `int` end flag of the distance extension is [`CurveEnd`];
//!   `SmBoolean bRightHanded` is a `bool`.
//! - **Missing NURB.** Where upstream dereferences the `NULL` NURB of a curve without
//!   one (`GetOrCreateGwNurbPointer` cannot make it), the port returns `SM_ERR`.
//! - **Errors.** `NL_SER` / `SER(SM_ERR)` become a [`BSplineFailure`] with status `SM_ERR`
//!   (an NLib failure kept as its cause),
//!   `SM_ERR_INVALID_INPUT` checks [`SolidError::InvalidInput`]; [`SolidError::Unported`]
//!   passes through. Where upstream would index outside its arrays the port returns
//!   `InvalidInput`. `sm_ApproxCircArc`'s bare `NL_YES` exits are `InvalidInput` with
//!   [`BARE_FLAG_REASON`].
//! - **Degree type.** `CreateApproximatingCurve` casts `lDegree` to `NL_DEGREE` (a
//!   `short`), so on its unchecked one-vector path a degree of 32768 or more wraps; the
//!   port takes a `usize` (no wrap), and the difftest FFI caps the degree at
//!   `NL_MAXDEG` (17).
//! - **Given parameters (SolidCraft fork `0cc8cd4`; `68f6913` in tangency-labs/smlib#76,
//!   the same patch).** The fork's optional last
//!   argument `cpOptParams` of `CreateInterpolatingCurve` is
//!   [`BSplineCurve::create_interpolating_curve_with_params`];
//!   [`BSplineCurve::create_interpolating_curve`] is it with `None` (the pinned
//!   routine, unchanged).
//! - **Input arrays.** `CreateInterpolatingCurve` reinterprets its `const` vector array
//!   as the in/out `D` of `N_FitCrvFirstDeriv`, which rescales the caller's vectors in
//!   place when their magnitudes are ignored; the port works on a copy.
//!   `InterpolatePoints` copies `cpOptParams->GetSize()` parameters into an array of
//!   `m + 1`; the port requires exactly `m + 1` (`InvalidInput` otherwise).
//! - **`DampenKnotSpacing`** loops forever when a split never brings the span ratios
//!   below the factor (e.g. a factor at most 1); the port stops after
//!   `DAMPEN_SPLIT_LIMIT` splits with [`SolidError::NotConverged`]. Its
//!   `InsertAt(.., lMultiplicityOfNewKnots)` growth fails softly upstream (ignored);
//!   the port reserves it fallibly and returns `InvalidInput` when the caller's
//!   multiplicity makes the new knots too large for memory.
//! - **Tolerances of `Trim`.** The public ownerless trim uses the system zone
//!   tolerance; `trim_with_zone_tol` accepts the caller-resolved owning edge's
//!   tolerance (`SmTol::GetZoneTol3d(this)`). `SmTol::MapTo1d(tol, t, curve)` maps
//!   with the first derivative of `Evaluate(t, 1, TRUE, .., bNonZeroTangents = TRUE)`
//!   (the `SmCurve.h` default), computed by [`BSplineCurve::evaluate`].
//!   `sm_CrvTrim` returns the non-`NL_YES` flag `NL_INP_ERR` for `ur <= ul` and
//!   upstream then dereferences its `NULL` result; the port returns `InvalidInput`.
//! - **UV trimming (WR-441, #1114).** Degenerate end-span removal applies only to
//!   dimension-3 model curves. UV spans are in surface parameter units and must not
//!   be removed using a 3D zone tolerance. A short UV end span that collapses to a
//!   pole (its control points within check test #15's tolerance `SM_ZONE_TOL_3D / 10`)
//!   is still removed, and only the pole spans are, as upstream's removal takes them
//!   out, so the rest keeps the parameters its partner curves have; every other span
//!   stays (#2129, #21524).
//! - **Rational end spans (WR-575, #1529).** A rational trimmed curve (a conic's NURB)
//!   keeps its short end spans: upstream's removal stretches the rest of the curve and
//!   moves it off its conic. A model curve's trim end whose span to an end of the knot
//!   span holding it, an interior knot, collapses to a pole (its control points within
//!   check test #15's tolerance `SM_ZONE_TOL_3D / 10`, #2090) is that knot, whichever
//!   side of the end is kept, so both pieces of a split meet at one parameter (#2424).
//!   On a curve degenerate at the zone tolerance (a circle of radius 1e-6) ends stay
//!   where they were asked, so its pieces do not overlap. A UV curve's pole end span is
//!   removed as above, as its ends are its edge's.
//! - **Back-edges.** `SetIntersectionCurveThroughPoint` starts with
//!   `IsIntersectorApprox` ([`BSplineCurve::is_intersector_approx`]) and uses
//!   `SmCurve::ApproximateLength` ([`crate::curve::curve::p2`]), `SmSurface::LocalPointSolve`
//!   (`surface.surface_p5`), `SmSurface::GetNaturalUVDomain`, `SmSurface::Evaluate` and
//!   `smsurf_DropVectors` ([`crate::surface::surface::p2`]); `DeformToEndPointTargets` calls
//!   [`BSplineCurve::degree_elevate`] for curves of degree below 3 or of even degree.
//!   The calls into unported units return [`SolidError::Unported`] until they land.
//!   Surfaces are any [`crate::surface::surface::p2::SurfaceEvaluate`] `S`.
//!   `DeformToEndPointTargets` forwards derived curve types to
//!   `SmCurve::DeformToEndPointTargets` (`curve.curve_p6`); a [`BSplineCurve`] is never
//!   a derived type, so that branch does not exist here.
//! - Status values upstream ignores stay ignored: the knot insertions and the
//!   refinement of `DeformToEndPointTargets` (a failed one leaves the curve unchanged),
//!   `ScaleKnotVector`'s `N_CrvReparam`, `CreateHelixSegment`'s `Transform`, the
//!   evaluations of `SetIntersectionCurveThroughPoint` (a failed one leaves upstream's
//!   default-constructed vectors, [`Vec3::UNDEF`]).

use crate::blend::fillet_section::interval::Ivl;
use crate::error::nurbs::BSplineFailure;
use crate::error::{nurbs::NurbsFailure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::tol::{
    are_same_to_tol, map_to_1d, zone_tol_3d, ScaledZero, SmallTopoType, ZONE_TOL_3D,
};
use crate::geom::vector2d::Vec2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{min2, EFF_ZERO};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::crv_adv::p1::{Continuity, CurveEnd, BARE_FLAG_REASON};
use crate::nurbs::crv_adv::p2::{Closure, ConstrainedEnds, UnboundedEval};
use crate::nurbs::crv_approx::{
    approx_circ_arc_with_crv_data, approx_nurbs_with_non_rat_crv, calc_num_cpts_to_approx_arc,
    CircArcData,
};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::nurbs::crv_fit::p2::interp;
use crate::nurbs::crv_fit::p3::{
    approx_closed_conditions, interp_first_derivs, interp_high_derivs, interp_high_derivs_params,
    interp_knots_and_tangents, EndTangents, ParamSource, VectorKind,
};
use crate::nurbs::crv_fit::p4::approx_end_derivs;
use crate::nurbs::crv_geom::ToleranceKind;
use crate::nurbs::crv_tool::p2::{make_compatible_adj_knots, make_compatible_knot_tol};
use crate::nurbs::geom::{normalize, PI};
use crate::nurbs::knots::{Side, MAX_DEGREE};
use crate::nurbs::math::{translate_sum2_pts, CPoint, MODEL_TOL, NOW, NOZ};
use crate::nurbs::nurbs_crv::{copy_nurb_curve, crv_trim, is_ncrv_degenerate, to_euclid};
use crate::nurbs::spiral::{approx_spiral, Hand, SpiralSpec};
use crate::surface::surface::p2::{drop_vectors, SurfaceEvaluate};

/// `lVecCount` of `SetIntersectionCurveThroughPoint`: UV values per UV curve.
const UV_VEC_COUNT: usize = 6;
/// Inner knots of the displacement curve of `DeformToEndPointTargets`.
const DISP_INSIDE_KNT_CNT: usize = 4;

const OP_ARC_FIT: &str = "nurbs::b_spline_curve_n_lib::approx_circ_arc";
const OP_ARC: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::approximate_arc";
const OP_RAT: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::approximate_rational_curve";
const OP_HELIX: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::create_helix_segment";

/// Most spans [`BSplineCurve::create_helix_segment`] refines a helix to once the fit
/// stops at its `NL_CCPLIM - 6` cap: enough for 1e-6 at radius 5 over 124.25 turns
/// (10,451 spans; the deviation grows with the radius and with the fourth power
/// of the turns per span).
const HELIX_SPAN_LIMIT: usize = 1 << 16;
const OP_EXT: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::create_extended_curve";
const OP_CONTINUE: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::create_continued_curve";
const OP_EXT_DIST: &str =
    "nurbs::b_spline_curve_n_lib::BSplineCurve::create_extended_curve_by_distance";
const OP_INTERP_CRV: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::create_interpolating_curve";
const OP_APPROX_CRV: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::create_approximating_curve";
const OP_DAMPEN: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::dampen_knot_spacing";
const OP_DEG_RED: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::degree_reduction";
const OP_INS_ONE: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::insert_one_knot";
const OP_REMOVE_CERT: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::remove_knot_certified";
const OP_THROUGH: &str =
    "nurbs::b_spline_curve_n_lib::BSplineCurve::set_intersection_curve_through_point";
const OP_EVEN: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::equally_spaced_points";
const OP_INS: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::insert_knots";
const OP_INTERP: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::interpolate_points";
const OP_COMPAT: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::make_curves_compatible";
const OP_DEFORM: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::deform_to_end_point_targets";
const OP_REMOVE_KNOTS: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::remove_knots";
const OP_REPARAM: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::reparametrize_with_arc_length";
const OP_MAKE_NON_RATIONAL: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::make_non_rational";
const OP_SCALE: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::scale";
const OP_SCALE_KNOTS: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::scale_knot_vector";
const OP_SYNC: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::synchronize_knots_of_curves";
const OP_TRIM: &str = "nurbs::b_spline_curve_n_lib::BSplineCurve::trim";

/// Largest projection residual at which [`BSplineCurve::set_intersection_curve_through_point`]
/// takes a point to lie on its surface (upstream's literal).
const ON_SURFACE: f64 = 1e-8;

/// Most span splits [`BSplineCurve::dampen_knot_spacing`] makes before giving up
/// (upstream loops forever).
pub const DAMPEN_SPLIT_LIMIT: usize = 1 << 14;

/// `SmInValueType`: how an optional target value is used; discriminants are the
/// upstream values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InValueType {
    /// `SM_IV_SPECIFIED`: use the given value.
    Specified = 0,
    /// `SM_IV_SAME`: keep the current value.
    #[default]
    Same = 1,
    /// `SM_IV_UNCONSTRAINED`: ignore the value.
    Unconstrained = 2,
}

/// Optional outcome of an actual copy's source-parameter construction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopySourceOutcome {
    /// No complete unchanged source frame was certified.
    #[default]
    Uncertified,
    /// The actual copied definition retained its source parameter frame.
    Preserved,
}

/// Optional actual retained source domain of a completed physical trim.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum TrimSourceOutcome {
    /// A plan, failure, cleanup or rewrite has no proved source-domain transport.
    #[default]
    Uncertified,
    /// This source interval was retained by the actual unchanged construction.
    Retained(Extent1d),
}

/// What [`BSplineCurve::trim`] does (upstream's tri-state `bNotify`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TrimMode {
    /// `TRUE` (default): trim, then notify.
    #[default]
    Notify,
    /// `FALSE`: trim without the final notification.
    Silent,
    /// `UNSURE`: only snap the trim interval, do not trim.
    IntervalOnly,
}

/// A circular arc for [`approx_circ_arc`] (the circle arguments of `sm_ApproxCircArc`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CircArcSpec {
    /// Centre `cen`.
    pub center: Vec3,
    /// Local `X` axis (normalised before use).
    pub x: Vec3,
    /// Local `Y` axis (normalised before use).
    pub y: Vec3,
    /// Radius `rad`.
    pub radius: f64,
    /// Start angle `as` in degrees.
    pub start_angle: f64,
    /// End angle `ae` in degrees (`ae < as` adds 360).
    pub end_angle: f64,
    /// Exact start point `Ps`, or `None` for the point on the circle.
    pub start: Option<Vec3>,
    /// Exact end point `Pe`, or `None` for the point on the circle.
    pub end: Option<Vec3>,
}

/// A helix (or spiral) for [`BSplineCurve::create_helix_segment`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HelixSpec {
    /// Placement: the helix runs about its Z axis from `z = 0` on its X axis to
    /// `z = height`.
    pub frame: Axis2Placement,
    /// Height along Z (at least `-SM_EFF_ZERO`).
    pub height: f64,
    /// Radius at `z = 0` (at least 0).
    pub radius_start: f64,
    /// Radius at `z = height` (at least 0).
    pub radius_end: f64,
    /// Number of turns (at least `SM_EFF_ZERO`).
    pub num_turns: f64,
    /// Right-handed (`TRUE`) or left-handed.
    pub right_handed: bool,
    /// Largest allowed deviation from the exact helix.
    pub approx_tol: f64,
}

fn invalid(operation: &'static str, reason: &'static str) -> SolidError {
    SolidError::InvalidInput { operation, reason }
}

fn knot_at(u: &[f64], i: usize, operation: &'static str) -> Result<f64> {
    u.get(i)
        .copied()
        .ok_or_else(|| invalid(operation, "knot index out of range"))
}

fn cpt_at(pw: &[CPoint], i: usize, operation: &'static str) -> Result<CPoint> {
    pw.get(i)
        .copied()
        .ok_or_else(|| invalid(operation, "control point index out of range"))
}

fn cpt_mut<'a>(pw: &'a mut [CPoint], i: usize, operation: &'static str) -> Result<&'a mut CPoint> {
    pw.get_mut(i)
        .ok_or_else(|| invalid(operation, "control point index out of range"))
}

fn vec_at<T: Copy>(v: &[T], i: usize, operation: &'static str) -> Result<T> {
    v.get(i)
        .copied()
        .ok_or_else(|| invalid(operation, "index out of range"))
}

/// `Evaluate(t, 1, left, vals)` of `curve` (the `SmBSplineCurve.h` default
/// `bNonZeroTangents = FALSE`); upstream ignores the status, so a failed evaluation
/// keeps `keep`.
fn eval2(curve: &BSplineCurve, t: f64, left: bool, keep: [Vec3; 2]) -> [Vec3; 2] {
    match curve.evaluate(t, 1, left, false) {
        Ok(v) => match (v.first(), v.get(1)) {
            (Some(&a), Some(&b)) => [a, b],
            _ => keep,
        },
        Err(_) => keep,
    }
}

/// The 3D distance between two control points (`sm_GetControlPointSpacing`): their
/// difference (`N_Diff2CPts`) with the weight dropped (`N_CPtToPt`), not divided.
#[must_use]
pub fn control_point_spacing(a: CPoint, b: CPoint) -> f64 {
    let v = CPoint::diff(a, b).drop_w();
    (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
}

/// `MakeUnitOrthoVectors` with upstream's partial writes: on failure `x` is the
/// failed `Unitize` result `(0, 0, 1)` and `y`, `z` keep their values.
fn make_unit_ortho_into(v: Vec3, y_ref: Option<Vec3>, x: &mut Vec3, y: &mut Vec3, z: &mut Vec3) {
    match v.make_unit_ortho_vectors(y_ref) {
        Ok([a, b, c]) => {
            *x = a;
            *y = b;
            *z = c;
        }
        Err(_) => {
            // The status is ignored upstream.
            *x = v.unitize_or_z();
        }
    }
}

/// The frames that take an end's tangent `current` to `target` for
/// `DeformToEndPointTargets`: `from` with `x` along `current` and `y` towards `target`, `to`
/// with `x` along `target` and `y` the `from` one turned with it in their plane, by the same
/// angle. Upstream built `to`'s `y` from `current` and negated it, which is the same where
/// the two directions differ; where they are the same direction both `y` are the one
/// arbitrary perpendicular, and the negated one turned the end over about its tangent
/// (#33565). A frame that cannot be built (a tangent of no length) is left as upstream
/// leaves it. Each frame's plane is chosen with the other tangent at unit length: a short
/// tangent read as given fails the frame's parallel test and gives the arbitrary
/// perpendicular, which can lie square to both, and the `y` turned with it is then zero.
fn tangent_frames(current: Vec3, target: Vec3, from: &mut [Vec3; 3], to: &mut [Vec3; 3]) {
    let built = current.make_unit_ortho_vectors(Some(target)).is_ok()
        && target.make_unit_ortho_vectors(Some(current)).is_ok();
    let unit = |v: Vec3| {
        let length = v.length();
        if length > 0.0 {
            v * (1.0 / length)
        } else {
            v
        }
    };
    let [from_x, from_y, from_z] = from;
    let [to_x, to_y, to_z] = to;
    make_unit_ortho_into(current, Some(unit(target)), from_x, from_y, from_z);
    make_unit_ortho_into(target, Some(unit(current)), to_x, to_y, to_z);
    *to_y = if built {
        from_x.dot(*to_x) * *from_y - from_y.dot(*to_x) * *from_x
    } else {
        -*to_y
    };
}

/// The NLib continuity flag of a curve extension (`SM_G1` -> `NL_G1`, `SM_G1G2` ->
/// `NL_G2`, `SM_CINFINITY` -> `NL_CMAX`); `SM_ERR` for any other continuity.
fn extension_continuity(continuity: ContinuityType, operation: &'static str) -> Result<Continuity> {
    match continuity {
        ContinuityType::G1 => Ok(Continuity::G1),
        ContinuityType::G1G2 => Ok(Continuity::G2),
        ContinuityType::CInfinity => Ok(Continuity::Cmax),
        continuity => Err(SolidError::b_spline(
            operation,
            BSplineFailure::ContinuityNotExtendable { continuity },
        )),
    }
}

/// The NURB of `curve` for read-only use (`GetOrCreateGwNurbPointer`).
fn nurb_of<'a>(curve: &'a BSplineCurve, operation: &'static str) -> Result<&'a Curve> {
    curve
        .nurb
        .as_ref()
        .ok_or_else(|| SolidError::b_spline(operation, BSplineFailure::NoNurbsForm))
}

/// Not upstream: an upper bound on the distance, at every parameter, between the
/// non-rational curve `before` and `after`, which is `before` with its knot `knot`
/// removed `removed` times ([`BSplineCurve::remove_knot_certified`]). `knot` is inserted
/// back `removed` times into `after` by Boehm's algorithm in rounded interval arithmetic:
/// each new control point `a P[i] + (1 - a) P[i-1]`, `a = (knot - U[i]) / (U[i+p] - U[i])`,
/// is enclosed, so the enclosures hold the control points of `after` over `before`'s
/// knot vector. With one basis (non-negative, summing to one) the curves differ by at
/// most the largest distance between paired control points, taken as the upper end of
/// its enclosure. `None` when that knot vector is not `before`'s bit for bit, a curve is
/// rational, the point counts or dimensions differ, or a bound is not finite. The loops
/// are bounded by `removed` and the point count.
fn removal_moves_at_most(before: &Curve, after: &Curve, knot: f64, removed: usize) -> Option<f64> {
    let p = before.degree();
    let planar = before.cpts().first()?.z == NOZ;
    if after.degree() != p {
        return None;
    }
    let target = ivl_points(before, planar)?;
    let mut u: Vec<f64> = after.knots().to_vec();
    let mut q = ivl_points(after, planar)?;
    for _ in 0..removed {
        insert_ivl(&mut u, &mut q, p, knot)?;
    }
    if u.as_slice() != before.knots() {
        return None;
    }
    farthest_pair(&target, &q)
}

/// The control points of the non-rational `c` as exact intervals (`z = 0` when
/// `planar`); `None` when a point is rational or not of that planar form.
fn ivl_points(c: &Curve, planar: bool) -> Option<Vec<[Ivl; 3]>> {
    c.cpts()
        .iter()
        .map(|pt| {
            if pt.w != NOW || (pt.z == NOZ) != planar {
                return None;
            }
            let z = if planar { 0.0 } else { pt.z };
            Some([Ivl::from(pt.x), Ivl::from(pt.y), Ivl::from(z)])
        })
        .collect()
}

/// Boehm's insertion of `knot` once into the degree-`p` curve `(u, q)`, in rounded
/// interval arithmetic: each new control point `a Q[i] + (1 - a) Q[i-1]`,
/// `a = (knot - U[i]) / (U[i+p] - U[i])`, is enclosed. `None` when `knot` is not inside
/// the curve's knots (the span `k`, `U[k] <= knot < U[k+1]`, must have `p <= k < n + 1`).
fn insert_ivl(u: &mut Vec<f64>, q: &mut Vec<[Ivl; 3]>, p: usize, knot: f64) -> Option<()> {
    let k = u.iter().rposition(|&x| x <= knot)?;
    if k < p || k + 1 >= u.len().checked_sub(p)? {
        return None;
    }
    let mut next: Vec<[Ivl; 3]> = Vec::new();
    for i in 0..=q.len() {
        let point = if i + p <= k {
            *q.get(i)?
        } else if i > k {
            *q.get(i.checked_sub(1)?)?
        } else {
            let ui = Ivl::from(*u.get(i)?);
            let a = (Ivl::from(knot) - ui) / (Ivl::from(*u.get(i + p)?) - ui);
            let b = Ivl::from(1.0) - a;
            let [x1, y1, z1] = *q.get(i)?;
            let [x0, y0, z0] = *q.get(i.checked_sub(1)?)?;
            [a * x1 + b * x0, a * y1 + b * y0, a * z1 + b * z0]
        };
        next.push(point);
    }
    *q = next;
    let mut grown: Vec<f64> = u.iter().take(k + 1).copied().collect();
    grown.push(knot);
    grown.extend(u.iter().skip(k + 1));
    *u = grown;
    Some(())
}

/// The largest distance between paired enclosed points, the upper end of its enclosure;
/// `None` when the counts differ or the bound is not finite.
fn farthest_pair(a: &[[Ivl; 3]], b: &[[Ivl; 3]]) -> Option<f64> {
    if a.len() != b.len() {
        return None;
    }
    let mut worst = 0.0_f64;
    for ([x0, y0, z0], [x1, y1, z1]) in a.iter().zip(b) {
        let (dx, dy, dz) = (*x0 - *x1, *y0 - *y1, *z0 - *z1);
        let d = (dx * dx + dy * dy + dz * dz).sqrt().hi;
        if !d.is_finite() {
            return None;
        }
        worst = worst.max(d);
    }
    Some(worst)
}

/// Inserts every knot of `target` (sorted) that `(u, q)` holds fewer times, by
/// [`insert_ivl`]; `None` when an insertion fails.
fn refine_ivl(u: &mut Vec<f64>, q: &mut Vec<[Ivl; 3]>, p: usize, target: &[f64]) -> Option<()> {
    let mut i = 0;
    while let Some(&t) = target.get(i) {
        let want = target.iter().skip(i).take_while(|&&x| x == t).count();
        let have = u.iter().filter(|&&x| x == t).count();
        for _ in have..want {
            insert_ivl(u, q, p, t)?;
        }
        i += want;
    }
    Some(())
}

/// The knot values of `a` and `b` merged, each as many times as the one holding it more
/// often.
pub fn knot_union(a: &[f64], b: &[f64]) -> Vec<f64> {
    let mut all: Vec<f64> = a.iter().chain(b).copied().collect();
    cad_geom::sort::f64_total(&mut all);
    all.dedup();
    let mut out = Vec::new();
    for t in all {
        let n = a
            .iter()
            .filter(|&&x| x == t)
            .count()
            .max(b.iter().filter(|&&x| x == t).count());
        out.extend(core::iter::repeat_n(t, n));
    }
    out
}

/// Not upstream: an upper bound on the distance, at every parameter of `piece`, between
/// the non-rational curve `piece` and `parent` over the piece's parameter interval
/// `[a, b]` (a piece cut from `parent`, e.g. by [`BSplineCurve::create_by_split_curve`],
/// which [`BSplineCurve::trim`]'s end-span cleanup may reshape). In rounded interval
/// arithmetic ([`insert_ivl`]), `a` and `b` are inserted into `parent` to multiplicity
/// `p`, and its control points over `[a, b]` taken; both nets are then refined to the
/// union of their knots. With one knot vector, one basis (non-negative, summing to one)
/// holds for both, so the curves differ by at most the largest distance between paired
/// control points, rounded up. `None` when a curve is rational or has no NURB form, the
/// degrees, dimensions or refined knot vectors differ, or a bound is not finite. The
/// loops are bounded by the knot and point counts.
pub(crate) fn piece_moves_at_most(parent: &BSplineCurve, piece: &BSplineCurve) -> Option<f64> {
    let (whole, part) = (parent.nurb.as_ref()?, piece.nurb.as_ref()?);
    let p = whole.degree();
    let planar = whole.cpts().first()?.z == NOZ;
    if part.degree() != p {
        return None;
    }
    let (a, b) = (*part.knots().first()?, *part.knots().last()?);
    let mut u: Vec<f64> = whole.knots().to_vec();
    let mut q = ivl_points(whole, planar)?;
    for t in [a, b] {
        let have = u.iter().filter(|&&x| x == t).count();
        for _ in have..p {
            insert_ivl(&mut u, &mut q, p, t)?;
        }
    }
    // the net over [a, b]: s the last a, f the first b
    let s = u.iter().rposition(|&x| x == a)?;
    let f = u.iter().position(|&x| x == b)?;
    let first = s.checked_sub(p)?;
    let mut sub_u = vec![a];
    sub_u.extend(u.get(first + 1..f.checked_add(p)?)?);
    sub_u.push(b);
    let mut sub_q: Vec<[Ivl; 3]> = q.get(first..f)?.to_vec();
    if sub_u.len() != sub_q.len() + p + 1 {
        return None;
    }
    let mut piece_u: Vec<f64> = part.knots().to_vec();
    let mut piece_q = ivl_points(part, planar)?;
    let target = knot_union(&sub_u, &piece_u);
    refine_ivl(&mut sub_u, &mut sub_q, p, &target)?;
    refine_ivl(&mut piece_u, &mut piece_q, p, &target)?;
    if sub_u != piece_u {
        return None;
    }
    farthest_pair(&sub_q, &piece_q)
}

/// A copy of the NURB of `curve` (`sm_CreateNlibCurve`: `N_AllocCrvAndArrays` +
/// `N_CrvCopy`).
fn nlib_curve(curve: &BSplineCurve, operation: &'static str) -> Result<Curve> {
    Ok(nurb_of(curve, operation)?.clone())
}

// ---- back-edges -------------------------------------------------------------------

/// `SmBSplineCurve::IsIntersectorApprox`: degree 3 and `IsPiecewiseC0`.
fn is_intersector_approx(curve: &BSplineCurve) -> Result<bool> {
    curve.is_intersector_approx()
}

/// `SmBSplineCurve::DegreeElevate`.
fn degree_elevate(curve: &mut BSplineCurve, new_degree: usize) -> Result<()> {
    curve.degree_elevate(new_degree)
}

/// `SmCurve::ApproximateLength` of `curve` over `interval` with `samples` samples.
fn approximate_length(
    k: &Kernel,
    curve: &BSplineCurve,
    interval: &Extent1d,
    samples: usize,
) -> Result<f64> {
    Ok(crate::curve::curve::p2::approximate_length(k, curve, interval, samples, false)?.0)
}

/// `SmSurface::LocalPointSolve(domain, SM_SO_MINIMIZE, point, guess, found, sol)`:
/// whether an answer was found, the solution value and the parameters of
/// `sol.m_vStart`.
fn surface_local_point_solve<S: SurfaceEvaluate>(
    k: &Kernel,
    surface: &S,
    domain: &Extent2d,
    point: Point3,
    guess: Vec2,
) -> Result<(bool, f64, Vec2)> {
    surface.local_point_solve_minimize(k, domain, point, guess)
}

/// `SmSurface::Evaluate(uv, 1, 1, TRUE, TRUE, TRUE, vals)`: `vals[i][j]` is the
/// derivative `i` times in `u` and `j` times in `v`.
fn surface_evaluate<S: SurfaceEvaluate>(
    k: &Kernel,
    surface: &S,
    uv: Vec2,
) -> Result<[[Vec3; 2]; 2]> {
    let d = surface.evaluate(
        k,
        uv,
        1,
        1,
        EvaluateFlags {
            only_upper_half: true,
            ..EvaluateFlags::default()
        },
    )?;
    let at = |i: usize, j: usize| -> Result<Vec3> {
        d.get(i)
            .and_then(|r| r.get(j))
            .copied()
            .ok_or_else(|| invalid(OP_THROUGH, "short surface evaluation"))
    };
    // [1][1] is not computed (upper half only): upstream leaves it untouched
    Ok([[at(0, 0)?, at(0, 1)?], [at(1, 0)?, Vec3::UNDEF]])
}

/// `smsurf_DropVectors(su, sv, 1, &vec, &uv_vec)`: `vec` in the tangent plane's
/// `(su, sv)` coordinates.
fn surface_drop_vector(su: Vec3, sv: Vec3, vec: Vec3) -> Result<Vec2> {
    drop_vectors(su, sv, &[vec])?
        .first()
        .copied()
        .ok_or_else(|| invalid(OP_THROUGH, "no dropped vector"))
}

// ---- free functions -----------------------------------------------------------------

/// Non-rational curve of degree `deg` (2 to 4) approximating a circular arc
/// (`sm_ApproxCircArc`): the radial error is `tol` (`kind` [`ToleranceKind::Relative`]:
/// percent of the radius; [`ToleranceKind::Absolute`]: a distance), the number of
/// control points comes from [`calc_num_cpts_to_approx_arc`] (at least `deg`) unless
/// `num_control_points` gives it. The axes are normalised and the end points are the
/// given ones or the points on the circle.
///
/// # Errors
///
/// `InvalidInput` ([`BARE_FLAG_REASON`]) for a degree outside 2 to 4, a radius `<= 0`
/// or equal angles; the errors of [`calc_num_cpts_to_approx_arc`], [`normalize`] and
/// [`approx_circ_arc_with_crv_data`] (`NL_INP_ERR` for fewer than `deg + 1` given
/// control points).
pub fn approx_circ_arc(
    arc: &CircArcSpec,
    deg: usize,
    tol: f64,
    kind: ToleranceKind,
    num_control_points: Option<u64>,
) -> Result<Curve> {
    let bare = || invalid(OP_ARC_FIT, BARE_FLAG_REASON);
    let rad = arc.radius;
    let as_ = arc.start_angle;
    let mut ae = arc.end_angle;
    let mut tol = tol;

    // Check for errors on input
    if !(2..=4).contains(&deg) {
        return Err(bare());
    }
    if rad <= 0.0 || as_ == ae {
        return Err(bare());
    }

    // Get number of control points required for fit
    if ae < as_ {
        ae += 360.0;
    }
    let sweep = ae - as_;
    if kind == ToleranceKind::Absolute {
        tol = 100.0 * (tol / rad);
    }

    let nc: i64 = match num_control_points {
        None => {
            let nc = calc_num_cpts_to_approx_arc(tol, sweep, deg, None)?;
            if nc < deg as i64 {
                deg as i64
            } else {
                nc
            }
        }
        // ULONG - 1 as NL_INDEX: 0 gives -1
        Some(count) => count as i64 - 1,
    };

    // Now fit nonrational curve to circle data
    let (x, _) = normalize(arc.x)?;
    let (y, _) = normalize(arc.y)?;
    let cen = arc.center;

    let rs = match arc.start {
        None => {
            let dd = as_ * (PI / 180.0);
            translate_sum2_pts(cen, rad * det::cos(dd), x, rad * det::sin(dd), y)
        }
        Some(p) => p,
    };
    let re = match arc.end {
        None => {
            if sweep == 360.0 {
                rs
            } else {
                let dd = ae * (PI / 180.0);
                translate_sum2_pts(cen, rad * det::cos(dd), x, rad * det::sin(dd), y)
            }
        }
        Some(p) => p,
    };

    // N_ApproxCircArcWithCrvData rejects nc < deg first (a negative nc included)
    let nc = usize::try_from(nc).map_err(|_| {
        SolidError::nurbs(
            "nurbs::crv_approx::approx_circ_arc_with_crv_data",
            NurbsFailure::Input,
        )
    })?;
    let data = CircArcData {
        center: cen,
        x,
        y,
        radius: rad,
        start_angle: as_,
        end_angle: ae,
        start: rs,
        end: re,
    };
    approx_circ_arc_with_crv_data(&data, deg, nc)
}

// ---- SmBSplineCurve methods -----------------------------------------------------------

impl BSplineCurve {
    /// Replaces the NURB by a compact copy of `cur` with fixed-up knots (upstream's
    /// swap with `SmBSplineCurve(GetDim(), &cur)`); the other members stay.
    fn swap_in_nurb(&mut self, cur: &Curve) {
        let tmp = Self::from_gw_nurb(self.dim, cur);
        self.nurb = tmp.nurb;
    }

    /// The curve reparametrised linearly onto `ivl`: its knots rescaled, its control points
    /// as they are, so every point of it stays (`N_CrvReparam`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB; those of the reparametrisation.
    pub(crate) fn reparam_to(&mut self, ivl: &Extent1d) -> Result<()> {
        let mut cur = self.nurb_mut(OP_TRIM)?.clone();
        cur.reparam(ivl.min(), ivl.max())
            .map_err(SolidError::nurbs_routine(OP_TRIM))?;
        self.swap_in_nurb(&cur);
        Ok(())
    }

    /// The NURB, mutable (`GetOrCreateGwNurbPointer`).
    fn nurb_mut(&mut self, operation: &'static str) -> Result<&mut Curve> {
        self.nurb
            .as_mut()
            .ok_or_else(|| SolidError::b_spline(operation, BSplineFailure::NoNurbsForm))
    }

    /// Cubic non-rational approximation of a circular arc of `radius` from
    /// `start_angle` to `end_angle` (degrees, counter-clockwise from the X axis of
    /// `frame`, in its XY plane) within `tol_percent_radius` percent of the radius
    /// (`ApproximateArc`). A sweep within `1e-10` of 90 degrees is made exactly 90.
    /// `num_control_points` fixes the control point count. A 2D result
    /// (`dim == 2`) drops `z`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when [`approx_circ_arc`] fails.
    pub fn approximate_arc(
        dim: u64,
        num_control_points: Option<u64>,
        frame: &Axis2Placement,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        tol_percent_radius: f64,
    ) -> Result<Self> {
        let deg = 3;
        let tol = tol_percent_radius;
        let rad = radius;
        let as_ = start_angle;
        let mut ae = end_angle;

        // GWC??? I don't see what's being done with this change in arc size
        if (ae - as_ - 90.0).abs() < 1.0e-10 {
            ae = as_ + 90.0;
        }

        // Build approximation to arc - but without specifying exact endPoint values.
        let spec = CircArcSpec {
            center: frame.origin(),
            x: frame.x_axis(),
            y: frame.y_axis(),
            radius: rad,
            start_angle: as_,
            end_angle: ae,
            start: None,
            end: None,
        };
        let mut cur = approx_circ_arc(&spec, deg, tol, ToleranceKind::Relative, num_control_points)
            .map_err(SolidError::nurbs_routine(OP_ARC))?;

        // preserve 2D curves
        if dim == 2 {
            cur.to_2d();
        }

        Ok(Self::from_gw_nurb(dim, &cur))
    }

    /// Cubic non-rational approximation of this rational curve within `tol`
    /// (`ApproximateRationalCurve`, `N_ApproxNurbsWithNonRatCrv` with inherited
    /// parameters and end tangents kept); a 3D curve.
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB, for a non-rational curve, or when the approximation
    /// fails.
    pub fn approximate_rational_curve(&self, tol: f64) -> Result<Self> {
        // input check - only run on rational BSplineCurves
        if !self
            .is_rational()
            .map_err(SolidError::nurbs_routine(OP_RAT))?
        {
            return Err(SolidError::b_spline(OP_RAT, BSplineFailure::NotRational));
        }
        let cur_this = nurb_of(self, OP_RAT)?;
        let deg = 3;
        let cur_new =
            approx_nurbs_with_non_rat_crv(cur_this, tol, deg, ParamSource::Inherited, true)
                .map_err(SolidError::nurbs_routine(OP_RAT))?;
        Ok(Self::from_gw_nurb(3, &cur_new))
    }

    /// Cubic B-spline approximation of a helix (`CreateHelixSegment`, through
    /// `N_CrvApproxSpiral`), placed by `spec.frame`; its form is `HelicalArc`. Where
    /// the fit stops at its span cap out of tolerance, the helix is interpolated at
    /// more equal-angle spans, up to `HELIX_SPAN_LIMIT` (65,536).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a height below `-SM_EFF_ZERO`, a negative radius or fewer
    /// than `SM_EFF_ZERO` turns (also for NaN); `SM_ERR` when the approximation fails.
    pub fn create_helix_segment(spec: &HelixSpec) -> Result<Self> {
        // check input
        let check = |ok: bool| {
            if ok {
                Ok(())
            } else {
                Err(invalid(OP_HELIX, "bad helix dimension"))
            }
        };
        check(spec.height >= -EFF_ZERO)?;
        check(spec.radius_start >= 0.0)?;
        check(spec.radius_end >= 0.0)?;
        check(spec.num_turns >= EFF_ZERO)?;

        // Build the helical approximation
        let spiral = SpiralSpec {
            height: spec.height,
            rad0: spec.radius_start,
            rad1: spec.radius_end,
            num_turns: spec.num_turns,
            hand: Hand::from_flag(i64::from(spec.right_handed)),
            num_points: 0,
            tol: spec.approx_tol,
        };
        let mut res = approx_spiral(&spiral).map_err(SolidError::nurbs_routine(OP_HELIX))?;

        // The fit stops at `NL_CCPLIM - 6` spans whatever its tolerance asks, so a long
        // helix came back out of tolerance (#30906). Past that cap, interpolate at more
        // equal-angle spans: the cubic's deviation falls as `spans^-4`, so the count is
        // scaled by the fourth root of twice the deviation over the tolerance (half the
        // tolerance as the target, since the fit checks the radius at span midpoints
        // only), up to `HELIX_SPAN_LIMIT`.
        let tol = spec.approx_tol.max(10.0 * MODEL_TOL); // the fitter's own floor
        loop {
            let spans = res.curve.knots().len().saturating_sub(7); // clamped cubic
            if res.tol.is_nan() || res.tol < tol || spans >= HELIX_SPAN_LIMIT {
                break;
            }
            let scale = (2.0 * res.tol / tol).sqrt().sqrt();
            // `as usize` saturates; the minimum makes every pass add spans.
            let next = ((spans as f64 * scale).ceil() as usize)
                .max(spans + 1)
                .min(HELIX_SPAN_LIMIT);
            res = approx_spiral(&SpiralSpec {
                num_points: i64::try_from(next + 1).unwrap_or(i64::MAX),
                ..spiral
            })
            .map_err(SolidError::nurbs_routine(OP_HELIX))?;
        }

        // Build SMLib Curve from NLib Curve
        let mut new_curve = Self::from_gw_nurb(3, &res.curve);

        // position helix (status ignored upstream)
        let _ = new_curve.transform(&spec.frame, None);

        new_curve.form = BSplineCurveForm::HelicalArc;
        Ok(new_curve)
    }

    /// The curve extended to the parameter `parameter` with continuity `continuity`
    /// ([`ContinuityType::G1`] linear, [`ContinuityType::G1G2`] with second
    /// derivative, [`ContinuityType::CInfinity`] polynomial) (`CreateExtendedCurve`,
    /// through `N_CrvEvalUnboundedPtsAndDerivs`). Without `precise` a parameter outside
    /// the natural interval moves one interval length further out. `None` when the
    /// parameter is inside the interval (nothing to extend); a G1-closed curve comes
    /// back unextended (it is evaluated periodically).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB, for another continuity, or when the extension fails.
    pub fn create_extended_curve(
        &self,
        parameter: f64,
        continuity: ContinuityType,
        precise: bool,
    ) -> Result<Option<Self>> {
        self.extend_to(parameter, continuity, precise, Closure::Tested, OP_EXT)
    }

    /// The curve continued to the parameter `parameter` as the polynomials of its end spans
    /// (`C-infinity`), for a curve read as a function of its parameter, such as a radius law
    /// (solidcore's, #2706). It is [`BSplineCurve::create_extended_curve`] with
    /// [`ContinuityType::CInfinity`] and a precise extension, the same path, except that the
    /// curve is never taken as closed ([`Closure::Open`]): a function of its parameter does
    /// not wrap round, so its ends are not tested for G1 closure, a test that has no answer
    /// where an end's derivative vanishes (a curve that is one point). `None` when the
    /// parameter is inside the interval (nothing to extend).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB, or when the extension fails.
    pub fn create_continued_curve(&self, parameter: f64) -> Result<Option<Self>> {
        self.extend_to(
            parameter,
            ContinuityType::CInfinity,
            true,
            Closure::Open,
            OP_CONTINUE,
        )
    }

    /// `CreateExtendedCurve`'s body, the one extension of [`BSplineCurve::create_extended_curve`]
    /// and [`BSplineCurve::create_continued_curve`]: `closure` says whether the curve is
    /// tested for G1 closure, `op` names the caller in its errors.
    fn extend_to(
        &self,
        parameter: f64,
        continuity: ContinuityType,
        precise: bool,
        closure: Closure,
        op: &'static str,
    ) -> Result<Option<Self>> {
        // get curve interval
        let ivl = self.natural_interval();
        let mut parameter = parameter;

        // when bPreciseExtension == 0 - extend dParameter value by curve's interval amount
        if !precise {
            if parameter < ivl.min() {
                parameter -= ivl.max() - ivl.min();
            } else if parameter > ivl.max() {
                parameter += ivl.max() - ivl.min();
            }
        }

        let cur = nurb_of(self, op)?;
        let t = parameter;
        let ndr = 0;
        let gflg = extension_continuity(continuity, op)?;

        // NLIB eval curve at t,
        // side effect: create extended curve in ecur when t is outside curve interval
        let mut state = UnboundedEval {
            closure,
            ..UnboundedEval::default()
        };
        cur.eval_unbounded_pts_and_derivs(t, ndr, gflg, &mut state)
            .map_err(SolidError::nurbs_routine(op))?;

        // build output: new SMBSplineCurve object from ecur
        Ok(state.ext.map(|ecur| Self::from_gw_nurb(self.dim, &ecur)))
    }

    /// The curve extended at `end` by about the arc length `distance` with continuity
    /// `continuity` (as [`BSplineCurve::create_extended_curve`])
    /// (`CreateExtendedCurve`, distance overload, through `N_CrvExtendByDist`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB, for another continuity, or when the extension fails.
    pub fn create_extended_curve_by_distance(
        &self,
        distance: f64,
        end: CurveEnd,
        continuity: ContinuityType,
    ) -> Result<Option<Self>> {
        let cur = nurb_of(self, OP_EXT_DIST)?;
        let dist = distance;
        let gflg = extension_continuity(continuity, OP_EXT_DIST)?;

        let ecur = cur
            .extend_by_dist(dist, ToleranceKind::Absolute, end, gflg)
            .map_err(SolidError::nurbs_routine(OP_EXT_DIST))?;

        // build output: new SMBSplineCurve object from ecur
        Ok(Some(Self::from_gw_nurb(self.dim, &ecur)))
    }

    /// A curve of dimension `dim` (2 or 3) and degree `degree` interpolating `points`
    /// (`CreateInterpolatingCurve`), with parameters by `par`:
    /// - degree 1 and two points: the line segment;
    /// - one vector per point (more than two points; degree 2 or 3): first derivatives
    ///   at every point (`ignore_vector_magnitude`: only their directions);
    /// - two vectors: start and end first derivatives, plus the second (and third)
    ///   derivatives from `more_vectors[0..2]` (`[2..4]`), raising the degree to 3 (4);
    /// - one vector: the start first derivative, plus the second from
    ///   `more_vectors[0]`;
    /// - no vectors: plain interpolation.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for another dimension or vector count, a degree outside the branch's
    /// range, or when the fit fails; the errors of
    /// [`BSplineCurve::create_line_segment`].
    pub fn create_interpolating_curve(
        par: ParamMethod,
        dim: u64,
        degree: usize,
        points: &[Point3],
        vectors: &[Vec3],
        more_vectors: Option<&[Vec3]>,
        ignore_vector_magnitude: bool,
    ) -> Result<Self> {
        Self::create_interpolating_curve_with_params(
            par,
            dim,
            degree,
            points,
            vectors,
            more_vectors,
            ignore_vector_magnitude,
            None,
        )
    }

    /// [`BSplineCurve::create_interpolating_curve`] with optional parameters of the
    /// points (SolidCraft fork `cpOptParams` of `CreateInterpolatingCurve`). With
    /// `params`, one per point and strictly increasing, the end-derivative branches
    /// (no vectors, a start vector, start and end vectors, with their higher
    /// derivatives) interpolate at them in place of `par`, the end derivatives taken
    /// with respect to them, and degree 1 with two points is no longer the line
    /// segment shortcut. `None` is [`BSplineCurve::create_interpolating_curve`].
    ///
    /// # Errors
    ///
    /// Those of [`BSplineCurve::create_interpolating_curve`]; `InvalidInput`
    /// (`SM_ERR_INVALID_INPUT`) when `params` is given with a length other than the
    /// point count, with one vector per point (more than two points), or not strictly
    /// increasing.
    pub fn create_interpolating_curve_with_params(
        par: ParamMethod,
        dim: u64,
        degree: usize,
        points: &[Point3],
        vectors: &[Vec3],
        more_vectors: Option<&[Vec3]>,
        ignore_vector_magnitude: bool,
        params: Option<&[f64]>,
    ) -> Result<Self> {
        const OP: &str = OP_INTERP_CRV;
        let mut degree = degree;

        if degree == 1 && points.len() == 2 && params.is_none() {
            let p0 = vec_at(points, 0, OP)?;
            let p1 = vec_at(points, 1, OP)?;
            return Self::create_line_segment(dim, p0, p1);
        }

        if dim != 2 && dim != 3 {
            return Err(SolidError::b_spline(
                OP,
                BSplineFailure::DimensionNot2Or3 { dim },
            ));
        }

        let more = more_vectors.unwrap_or(&[]);

        // SolidCraft change: the given parameters, one per point, strictly increasing
        if let Some(u) = params {
            if u.len() != points.len() || (vectors.len() == points.len() && points.len() > 2) {
                return Err(SolidError::invalid_input(
                    OP,
                    "parameters: one per point, not with a vector per point",
                ));
            }
            if u.windows(2).any(|w| !matches!(w, [a, b] if b > a)) {
                return Err(SolidError::invalid_input(
                    OP,
                    "parameters not strictly increasing",
                ));
            }
        }
        // the end-derivative interpolation, at the given parameters or by the parametrization
        let fit_high_derivs = |ds: &[Vec3], de: &[Vec3], degree: usize| match params {
            Some(u) => interp_high_derivs_params(points, degree, ds, de, u),
            None => interp_high_derivs(points, degree, ds, de, par),
        };

        // branch to construct new gw_CURVE
        let cur = if vectors.len() == points.len() && points.len() > 2 {
            if degree != 2 && degree != 3 {
                return Err(SolidError::b_spline(
                    OP,
                    BSplineFailure::DegreeOutside {
                        given: degree as i64,
                        min: 2,
                        max: 3,
                    },
                ));
            }
            let mut d = vectors.to_vec();
            let vec = if ignore_vector_magnitude {
                VectorKind::Tangent
            } else {
                VectorKind::Derivative
            };
            interp_first_derivs(points, &mut d, degree, vec, par)
                .map_err(SolidError::nurbs_routine(OP))?
        } else if vectors.len() == 2 {
            if !(2..=MAX_DEGREE).contains(&degree) {
                return Err(SolidError::b_spline(
                    OP,
                    BSplineFailure::DegreeOutside {
                        given: degree as i64,
                        min: 2,
                        max: MAX_DEGREE as i64,
                    },
                ));
            }
            let mut ds = vec![vec_at(vectors, 0, OP)?];
            let mut de = vec![vec_at(vectors, 1, OP)?];
            if more_vectors.is_some() && more.len() > 1 {
                ds.push(vec_at(more, 0, OP)?);
                de.push(vec_at(more, 1, OP)?);
                if degree <= 2 {
                    degree = 3;
                }
                if more.len() > 3 {
                    ds.push(vec_at(more, 2, OP)?);
                    de.push(vec_at(more, 3, OP)?);
                    if degree <= 3 {
                        degree = 4;
                    }
                }
            }
            fit_high_derivs(&ds, &de, degree).map_err(SolidError::nurbs_routine(OP))?
        } else if vectors.len() == 1 {
            // Start Vector
            let mut ds = vec![vec_at(vectors, 0, OP)?];
            if more_vectors.is_some() && !more.is_empty() {
                ds.push(vec_at(more, 0, OP)?);
            }
            fit_high_derivs(&ds, &[], degree).map_err(SolidError::nurbs_routine(OP))?
        } else if vectors.is_empty() {
            fit_high_derivs(&[], &[], degree).map_err(SolidError::nurbs_routine(OP))?
        } else {
            return Err(SolidError::b_spline(
                OP,
                BSplineFailure::TooManyVectors {
                    given: vectors.len(),
                },
            ));
        };

        // construct output from new gw_CURVE
        Ok(Self::from_gw_nurb(dim, &cur))
    }

    /// A curve of dimension `dim` (not checked, as upstream) and degree `degree` with
    /// `num_points` control points approximating `points` in the least-squares sense
    /// (`CreateApproximatingCurve`, through `N_FitCrvApproxDerivs`), with parameters by
    /// `par`:
    /// - two vectors: start and end first derivatives, plus the second (and third)
    ///   derivatives from `more_vectors[0..2]` (`[2..4]`);
    /// - one vector: the start first derivative, plus the second from `more_vectors[0]`
    ///   and the third from `more_vectors[2]` (the documented layout: `[0]`/`[1]` start /
    ///   end second derivatives, `[2]`/`[3]` start / end third; read only when present);
    /// - no vectors: no derivative constraints.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for more than two vectors, a degree outside `2..=MAX_DEGREE` with two or
    /// no vectors, no control points asked for, or when the fit fails.
    pub fn create_approximating_curve(
        num_points: usize,
        par: ParamMethod,
        dim: u64,
        degree: usize,
        points: &[Point3],
        vectors: &[Vec3],
        more_vectors: Option<&[Vec3]>,
    ) -> Result<Self> {
        const OP: &str = OP_APPROX_CRV;
        // n = lNumPoints - 1 is -1 for no control points: N_FitCrvApproxDerivs' p > n
        let n = num_points
            .checked_sub(1)
            .ok_or_else(|| SolidError::b_spline(OP, BSplineFailure::NoControlPoints))?;
        let p = degree;

        // option 1: given two end tangents as constraints
        let cur = if vectors.len() == 2 {
            // check input - range on degree
            if !(2..=MAX_DEGREE).contains(&degree) {
                return Err(SolidError::b_spline(
                    OP,
                    BSplineFailure::DegreeOutside {
                        given: degree as i64,
                        min: 2,
                        max: MAX_DEGREE as i64,
                    },
                ));
            }
            // Ds[1] = vectors[0], De[1] = vectors[1]
            let mut ds = vec![vec_at(vectors, 0, OP)?];
            let mut de = vec![vec_at(vectors, 1, OP)?];
            // when given, the 2nd (and 3rd) derivatives
            if let Some(more) = more_vectors.filter(|m| m.len() > 1) {
                ds.push(vec_at(more, 0, OP)?);
                de.push(vec_at(more, 1, OP)?);
                if more.len() > 3 {
                    ds.push(vec_at(more, 2, OP)?);
                    de.push(vec_at(more, 3, OP)?);
                }
            }
            approx_end_derivs(points, &ds, &de, n, p, par).map_err(SolidError::nurbs_routine(OP))?
        }
        // option 2: given one Vector as constraint
        else if vectors.len() == 1 {
            let mut ds = vec![vec_at(vectors, 0, OP)?];
            if let Some(more) = more_vectors.filter(|m| !m.is_empty()) {
                ds.push(vec_at(more, 0, OP)?);
                if more.len() > 2 {
                    ds.push(vec_at(more, 2, OP)?);
                }
            }
            approx_end_derivs(points, &ds, &[], n, p, par).map_err(SolidError::nurbs_routine(OP))?
        }
        // option 3: no Vectors to interpolate
        else if vectors.is_empty() {
            if !(2..=MAX_DEGREE).contains(&degree) {
                return Err(SolidError::b_spline(
                    OP,
                    BSplineFailure::DegreeOutside {
                        given: degree as i64,
                        min: 2,
                        max: MAX_DEGREE as i64,
                    },
                ));
            }
            approx_end_derivs(points, &[], &[], n, p, par).map_err(SolidError::nurbs_routine(OP))?
        } else {
            // unsupported option
            return Err(SolidError::b_spline(
                OP,
                BSplineFailure::TooManyVectors {
                    given: vectors.len(),
                },
            ));
        };

        // set output
        Ok(Self::from_gw_nurb(dim, &cur))
    }

    /// Splits knot spans (at their middle, inserting the new knot `multiplicity`
    /// times) until no span is more than `max_delta_factor` times longer than a
    /// neighbouring span (`DampenKnotSpacing`); the spans are compared on the unique
    /// knots.
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB or when the knot insertion fails;
    /// [`SolidError::NotConverged`] after [`DAMPEN_SPLIT_LIMIT`] splits;
    /// `InvalidInput` when the new knots do not fit in memory.
    pub fn dampen_knot_spacing(
        &mut self,
        max_delta_factor: f64,
        multiplicity: usize,
    ) -> Result<()> {
        let mut new_knots: Vec<f64> = Vec::new();
        let (mut knot_vector, _) = self
            .knots(None)
            .map_err(SolidError::nurbs_routine(OP_DAMPEN))?;
        let mut splits = 0usize;

        let mut done = false;
        while !done {
            done = true;
            let mut i = 0usize;
            while i + 1 < knot_vector.len() {
                // note: can't say sNewKnotVector.GetSize()-1
                let mut split = false;
                let span_size =
                    knot_at(&knot_vector, i + 1, OP_DAMPEN)? - knot_at(&knot_vector, i, OP_DAMPEN)?;
                if i > 0 {
                    // Look at size of previous span
                    let last_span_size = knot_at(&knot_vector, i, OP_DAMPEN)?
                        - knot_at(&knot_vector, i - 1, OP_DAMPEN)?;
                    if span_size / last_span_size > max_delta_factor {
                        split = true;
                    }
                }
                if i + 2 < knot_vector.len() {
                    // Look at size of next span
                    let next_span_size = knot_at(&knot_vector, i + 2, OP_DAMPEN)?
                        - knot_at(&knot_vector, i + 1, OP_DAMPEN)?;
                    if span_size / next_span_size > max_delta_factor {
                        split = true;
                    }
                }
                // See if we need to split this span
                if !split {
                    i += 1;
                    continue;
                }

                // Split the span
                splits += 1;
                if splits > DAMPEN_SPLIT_LIMIT {
                    return Err(SolidError::NotConverged {
                        operation: OP_DAMPEN,
                        iterations: DAMPEN_SPLIT_LIMIT as u32,
                    });
                }
                done = false;
                let split_knot = (knot_at(&knot_vector, i + 1, OP_DAMPEN)?
                    + knot_at(&knot_vector, i, OP_DAMPEN)?)
                    / 2.0;
                knot_vector.insert(i + 1, split_knot);
                let insert_point = new_knots
                    .iter()
                    .position(|&k| k > split_knot)
                    .unwrap_or(new_knots.len());
                // (InsertAt with a count; fallible, as the caller's multiplicity sizes it)
                new_knots.try_reserve(multiplicity).map_err(|_| {
                    SolidError::invalid_input(OP_DAMPEN, "new knots too large for memory")
                })?;
                new_knots.splice(
                    insert_point..insert_point,
                    core::iter::repeat_n(split_knot, multiplicity),
                );
                i += 1;
            }
        }

        if !new_knots.is_empty() {
            self.insert_knots(&new_knots)?;
        }
        Ok(())
    }

    /// Reduces the degree by one within `tol`, or (`max_reduce`) as far as possible
    /// (`DegreeReduction`, `N_CrvReduceDegreeOnce` / `N_CrvReduceDegree`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB, when the reduction fails, or when a single reduction
    /// is not within `tol`.
    pub fn degree_reduction(&mut self, tol: f64, max_reduce: bool) -> Result<()> {
        let cur_p = nurb_of(self, OP_DEG_RED)?;
        let cur_new = if max_reduce {
            cur_p
                .reduce_degree(tol)
                .map_err(SolidError::nurbs_routine(OP_DEG_RED))?
        } else {
            let red = cur_p
                .reduce_degree_once(tol)
                .map_err(SolidError::nurbs_routine(OP_DEG_RED))?;
            match red.curve {
                Some(c) => c,
                // a degree 1 curve has no lower degree
                None if cur_p.degree() <= 1 => {
                    return Err(SolidError::b_spline(
                        OP_DEG_RED,
                        BSplineFailure::DegreeTooLowToReduce {
                            degree: cur_p.degree(),
                        },
                    ))
                }
                // MSG(_T("Degree reduction failure"))
                None => {
                    return Err(SolidError::b_spline(
                        OP_DEG_RED,
                        BSplineFailure::DegreeNotReducible {
                            error: red.max_err,
                            tolerance: tol,
                        },
                    ))
                }
            }
        };
        self.swap_in_nurb(&cur_new);
        Ok(())
    }

    /// Removes every knot whose removal keeps the curve within `tol` of the current
    /// one, keeping the 1st to `highest_deriv_constraint`-th derivatives at both ends
    /// when `constrain_end_deriv` (`RemoveKnots`, `N_CrvRemoveKnotsDerivConstraints`;
    /// upstream's defaults are `false` and `0`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB or when the removal fails.
    pub fn remove_knots(
        &mut self,
        tol: f64,
        constrain_end_deriv: bool,
        highest_deriv_constraint: usize,
    ) -> Result<()> {
        let (constraints, der) = if constrain_end_deriv {
            (ConstrainedEnds::Both, highest_deriv_constraint)
        } else {
            (ConstrainedEnds::None, 0)
        };
        let cur_p = nurb_of(self, OP_REMOVE_KNOTS)?;
        let cur_new = cur_p
            .remove_knots_deriv_constraints(tol, constraints, der)
            .map_err(SolidError::nurbs_routine(OP_REMOVE_KNOTS))?;
        self.swap_in_nurb(&cur_new);
        Ok(())
    }

    /// Not upstream: removes the interior knot `knot` up to `times` times
    /// (`N_CrvRemoveKnot`, algorithm A5.8, stopping at the first removal its error
    /// estimate puts above `tol`), and keeps the `r` removals that pass only when a
    /// certified bound says the curve moved by at most `r * tol`. Returns `r`; `0`
    /// leaves the curve as it was.
    ///
    /// The certificate does not rest on A5.8's estimate (an exact-arithmetic bound with
    /// a numerically found basis maximum). The knot is inserted back `r` times into the
    /// result in rounded interval arithmetic (Boehm's algorithm). That encloses the
    /// control points of the result over the original knot vector, so the two curves
    /// share one basis, which is non-negative and sums to one: they differ nowhere by
    /// more than the largest distance between paired control points, enclosed the same
    /// way. A rational curve is left as it is: its basis depends on the weights, which a
    /// removal changes.
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB; those of the removal for a knot on or outside the ends.
    pub fn remove_knot_certified(&mut self, knot: f64, times: usize, tol: f64) -> Result<usize> {
        let cur_p = nurb_of(self, OP_REMOVE_CERT)?;
        if times == 0 || cur_p.cpts().iter().any(|c| c.w != NOW) {
            return Ok(0);
        }
        let removal = cur_p.remove_knot(knot, times, tol)?;
        let removed = removal.removed;
        if removed == 0 {
            return Ok(0);
        }
        // the result as it would be stored (its knots fixed up), so the bound is on it
        let candidate = Self::from_gw_nurb(self.dim, &removal.curve);
        let after = nurb_of(&candidate, OP_REMOVE_CERT)?;
        let Some(moved) = removal_moves_at_most(cur_p, after, knot, removed) else {
            return Ok(0);
        };
        let budget = (Ivl::from(removed as f64) * Ivl::from(tol)).hi;
        if moved.is_nan() || budget.is_nan() || moved > budget {
            return Ok(0);
        }
        self.nurb = candidate.nurb;
        Ok(removed)
    }

    /// Inserts the interior knot `knot` `times` times (`InsertOneKnot`,
    /// `N_CrvInsertKnot`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB or when the insertion fails (a knot on or outside the
    /// ends, or a multiplicity above the degree).
    pub fn insert_one_knot(&mut self, knot: f64, times: usize) -> Result<()> {
        let cur_p = nurb_of(self, OP_INS_ONE)?;
        let cur_new = cur_p
            .insert_knot(knot, times)
            .map_err(SolidError::nurbs_routine(OP_INS_ONE))?;
        self.swap_in_nurb(&cur_new);
        Ok(())
    }

    /// Makes a piecewise C0 cubic intersection curve interpolate `through` (with
    /// `tangent`, or its current tangent there) at about the parameter `*new_knot`,
    /// editing the matching UV trim curves on `surfaces` the same way
    /// (`SetIntersectionCurveThroughPoint`); `*new_knot` becomes the parameter used.
    /// Returns whether the curves were modified. `uv_points[i]` is the UV point of
    /// `through` on `surfaces[i]`, or `None` to project it; spans shorter than
    /// `min_span_percent` of the span are not created (an existing knot moves).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a curve that is not a cubic intersection approximation, a point off its
    /// surface, or a failed projection or knot insertion; `InvalidInput` for array
    /// lengths that do not match the curves; [`SolidError::Unported`] (see the module
    /// deviations).
    pub fn set_intersection_curve_through_point<S: SurfaceEvaluate>(
        &mut self,
        k: &Kernel,
        new_knot: &mut f64,
        through: Point3,
        tangent: Option<Vec3>,
        uv_curves: &mut [Self],
        surfaces: &[S],
        uv_points: &[Option<Vec2>],
        min_span_percent: f64,
    ) -> Result<bool> {
        const OP: &str = OP_THROUGH;

        // check state - Quit if the curve is not a piecewise C0, degree 3 curve
        if !is_intersector_approx(self)? {
            return Err(SolidError::b_spline(
                OP,
                BSplineFailure::NotIntersectionCurve,
            ));
        }

        // locals
        let interval = self.natural_interval();
        let uv_curve_count = uv_curves.len();
        let mut case: i64;
        let mut i_spn1: usize;
        let i_spn2: usize;
        let (degree, m_knots, mut pu) = {
            let crv = nurb_of(self, OP)?;
            (crv.degree(), crv.m(), crv.knots().to_vec())
        };

        // Find the target span containing or nearest to dNewKnot
        if *new_knot < interval.min() {
            i_spn1 = degree;
            case = 1;
        } else if *new_knot > interval.max() {
            i_spn1 = m_knots
                .checked_sub(degree + 1)
                .ok_or_else(|| invalid(OP, "knot vector too short"))?;
            case = 8;
        } else {
            // find the knot span, multiplicity, and nearest distance for dNewKnot
            // (the status is ignored upstream)
            let crv = nurb_of(self, OP)?;
            let kv = crv.knot_vector()?;
            i_spn1 = kv
                .find_span_and_mult(degree, *new_knot, Side::Left)
                .map_or(0, |(s, _)| s);
            case = 4;
        }

        // get the target span's size
        let u_s1 = knot_at(&pu, i_spn1, OP)?;
        let u_s1p = knot_at(&pu, i_spn1 + 1, OP)?;
        let span_interval = Extent1d::from_min_max(u_s1, u_s1p);
        let span_size = u_s1p - u_s1;

        // find the closest span boundary to dNewKnot,
        // boundary outward tangent vector, and displacement vector
        let mut near_knot_point = [Vec3::UNDEF; 2];
        let min_dist;
        let top_node;
        if (*new_knot - u_s1).abs() < (*new_knot - u_s1p).abs() {
            min_dist = (*new_knot - u_s1).abs();
            near_knot_point = eval2(self, u_s1, true, near_knot_point);
            near_knot_point[1] = -near_knot_point[1];
            top_node = false;
        } else {
            min_dist = (*new_knot - u_s1p).abs();
            near_knot_point = eval2(self, u_s1p, true, near_knot_point);
            top_node = true;
        }
        near_knot_point[1] = near_knot_point[1].unitize_or_z();
        let disp_vec = through - near_knot_point[0];

        // get span distance and 3d distance from nearest knot to through point
        let span_length = approximate_length(k, self, &span_interval, 5)?;
        let proj_dist_3d = near_knot_point[1].dot(disp_vec);

        // Use existing knots when adding a new knot would create a too small internal segment
        let move_knot = (min_dist / span_size < min_span_percent)
            && (proj_dist_3d > -0.01 * span_length)
            && (proj_dist_3d < 0.01);

        // classify the dNewKnot value into one of the cases
        let last_span = m_knots
            .checked_sub(degree + 1)
            .ok_or_else(|| invalid(OP, "knot vector too short"))?;
        case = if case == 1 && move_knot {
            2
        } else if case == 4 && move_knot && i_spn1 == degree && !top_node {
            3
        } else if case == 4 && move_knot && i_spn1 == last_span && top_node {
            6
        } else if case == 4 && move_knot {
            5
        } else if case == 8 && move_knot {
            7
        } else {
            case
        };

        // handle special case 5 when moving the bottom knot
        if case == 5 && !top_node {
            // move iSpn1 pointer down one interval
            i_spn1 = i_spn1
                .checked_sub(degree)
                .ok_or_else(|| invalid(OP, "span index out of range"))?;
        }

        // prepare a 3 point ThroughPoint array
        let mut pos_tang = [Vec3::UNDEF; 8];
        let new_tangent_index: usize;
        let mut uv_pos_tang = vec![Vec2::UNDEF; UV_VEC_COUNT * uv_curve_count];
        let scale1: f64;
        let scale2: f64;
        let mut param_array = [0.0; 3];
        let ku = |i: usize| knot_at(&pu, i, OP);

        match case {
            1 => {
                let add_knot = ku(i_spn1)?
                    + (ku(i_spn1 + 1)? - ku(i_spn1)?) * (ku(i_spn1)? - *new_knot)
                        / (ku(i_spn1 + 1)? - *new_knot);
                *new_knot = ku(i_spn1)?;

                param_array[0] = *new_knot; // to interpolate crThrough3dPoint
                param_array[1] = add_knot; // to interpolate current endPoint
                param_array[2] = ku(i_spn1 + 1)?;

                // scale CP spacing in 1st seg by ratio of segment sizes
                scale1 = (param_array[1] - param_array[0]) / (param_array[2] - param_array[1]);
                scale2 = 1.0;
                i_spn2 = i_spn1;

                pos_tang[0] = through;
                new_tangent_index = 1;
                [pos_tang[2], pos_tang[3]] =
                    eval2(self, param_array[0], true, [pos_tang[2], pos_tang[3]]);
                [pos_tang[4], pos_tang[5]] =
                    eval2(self, param_array[2], false, [pos_tang[4], pos_tang[5]]);
            }
            2 | 3 => {
                *new_knot = ku(i_spn1)?;
                param_array[0] = *new_knot;
                param_array[1] = ku(i_spn1 + 1)?;
                param_array[2] = param_array[1]; // unused - but initialized

                // scale CP spacing by change in arc length
                scale1 = (span_length - proj_dist_3d) / span_length;
                scale2 = 1.0;
                i_spn2 = i_spn1;

                pos_tang[0] = through;
                new_tangent_index = 1;
                [pos_tang[2], pos_tang[3]] =
                    eval2(self, param_array[1], false, [pos_tang[2], pos_tang[3]]);
                pos_tang[4] = pos_tang[2];
                pos_tang[5] = pos_tang[3];
            }
            4 => {
                param_array[0] = ku(i_spn1)?;
                param_array[1] = *new_knot;
                param_array[2] = ku(i_spn1 + 1)?;

                // scale CP spacing by parameter ratios
                scale1 = (param_array[1] - param_array[0]) / (param_array[2] - param_array[0]);
                scale2 = (param_array[2] - param_array[1]) / (param_array[2] - param_array[0]);
                i_spn2 = i_spn1;

                [pos_tang[0], pos_tang[1]] =
                    eval2(self, param_array[0], true, [pos_tang[0], pos_tang[1]]);
                pos_tang[2] = through;
                new_tangent_index = 3;
                [pos_tang[4], pos_tang[5]] =
                    eval2(self, param_array[2], false, [pos_tang[4], pos_tang[5]]);
            }
            5 => {
                param_array[0] = ku(i_spn1)?;
                param_array[1] = *new_knot;
                param_array[2] = ku(i_spn1 + 1 + degree)?;

                // scale CP spacing by change in param length
                scale1 = (param_array[1] - param_array[0]) / (ku(i_spn1 + 1)? - ku(i_spn1)?);
                scale2 = (param_array[2] - param_array[1])
                    / (ku(i_spn1 + 1 + degree)? - ku(i_spn1 + 1)?);
                i_spn2 = i_spn1 + degree;

                [pos_tang[0], pos_tang[1]] =
                    eval2(self, param_array[0], true, [pos_tang[0], pos_tang[1]]);
                pos_tang[2] = through;
                new_tangent_index = 3;
                [pos_tang[4], pos_tang[5]] =
                    eval2(self, param_array[2], false, [pos_tang[4], pos_tang[5]]);
            }
            6 | 7 => {
                *new_knot = ku(i_spn1 + 1)?;
                param_array[0] = ku(i_spn1)?;
                param_array[1] = *new_knot;
                param_array[2] = param_array[1]; // unused - but initialized

                // scale CP spacing by change in arc length
                scale1 = (span_length + proj_dist_3d) / span_length;
                scale2 = 1.0;
                i_spn2 = i_spn1;

                [pos_tang[0], pos_tang[1]] =
                    eval2(self, param_array[0], true, [pos_tang[0], pos_tang[1]]);
                pos_tang[2] = through;
                new_tangent_index = 3;
                pos_tang[4] = pos_tang[0];
                pos_tang[5] = pos_tang[1];
            }
            // case 8: the classification above leaves only the cases 1 to 8
            _ => {
                let add_knot = ku(i_spn1)?
                    + (ku(i_spn1 + 1)? - ku(i_spn1)?) * (ku(i_spn1)? - *new_knot)
                        / (ku(i_spn1 + 1)? - *new_knot);
                *new_knot = ku(i_spn1 + 1)?;

                param_array[0] = ku(i_spn1)?;
                param_array[1] = add_knot; // to interpolate current endPoint
                param_array[2] = *new_knot; // to interpolate crThrough3dPoint

                // scale CP spacing in 1st seg by ratio of segment sizes
                scale1 = 1.0;
                scale2 = (param_array[2] - param_array[1]) / (param_array[1] - param_array[0]);
                i_spn2 = i_spn1;

                [pos_tang[0], pos_tang[1]] =
                    eval2(self, param_array[0], true, [pos_tang[0], pos_tang[1]]);
                [pos_tang[2], pos_tang[3]] =
                    eval2(self, param_array[2], true, [pos_tang[2], pos_tang[3]]);
                pos_tang[4] = through;
                new_tangent_index = 5;
            }
        }

        // set the tangent value for the through point
        if let Some(t) = tangent {
            *pos_tang
                .get_mut(new_tangent_index)
                .ok_or_else(|| invalid(OP, "tangent index out of range"))? = t;
        } else {
            // current Tangent value at param value - allow OutOfBounds evaluations
            let saved = self.out_of_bounds_enabled;
            self.out_of_bounds_enabled = true;
            [pos_tang[6], pos_tang[7]] = eval2(self, *new_knot, true, [pos_tang[6], pos_tang[7]]);
            self.out_of_bounds_enabled = saved;
            *pos_tang
                .get_mut(new_tangent_index)
                .ok_or_else(|| invalid(OP, "tangent index out of range"))? = pos_tang[7];
        }

        // normalize the 3 tangent vectors (must have been initialised if unused)
        pos_tang[1] = pos_tang[1].unitize_or_z();
        pos_tang[3] = pos_tang[3].unitize_or_z();
        pos_tang[5] = pos_tang[5].unitize_or_z();

        // get the control point spacing for the segments being modified
        let lo1 = i_spn1
            .checked_sub(degree)
            .ok_or_else(|| invalid(OP, "span index out of range"))?;
        let lo2 = i_spn2
            .checked_sub(degree)
            .ok_or_else(|| invalid(OP, "span index out of range"))?;
        let (orig_cp_spacing1, orig_cp_spacing2) = {
            let pw = nurb_of(self, OP)?.cpts();
            (
                control_point_spacing(cpt_at(pw, lo1, OP)?, cpt_at(pw, lo1 + 1, OP)?),
                control_point_spacing(cpt_at(pw, lo2, OP)?, cpt_at(pw, lo2 + 1, OP)?),
            )
        };

        // UVCurve, segment2 spacing memory
        let mut uv_cp_spacing1: Vec<f64> = Vec::new();
        let mut uv_cp_spacing2: Vec<f64> = Vec::new();

        // for all UVCurves - set sUVPosTang array values
        for ii in 0..uv_curve_count {
            let off = UV_VEC_COUNT * ii;
            let uv_curve = uv_curves
                .get(ii)
                .ok_or_else(|| invalid(OP, "uv curve index out of range"))?;
            let surface = surfaces
                .get(ii)
                .ok_or_else(|| invalid(OP, "fewer surfaces than uv curves"))?;
            let uv_point = vec_at(uv_points, ii, OP)?;

            // for all three points
            let mut jj = 0usize;
            while jj < 3 {
                let param_jj = vec_at(&param_array, jj, OP)?;
                let pos_jj = vec_at(&pos_tang, 2 * jj, OP)?;
                let tan_jj = vec_at(&pos_tang, 2 * jj + 1, OP)?;
                // get Surface1 UV point - either as given or by projection
                let uv_slot = if let (true, Some(uv)) = (param_jj == *new_knot, uv_point) {
                    uv
                } else {
                    // evaluate UVCurve1 to get guess point for upcoming projection
                    // (the status is ignored upstream)
                    let guess_3d = uv_curve.evaluate_point(param_jj).unwrap_or(Vec3::UNDEF);

                    // project 3dPoint (sPosTang[2*jj]) to Surface1 near sUVGuessPoint
                    let guess = Vec2::new(guess_3d.x, guess_3d.y);
                    let domain = surface.natural_uv_domain_with_nurb(k)?;
                    let (_found, sol_value, sol_params) =
                        surface_local_point_solve(k, surface, &domain, pos_jj, guess)?;

                    // check and store the Surface1 answer
                    if sol_value > ON_SURFACE {
                        return Err(SolidError::b_spline(
                            OP,
                            BSplineFailure::PointOffSurface {
                                residual: sol_value,
                                tolerance: ON_SURFACE,
                            },
                        ));
                    }
                    sol_params
                };
                *uv_pos_tang
                    .get_mut(off + 2 * jj)
                    .ok_or_else(|| invalid(OP, "uv index out of range"))? = uv_slot;

                // get Surface values at UVpoints
                let vals = surface_evaluate(k, surface, uv_slot)?;

                // project unit 3D vector onto Surface plane
                let dropped = surface_drop_vector(vals[1][0], vals[0][1], tan_jj)?;

                // unitize the vector (a failed Unitize leaves it unchanged)
                let tan_slot = uv_pos_tang
                    .get_mut(off + 2 * jj + 1)
                    .ok_or_else(|| invalid(OP, "uv index out of range"))?;
                *tan_slot = dropped.unitize().unwrap_or(dropped);

                // get the control point spacing for the segments being modified
                let pw_uv = nurb_of(uv_curve, OP)?.cpts();
                uv_cp_spacing1.push(control_point_spacing(
                    cpt_at(pw_uv, lo1, OP)?,
                    cpt_at(pw_uv, lo1 + 1, OP)?,
                ));
                uv_cp_spacing2.push(control_point_spacing(
                    cpt_at(pw_uv, lo2, OP)?,
                    cpt_at(pw_uv, lo2 + 1, OP)?,
                ));

                // some cases only use two points
                if jj == 1 && (case == 2 || case == 3 || case == 6 || case == 7) {
                    jj += 1;
                }
                jj += 1;
            }
        }

        // modify the knot vector so that dNewKnot is the interpolating parameter
        let modified_curve = true;

        // new curves for cases 1, 4, 8 (the control points are edited there)
        let mut new_crv: Option<Curve> = None;
        let mut new_uv_crv: Vec<Curve> = Vec::new();

        match case {
            2 | 3 => {
                // move start Interval end-point params to dNewKnot
                let first = if i_spn1 == degree {
                    0
                } else {
                    i_spn1 + 1 - degree
                };
                for ii in first..=i_spn1 {
                    *pu.get_mut(ii)
                        .ok_or_else(|| invalid(OP, "knot index out of range"))? = *new_knot;
                    for uv_curve in uv_curves.iter_mut() {
                        let u = uv_curve.nurb_mut(OP)?.knots_mut();
                        *u.get_mut(ii)
                            .ok_or_else(|| invalid(OP, "knot index out of range"))? = *new_knot;
                    }
                }
                self.nurb_mut(OP)?.knots_mut().copy_from_slice(&pu);
            }
            5..=7 => {
                // move end Interval end-point params to dNewKnot
                let last = if i_spn1 == last_span {
                    i_spn1 + degree + 1
                } else {
                    i_spn1 + degree
                };
                let mut ii = last;
                while ii > i_spn1 {
                    *pu.get_mut(ii)
                        .ok_or_else(|| invalid(OP, "knot index out of range"))? = *new_knot;
                    for uv_curve in uv_curves.iter_mut() {
                        let u = uv_curve.nurb_mut(OP)?.knots_mut();
                        *u.get_mut(ii)
                            .ok_or_else(|| invalid(OP, "knot index out of range"))? = *new_knot;
                    }
                    ii -= 1;
                }
                self.nurb_mut(OP)?.knots_mut().copy_from_slice(&pu);
            }
            _ => {
                // cases 1, 4, 8: insert a new knot at 1st span's dParamArray[1] mid-point
                let crv = nurb_of(self, OP)?;
                new_crv = Some(
                    crv.insert_knot(param_array[1], degree)
                        .map_err(SolidError::nurbs_routine(OP))?,
                );
                for uv_curve in uv_curves.iter() {
                    let uvc = nurb_of(uv_curve, OP)?;
                    new_uv_crv.push(
                        uvc.insert_knot(param_array[1], degree)
                            .map_err(SolidError::nurbs_routine(OP))?,
                    );
                }
            }
        }

        // get the control point locations - for the first segment
        let mut p_1 = pos_tang[0];
        let mut p_4 = pos_tang[2];

        // scale mid ControlPoint spacing
        let mut d_1 = pos_tang[1] * orig_cp_spacing1 * scale1;
        let mut d_2 = pos_tang[3] * orig_cp_spacing1 * scale1;

        // mid-ControlPoint positions
        let mut p_2 = p_1 + d_1;
        let mut p_3 = p_4 - d_2;

        {
            let pw = match new_crv.as_mut() {
                Some(c) => c.cpts_mut(),
                None => self.nurb_mut(OP)?.cpts_mut(),
            };
            *cpt_mut(pw, lo1, OP)? = CPoint::new(p_1.x, p_1.y, p_1.z, NOW);
            *cpt_mut(pw, lo1 + 1, OP)? = CPoint::new(p_2.x, p_2.y, p_2.z, NOW);
            *cpt_mut(pw, lo1 + 2, OP)? = CPoint::new(p_3.x, p_3.y, p_3.z, NOW);
            *cpt_mut(pw, lo1 + 3, OP)? = CPoint::new(p_4.x, p_4.y, p_4.z, NOW);
        }

        // Do the same for every UVCurve
        for ii in 0..uv_curve_count {
            let off = UV_VEC_COUNT * ii;
            let puv_1 = vec_at(&uv_pos_tang, off, OP)?;
            let puv_4 = vec_at(&uv_pos_tang, off + 2, OP)?;
            let sp1 = vec_at(&uv_cp_spacing1, ii, OP)?;

            // scale UVCurve mid-CP spacing same as 3d curve
            let duv_1 = vec_at(&uv_pos_tang, off + 1, OP)? * sp1 * scale1;
            let duv_2 = vec_at(&uv_pos_tang, off + 3, OP)? * sp1 * scale1;

            // mid-ControlPoint positions
            let puv_2 = puv_1 + duv_1;
            let puv_3 = puv_4 - duv_2;

            let pw = if new_uv_crv.is_empty() {
                uv_curves
                    .get_mut(ii)
                    .ok_or_else(|| invalid(OP, "uv curve index out of range"))?
                    .nurb_mut(OP)?
                    .cpts_mut()
            } else {
                new_uv_crv
                    .get_mut(ii)
                    .ok_or_else(|| invalid(OP, "uv curve index out of range"))?
                    .cpts_mut()
            };
            let z_val = cpt_at(pw, lo1, OP)?.z;
            *cpt_mut(pw, lo1, OP)? = CPoint::new(puv_1.x, puv_1.y, z_val, NOW);
            *cpt_mut(pw, lo1 + 1, OP)? = CPoint::new(puv_2.x, puv_2.y, z_val, NOW);
            *cpt_mut(pw, lo1 + 2, OP)? = CPoint::new(puv_3.x, puv_3.y, z_val, NOW);
            *cpt_mut(pw, lo1 + 3, OP)? = CPoint::new(puv_4.x, puv_4.y, z_val, NOW);
        }

        // for all cases which require updating the control points for a 2nd segment
        if case == 1 || case == 4 || case == 5 || case == 8 {
            // get the control point locations - for the 2nd segment
            p_1 = pos_tang[2];
            p_4 = pos_tang[4];

            // scale mid-ControlPoint spacing
            d_1 = pos_tang[3] * orig_cp_spacing2 * scale2;
            d_2 = pos_tang[5] * orig_cp_spacing2 * scale2;

            // mid-ControlPoint positions
            p_2 = p_1 + d_1;
            p_3 = p_4 - d_2;

            {
                let pw = match new_crv.as_mut() {
                    Some(c) => c.cpts_mut(),
                    None => self.nurb_mut(OP)?.cpts_mut(),
                };
                *cpt_mut(pw, lo1 + 4, OP)? = CPoint::new(p_2.x, p_2.y, p_2.z, NOW);
                *cpt_mut(pw, lo1 + 5, OP)? = CPoint::new(p_3.x, p_3.y, p_3.z, NOW);
                *cpt_mut(pw, lo1 + 6, OP)? = CPoint::new(p_4.x, p_4.y, p_4.z, NOW);
            }

            // Do the same for every UVCurve
            for ii in 0..uv_curve_count {
                let off = UV_VEC_COUNT * ii;
                let puv_1 = vec_at(&uv_pos_tang, off + 2, OP)?;
                let puv_4 = vec_at(&uv_pos_tang, off + 4, OP)?;
                let sp2 = vec_at(&uv_cp_spacing2, ii, OP)?;

                // scale mid CP spacing the same as the 3d curve
                let duv_1 = vec_at(&uv_pos_tang, off + 3, OP)? * sp2 * scale2;
                let duv_2 = vec_at(&uv_pos_tang, off + 5, OP)? * sp2 * scale2;

                // get mid-ControlPoint positions
                let puv_2 = puv_1 + duv_1;
                let puv_3 = puv_4 - duv_2;

                let pw = if new_uv_crv.is_empty() {
                    uv_curves
                        .get_mut(ii)
                        .ok_or_else(|| invalid(OP, "uv curve index out of range"))?
                        .nurb_mut(OP)?
                        .cpts_mut()
                } else {
                    new_uv_crv
                        .get_mut(ii)
                        .ok_or_else(|| invalid(OP, "uv curve index out of range"))?
                        .cpts_mut()
                };
                let z_val = cpt_at(pw, lo1 + 4, OP)?.z;
                *cpt_mut(pw, lo1 + 4, OP)? = CPoint::new(puv_2.x, puv_2.y, z_val, NOW);
                *cpt_mut(pw, lo1 + 5, OP)? = CPoint::new(puv_3.x, puv_3.y, z_val, NOW);
                *cpt_mut(pw, lo1 + 6, OP)? = CPoint::new(puv_4.x, puv_4.y, z_val, NOW);
            }
        }

        // for all cases which inserted knots: make the changes stick
        if let Some(c) = new_crv {
            self.swap_in_nurb(&c);
            for (uv_curve, c) in uv_curves.iter_mut().zip(new_uv_crv.iter()) {
                uv_curve.swap_in_nurb(c);
            }
        }

        Ok(modified_curve)
    }

    /// `n + 1` approximately evenly spaced points between the parameters `t0` and
    /// `t1` (chord lengths equal within `tol` relative) and their parameters
    /// (`EquallySpacedPoints`, `N_CrvEvalEvenSpacedPts`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB or when the NLib routine fails.
    pub fn equally_spaced_points(
        &self,
        t0: f64,
        t1: f64,
        n: usize,
        tol: f64,
    ) -> Result<(Vec<Point3>, Vec<f64>)> {
        let cur = nurb_of(self, OP_EVEN)?;
        let res = cur
            .eval_even_spaced_pts(t0, t1, n, tol)
            .map_err(SolidError::nurbs_routine(OP_EVEN))?;
        Ok((res.points, res.params))
    }

    /// Inserts the knots `new_knots` (non-decreasing, interior; an existing value
    /// raises that knot's multiplicity) (`InsertKnots`, `N_CrvRefine`); the NURB
    /// becomes a compact copy (`SetFromGwNurb`). Nothing happens for no knots.
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB or when the refinement fails.
    pub fn insert_knots(&mut self, new_knots: &[f64]) -> Result<()> {
        if new_knots.is_empty() {
            return Ok(());
        }
        let cur = nurb_of(self, OP_INS)?;
        let newcur = cur
            .refine(new_knots)
            .map_err(SolidError::nurbs_routine(OP_INS))?;
        self.set_from_gw_nurb(Some(&newcur))
    }

    /// A 3D curve of degree `degree` interpolating `points` (`InterpolatePoints`):
    /// closed (with the start / end tangent, if any, as the derivative at the seam,
    /// else C1 at the seam; `params` ignored), open through the parameters `params`
    /// with optional end tangent directions, open with optional end derivatives and
    /// parameters by `par`, or plain interpolation.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the fit fails; `InvalidInput` when `params` does not hold one
    /// parameter per point.
    pub fn interpolate_points(
        points: &[Point3],
        params: Option<&[f64]>,
        degree: usize,
        start_tangent: Option<Vec3>,
        end_tangent: Option<Vec3>,
        closed: bool,
        par: ParamMethod,
    ) -> Result<Self> {
        const OP: &str = OP_INTERP;
        let p = degree;
        let mut ts = Vec3::new(0.0, 0.0, 0.0);
        let mut te = Vec3::new(0.0, 0.0, 0.0);
        if let Some(t) = start_tangent {
            ts = t;
        }
        if let Some(t) = end_tangent {
            te = t;
        }

        let cur = if closed {
            // Closed curve, input parametrization (if given) is ignored.
            let mut d: Option<[Vec3; 1]> = None;
            if start_tangent.is_some() {
                d = Some([ts]);
            }
            if end_tangent.is_some() {
                d = Some([te]);
            }

            // k still has to be 1 regardless if pD is NULL or not
            let k = 1;
            approx_closed_conditions(points, p, d.as_ref().map(|d| &d[..]), k, par)
                .map_err(SolidError::nurbs_routine(OP))?
        } else if let Some(params) = params {
            // Open and Parameterization is given
            if params.len() != points.len() {
                return Err(invalid(OP, "one parameter per point needed"));
            }
            let mut knots: Option<Vec<f64>> = None;
            let tangents = match (start_tangent.is_some(), end_tangent.is_some()) {
                (true, true) => EndTangents::Both(&mut ts, &mut te),
                (true, false) => EndTangents::Start(&mut ts),
                (false, true) => EndTangents::End(&mut te),
                (false, false) => EndTangents::None,
            };
            interp_knots_and_tangents(
                points,
                Some(params),
                tangents,
                VectorKind::Tangent,
                &mut knots,
                1.0,
                p,
            )
            .map_err(SolidError::nurbs_routine(OP))?
        } else if start_tangent.is_some() || end_tangent.is_some() {
            // Open, no given Parameterization, and end derivs.
            let ds: Vec<Vec3> = if start_tangent.is_some() {
                vec![ts]
            } else {
                Vec::new()
            };
            let de: Vec<Vec3> = if end_tangent.is_some() {
                vec![te]
            } else {
                Vec::new()
            };
            interp_high_derivs(points, p, &ds, &de, par).map_err(SolidError::nurbs_routine(OP))?
        } else {
            // Open and no given Parameterization
            interp(points, p, par).map_err(SolidError::nurbs_routine(OP))?
        };

        Ok(Self::from_gw_nurb(3, &cur))
    }

    /// Makes `curves` compatible: the same degree and knot vector (knots closer than
    /// `knot_tol` merged), by degree elevation and knot insertion
    /// (`MakeCurvesCompatible`, `N_CrvsMakeCompatibleKnotTol`); the knots of every
    /// curve are fixed up with `knot_tol` before and after.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a curve without NURB or when NLib fails (the knot fix-ups made
    /// before stay); `InvalidInput` for an empty set.
    pub fn make_curves_compatible(curves: &mut [Self], knot_tol: f64) -> Result<()> {
        if curves.is_empty() {
            return Err(invalid(OP_COMPAT, "no curves"));
        }
        // First create an array of NLib curves from the input curves.
        let mut nl_curves: Vec<Curve> = Vec::with_capacity(curves.len());
        for curve in curves.iter_mut() {
            if curve.nurb.is_none() {
                curve
                    .make_nurb()
                    .map_err(SolidError::nurbs_routine(OP_COMPAT))?;
            }

            // fix up knot vector before call to N_CrvsMakeCompatibleKnotTol
            curve.fixup_knot_vector(knot_tol)?;
            nl_curves.push(nlib_curve(curve, OP_COMPAT)?);
        }

        // Invoke NLib to make compatible
        make_compatible_knot_tol(&mut nl_curves, knot_tol)
            .map_err(SolidError::nurbs_routine(OP_COMPAT))?;

        // Put the modified NLib curves back into our curves,
        // and do the (changed) knot vectors again.
        for (curve, nl) in curves.iter_mut().zip(nl_curves.iter()) {
            curve.set_from_gw_nurb(Some(nl))?;
            curve.fixup_knot_vector(knot_tol)?;
        }
        Ok(())
    }

    /// Deforms the curve so that its ends move to `tgt_start` / `tgt_end` and (for
    /// [`InValueType::Specified`]) its end tangents point along `start_tan` /
    /// `end_tan`, keeping its general shape (`DeformToEndPointTargets`): rigid
    /// motions of the end regions (15% of the parameter range) blended by a
    /// displacement curve over the middle; knots are added near the ends as needed.
    /// Nothing happens when nothing is asked.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for [`InValueType::Specified`] without a tangent or without a NURB;
    /// `InvalidInput` where upstream would index outside its arrays (e.g. a curve over
    /// a zero-length knot interval, whose degree elevation fails; upstream ignores
    /// that status).
    pub fn deform_to_end_point_targets(
        &mut self,
        tgt_start: Option<Point3>,
        tgt_end: Option<Point3>,
        start_tan: Option<Vec3>,
        start_tan_type: InValueType,
        end_tan: Option<Vec3>,
        end_tan_type: InValueType,
    ) -> Result<()> {
        const OP: &str = OP_DEFORM;

        // no work - no requested changes
        if tgt_start.is_none()
            && tgt_end.is_none()
            && (start_tan_type == InValueType::Same || start_tan_type == InValueType::Unconstrained)
            && (end_tan_type == InValueType::Same || end_tan_type == InValueType::Unconstrained)
        {
            return Ok(());
        }

        // Algorithm fixed parameters
        let break_param_percent = 0.15;
        let near_param_percent = 1.0e-3;

        // check input: a specified tangent is given
        let start_tan = match (start_tan_type, start_tan) {
            (InValueType::Specified, None) => {
                return Err(SolidError::b_spline(
                    OP,
                    BSplineFailure::StartTangentNotGiven,
                ))
            }
            (InValueType::Specified, tan) => tan,
            _ => None,
        };
        let end_tan = match (end_tan_type, end_tan) {
            (InValueType::Specified, None) => {
                return Err(SolidError::b_spline(OP, BSplineFailure::EndTangentNotGiven))
            }
            (InValueType::Specified, tan) => tan,
            _ => None,
        };

        // increment CurrCrv degree when needed (the status is ignored upstream, e.g.
        // for a curve over a zero-length knot interval)
        let degree = nurb_of(self, OP)?.degree();
        let elevated = if degree < 3 {
            degree_elevate(self, 3)
        } else if degree % 2 == 0 {
            degree_elevate(self, degree + 1)
        } else {
            Ok(())
        };
        if let Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) = elevated
        {
            return Err(e);
        }

        // Build new curve - a copy of the current one
        let mut curr = nurb_of(self, OP)?.clone();

        let mut curr_reg1_cnt = 0usize;
        let mut curr_reg2_cnt = 0usize;
        let mut curr_reg3_cnt = 0usize;
        let p = curr.degree();
        let m = curr.m();
        let knts = curr.knots();
        let knt_min = knot_at(knts, p, OP)?;
        let knt_max = knot_at(
            knts,
            m.checked_sub(p).ok_or_else(|| invalid(OP, "short knots"))?,
            OP,
        )?;
        let knt_ivl = knt_max - knt_min;

        // DispCrv inside Knot locals
        let break1 = knt_min + break_param_percent * knt_ivl;
        let break2 = knt_max - break_param_percent * knt_ivl;
        let near_param_dist = min2(near_param_percent * (1.0 + knt_ivl), knt_ivl * 0.35);
        let mut new_knt_index: [Option<usize>; DISP_INSIDE_KNT_CNT] = [None; DISP_INSIDE_KNT_CNT];
        let mut new_knts: [f64; DISP_INSIDE_KNT_CNT] = [
            knt_min + break_param_percent / 2.0 * knt_ivl,
            knt_min + break_param_percent * knt_ivl,
            knt_max - break_param_percent * knt_ivl,
            knt_max - break_param_percent / 2.0 * knt_ivl,
        ];

        // for every interior CurrCrv Knot - count knots in each of 3 regions
        {
            for ii in p + 1..m.saturating_sub(p) {
                let k = knot_at(knts, ii, OP)?;
                if k <= break1 + near_param_dist {
                    curr_reg1_cnt += 1;
                } else if k < break2 - near_param_dist {
                    curr_reg2_cnt += 1;
                } else {
                    curr_reg3_cnt += 1;
                }

                // snap NewKnts to existing knots when near enough - remember the snap
                for (idx, knt) in new_knt_index.iter_mut().zip(new_knts.iter_mut()) {
                    if idx.is_none() && are_same_to_tol(k, *knt, near_param_dist) {
                        *knt = k;
                        *idx = Some(ii);
                        break;
                    }
                }
            }
        }

        // add knots to CurrCrv as needed (hard coded for adding 2 knots in Reg1 and Reg3)
        let mut ii = 0usize;
        while ii < DISP_INSIDE_KNT_CNT {
            if vec_at(&new_knt_index, ii, OP)?.is_none()
                && ((ii < DISP_INSIDE_KNT_CNT / 2 && curr_reg1_cnt < 2)
                    || (ii >= DISP_INSIDE_KNT_CNT / 2 && curr_reg3_cnt < 2))
            {
                let knts = curr.knots();
                let m = curr.m();
                // pick the NewKnot furthest away from the one existing knot in Reg1
                if ii == 0 && curr_reg1_cnt == 1 {
                    let first_inner = knot_at(knts, p + 1, OP)?;
                    if (new_knts[1] - first_inner).abs() > (new_knts[0] - first_inner).abs() {
                        ii += 1;
                    }
                }
                // pick the NewKnot furthest away from the one existing knot in Reg3
                else if ii == 2 && curr_reg3_cnt == 1 {
                    let last_inner = knot_at(
                        knts,
                        m.checked_sub(p + 1)
                            .ok_or_else(|| invalid(OP, "short knots"))?,
                        OP,
                    )?;
                    if (new_knts[2] - last_inner).abs() < (new_knts[3] - last_inner).abs() {
                        ii += 1;
                    }
                }

                // insert a DispCrv inside knot (in place; the status is ignored)
                let knot = vec_at(&new_knts, ii, OP)?;
                if let Ok(c) = curr.insert_knot(knot, 1) {
                    curr = c;
                }

                // keep count
                if knot <= break1 + near_param_dist / 2.0 {
                    curr_reg1_cnt += 1;
                } else {
                    curr_reg3_cnt += 1;
                }
            }
            ii += 1;
        }

        // refresh CurrCrv locals
        let curr_cpt_index = curr.n();
        let p = curr.degree();

        // build DispCrv - with all the same Reg1 and Reg3 nCurrCrv knots
        let disp_degree = p;
        let disp_knot_index = curr_reg1_cnt + curr_reg3_cnt + 2 * p + 1;
        let disp_cpt_index = disp_knot_index - disp_degree - 1;
        let mut disp_knts = vec![0.0; disp_knot_index + 1];
        let mut disp_cpts = vec![CPoint::default(); disp_cpt_index + 1];
        {
            let curr_knts = curr.knots();
            // copy Reg1 knot values into nDispCrv_Knts array
            for ii in 0..=curr_reg1_cnt + p {
                *disp_knts
                    .get_mut(ii)
                    .ok_or_else(|| invalid(OP, "knot index out of range"))? =
                    knot_at(curr_knts, ii, OP)?;
            }
            // copy Reg3 knot values into nDispCrv_Knts array
            let i0_start = curr_reg1_cnt + p + 1;
            for i0 in i0_start..=disp_knot_index {
                // i1 = CurrCrv index
                let i1 = i0 + curr_reg2_cnt;
                *disp_knts
                    .get_mut(i0)
                    .ok_or_else(|| invalid(OP, "knot index out of range"))? =
                    knot_at(curr_knts, i1, OP)?;
            }
        }

        // 1. Build StartTransform = disp + rotation to set CurveStart position and tangent
        let curr_cpts = curr.cpts();
        let start_from_origin = cpt_at(curr_cpts, 0, OP)?.to_euclid();
        let start_to_origin = tgt_start.unwrap_or(start_from_origin);
        let axes = [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ];
        let (mut start_from, mut start_to) = (axes, axes);

        // when asked to manage start tangent values: the tangent the end has is along its
        // first two points themselves (for a rational curve not along the difference of the
        // weighted ones, which upstream took, #33565)
        if let Some(tgt) = start_tan {
            let pt0 = cpt_at(curr_cpts, 0, OP)?.to_euclid();
            let pt1 = cpt_at(curr_cpts, 1, OP)?.to_euclid();
            tangent_frames(pt1 - pt0, tgt, &mut start_from, &mut start_to);
        }

        // start Displacement transform
        let disp_start_transform = Axis2Placement::from_to(
            &Axis2Placement::new(start_from_origin, start_from[0], start_from[1]),
            &Axis2Placement::new(start_to_origin, start_to[0], start_to[1]),
        );

        // 2. Build EndTransform
        let end_from_origin = cpt_at(curr_cpts, curr_cpt_index, OP)?.to_euclid();
        let end_to_origin = tgt_end.unwrap_or(end_from_origin);
        let (mut end_from, mut end_to) = (axes, axes);

        // when asked to manage end tangent values
        if let Some(tgt) = end_tan {
            let pt_n = cpt_at(curr_cpts, curr_cpt_index, OP)?.to_euclid();
            let pt_n1 = cpt_at(
                curr_cpts,
                curr_cpt_index
                    .checked_sub(1)
                    .ok_or_else(|| invalid(OP, "control point index out of range"))?,
                OP,
            )?
            .to_euclid();
            tangent_frames(pt_n - pt_n1, tgt, &mut end_from, &mut end_to);
        }

        // end Displacement transform
        let disp_end_transform = Axis2Placement::from_to(
            &Axis2Placement::new(end_from_origin, end_from[0], end_from[1]),
            &Axis2Placement::new(end_to_origin, end_to[0], end_to[1]),
        );

        // 3./4. Set all DispCrv Reg1 / Reg3 CPts from displacements
        let reg1_cpt_cnt = curr_reg1_cnt + disp_degree.div_ceil(2);
        let reg2_cpt_cnt = curr_cpt_index
            .checked_sub(disp_cpt_index)
            .ok_or_else(|| invalid(OP, "displacement curve larger than the curve"))?;
        let reg3_cpt_cnt = curr_reg3_cnt + disp_degree.div_ceil(2);

        // for every Reg1 Cpt
        for ii in 0..reg1_cpt_cnt {
            let in_point = cpt_at(curr_cpts, ii, OP)?.to_euclid();
            let out_point = disp_start_transform.transform_point(in_point);
            *cpt_mut(&mut disp_cpts, ii, OP)? = CPoint::new(
                out_point.x - in_point.x,
                out_point.y - in_point.y,
                out_point.z - in_point.z,
                NOW,
            );
        }

        // for every Reg3 Cpt
        for ii in 0..reg3_cpt_cnt {
            let i0 = reg1_cpt_cnt + ii;
            let i1 = reg1_cpt_cnt + reg2_cpt_cnt + ii;
            let in_point = cpt_at(curr_cpts, i1, OP)?.to_euclid();
            let out_point = disp_end_transform.transform_point(in_point);
            *cpt_mut(&mut disp_cpts, i0, OP)? = CPoint::new(
                out_point.x - in_point.x,
                out_point.y - in_point.y,
                out_point.z - in_point.z,
                NOW,
            );
        }

        let mut disp = Curve::new(disp_cpts, disp_degree, disp_knts)?;

        // KnotVector of CurrCrv Reg2 knots
        let mut reg2_knt = Vec::with_capacity(curr_reg2_cnt);
        for ii in 0..curr_reg2_cnt {
            reg2_knt.push(knot_at(curr.knots(), curr_reg1_cnt + p + 1 + ii, OP)?);
        }

        // insert CurrCrv Reg2 knots into DispCrv (in place; the status is ignored)
        if let Ok(c) = disp.refine(&reg2_knt) {
            disp = c;
        }

        // Next: pCurrCrv = pCurrCrv + pDispCrv - Add CPt positions
        let disp_cpts = disp.cpts();
        for ii in 0..=curr_cpt_index {
            let cart_disp = cpt_at(disp_cpts, ii, OP)?.drop_w();
            let slot = cpt_mut(curr.cpts_mut(), ii, OP)?;
            let curr_pt = slot.to_euclid();
            let new_pt = Vec3::new(
                cart_disp.x + curr_pt.x,
                cart_disp.y + curr_pt.y,
                cart_disp.z + curr_pt.z,
            );
            *slot = CPoint::weighted(new_pt, slot.w);
        }

        // copy into a compact block and swap it in
        self.swap_in_nurb(&curr);
        Ok(())
    }

    /// Reparametrises the curve by arc length at its knots of multiplicity at least
    /// the degree (relative tolerance `1e-3`; the shape does not change)
    /// (`ReparametrizeWithArcLength`, `N_SrfReparamMultKnots`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB or when the arc length fails.
    pub fn reparametrize_with_arc_length(&mut self) -> Result<()> {
        let relative_tol = 1.0e-3;
        let cur = nurb_of(self, OP_REPARAM)?;
        let cur_new = cur
            .reparam_mult_knots(relative_tol)
            .map_err(SolidError::nurbs_routine(OP_REPARAM))?;
        self.swap_in_nurb(&cur_new);
        Ok(())
    }

    /// Multiplies every control point, weight included, by `scale_factor` (not a
    /// geometric scaling for rational curves) (`Scale(double)`, `N_CrvScaleCPts`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB.
    pub fn scale(&mut self, scale_factor: f64) -> Result<()> {
        self.nurb_mut(OP_SCALE)?.scale_cpts(scale_factor);
        Ok(())
    }

    /// Divides each weighted control point by its weight and drops the weight
    /// (`MakeNonRational`): the curve keeps its shape only where its weights are all one
    /// weight. (Upstream's warning for an ellipse or circle has no counterpart: such a
    /// curve is not a [`BSplineCurve`] here.)
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB.
    pub fn make_non_rational(&mut self) -> Result<()> {
        let cur = self
            .get_or_create_gw_nurb()
            .map_err(|_| SolidError::b_spline(OP_MAKE_NON_RATIONAL, BSplineFailure::NoNurbsForm))?;
        for cp in cur.cpts_mut() {
            if cp.w != NOW {
                let w = cp.w;
                cp.x /= w;
                cp.y /= w;
                if cp.z != NOZ {
                    cp.z /= w;
                }
                cp.w = NOW;
            }
        }
        Ok(())
    }

    /// Rescales the knot vector to `[min, max]` without changing the shape
    /// (`ScaleKnotVector`, `N_CrvReparam`; its status is ignored).
    ///
    /// # Errors
    ///
    /// `SM_ERR` without a NURB.
    pub fn scale_knot_vector(&mut self, interval_min: f64, interval_max: f64) -> Result<()> {
        let cur = self.nurb_mut(OP_SCALE_KNOTS)?;
        let _ = cur.reparam(interval_min, interval_max);
        Ok(())
    }

    /// Makes `curves` compatible with knots within `tol` counted as identical
    /// (`SyncronizeKnotsOfCurves`, `N_CrvsMakeCompatibleAdjKnots`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a curve without NURB or when NLib fails; `InvalidInput` for an
    /// empty set.
    pub fn synchronize_knots_of_curves(curves: &mut [Self], tol: f64) -> Result<()> {
        if curves.is_empty() {
            return Err(invalid(OP_SYNC, "no curves"));
        }
        let mut gw_curves: Vec<Curve> = Vec::with_capacity(curves.len());
        for curve in curves.iter_mut() {
            if curve.nurb.is_none() {
                curve
                    .make_nurb()
                    .map_err(SolidError::nurbs_routine(OP_SYNC))?;
            }
            gw_curves.push(nlib_curve(curve, OP_SYNC)?);
        }

        // Syncronize the curves with knot vectors
        make_compatible_adj_knots(&mut gw_curves, tol)
            .map_err(SolidError::nurbs_routine(OP_SYNC))?;

        for (curve, nl) in curves.iter_mut().zip(gw_curves.iter()) {
            curve.set_from_gw_nurb(Some(nl))?;
        }
        Ok(())
    }

    /// Trims the curve to `trim_interval` (`Trim`). Ends within `100` scaled zeros
    /// of the natural interval or of a knot snap to it, and `trim_interval` is
    /// updated to the snapped values; an interval containing the natural interval
    /// changes nothing. Degenerate end segments created by the trim (shorter than the
    /// zone tolerance mapped to parameter space) are removed from dimension-3 model
    /// curves only (WR-441), preserving UV spans exactly, except a short UV end span
    /// that collapses to a pole, which alone is removed (#2129, #21524). A
    /// rational curve keeps its short end spans, and a model curve's end within a pole
    /// of an interior knot of the knot span holding it snaps to that knot, unless the
    /// curve is degenerate at the zone tolerance (WR-575, #2424). With
    /// [`TrimMode::IntervalOnly`] only the interval is computed.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for an end clearly outside the natural interval, without a NURB, or
    /// when the trim fails; `InvalidInput` for ends closer than `SM_EFF_ZERO`.
    pub fn trim(&mut self, k: &Kernel, trim_interval: &mut Extent1d, mode: TrimMode) -> Result<()> {
        self.trim_with_zone_tol(
            trim_interval,
            mode,
            zone_tol_3d(k, SmallTopoType::NormalSize),
        )
    }

    /// Trims with the caller-resolved `SmTol::GetZoneTol3d(this)` ownership context.
    /// The supplied 3D tolerance controls parameter-space end-span detection and
    /// degenerate-segment removal; snapping, modes and UV-span policy are unchanged.
    ///
    /// # Errors
    ///
    /// The same errors as [`Self::trim`].
    pub(crate) fn trim_with_zone_tol(
        &mut self,
        trim_interval: &mut Extent1d,
        mode: TrimMode,
        zone_tol_3d: f64,
    ) -> Result<()> {
        self.trim_with_zone_tol_impl(trim_interval, mode, zone_tol_3d, false)
            .map(|_| ())
    }

    /// The same trim; evidence follows actual construction and is invalidated by cleanup.
    pub(crate) fn trim_with_zone_tol_observed(
        &mut self,
        trim_interval: &mut Extent1d,
        mode: TrimMode,
        zone_tol_3d: f64,
    ) -> Result<TrimSourceOutcome> {
        self.trim_with_zone_tol_impl(trim_interval, mode, zone_tol_3d, true)
    }

    fn trim_with_zone_tol_impl(
        &mut self,
        trim_interval: &mut Extent1d,
        mode: TrimMode,
        zone_tol_3d: f64,
        collect_source: bool,
    ) -> Result<TrimSourceOutcome> {
        const OP: &str = OP_TRIM;
        let mut outcome = TrimSourceOutcome::Uncertified;
        let mut source_proved = true;

        // no work - the natural interval is contained by the new interval
        let nat_ivl = self.natural_interval();
        if nat_ivl.is_contained_by(trim_interval, EFF_ZERO) {
            if mode != TrimMode::IntervalOnly && collect_source {
                outcome = TrimSourceOutcome::Retained(nat_ivl);
            }
            return Ok(outcome);
        }

        // locals
        let mut d_min = trim_interval.min();
        let mut d_max = trim_interval.max();
        let scaled_zero_min = 100.0 * d_min.scaled_zero();
        let scaled_zero_max = 100.0 * d_max.scaled_zero();
        let zone_tol_1d_min = self.map_tol_to_1d(zone_tol_3d, d_min);
        let zone_tol_1d_max = self.map_tol_to_1d(zone_tol_3d, d_max);
        // On a 3D curve with large speed (e.g. a scale-1000 circle parameterised on [0, 1]),
        // `100 * scaled_zero` in parameter space can exceed `zone_tol_3d` in 3D and silently
        // pull an interior split back onto an end knot. Cap knot snapping so it never shifts
        // a 3D endpoint beyond a small fraction of `zone_tol_3d`, while staying at or above
        // `BSplineCurve::copy`'s `scaled_zero2(nat_min, nat_max)` knot-merge threshold so a
        // subsequent copy never merges a retained short span without moving control points.
        let copy_floor = crate::geom::tol::scaled_zero2(&nat_ivl.min(), &nat_ivl.max());
        let knot_snap_tol = |d: f64, legacy: f64, zone_tol_1d: f64| -> f64 {
            if self.dim == 3 && zone_tol_1d.is_finite() && zone_tol_1d > 0.0 {
                legacy
                    .min(zone_tol_1d / 100.0)
                    .max(d.scaled_zero())
                    .max(copy_floor)
            } else {
                legacy
            }
        };
        let snap_tol_min = knot_snap_tol(d_min, scaled_zero_min, zone_tol_1d_min);
        let snap_tol_max = knot_snap_tol(d_max, scaled_zero_max, zone_tol_1d_max);
        let degree = self.degree().map_err(SolidError::nurbs_routine(OP))?;

        // when MinParam is not contained - snap within tight tolerance or quit
        if !nat_ivl.contains_value(d_min, 0.0) {
            if (nat_ivl.min() - d_min).abs() < scaled_zero_min {
                d_min = nat_ivl.clamp_value(d_min);
            } else {
                return Err(SolidError::b_spline(
                    OP,
                    BSplineFailure::ParameterOutside {
                        parameter: d_min,
                        lo: nat_ivl.min(),
                        hi: nat_ivl.max(),
                    },
                ));
            }
        }

        // when MaxParam is not contained - snap within tight tolerance or quit
        if !nat_ivl.contains_value(d_max, 0.0) {
            if (nat_ivl.max() - d_max).abs() < scaled_zero_max {
                d_max = nat_ivl.clamp_value(d_max);
            } else {
                return Err(SolidError::b_spline(
                    OP,
                    BSplineFailure::ParameterOutside {
                        parameter: d_max,
                        lo: nat_ivl.min(),
                        hi: nat_ivl.max(),
                    },
                ));
            }
        }

        // for every knot - snap interval min/max values within tolerance to existing knots
        let (knots, _) = self.knots(None).map_err(SolidError::nurbs_routine(OP))?;
        for &knot in &knots {
            // snap minParam to knots within tight tolerance
            if (knot - d_min).abs() < snap_tol_min {
                d_min = knot;
            }

            // snap maxParam to knots within tight tolerance
            if (knot - d_max).abs() < snap_tol_max {
                d_max = knot;
                break;
            }

            if knot > d_max + snap_tol_max {
                break;
            }
        }

        // avoid making a degenerate interval due to snapping
        if (d_min - d_max).abs() < snap_tol_min + snap_tol_max {
            // Just have to default back to original trim interval
            d_min = trim_interval.min();
            d_max = trim_interval.max();
            if d_max - d_min < EFF_ZERO {
                // Error here because trim points are too close together
                return Err(invalid(OP, "trim points too close together"));
            }
        }

        // (WR-575) a rational curve keeps its short end spans, as removing one moves the
        // conic off its shape. A model curve's end within a pole of an interior knot
        // (#2090) is that knot whichever side of it is kept, so pieces split there, and
        // the edge's UV trims split at its end, all end at the same parameter (#2424)
        let keeps_rational = self.nurb.as_ref().is_some_and(Curve::is_rational);
        if keeps_rational && self.dim == 3 {
            let this_cur = nurb_of(self, OP)?;
            let at_min = knot_within_pole(
                this_cur,
                &knots,
                d_min,
                zone_tol_1d_min,
                zone_tol_3d,
                degree,
            )?;
            let at_max = knot_within_pole(
                this_cur,
                &knots,
                d_max,
                zone_tol_1d_max,
                zone_tol_3d,
                degree,
            )?;
            // unless nothing is left between them: the end span is then not kept below
            if at_max - at_min > snap_tol_min + snap_tol_max {
                d_min = at_min;
                d_max = at_max;
            }
        }

        // no work - both knots are within tight tol of trim boundary
        let first_knot = vec_at(&knots, 0, OP)?;
        let last_knot = knots
            .last()
            .copied()
            .ok_or_else(|| invalid(OP, "no knots"))?;
        if (d_min - first_knot).abs() < snap_tol_min && (d_max - last_knot).abs() < snap_tol_max {
            if mode != TrimMode::IntervalOnly && collect_source {
                outcome = TrimSourceOutcome::Retained(nat_ivl);
            }
            return Ok(outcome);
        }

        // Reset interval if we happen to fall nearly on some knots (status ignored).
        let _ = trim_interval.set_min_max(d_min, d_max);

        // Trim when asked
        if mode != TrimMode::IntervalOnly {
            let this_cur = nurb_of(self, OP)?;
            if d_max <= d_min {
                // sm_CrvTrim's NL_INP_ERR flag is not NL_YES; upstream then uses its NULL result
                return Err(invalid(OP, "sm_CrvTrim with ur <= ul"));
            }
            let mut cur1 =
                crv_trim(this_cur, d_min, d_max).map_err(SolidError::nurbs_routine(OP))?;

            // watch out for new degenerate segments
            let p_knots = cur1.knots();
            let max_indx = cur1.m();
            let head = knot_at(p_knots, degree + 1, OP)? - knot_at(p_knots, 0, OP)?;
            let tail = knot_at(p_knots, max_indx, OP)?
                - knot_at(
                    p_knots,
                    max_indx
                        .checked_sub(degree + 1)
                        .ok_or_else(|| invalid(OP, "short knots"))?,
                    OP,
                )?;
            // an end span that collapses to a pole as check test #15 measures one
            // (`SM_ZONE_TOL_3D / 10`)
            let pole_end = short_end_span_is_pole(
                cur1.cpts(),
                degree,
                knots.len() > 2 && head < zone_tol_1d_min,
                knots.len() > 2 && tail < zone_tol_1d_max,
            );
            // (WR-575) a rational curve's short end span stays, unless it is a pole: a
            // model curve's ends are at the knot then (above), and a UV curve, whose
            // ends are its edge's, loses its pole spans (below)
            let keeps_rational = keeps_rational && cur1.is_rational() && !pole_end;
            // (WR-441) a UV curve keeps its short end spans, unless one collapses to a
            // pole that check test #15 would report (`SM_ZONE_TOL_3D / 10`); only those
            // spans go (#2129, #21524)
            let cleans_spans = self.dim == 3 || pole_end;
            if cleans_spans
                && !keeps_rational
                && ((head < zone_tol_1d_min && knots.len() > 2)
                    || (tail < zone_tol_1d_max && knots.len() > 2))
            {
                if self.dim == 3 {
                    let removal = cur1
                        .remove_degen_segs(zone_tol_3d)
                        .map_err(SolidError::nurbs_routine(OP))?;

                    // when segs removed - sCur2 is allocated and set, otherwise it's untouched
                    if let Some(r) = removal {
                        source_proved = false;
                        cur1 = copy_nurb_curve(&r.curve);
                    }
                } else {
                    // a UV curve loses its pole end spans only: upstream's removal would
                    // also cut every other span shorter than the 3D zone tolerance
                    source_proved = false;
                    cur1 = without_pole_end_spans(&cur1, zone_tol_3d)?;
                }
            }

            // save the new pCur as the BSplineCurve->m_pNurb curve
            self.nurb_is_borrowed = false;
            self.nurb = Some(cur1);
        }
        if mode != TrimMode::IntervalOnly && source_proved && collect_source {
            let source = Extent1d::from_min_max(d_min, d_max);
            if self.natural_interval() == source {
                outcome = TrimSourceOutcome::Retained(source);
            }
        }
        Ok(outcome)
    }

    /// `SmTol::MapTo1d(tol, t, *this)`: `tol` mapped to parameter space with the first
    /// derivative at `t` (`Evaluate(t, 1, TRUE, .., TRUE)`; a failed evaluation leaves
    /// upstream's default-constructed derivative, [`Vec3::UNDEF`]).
    fn map_tol_to_1d(&self, tol: f64, t: f64) -> f64 {
        let deriv = self
            .evaluate(t, 1, true, true)
            .ok()
            .and_then(|v| v.get(1).copied())
            .unwrap_or(Vec3::UNDEF);
        map_to_1d(tol, deriv, &self.natural_interval())
    }
}

/// Where a trim at `t` ends (#2090, #2424; not upstream): at an end of the knot span
/// `[lo, hi]` of `knots` (distinct, ascending) holding `t` when that end is an interior
/// knot within `zone_tol_1d` of `t` and the piece between them collapses to a pole as
/// check test #15 measures one ([`end_span_is_pole`] with its tolerance
/// `SM_ZONE_TOL_3D / 10`), the nearer such end first; else at `t`.
///
/// The answer depends on `t`, the curve and the tolerances alone, never on which side
/// of `t` the trim keeps, so the pieces of a split meet at one parameter. Only `lo` and
/// `hi` can bound the end span a trim at `t` makes, so no other knot is a candidate.
///
/// `t` also stays on a curve that is degenerate at the zone tolerance `zone_tol_3d`
/// (`is_ncrv_degenerate`, the measure of `SmBSplineCurve::IsDegenerate`: its control
/// points' box is point-sized). Such a curve (a circle of radius 1e-6) is a point to the
/// kernel at that tolerance, and every split of it is at the pole scale: moving ends to
/// knots would move them by large parts of the curve, and two ends of one piece would
/// move to one knot, so the pieces would overlap. A pole end span the trim then leaves
/// is cleaned as upstream cleans it (`pole_end` in the caller), so check test #15 (which
/// skips only curves degenerate at its own 1e-6 pole tolerance) is still met. The test
/// is on the curve passed in: trimming an already trimmed copy of a curve near the
/// threshold can decide differently, while the pieces of one edge's split, cut from the
/// same curve, always agree. A curve larger than that snaps as described, short knot
/// spans included. A piece of such a
/// curve whose two ends both lie within a pole of one knot (shorter than twice the pole
/// tolerance) still keeps its requested ends in the caller while its neighbours move to
/// the knot.
fn knot_within_pole(
    cur: &Curve,
    knots: &[f64],
    t: f64,
    zone_tol_1d: f64,
    zone_tol_3d: f64,
    degree: usize,
) -> Result<f64> {
    let pole_tol = ZONE_TOL_3D / 10.0;
    // the knot span holding `t` inside it (none when `t` is on a knot or outside)
    let Some(hi_at) = knots.iter().position(|&knot| knot > t) else {
        return Ok(t);
    };
    let Some(lo_at) = hi_at.checked_sub(1) else {
        return Ok(t);
    };
    let (Some(&lo), Some(&hi)) = (knots.get(lo_at), knots.get(hi_at)) else {
        return Ok(t);
    };
    if lo >= t {
        return Ok(t);
    }
    // the interior ends of the span, the nearer first (the lower on a tie)
    let last_at = knots.len().saturating_sub(1);
    let lo_end = (lo_at > 0).then_some(lo);
    let hi_end = (hi_at < last_at).then_some(hi);
    let candidates = if hi - t < t - lo {
        [hi_end, lo_end]
    } else {
        [lo_end, hi_end]
    };
    for knot in candidates.into_iter().flatten() {
        let gap = (knot - t).abs();
        if gap < zone_tol_1d {
            let span = crv_trim(cur, knot.min(t), knot.max(t))
                .map_err(SolidError::nurbs_routine(OP_TRIM))?;
            if end_span_is_pole(span.cpts(), 0, degree, pole_tol) {
                // (the curve's test does not depend on the knot: once is enough)
                if is_ncrv_degenerate(cur, zone_tol_3d)? {
                    return Ok(t);
                }
                return Ok(knot);
            }
        }
    }
    Ok(t)
}

/// Whether the short head span (`head`) or short tail span (`tail`) of a trimmed curve
/// collapses to a pole as check test #15 measures one ([`end_span_is_pole`] with its
/// tolerance `SM_ZONE_TOL_3D / 10`). Not upstream (#2129).
fn short_end_span_is_pole(cpts: &[CPoint], degree: usize, head: bool, tail: bool) -> bool {
    let pole_tol = ZONE_TOL_3D / 10.0;
    let n_cpts = cpts.len();
    (head && end_span_is_pole(cpts, 0, degree, pole_tol))
        || (tail
            && n_cpts > degree
            && end_span_is_pole(cpts, n_cpts - 1 - degree, degree, pole_tol))
}

/// `cur` without the spans at its ends that collapse to poles as check test #15 measures
/// one ([`end_span_is_pole`] with its tolerance `SM_ZONE_TOL_3D / 10`), never its last
/// span. The runs of pole spans go as upstream's `N_CrvRemoveDegenSegs` takes a degenerate
/// segment out ([`Curve::remove_segs`]), so the rest of the curve runs at the parameters
/// the edge's other curves have, as when every short span went that way; an affine remap
/// of the rest onto the interval moved every interior parameter, and a shell's loop then
/// kept a gap (`issue_1818_mated_shell_wall`). Every other span, however short, stays. Each
/// span is judged on the curve that removal leaves without the spans before it: the
/// removal keeps the end control point, so the next span's first control point changes,
/// which can make that span a pole too. The curve keeps its end points (the removal keeps
/// the end control point); the spans next to a removed run change shape as upstream's
/// removal changes them, which moves the curve's end knot onto them, a rational curve's
/// with the end point's weight. Not upstream (#2129, #21524).
fn without_pole_end_spans(cur: &Curve, zone_tol_3d: f64) -> Result<Curve> {
    // the distinct knots, which bound the spans
    let mut bounds: Vec<f64> = Vec::new();
    for &u in cur.knots() {
        if bounds.last().is_none_or(|&b| u > b) {
            bounds.push(u);
        }
    }
    let (Some(&start), Some(&end)) = (bounds.first(), bounds.last()) else {
        return Ok(cur.clone());
    };
    // the kept spans run from bounds[lo] to bounds[hi]
    let (mut lo, mut hi) = (0, bounds.len().saturating_sub(1));
    let mut kept = cur.clone();
    loop {
        let (cpts, degree) = (kept.cpts(), kept.degree());
        let head = hi.saturating_sub(lo) > 1 && short_end_span_is_pole(cpts, degree, true, false);
        let tail = hi.saturating_sub(lo) > 1 + usize::from(head)
            && short_end_span_is_pole(cpts, degree, false, true);
        if !head && !tail {
            break;
        }
        lo += usize::from(head);
        hi = hi.saturating_sub(usize::from(tail));
        // the runs found so far: [start, bounds[lo]] and [bounds[hi], end]
        let mut runs = Vec::new();
        if let Some(&a) = bounds.get(lo).filter(|_| lo > 0) {
            runs.push((start, a));
        }
        if let Some(&b) = bounds.get(hi).filter(|_| hi + 1 < bounds.len()) {
            runs.push((b, end));
        }
        let removal = cur
            .remove_segs(runs, zone_tol_3d)
            .map_err(SolidError::nurbs_routine(OP_TRIM))?;
        kept = match removal {
            Some(r) => copy_nurb_curve(&r.curve),
            None => return Err(invalid(OP_TRIM, "pole end spans not removed")),
        };
    }
    Ok(kept)
}

/// Whether the `degree + 1` control points of the span starting at control point
/// `first` all lie within `tol` of the first, as check test #15 measures a pole
/// (`SmBSplineCurve::HasInternalPole`, [`BSplineCurve::has_internal_pole`]); `false`
/// when the span runs past the control points. Not upstream (#2090).
fn end_span_is_pole(cpts: &[CPoint], first: usize, degree: usize, tol: f64) -> bool {
    let Some(pt) = cpts.get(first).map(|&p| to_euclid(p)) else {
        return false;
    };
    (1..=degree).all(|jj| {
        cpts.get(first + jj)
            .is_some_and(|&p| pt.closer_than(tol, to_euclid(p)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::nurbs_crv::allocate_nurb_curve;

    /// The removal certificate bounds the move at every parameter, sees a control point
    /// the removal did not put there, and refuses a curve whose knots do not fit.
    #[test]
    fn the_removal_certificate_bounds_the_move_and_sees_a_moved_point() {
        let pw = vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 2.0, 0.5, NOW),
            CPoint::new(3.0, 3.0, -1.0, NOW),
            CPoint::new(4.0, 1.0, 2.0, NOW),
            CPoint::new(6.0, 0.0, 1.0, NOW),
        ];
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 2.5, 2.5, 2.5];
        let before = Curve::new(pw, 3, u).unwrap();
        let removal = before.remove_knot(1.0, 1, 10.0).unwrap();
        assert_eq!(removal.removed, 1);
        let after = BSplineCurve::from_gw_nurb(3, &removal.curve);
        let after = nurb_of(&after, OP_REMOVE_CERT).unwrap().clone();
        let bound = removal_moves_at_most(&before, &after, 1.0, 1).unwrap();
        let sampled = |a: &Curve, b: &Curve| {
            let (ca, cb) = (
                BSplineCurve::from_gw_nurb(3, a),
                BSplineCurve::from_gw_nurb(3, b),
            );
            (0..=250)
                .map(|j| {
                    let t = 0.01 * f64::from(j);
                    let (p, q) = (ca.evaluate_point(t).unwrap(), cb.evaluate_point(t).unwrap());
                    p.distance(q)
                })
                .fold(0.0_f64, f64::max)
        };
        let moved = sampled(&before, &after);
        assert!(moved > 0.1 && moved <= bound, "{moved} {bound}");
        // the first control point moved by 1e-3, which the reinsertion maps to itself
        let mut nudged = after.clone();
        nudged.cpts_mut()[0].x += 1e-3;
        let b2 = removal_moves_at_most(&before, &nudged, 1.0, 1).unwrap();
        assert!(
            b2 >= bound.max(1e-3) && b2 >= sampled(&before, &nudged),
            "{b2}"
        );
        // the knot reinserted twice does not give the curve's knots
        assert!(removal_moves_at_most(&before, &after, 1.0, 2).is_none());
    }

    fn cubic() -> BSplineCurve {
        let pts = [
            [0.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [3.0, 3.0, 1.0],
            [5.0, 1.0, 0.0],
            [6.0, -1.0, 2.0],
            [8.0, 0.0, 0.0],
        ];
        let u = [0.0, 0.0, 0.0, 0.0, 0.3, 0.6, 1.0, 1.0, 1.0, 1.0];
        let mut c = allocate_nurb_curve(5, 3, 9).unwrap();
        for (d, s) in c.cpts_mut().iter_mut().zip(pts) {
            *d = CPoint::new(s[0], s[1], s[2], NOW);
        }
        c.knots_mut().copy_from_slice(&u);
        BSplineCurve::from_nurb(c, 3, false)
    }

    /// The fork's tangent-end call (cd47efd): degree 3, a zero start vector and a
    /// start second derivative, at given stations on [1, 3]. The fit reproduces
    /// X(t) = (s^2, s^3, 2 s^2 - s^3), s = t - 1, which lies in its spline space.
    #[test]
    fn interpolating_curve_at_given_params() {
        let x = |t: f64| {
            let s = t - 1.0;
            Vec3::new(s * s, s * s * s, 2.0 * s * s - s * s * s)
        };
        let u = [1.0, 1.1, 1.5, 2.2, 3.0];
        let pts: Vec<Point3> = u.iter().map(|&t| x(t)).collect();
        let d1 = [Vec3::ZERO];
        let d2 = [Vec3::new(2.0, 0.0, 4.0)];
        let c = BSplineCurve::create_interpolating_curve_with_params(
            ParamMethod::Uniform,
            3,
            3,
            &pts,
            &d1,
            Some(&d2),
            false,
            Some(&u),
        )
        .unwrap();
        for i in 0..=40 {
            let t = 1.0 + 2.0 * f64::from(i) / 40.0;
            let p = c.evaluate_point(t).unwrap();
            assert!((p - x(t)).length() < 1e-12, "t = {t}: {p:?}");
        }
        let d = c.evaluate(1.0, 2, false, false).unwrap();
        assert!(d[1].length() < 1e-12);
        assert!((d[2] - d2[0]).length() < 1e-11);

        // None is the pinned routine.
        let a = BSplineCurve::create_interpolating_curve(
            ParamMethod::ChordLength,
            3,
            3,
            &pts,
            &d1,
            Some(&d2),
            false,
        )
        .unwrap();
        let b = BSplineCurve::create_interpolating_curve_with_params(
            ParamMethod::ChordLength,
            3,
            3,
            &pts,
            &d1,
            Some(&d2),
            false,
            None,
        )
        .unwrap();
        assert_eq!(format!("{a:?}"), format!("{b:?}"));

        // Degree 1 with two points and parameters: no line-segment shortcut, the
        // domain is the parameters'.
        let two = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 2.0, 0.0)];
        let l = BSplineCurve::create_interpolating_curve_with_params(
            ParamMethod::Uniform,
            3,
            1,
            &two,
            &[],
            None,
            false,
            Some(&[2.0, 6.0]),
        )
        .unwrap();
        let m = l.evaluate_point(3.0).unwrap();
        assert!((m - Vec3::new(1.0, 0.5, 0.0)).length() < 1e-15);

        // Refused: wrong count, not strictly increasing, a vector per point.
        let bad = |params: &[f64], vectors: &[Vec3]| {
            BSplineCurve::create_interpolating_curve_with_params(
                ParamMethod::Uniform,
                3,
                3,
                &pts,
                vectors,
                None,
                false,
                Some(params),
            )
        };
        assert!(matches!(
            bad(&u[..4], &[]),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            bad(&[1.0, 1.1, 1.1, 2.2, 3.0], &[]),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            bad(&[1.0, 1.1, f64::NAN, 2.2, 3.0], &[]),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            bad(&u, &[Vec3::ZERO; 5]),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn spacing_drops_weight() {
        let a = CPoint::new(3.0, 4.0, 0.0, 2.0);
        let b = CPoint::new(0.0, 0.0, 0.0, 1.0);
        assert_eq!(control_point_spacing(a, b), 5.0);
    }

    #[test]
    fn arc_and_helix() {
        let f = Axis2Placement::default();
        let c = BSplineCurve::approximate_arc(3, None, &f, 2.0, 0.0, 90.0, 0.01).unwrap();
        let e = c.ends().unwrap();
        assert!((e.start - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-12);
        assert!((e.end - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-9);
        assert!(BSplineCurve::approximate_arc(3, None, &f, 0.0, 0.0, 90.0, 0.01).is_err());
        let h = BSplineCurve::create_helix_segment(&HelixSpec {
            frame: f,
            height: 20.0,
            radius_start: 0.25,
            radius_end: 0.25,
            num_turns: 0.25,
            right_handed: true,
            approx_tol: 1e-7,
        })
        .unwrap();
        assert_eq!(h.form(), BSplineCurveForm::HelicalArc);
        assert!(BSplineCurve::create_helix_segment(&HelixSpec {
            frame: f,
            height: -1.0,
            radius_start: 0.25,
            radius_end: 0.25,
            num_turns: 1.0,
            right_handed: true,
            approx_tol: 1e-7,
        })
        .is_err());
    }

    #[test]
    fn interpolate_and_extend() {
        let pts = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(4.0, 4.0, 0.0),
            Vec3::new(8.0, 4.0, 0.0),
        ];
        let c = BSplineCurve::interpolate_points(
            &pts,
            None,
            3,
            None,
            None,
            false,
            ParamMethod::ChordLength,
        )
        .unwrap();
        assert_eq!(c.degree().unwrap(), 3);
        let ext = c
            .create_extended_curve(1.5, ContinuityType::CInfinity, false)
            .unwrap()
            .unwrap();
        assert!(ext.natural_interval().max() > 1.0);
        assert!(c
            .create_extended_curve(0.5, ContinuityType::CInfinity, true)
            .unwrap()
            .is_none());
        assert_eq!(
            b_spline_cause(c.create_extended_curve(1.5, ContinuityType::C0, true)),
            BSplineFailure::ContinuityNotExtendable {
                continuity: ContinuityType::C0
            }
        );
        let line = BSplineCurve::create_interpolating_curve(
            ParamMethod::ChordLength,
            3,
            1,
            &pts[..2],
            &[],
            None,
            true,
        )
        .unwrap();
        assert_eq!(line.degree().unwrap(), 1);
    }

    #[test]
    fn knots_edit_and_trim() {
        let mut c = cubic();
        c.insert_one_knot(0.45, 2).unwrap();
        assert_eq!(c.number_natural_knots().unwrap(), 12);
        c.insert_knots(&[0.1, 0.2]).unwrap();
        assert_eq!(c.number_natural_knots().unwrap(), 14);
        let mut d = cubic();
        d.insert_one_knot(0.45, 1).unwrap();
        d.dampen_knot_spacing(2.0, 2).unwrap();
        assert_eq!(
            d.knots(None).unwrap().0,
            vec![0.0, 0.3, 0.45, 0.6, 0.8, 1.0]
        );
        assert_eq!(d.number_natural_knots().unwrap(), 13);
        let mut e = cubic();
        assert!(matches!(
            e.dampen_knot_spacing(0.5, 1),
            Err(SolidError::NotConverged { .. })
        ));
        let k = Kernel::default();
        let mut t = cubic();
        let mut ivl = Extent1d::from_min_max(0.2, 0.8);
        t.trim(&k, &mut ivl, TrimMode::Notify).unwrap();
        assert_eq!(t.natural_interval(), Extent1d::from_min_max(0.2, 0.8));
        let mut ivl = Extent1d::from_min_max(-5.0, 0.5);
        assert!(cubic().trim(&k, &mut ivl, TrimMode::Notify).is_err());
    }

    // Two rational quarter circles. A trim just before or after the middle knot
    // leaves an end span shorter than the 3D zone tolerance in UV units, although
    // lifting it onto a plane scaled by 38 makes it longer than that tolerance.
    fn short_span_arc(dim: u64) -> BSplineCurve {
        let r = 0.14;
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let points = [
            CPoint::new(r, 0.0, 0.0, NOW),
            CPoint::new(r * w, r * w, 0.0, w),
            CPoint::new(0.0, r, 0.0, NOW),
            CPoint::new(-r * w, r * w, 0.0, w),
            CPoint::new(-r, 0.0, 0.0, NOW),
        ];
        let mut nurb = allocate_nurb_curve(4, 2, 7).unwrap();
        nurb.cpts_mut().copy_from_slice(&points);
        nurb.knots_mut()
            .copy_from_slice(&[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]);
        BSplineCurve::from_nurb(nurb, dim, false)
    }

    fn lifted_trim_gap(original: &BSplineCurve, trimmed: &BSplineCurve, ivl: Extent1d) -> f64 {
        (0..=64)
            .map(|i| {
                let t = ivl.evaluate(f64::from(i) / 64.0);
                let delta =
                    trimmed.evaluate_point(t).unwrap() - original.evaluate_point(t).unwrap();
                let gap = (38.0 * delta).length();
                assert!(gap.is_finite());
                gap
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn trim_uses_caller_zone_tolerance_for_short_end_span() {
        let k = Kernel::default();
        let original = short_span_arc(3);
        let interval = Extent1d::from_min_max(0.5 - 3.5e-6, 0.9);
        let mut standalone = original.clone();
        let mut standalone_interval = interval;
        standalone
            .trim(&k, &mut standalone_interval, TrimMode::Silent)
            .unwrap();

        let mut owned = original.clone();
        let mut owned_interval = interval;
        owned
            .trim_with_zone_tol(&mut owned_interval, TrimMode::Silent, 1e-9)
            .unwrap();
        assert_eq!(owned_interval, interval);
        assert_eq!(owned.natural_interval(), interval);
        assert_eq!(
            owned.knots(None).unwrap().0,
            vec![interval.min(), 0.5, interval.max()]
        );
        assert_ne!(owned.nurb, standalone.nurb);
        assert!(lifted_trim_gap(&original, &owned, interval) < 1e-12);
        assert!(lifted_trim_gap(&original, &standalone, interval) > k.tolerances.zone_tol_3d);
    }

    // The rational half circle of radius `r` about the origin in z = 0 (two quarters,
    // the middle knot at 0.5), a model curve: every control point carries its weight, as
    // a rational NURB's do (`N_IsCrvRat` reads the first; `NOW` marks no weight).
    fn half_circle(r: f64) -> BSplineCurve {
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let points = [
            CPoint::new(r, 0.0, 0.0, 1.0),
            CPoint::new(r * w, r * w, 0.0, w),
            CPoint::new(0.0, r, 0.0, 1.0),
            CPoint::new(-r * w, r * w, 0.0, w),
            CPoint::new(-r, 0.0, 0.0, 1.0),
        ];
        let mut nurb = allocate_nurb_curve(4, 2, 7).unwrap();
        nurb.cpts_mut().copy_from_slice(&points);
        nurb.knots_mut()
            .copy_from_slice(&[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]);
        BSplineCurve::from_nurb(nurb, 3, false)
    }

    // The largest distance of the curve from the circle of radius `r` about the origin.
    fn off_circle(c: &BSplineCurve, r: f64) -> f64 {
        let ivl = c.natural_interval();
        (0..=256)
            .map(|i| {
                let p = c
                    .evaluate_point(ivl.evaluate(f64::from(i) / 256.0))
                    .unwrap();
                (p.length() - r).abs()
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn wr_575_trim_keeps_a_rational_short_end_span_on_the_circle() {
        // #1529: a trim 1e-7 from the middle knot of a radius 16 half circle leaves an end
        // span of about 3.5e-6, shorter than the 3D zone tolerance
        let r = 16.0;
        let fixed = Kernel::default();
        for (min, max) in [(0.5 - 1e-7, 0.9), (0.1, 0.5 + 1e-7)] {
            let ivl = Extent1d::from_min_max(min, max);
            let mut kept = half_circle(r);
            let mut kept_ivl = ivl;
            kept.trim(&fixed, &mut kept_ivl, TrimMode::Notify).unwrap();
            assert_eq!(kept.knots(None).unwrap().0, vec![min, 0.5, max]);
            let off = off_circle(&kept, r);
            assert!(off < 1e-12 * r, "{ivl:?}: kept span {off} off the circle");
        }
    }

    // Test indices `assert_valid` reports for `c`.
    fn failed_checks(k: &Kernel, c: &BSplineCurve) -> (bool, Vec<u64>) {
        use crate::geom::assert_array::{AssertArray, ObjectKey};
        let mut list = AssertArray::new();
        let ok = c
            .assert_valid(k, Some(&mut list), false, ObjectKey(1))
            .unwrap();
        let idx = (0..list.len())
            .filter_map(|i| list.get(i).map(|r| r.test_index))
            .collect();
        (ok, idx)
    }

    #[test]
    fn issue_2090_kept_rational_end_span_passes_check_test_15() {
        // #2090: a kept end span 1e-8 of the parameter long leaves its three control
        // points about 2e-7 apart, within the 1e-6 pole tolerance of check test #15; the
        // trim then ends at the interior knot, on the circle
        let r = 16.0;
        let fixed = Kernel::default();
        let full = half_circle(r);
        // (d, whether the short span is kept)
        for (d, kept) in [
            (1e-7, true),
            (1e-8, false),
            (2e-9, false),
            (1e-9, false),
            (1e-10, false),
        ] {
            for head in [true, false] {
                let (min, max) = if head { (0.5 - d, 0.9) } else { (0.1, 0.5 + d) };
                let ivl = Extent1d::from_min_max(min, max);
                let mut c = half_circle(r);
                let mut c_ivl = ivl;
                c.trim(&fixed, &mut c_ivl, TrimMode::Notify).unwrap();
                let knots = c.knots(None).unwrap().0;
                if kept {
                    assert_eq!(knots, vec![min, 0.5, max], "d {d}, head {head}");
                    assert_eq!(c_ivl, ivl);
                } else if head {
                    assert_eq!(knots, vec![0.5, max], "d {d}");
                    assert_eq!(c_ivl, Extent1d::from_min_max(0.5, max));
                } else {
                    assert_eq!(knots, vec![min, 0.5], "d {d}");
                    assert_eq!(c_ivl, Extent1d::from_min_max(min, 0.5));
                }
                assert_eq!(c.natural_interval(), c_ivl);
                // the conic is still kept
                let off = off_circle(&c, r);
                assert!(off < 1e-12 * r, "d {d}, head {head}: {off} off the circle");
                // the end within the pole tolerance of the requested point
                let ends = c.ends().unwrap();
                let want_start = full.evaluate_point(min).unwrap();
                let want_end = full.evaluate_point(max).unwrap();
                assert!(
                    (ends.start - want_start).length() < 1e-6,
                    "d {d}, head {head}"
                );
                assert!((ends.end - want_end).length() < 1e-6, "d {d}, head {head}");
                let (ok, idx) = failed_checks(&fixed, &c);
                assert!(ok && !idx.contains(&15), "d {d}, head {head}: {idx:?}");
            }
        }
    }

    #[test]
    fn issue_2424_both_pieces_of_a_split_end_at_the_same_parameter() {
        // #2424: an edge split `d` from the middle knot of a radius 16 half circle. Where
        // the span between the split and the knot is a pole (#2090), the trim ends at the
        // knot whichever side of the split it keeps, so the two pieces, and the UV trims
        // split at the edge's end, meet at one parameter; a longer span is kept on both
        // sides and the split stays where it was asked
        let r = 16.0;
        let fixed = Kernel::default();
        // (d, where the pieces meet)
        for (d, meet) in [
            (1e-8, 0.5),
            (-1e-8, 0.5),
            (1e-7, 0.5 + 1e-7),
            (-1e-7, 0.5 - 1e-7),
        ] {
            let split = 0.5 + d;
            let mut before = half_circle(r);
            let mut before_ivl = Extent1d::from_min_max(0.1, split);
            before
                .trim(&fixed, &mut before_ivl, TrimMode::Notify)
                .unwrap();
            let mut after = half_circle(r);
            let mut after_ivl = Extent1d::from_min_max(split, 0.9);
            after
                .trim(&fixed, &mut after_ivl, TrimMode::Notify)
                .unwrap();
            assert_eq!(before_ivl, Extent1d::from_min_max(0.1, meet), "d {d}");
            assert_eq!(after_ivl, Extent1d::from_min_max(meet, 0.9), "d {d}");
            assert_eq!(before.natural_interval(), before_ivl, "d {d}");
            assert_eq!(after.natural_interval(), after_ivl, "d {d}");
            // the interval alone is the one the trim makes
            let mut only = Extent1d::from_min_max(split, 0.9);
            half_circle(r)
                .trim(&fixed, &mut only, TrimMode::IntervalOnly)
                .unwrap();
            assert_eq!(only, after_ivl, "d {d}");
            for c in [&before, &after] {
                let off = off_circle(c, r);
                assert!(off < 1e-12 * r, "d {d}: {off} off the circle");
                let (ok, idx) = failed_checks(&fixed, c);
                assert!(ok && !idx.contains(&15), "d {d}: {idx:?}");
            }
        }
    }

    #[test]
    fn wr_575_split_pieces_of_a_circle_within_the_zone_tolerance_tile_as_asked() {
        // `intersect.curve_class_p5` gen0231 (#17404): a circle of radius 1e-6, its NURB
        // knots at the quarters, split into n equal pieces. Each 90-degree knot span is
        // within the 1e-5 zone tolerance, so no end moves to a knot: before, 0.2 moved to
        // 0.25 and 0.4 to 0.25, and [0, 0.25], [0.2, 0.4], [0.25, 0.5] overlapped
        use crate::curve::curve::p2::Curve as Geom;
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let k = Kernel::default();
        let r = 1e-6;
        let circle = Geom::from(
            Ellipse::new_circle(
                &k,
                Vec3::ZERO,
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent1d::from_min_max(0.0, 360.0),
                r,
                &EllipseOptions::default(),
            )
            .unwrap(),
        );
        assert_eq!(circle.natural_interval(), Extent1d::from_min_max(0.0, 1.0));
        for n in 3..=8u32 {
            for j in 0..n {
                let ivl = Extent1d::from_min_max(
                    f64::from(j) / f64::from(n),
                    f64::from(j + 1) / f64::from(n),
                );
                let mut piece = circle.copy(&k).unwrap();
                let mut piece_ivl = ivl;
                piece.trim(&k, &mut piece_ivl, TrimMode::Notify).unwrap();
                // exactly the requested interval, so the pieces meet end to end
                assert_eq!(piece_ivl, ivl, "n {n}, piece {j}");
                assert_eq!(piece.natural_interval(), ivl, "n {n}, piece {j}");
                // the piece's ends are the circle's points there: a clamped curve ends at
                // its end control points, which the trim takes from the circle (rounding
                // of a few ulps of r), and the end-span cleanup moves only interior ones
                for t in [ivl.min(), ivl.max()] {
                    let want = circle.evaluate_point(&k, t).unwrap();
                    let got = piece.evaluate_point(&k, t).unwrap();
                    let gap = (got - want).length();
                    assert!(gap <= 1e-12 * r, "n {n}, piece {j}, t {t}: {gap}");
                }
            }
        }
    }

    #[test]
    fn wr_575_trim_end_moves_to_the_nearer_end_of_its_own_knot_span() {
        // a radius 16 half circle with a second knot 2e-9 past its middle knot: both ends
        // of the knot span [0.5, 0.5 + 2e-9] are within a pole of any end inside it. The
        // end moves to the nearer end of that span, the same answer for both sides of a
        // split; an end just past the second knot moves to it, never to 0.5 outside its
        // own span (whose piece to it is a pole too)
        let second = 0.5 + 2e-9;
        let with_second = |r: f64| {
            let mut c = half_circle(r);
            c.insert_one_knot(second, 1).unwrap();
            c
        };
        let c = with_second(16.0);
        let knots = c.knots(None).unwrap().0;
        assert_eq!(knots, vec![0.0, 0.5, second, 1.0]);
        let cur = c.nurb.as_ref().unwrap();
        for (t, nearer) in [
            (0.5 + 1.5e-9, second),
            (0.5 + 0.5e-9, 0.5),
            (second + 1e-9, second),
        ] {
            let got = knot_within_pole(cur, &knots, t, 1.0, ZONE_TOL_3D, 2).unwrap();
            assert_eq!(got, nearer, "t {t}");
        }
        // on a knot, outside the curve and NaN: the end stays
        for t in [0.5, second, -1.0, 2.0] {
            assert_eq!(
                knot_within_pole(cur, &knots, t, 1.0, ZONE_TOL_3D, 2).unwrap(),
                t
            );
        }
        assert!(knot_within_pole(cur, &knots, f64::NAN, 1.0, ZONE_TOL_3D, 2)
            .unwrap()
            .is_nan());
        // the same curve with radius 1e-6 is degenerate at the zone tolerance (its box is
        // 2e-6 across): every end stays as asked
        let tiny = with_second(1e-6);
        let tiny_cur = tiny.nurb.as_ref().unwrap();
        for t in [0.5 + 1.5e-9, 0.5 + 0.5e-9, second + 1e-9, 0.45] {
            let got = knot_within_pole(tiny_cur, &knots, t, 1.0, ZONE_TOL_3D, 2).unwrap();
            assert_eq!(got, t, "t {t}");
        }
    }

    #[test]
    fn wr_575_split_inside_a_short_knot_span_meets_at_the_knot_on_the_circle() {
        // a radius 16 half circle with a second knot 1e-7 past its middle knot (a knot
        // span about 4.5e-6 long, under the 1e-5 zone tolerance), split 1e-8 before the
        // second knot: the piece from the split to that knot (about 4.5e-7) is a pole, so
        // both pieces end at the knot and stay exactly on the circle, and neither has a
        // pole span for check test #15
        let r = 16.0;
        let k = Kernel::default();
        let second = 0.5 + 1e-7;
        let split = second - 1e-8;
        let with_second = || {
            let mut c = half_circle(r);
            c.insert_one_knot(second, 1).unwrap();
            c
        };
        let mut before = with_second();
        let mut before_ivl = Extent1d::from_min_max(0.1, split);
        before.trim(&k, &mut before_ivl, TrimMode::Notify).unwrap();
        let mut after = with_second();
        let mut after_ivl = Extent1d::from_min_max(split, 0.9);
        after.trim(&k, &mut after_ivl, TrimMode::Notify).unwrap();
        assert_eq!(before_ivl, Extent1d::from_min_max(0.1, second));
        assert_eq!(after_ivl, Extent1d::from_min_max(second, 0.9));
        assert_eq!(before.natural_interval(), before_ivl);
        assert_eq!(after.natural_interval(), after_ivl);
        for c in [&before, &after] {
            let off = off_circle(c, r);
            assert!(off < 1e-12 * r, "{off} off the circle");
            let (ok, idx) = failed_checks(&k, c);
            assert!(ok && !idx.contains(&15), "{idx:?}");
        }
    }

    #[test]
    fn wr_575_non_rational_short_end_span_is_still_removed() {
        let k = Kernel::default();
        // a polynomial (weights 1) curve with an interior knot at 0.5
        let points = [
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(10.0, 20.0, 0.0, NOW),
            CPoint::new(30.0, 30.0, 10.0, NOW),
            CPoint::new(40.0, 10.0, 0.0, NOW),
            CPoint::new(60.0, 0.0, 0.0, NOW),
        ];
        let mut nurb = allocate_nurb_curve(4, 2, 7).unwrap();
        nurb.cpts_mut().copy_from_slice(&points);
        nurb.knots_mut()
            .copy_from_slice(&[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]);
        let original = BSplineCurve::from_nurb(nurb, 3, false);
        let ivl = Extent1d::from_min_max(0.5 - 1e-8, 0.9);
        let mut a = original;
        let mut a_ivl = ivl;
        a.trim(&k, &mut a_ivl, TrimMode::Notify).unwrap();
        // upstream's `N_CrvRemoveDegenSegs`: the short span at the interior knot is gone
        // and the requested interval stays
        assert_eq!(a.knots(None).unwrap().0, vec![0.5 - 1e-8, 0.9]);
        assert_eq!(a_ivl, ivl);
        assert_eq!(a.natural_interval(), ivl);
    }

    #[test]
    fn uv_trim_keeps_short_head_and_tail_spans() {
        let k = Kernel::default();
        for mode in [TrimMode::Notify, TrimMode::Silent] {
            for (min, max) in [(0.5 - 3.5e-6, 0.9), (0.1, 0.5 + 3.5e-6)] {
                let original = short_span_arc(2);
                let mut trimmed = original.clone();
                let mut ivl = Extent1d::from_min_max(min, max);
                trimmed.trim(&k, &mut ivl, mode).unwrap();
                assert_eq!(ivl, Extent1d::from_min_max(min, max));
                assert_eq!(trimmed.natural_interval(), ivl);
                let gap = lifted_trim_gap(&original, &trimmed, ivl);
                assert!(gap < 1e-12, "{mode:?}, {ivl:?}: lifted gap {gap}");
                // The interior knot and both pieces must survive the trim.
                assert_eq!(trimmed.knots(None).unwrap().0, vec![min, 0.5, max]);
            }
        }
    }

    #[test]
    fn model_space_trim_still_removes_short_end_spans() {
        let k = Kernel::default();
        for (min, max) in [(0.5 - 3.5e-6, 0.9), (0.1, 0.5 + 3.5e-6)] {
            let original = short_span_arc(3);
            let ivl = Extent1d::from_min_max(min, max);
            let mut model = original.clone();
            let mut model_ivl = ivl;
            model.trim(&k, &mut model_ivl, TrimMode::Notify).unwrap();
            // upstream's `N_CrvRemoveDegenSegs` still runs on a model curve: the short
            // span at the interior knot is gone (a UV curve keeps it, above)
            assert_eq!(model.knots(None).unwrap().0, vec![min, max]);
            let gap = lifted_trim_gap(&original, &model, ivl);
            assert!(gap > k.tolerances.zone_tol_3d, "gap {gap}");
        }
    }

    // What the trim drops stays at the trimmed curve's end: the untrimmed curve's part
    // `[from, to]` lies in the hull of its control points, as the curve is not rational. So
    // each of those points within `bound` of the trimmed curve's point at `end` puts the whole
    // dropped image within `bound` of it: a closed bound, no samples.
    fn assert_dropped_part_within(
        original: &BSplineCurve,
        trimmed: &BSplineCurve,
        (from, to): (f64, f64),
        end: f64,
        bound: f64,
        label: &str,
    ) {
        let dropped = crv_trim(original.nurb.as_ref().unwrap(), from, to).unwrap();
        let at = trimmed.evaluate_point(end).unwrap();
        for c in dropped.cpts() {
            let gap = det::hypot(c.x - at.x, c.y - at.y);
            assert!(
                gap <= bound,
                "{label}: dropped control point {gap:e} from the end"
            );
        }
    }

    // The knots of `of` (with their multiplicities) that `into` lacks, for a refinement of
    // `into` onto the union of the two knot vectors.
    fn knots_lacking(of: &[f64], into: &[f64]) -> Vec<f64> {
        let mut lacking = Vec::new();
        for (at, &u) in of.iter().enumerate() {
            let rank = of[..at].iter().filter(|&&v| v == u).count();
            if into.iter().filter(|&&v| v == u).count() <= rank {
                lacking.push(u);
            }
        }
        lacking
    }

    // The partner #21524 certifies the trimmed UV curve on: the same curve as the edge's model
    // curve on the plane z = 0, trimmed with the same kernel to the same interval. A model
    // curve's trim takes out every span shorter than the zone tolerance (upstream's
    // `N_CrvRemoveDegenSegs`), so the partner also loses the UV curve's short non-pole span
    // (when there is one, the UV knot that bounds it lies near `short_near`). The knots are
    // the parameterisation: the UV knots are the partner's, bit for bit, plus that one. Without
    // a short span the two curves are one (same knot vector, same control points). With one,
    // the partner stretches a neighbour over the short span's parameters, which bends the
    // spans that share its knots. The gap between the two at one parameter is then bounded
    // over the whole interval, in closed form: refined onto the union of their knot vectors
    // (knot insertion leaves a curve as it is), both have one basis, and the difference curve
    // lies in the hull of the differences of their control points (no weights). That bound,
    // rounded up for the refinement's arithmetic, stays within the zone tolerance, the
    // bound an edge's curves meet at one parameter. An affine remap of the kept knots onto the
    // interval (the first version of this fix) moved every interior knot, and a shell's loop
    // then kept a gap (`issue_1818_mated_shell_wall`).
    fn assert_runs_with_partner(
        k: &Kernel,
        original: &BSplineCurve,
        trimmed: &BSplineCurve,
        ivl: Extent1d,
        short_near: Option<f64>,
        label: &str,
    ) {
        let mut partner = BSplineCurve::from_nurb(original.nurb.clone().unwrap(), 3, false);
        let mut partner_ivl = ivl;
        partner.trim(k, &mut partner_ivl, TrimMode::Notify).unwrap();
        assert_eq!(partner_ivl, ivl, "{label}");
        let uv_knots = trimmed.knots(None).unwrap().0;
        let partner_knots = partner.knots(None).unwrap().0;
        // the UV knots the partner does not have (bitwise): none, or the short span's
        let extra: Vec<f64> = uv_knots
            .iter()
            .copied()
            .filter(|u| !partner_knots.contains(u))
            .collect();
        assert_eq!(uv_knots.len(), partner_knots.len() + extra.len(), "{label}");
        let (uv, other) = (
            trimmed.nurb.as_ref().unwrap(),
            partner.nurb.as_ref().unwrap(),
        );
        match (short_near, extra.as_slice()) {
            (None, []) => {
                assert_eq!(uv.knots(), other.knots(), "{label}");
                assert_eq!(uv.cpts().len(), other.cpts().len(), "{label}");
                for (p, q) in uv.cpts().iter().zip(other.cpts()) {
                    let gap = det::hypot(p.x - q.x, p.y - q.y);
                    assert!(gap <= 8.0 * f64::EPSILON, "{label}: control point {gap:e}");
                }
            }
            (Some(near), &[s]) if (s - near).abs() < 1e-3 => {
                assert!(!uv.is_rational() && !other.is_rational(), "{label}");
                let refined = |c: &Curve, of: &Curve| {
                    let lacking = knots_lacking(of.knots(), c.knots());
                    if lacking.is_empty() {
                        c.clone()
                    } else {
                        c.refine(&lacking).unwrap()
                    }
                };
                let (uv, other) = (refined(uv, other), refined(other, uv));
                assert_eq!(uv.knots(), other.knots(), "{label}");
                let (mut gap, mut scale) = (0.0_f64, 0.0_f64);
                for (p, q) in uv.cpts().iter().zip(other.cpts()) {
                    gap = gap.max(det::hypot(p.x - q.x, p.y - q.y));
                    scale = scale.max(p.x.abs()).max(p.y.abs());
                }
                let bound = gap + 64.0 * f64::EPSILON * scale;
                assert!(bound <= ZONE_TOL_3D, "{label}: gap bound {bound:e}");
            }
            _ => panic!("{label}: UV knots {uv_knots:?}, the partner's {partner_knots:?}"),
        }
    }

    // A quadratic UV curve whose first span [0, 1e-4] is a pole (its three control points
    // coincide), with interior knots at 0.5 and 0.75; `reversed` gives the same curve run
    // backwards, its pole span at the end.
    fn pole_head_uv_curve(reversed: bool) -> BSplineCurve {
        let mut points = [
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(0.5, 0.2, 0.0, NOW),
            CPoint::new(1.0, 0.0, 0.0, NOW),
            CPoint::new(1.2, 0.3, 0.0, NOW),
        ];
        let mut knots = [0.0, 0.0, 0.0, 1e-4, 0.5, 0.75, 1.0, 1.0, 1.0];
        if reversed {
            points.reverse();
            knots.reverse();
            for u in &mut knots {
                *u = 1.0 - *u;
            }
        }
        let mut nurb = allocate_nurb_curve(5, 2, 8).unwrap();
        nurb.cpts_mut().copy_from_slice(&points);
        nurb.knots_mut().copy_from_slice(&knots);
        BSplineCurve::from_nurb(nurb, 2, false)
    }

    #[test]
    fn uv_trim_with_a_pole_end_keeps_its_short_other_end() {
        let k = Kernel::default();
        // The trim keeps the pole span at one end and a span of 1e-6 at the other end,
        // past an interior knot. The curve's speed there is about 2.2, so that span is
        // about 2.2e-6 long, below the zone tolerance (1e-5), but it is no pole.
        for reversed in [false, true] {
            let original = pole_head_uv_curve(reversed);
            let (ivl, kept) = if reversed {
                (
                    Extent1d::from_min_max(0.25 - 1e-6, 1.0),
                    (0.25 - 1e-6, 1.0 - 1e-4),
                )
            } else {
                (
                    Extent1d::from_min_max(0.0, 0.75 + 1e-6),
                    (1e-4, 0.75 + 1e-6),
                )
            };
            let mut trimmed = original.clone();
            let mut trimmed_ivl = ivl;
            trimmed
                .trim(&k, &mut trimmed_ivl, TrimMode::Notify)
                .unwrap();
            assert_eq!(trimmed_ivl, ivl, "reversed {reversed}");
            assert_eq!(trimmed.natural_interval(), ivl, "reversed {reversed}");

            let label = format!("reversed {reversed}");
            // Only the pole span goes, as upstream's removal takes it out: the short
            // non-pole span keeps its knot and its control points (those of the exact
            // restriction), and the rest runs at the partner's parameters.
            assert_eq!(trimmed.knots(None).unwrap().0.len(), 4, "{label}");
            let short_near = if reversed { 0.25 } else { 0.75 };
            assert_runs_with_partner(&k, &original, &trimmed, ivl, Some(short_near), &label);
            let restriction = crv_trim(original.nurb.as_ref().unwrap(), kept.0, kept.1).unwrap();
            let (cpts, kept_cpts) = (trimmed.nurb.as_ref().unwrap().cpts(), restriction.cpts());
            let short_span = 3;
            if reversed {
                assert_eq!(cpts[..short_span], kept_cpts[..short_span], "{label}");
            } else {
                let (n, m) = (cpts.len(), kept_cpts.len());
                assert_eq!(
                    cpts[n - short_span..],
                    kept_cpts[m - short_span..],
                    "{label}"
                );
            }
            // the ends stay on the curve's ends (the pole is one point)
            for t in [ivl.min(), ivl.max()] {
                let gap = trimmed.evaluate_point(t).unwrap() - original.evaluate_point(t).unwrap();
                assert!(gap.length() <= 4.0 * f64::EPSILON, "reversed {reversed}");
            }
            // the dropped pole span stays within the pole tolerance of that end
            let (dropped, end) = if reversed {
                ((kept.1, ivl.max()), ivl.max())
            } else {
                ((ivl.min(), kept.0), ivl.min())
            };
            let pole_tol = ZONE_TOL_3D / 10.0;
            assert_dropped_part_within(&original, &trimmed, dropped, end, pole_tol, &label);
            // and check test #15 finds no pole
            assert!(!trimmed.has_internal_pole(&k, ZONE_TOL_3D / 10.0).unwrap());
        }
    }

    // A quadratic UV curve with the knots `knots` and the control points `xs` on the u
    // axis.
    fn uv_curve_on_u_axis(knots: &[f64], xs: &[f64]) -> BSplineCurve {
        let mut nurb = allocate_nurb_curve(xs.len() - 1, 2, knots.len() - 1).unwrap();
        for (cpt, &x) in nurb.cpts_mut().iter_mut().zip(xs) {
            *cpt = CPoint::new(x, 0.0, 0.0, NOW);
        }
        nurb.knots_mut().copy_from_slice(knots);
        BSplineCurve::from_nurb(nurb, 2, false)
    }

    #[test]
    fn uv_trim_removes_the_whole_run_of_pole_spans_at_an_end() {
        let k = Kernel::default();
        let pole_tol = ZONE_TOL_3D / 10.0;
        // (curve, where the first span that is no pole starts); the trim's end at 0.9
        // moves only the last two control points. In the first curve the second span is
        // no pole on the curve's control points (0, 0, 1.1e-6), and it would be none on
        // the exact restriction either, which starts at C(1e-4) = (0, 0); but the removal
        // keeps the end control point (0.8e-6, 0), and then it is one. In the second the
        // second span is a pole longer than the zone tolerance mapped to the parameter
        // (1e-5 / 0.18 at the start).
        let cases = [
            (
                uv_curve_on_u_axis(
                    &[0.0, 0.0, 0.0, 1e-4, 2e-4, 0.5, 1.0, 1.0, 1.0],
                    &[0.8e-6, 0.0, 0.0, 1.1e-6, 0.5, 1.0],
                ),
                2e-4,
            ),
            (
                uv_curve_on_u_axis(
                    &[0.0, 0.0, 0.0, 1e-5, 1e-2, 0.5, 1.0, 1.0, 1.0],
                    &[0.0, 0.9e-6, 0.0, 0.9e-6, 0.5, 1.0],
                ),
                1e-2,
            ),
        ];
        for (at, (original, kept)) in cases.into_iter().enumerate() {
            let ivl = Extent1d::from_min_max(0.0, 0.9);
            let mut trimmed = original.clone();
            let mut trimmed_ivl = ivl;
            trimmed
                .trim(&k, &mut trimmed_ivl, TrimMode::Notify)
                .unwrap();
            assert_eq!(trimmed_ivl, ivl, "case {at}");
            assert_eq!(trimmed.natural_interval(), ivl, "case {at}");
            let label = format!("case {at}");
            // two spans are left, those of [kept, 0.9]; with no short span that is no
            // pole, the UV curve runs with its partner on all of them
            assert_eq!(trimmed.knots(None).unwrap().0.len(), 3, "{label}");
            assert_runs_with_partner(&k, &original, &trimmed, ivl, None, &label);
            assert!(!trimmed.has_internal_pole(&k, pole_tol).unwrap(), "{label}");
            // the two dropped pole spans stay within twice the pole tolerance each of the
            // trimmed curve's start
            let bound = 4.0 * pole_tol;
            assert_dropped_part_within(&original, &trimmed, (0.0, kept), 0.0, bound, &label);
        }
    }

    #[test]
    fn uv_trim_fix_preserves_interval_only_and_curve_dispatch() {
        let k = Kernel::default();
        let original = short_span_arc(2);
        let mut untouched = original.clone();
        let mut ivl = Extent1d::from_min_max(0.5 - 3.5e-6, 0.9);
        untouched
            .trim(&k, &mut ivl, TrimMode::IntervalOnly)
            .unwrap();
        assert_eq!(untouched.nurb, original.nurb);

        let mut curve = crate::curve::curve::Curve::from(original.clone());
        curve.trim(&k, &mut ivl, TrimMode::Silent).unwrap();
        for i in 0..=64 {
            let t = ivl.evaluate(f64::from(i) / 64.0);
            let delta = curve.evaluate_point(&k, t).unwrap() - original.evaluate_point(t).unwrap();
            assert!((38.0 * delta).length() < 1e-12);
        }
    }

    /// #33565, both cases. Asking for the tangent the start already has, while moving it, only
    /// moves the end region: the curve keeps bending the way it did there (the "to" frame was
    /// the "from" one turned over, so cross(C', C'') changed sign). And a rational end's
    /// tangent is along its first two points themselves, so the tangent asked is the one the
    /// result has (it was 37.6 degrees off, turned from the weighted points' difference).
    #[test]
    fn deform_keeps_the_side_of_a_kept_tangent_and_reads_a_rational_tangent_from_its_points() {
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0, 1.0, 1.0];
        let curve = |pts: &[[f64; 3]]| {
            let cpts = pts
                .iter()
                .map(|[x, y, w]| CPoint::new(x * w, y * w, 0.0, if *w == 1.0 { NOW } else { *w }))
                .collect();
            BSplineCurve::from_nurb(Curve::new(cpts, 3, knots.clone()).unwrap(), 3, false)
        };
        let start = |c: &BSplineCurve| c.evaluate(0.0, 2, false, false).unwrap();
        let unit = |v: Vec3| v / v.length();

        let mut c = curve(&[
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [2.0, 1.5, 1.0],
            [3.0, 1.5, 1.0],
            [4.0, 1.0, 1.0],
            [5.0, 0.0, 1.0],
        ]);
        let before = start(&c);
        let bend = before[1].cross(before[2]).z;
        assert!((bend + 121.5).abs() < 1e-9, "{bend}");
        let end = c.ends().unwrap().end;
        c.deform_to_end_point_targets(
            Some(Vec3::new(0.0, 0.1, 0.0)),
            None,
            Some(Vec3::new(1.0, 1.0, 0.0)),
            InValueType::Specified,
            None,
            InValueType::Same,
        )
        .unwrap();
        let after = start(&c);
        assert!((after[0] - Vec3::new(0.0, 0.1, 0.0)).length() < 1e-12);
        assert!((unit(after[1]) - unit(before[1])).length() < 1e-12);
        // the end region only moved: the same derivatives, so the same bend
        assert!((after[1] - before[1]).length() < 1e-9, "{:?}", after[1]);
        assert!((after[2] - before[2]).length() < 1e-9, "{:?}", after[2]);
        assert!((c.ends().unwrap().end - end).length() < 1e-12);

        let mut r = curve(&[
            [5.0, 5.0, 1.0],
            [6.0, 5.0, 3.0],
            [7.0, 6.0, 1.0],
            [8.0, 6.0, 1.0],
            [9.0, 5.0, 1.0],
            [10.0, 5.0, 1.0],
        ]);
        assert!((unit(start(&r)[1]) - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-12);
        r.deform_to_end_point_targets(
            None,
            None,
            Some(Vec3::new(0.0, 1.0, 0.0)),
            InValueType::Specified,
            None,
            InValueType::Same,
        )
        .unwrap();
        let tangent = unit(start(&r)[1]);
        assert!(
            (tangent - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-12,
            "{tangent:?}"
        );
        assert!((start(&r)[0] - Vec3::new(5.0, 5.0, 0.0)).length() < 1e-12);

        // a target tangent too short to set the frame's plane as given, square to the
        // tangent and off the plane of the arbitrary perpendicular: the end turns, at both
        // ends, onto it, and is not flattened onto a line
        for at_start in [true, false] {
            let mut t = curve(&[
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [2.0, 1.0, 1.0],
                [3.0, 1.0, 1.0],
                [4.0, 0.0, 1.0],
                [5.0, 0.0, 1.0],
            ]);
            let tiny = Some(Vec3::new(0.0, 0.0, 1e-12));
            let (start_t, end_t) = if at_start { (tiny, None) } else { (None, tiny) };
            let (start_kind, end_kind) = if at_start {
                (InValueType::Specified, InValueType::Same)
            } else {
                (InValueType::Same, InValueType::Specified)
            };
            t.deform_to_end_point_targets(None, None, start_t, start_kind, end_t, end_kind)
                .unwrap();
            let u = if at_start { 0.0 } else { 1.0 };
            let d = t.evaluate(u, 2, false, false).unwrap();
            assert!(
                (unit(d[1]) - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-9,
                "{at_start}: {:?}",
                d[1]
            );
            assert!(d[1].cross(d[2]).length() > 1.0, "{at_start}: {:?}", d[2]);
        }
    }

    #[test]
    fn deform_and_backedges() {
        let mut c = cubic();
        c.deform_to_end_point_targets(
            Some(Vec3::new(0.0, 0.5, 0.0)),
            None,
            None,
            InValueType::Same,
            None,
            InValueType::Same,
        )
        .unwrap();
        let s = c.ends().unwrap().start;
        assert!((s - Vec3::new(0.0, 0.5, 0.0)).length() < 1e-12);
        let mut q = cubic();
        q.degree_reduction(10.0, false).unwrap();
        assert_eq!(q.degree().unwrap(), 2);
        assert!(matches!(
            q.deform_to_end_point_targets(
                None,
                None,
                None,
                InValueType::Specified,
                None,
                InValueType::Same
            ),
            Err(e) if e.nurbs_failure()
                == Some(&NurbsFailure::BSpline(BSplineFailure::StartTangentNotGiven))
                && e.sm_status() == Some(crate::error::SM_ERR)
        ));
        // degree 2: elevated to 3 first (DegreeElevate)
        q.deform_to_end_point_targets(
            Some(Vec3::new(0.0, 0.5, 0.0)),
            None,
            None,
            InValueType::Same,
            None,
            InValueType::Same,
        )
        .unwrap();
        let s = q.ends().unwrap().start;
        assert!((s - Vec3::new(0.0, 0.5, 0.0)).length() < 1e-12);
        let mut knot = 0.5;
        let r = cubic()
            .set_intersection_curve_through_point::<crate::nurbs::b_spline_surface::BSplineSurface>(
                &Kernel::default(),
                &mut knot,
                Vec3::new(4.0, 2.0, 0.0),
                None,
                &mut [],
                &[],
                &[],
                0.1,
            );
        // not an intersector-form curve
        assert!(matches!(
            r,
            Err(e) if e.nurbs_failure()
                == Some(&NurbsFailure::BSpline(BSplineFailure::NotIntersectionCurve))
                && e.sm_status() == Some(crate::error::SM_ERR)
        ));
    }

    /// The B-spline failure of `r`, after checking that it keeps the status `SM_ERR` it had
    /// as a phrase and has the class its cause names.
    fn b_spline_cause<T>(r: Result<T>) -> BSplineFailure {
        match r {
            Err(e) => {
                assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR), "{e:?}");
                match e.nurbs_failure() {
                    Some(NurbsFailure::BSpline(b)) => {
                        assert_eq!(e.kind(), b.kind(), "{e:?}");
                        *b
                    }
                    other => panic!("{other:?}"),
                }
            }
            Ok(_) => panic!("the call succeeded"),
        }
    }

    /// The argument checks of the curve constructors and methods name their causes.
    #[test]
    fn argument_checks_name_their_causes() {
        use crate::error::ErrorKind;
        let pts = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(3.0, 1.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
        ];
        let three = [Vec3::new(1.0, 0.0, 0.0); 3];
        let par = ParamMethod::ChordLength;
        let b = b_spline_cause(cubic().approximate_rational_curve(0.1));
        assert_eq!(b, BSplineFailure::NotRational);
        assert_eq!(b.kind(), ErrorKind::Unsupported);
        let b = b_spline_cause(BSplineCurve::create_interpolating_curve(
            par,
            4,
            3,
            &pts,
            &[],
            None,
            false,
        ));
        assert_eq!(b, BSplineFailure::DimensionNot2Or3 { dim: 4 });
        assert_eq!(b.kind(), ErrorKind::InvalidInput);
        let b = b_spline_cause(BSplineCurve::create_interpolating_curve(
            par, 3, 3, &pts, &three, None, false,
        ));
        assert_eq!(b, BSplineFailure::TooManyVectors { given: 3 });
        let b = b_spline_cause(BSplineCurve::create_approximating_curve(
            5, par, 3, 3, &pts, &three, None,
        ));
        assert_eq!(b, BSplineFailure::TooManyVectors { given: 3 });
        // a count of 0 control points, though points are given
        let b = b_spline_cause(BSplineCurve::create_approximating_curve(
            0,
            par,
            3,
            3,
            &pts,
            &[],
            None,
        ));
        assert_eq!(b, BSplineFailure::NoControlPoints);
        let b = b_spline_cause(cubic().deform_to_end_point_targets(
            None,
            None,
            None,
            InValueType::Same,
            None,
            InValueType::Specified,
        ));
        assert_eq!(b, BSplineFailure::EndTangentNotGiven);
        assert_eq!(b.kind(), ErrorKind::InvalidInput);
        match b_spline_cause(cubic().degree_reduction(1e-12, false)) {
            b @ BSplineFailure::DegreeNotReducible { error, tolerance } => {
                assert_eq!(tolerance, 1e-12);
                assert!(error > tolerance, "{error}");
                assert_eq!(b.kind(), ErrorKind::NotWithinTolerance);
            }
            other => panic!("{other:?}"),
        }
        let mut line = BSplineCurve::create_line_segment(3, pts[0], pts[1]).unwrap();
        let b = b_spline_cause(line.degree_reduction(1.0, false));
        assert_eq!(b, BSplineFailure::DegreeTooLowToReduce { degree: 1 });
        assert_eq!(b.kind(), ErrorKind::InvalidInput);
    }

    #[test]
    fn compat_scale_and_points() {
        let mut v = vec![
            cubic(),
            BSplineCurve::approximate_arc(
                3,
                None,
                &Axis2Placement::default(),
                1.0,
                0.0,
                180.0,
                0.01,
            )
            .unwrap(),
        ];
        BSplineCurve::make_curves_compatible(&mut v, 1e-6).unwrap();
        assert_eq!(
            v[0].number_natural_knots().unwrap(),
            v[1].number_natural_knots().unwrap()
        );
        let mut w = vec![cubic(), cubic()];
        BSplineCurve::synchronize_knots_of_curves(&mut w, 1e-6).unwrap();
        let mut c = cubic();
        c.scale(2.0).unwrap();
        c.scale_knot_vector(5.0, 7.0).unwrap();
        assert_eq!(c.natural_interval(), Extent1d::from_min_max(5.0, 7.0));
        let (p, t) = cubic().equally_spaced_points(0.0, 1.0, 5, 1e-3).unwrap();
        assert_eq!((p.len(), t.len()), (6, 6));
        let mut r = cubic();
        r.reparametrize_with_arc_length().unwrap();
        assert!(BSplineCurve::new(3).scale(1.0).is_err());
    }

    #[test]
    fn dampen_absurd_multiplicity_is_an_error() {
        // fuzz regressions (nurbs.b_spline_curve_n_lib fuzz00889, fuzz01344): a huge
        // multiplicity inserted knots one at a time without end
        let mut c = cubic();
        let before = c.knots(None).unwrap();
        let r = c.dampen_knot_spacing(0.5, usize::MAX);
        assert!(r.is_err());
        assert_eq!(c.knots(None).unwrap(), before);
    }

    #[test]
    fn copy_source_evidence_observes_actual_knot_fixup() {
        let stable = cubic();
        let (observed, outcome) = stable.copy_with_source();
        assert_eq!(outcome, CopySourceOutcome::Preserved);
        assert!(observed.same_definition(&stable.copy()));

        let mut near_knots = cubic();
        let close = f64::from_bits(0.3_f64.to_bits() + 1);
        near_knots.nurb.as_mut().unwrap().knots_mut()[5] = close;
        let original_knots = near_knots.nurb.as_ref().unwrap().knots().to_vec();
        let plain = near_knots.copy();
        assert!(
            !plain.same_definition(&near_knots),
            "the source has an actual knot fix-up"
        );
        let (observed, outcome) = near_knots.copy_with_source();
        assert_eq!(outcome, CopySourceOutcome::Uncertified);
        assert!(
            observed.same_definition(&plain),
            "metadata leaves the actual copy unchanged"
        );
        assert_eq!(near_knots.nurb.as_ref().unwrap().knots(), original_knots);
    }

    #[test]
    fn source_trim_evidence_reports_the_actual_complementary_knot_spans() {
        let k = Kernel::default();
        let zone = zone_tol_3d(&k, SmallTopoType::NormalSize);
        let requested = f64::from_bits(0.3_f64.to_bits() + 1);
        for (input, expected) in [
            (
                Extent1d::from_min_max(0.0, requested),
                Extent1d::from_min_max(0.0, 0.3),
            ),
            (
                Extent1d::from_min_max(requested, 1.0),
                Extent1d::from_min_max(0.3, 1.0),
            ),
        ] {
            let mut plain = cubic();
            let mut plain_interval = input;
            plain
                .trim_with_zone_tol(&mut plain_interval, TrimMode::Silent, zone)
                .unwrap();
            let mut observed = cubic();
            let mut interval = input;
            let outcome = observed
                .trim_with_zone_tol_observed(&mut interval, TrimMode::Silent, zone)
                .unwrap();
            assert_eq!(outcome, TrimSourceOutcome::Retained(expected));
            assert_eq!(interval, plain_interval);
            assert!(observed.same_definition(&plain));
        }
    }

    #[test]
    fn physical_cleanup_does_not_claim_a_complete_source_trim() {
        let k = Kernel::default();
        let input = Extent1d::from_min_max(0.5 - 3.5e-6, 0.9);
        let zone = zone_tol_3d(&k, SmallTopoType::NormalSize);
        let mut plain = short_span_arc(3);
        let mut plain_interval = input;
        plain
            .trim_with_zone_tol(&mut plain_interval, TrimMode::Silent, zone)
            .unwrap();
        assert_eq!(
            plain.knots(None).unwrap().0,
            vec![input.min(), input.max()],
            "the existing fixture actually removes the interior span"
        );
        let mut observed = short_span_arc(3);
        let mut interval = input;
        let outcome = observed
            .trim_with_zone_tol_observed(&mut interval, TrimMode::Silent, zone)
            .unwrap();
        assert_eq!(outcome, TrimSourceOutcome::Uncertified);
        assert_eq!(interval, plain_interval);
        assert!(observed.same_definition(&plain));

        let mut retained = short_span_arc(3);
        let mut retained_interval = input;
        let outcome = retained
            .trim_with_zone_tol_observed(&mut retained_interval, TrimMode::Silent, 1e-9)
            .unwrap();
        assert_eq!(outcome, TrimSourceOutcome::Retained(input));
        assert_eq!(
            retained.knots(None).unwrap().0,
            vec![input.min(), 0.5, input.max()]
        );
    }

    #[test]
    fn interval_only_is_a_plan_while_no_edit_retains_the_actual_natural_domain() {
        let k = Kernel::default();
        let zone = zone_tol_3d(&k, SmallTopoType::NormalSize);
        let original = cubic();
        let natural = original.natural_interval();
        let mut observed = cubic();
        let mut interval = Extent1d::from_min_max(0.1, 0.9);
        let outcome = observed
            .trim_with_zone_tol_observed(&mut interval, TrimMode::IntervalOnly, zone)
            .unwrap();
        assert_eq!(outcome, TrimSourceOutcome::Uncertified);
        assert!(observed.same_definition(&original));
        let mut whole_request = Extent1d::from_min_max(-1.0, 2.0);
        let outcome = observed
            .trim_with_zone_tol_observed(&mut whole_request, TrimMode::Silent, zone)
            .unwrap();
        assert_eq!(outcome, TrimSourceOutcome::Retained(natural));
        assert!(observed.same_definition(&original));
    }

    #[test]
    fn trim_3d_knot_snap_respects_zone_tolerance_at_large_scale() {
        use crate::curve::ellipse::p2::{Ellipse, EllipseOptions};

        let k = Kernel::default();
        let zone = zone_tol_3d(&k, SmallTopoType::NormalSize);
        let full = Extent1d::from_min_max(0.0, 360.0);

        // Scale-1000 circle (R = 38000, circumference ~ 238761 on [0, 1]):
        // an offset of 2e-5 (2 * zone_tol_3d) lies at dt ~ 8.38e-11, inside the legacy
        // 100 * EFF_ZERO (1e-10 / 2e-10) band. Both complementary trims at `t = dt` and
        // `t = 1 - dt` must preserve the split parameter instead of snapping to 0 or 1.
        let big_r = 38_000.0_f64;
        let big = Ellipse::new_circle(
            &k,
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            full,
            big_r,
            &EllipseOptions::default(),
        )
        .unwrap();
        let dt = 2.0e-5 / (2.0 * core::f64::consts::PI * big_r);
        for split_t in [dt, 1.0 - dt] {
            let mut lo = big.base.clone();
            let mut lo_ivl = Extent1d::from_min_max(0.0, split_t);
            lo.trim_with_zone_tol(&mut lo_ivl, TrimMode::Silent, zone)
                .unwrap();

            let mut hi = big.base.clone();
            let mut hi_ivl = Extent1d::from_min_max(split_t, 1.0);
            hi.trim_with_zone_tol(&mut hi_ivl, TrimMode::Silent, zone)
                .unwrap();

            assert!(
                (lo_ivl.max() - split_t).abs() < 1e-15,
                "lower piece snapped: {lo_ivl:?} vs {split_t}",
            );
            assert!(
                (hi_ivl.min() - split_t).abs() < 1e-15,
                "upper piece snapped: {hi_ivl:?} vs {split_t}",
            );
            let p_orig = big.base.evaluate_point(split_t).unwrap();
            let p_lo = lo.evaluate_point(lo_ivl.max()).unwrap();
            let p_hi = hi.evaluate_point(hi_ivl.min()).unwrap();
            assert!(
                p_lo.distance(p_hi) < 1e-10,
                "split ends diverged: {p_lo:?} vs {p_hi:?}"
            );
            assert!(
                p_lo.distance(p_orig) < 1e-10,
                "split end moved off original curve: {p_lo:?} vs {p_orig:?}"
            );
            // At t = 0 on a 4-quadrant rational circle (w = 1/sqrt(2) on [0, 1/4]),
            // |C'(0)| = 4*sqrt(2)*R, so arc length at dt is 4*sqrt(2)*R*dt > zone.
            assert!(
                p_lo.distance(Point3::new(big_r, 0.0, 0.0)) > zone,
                "split point collapsed onto seam vertex: {p_lo:?}"
            );
        }

        // Scale-1 control (R = 38): dt = 5e-11 is only ~1.2e-8 in 3D (<< zone_tol_3d / 100),
        // so the legacy 100 * EFF_ZERO knot snap still pulls [5e-11, 1] cleanly onto 0.0.
        let small = Ellipse::new_circle(
            &k,
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            full,
            38.0,
            &EllipseOptions::default(),
        )
        .unwrap();
        let mut small_hi = small.base.clone();
        let mut small_ivl = Extent1d::from_min_max(5e-11, 1.0);
        small_hi
            .trim_with_zone_tol(&mut small_ivl, TrimMode::Silent, zone)
            .unwrap();
        assert_eq!(small_hi.natural_interval().min(), 0.0);
    }

    #[test]
    fn trim_3d_knot_snap_floor_matches_copy_merge_threshold() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;

        let k = Kernel::default();
        let zone = zone_tol_3d(&k, SmallTopoType::NormalSize);
        let nl = NlCurve::new(
            vec![
                CPoint::new(0.0, 0.0, 0.0, 1.0),
                CPoint::new(1.0, 0.0, 0.0, 1.0),
                CPoint::new(2.0, 0.0, 0.0, 1.0),
                CPoint::new(10.0, 0.0, 0.0, 1.0),
            ],
            1,
            vec![0.0, 0.0, 0.5 - 1e-8, 0.5, 1.0, 1.0],
        )
        .unwrap();
        let mut trimmed = BSplineCurve::from_nurb(nl, 3, false);
        let mut ivl = Extent1d::from_min_max(0.5 - 1.75e-12, 1.0);
        trimmed
            .trim_with_zone_tol(&mut ivl, TrimMode::Silent, zone)
            .unwrap();

        let copied = trimmed.copy();
        let nat = trimmed.natural_interval();
        assert_eq!(copied.natural_interval(), nat);
        for frac in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let t = nat.evaluate(frac);
            let p_trim = trimmed.evaluate_point(t).unwrap();
            let p_copy = copied.evaluate_point(t).unwrap();
            assert!(
                p_trim.distance(p_copy) < zone,
                "copy drifted from trim at frac={frac} (t={t}): {p_trim:?} vs {p_copy:?}"
            );
        }
    }
}
