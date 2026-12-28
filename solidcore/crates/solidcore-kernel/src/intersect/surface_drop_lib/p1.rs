//! `SmSurfaceDropLib`, part 1: the drop point record [`DropPt`] with its tests and
//! fix-ups (moving along a boundary, span accuracy, seam jumps, boundary tangents),
//! the span stack and control polygon helpers of `DropCurve`, and
//! [`Surface::drop_iso_curve`] / [`Surface::drop_and_trim_curve`].
//!
//! Upstream: `source/SMLib/src/SmSurfaceDropLib.cpp`.
//!
//! | Rust                                         | Upstream                                         |
//! |----------------------------------------------|--------------------------------------------------|
//! | [`DropPt`]                                   | `SmDropPt` (file-local class)                    |
//! | [`DropPt::new`]                              | `SmDropPt::SmDropPt(dT, bDegenCurve)`            |
//! | `Clone` / [`DropPt::assign`]                 | `SmDropPt::operator=`                            |
//! | [`DropPt::set_uninitialized`]                | `SmDropPt::SetUninitialized`                     |
//! | [`DropPt::is_good_tangent_drop`]             | `SmDropPt::IsGoodTangentDrop`                    |
//! | [`DropPt::is_moving_along_boundary`]         | `SmDropPt::IsMovingAlongBoundary`                |
//! | [`DropPt::test_span_accuracy`], [`SpanAccuracy`] | `SmDropPt::TestSpanAccuracy`                 |
//! | [`DropPt::check_seam_jump`]                  | `SmDropPt::CheckSeamJump`                        |
//! | [`DropPt::fix_boundary_tangents`]            | `SmDropPt::FixBoundaryTangents`                  |
//! | [`push_point`]                               | `sm_PushPoint` (static)                          |
//! | [`pop_stack`]                                | `sm_PopStack` (static)                           |
//! | [`stack_look`]                               | `sm_StackLook` (static)                          |
//! | [`fix_boundary_curves`]                      | `sm_FixBoundaryCurves` (static)                  |
//! | [`remove_duplicate_drop_point_solutions`]    | `sm_RemoveDuplicateDropPointSolutions` (static)  |
//! | [`Surface::drop_and_trim_curve`], [`Surface::drop_and_trim_curve_in`], [`DropAndTrim`], [`DropFailRecord`] | `SmSurface::DropAndTrimCurve` |
//! | [`Surface::drop_iso_curve`], [`IsoDrop`]     | `SmSurface::DropIsoCurve`                        |
//!
//! Deviations:
//! - **Tri-state flags.** `SmBoolean` members that start as `UNSURE` are
//!   `Option<bool>` (`None` = `UNSURE`); `m_eDropDerivRtn` is the raw status code,
//!   [`BIG_ULONG`] when unset. Where upstream passes such a member on as a
//!   boolean (`m_bFromLeftU` to `Evaluate1stDerivatives`), `UNSURE` is true, as
//!   upstream's truth test makes it.
//! - **Outputs.** Out-params become return values: [`SpanAccuracy`], [`IsoDrop`],
//!   [`DropAndTrim`], the `rbFixBTChange` / `rbFixBCChange` flags are returned
//!   (`sm_FixBoundaryCurves` only ever sets its flag, so the caller ORs the result
//!   into its own). On an error the partial outputs upstream may have written
//!   (`rbSuccessfulIsoDrop` before a failed `CreateLineSegment`) are not returned.
//! - **Boundary tangents.** Within the tolerance band, a point whose tangent runs
//!   mostly across the boundary keeps it (`FixBoundaryTangents`,
//!   `sm_FixBoundaryCurves`); flattening it would fold the trace into a cusp.
//!   Shallow in-domain crossings also keep their tangent when flattening
//!   would introduce a cusp. Exact boundary contacts flatten as upstream. A kept
//!   tangent whose handle lies outside the domain is shortened towards its knot point
//!   onto the boundary, keeping its direction (clamping one coordinate made a corner).
//!   Not upstream: on a surface whose traced UV jets are kept (#17016) upstream's
//!   fix-up is not made; [`DropPt::keep_boundary_tangents_inside`] instead zeroes only
//!   the across component of a tangent at an end on the boundary (within the rounding of
//!   the domain's coordinates) that would put the span's inner control point outside the
//!   domain, shortens it at an end within the UV tolerance of the boundary whose control
//!   point is outside by no more than that tolerance, so that the point lies on the
//!   boundary, and puts an end outside it by rounding on it (#22816).
//! - **Seam continuation.** A projected point across the seam keeps the same
//!   seam side when the starting tangent runs along it. A crossing keeps the
//!   existing 3D approximation bound; along the seam the two sides must be the
//!   same 3D point (within `1e-6` of the step), so a wide tolerance cannot move an
//!   end that is not on the seam.
//! - **Statuses.** `CheckSeamJump`'s `SM_ERR_OUTSIDE_OF_DOMAIN` is an
//!   [`IntersectFailure::SeamJumpNotSnapped`] (status [`SM_ERR_OUTSIDE_OF_DOMAIN`]);
//!   `sm_PopStack` / `sm_StackLook` on a short stack are an
//!   [`IntersectFailure::EmptyStack`] (`SM_ERR`).
//! - **Ignored statuses.** `IsMovingAlongBoundary` ignores the statuses of its
//!   surface evaluations and `TestSpanAccuracy` those of the two `EvaluatePoint`s of
//!   its domain clamp check; upstream then goes on with whatever the failed
//!   evaluator left in its outputs (the `SM_UNDEF_DOUBLE` member defaults, or values
//!   it wrote before failing). That failure path is not ported: here a failed
//!   evaluation propagates its error, and the difftest shim rejects those inputs. No
//!   generated or review case (poles, cone apex, collapsed B-spline edge) reaches it.
//!   `AngleBetween`'s status is ignored as upstream (angle `0`).
//! - **`sm_FixBoundaryCurves`.** A polygon of `3k` points (`k >= 2`) makes upstream
//!   read one point past the array (`SM_ASSERT(lNumPts == 1 + 3 * lNumSpans)` is
//!   compiled out); that is [`SolidError::InvalidInput`] here, before any change.
//! - **`DropAndTrimCurve`.** The record's `pUVCurvesArg` (the caller's output array)
//!   has no handle; it stays `None`. The surface and curve handles the record keeps
//!   come with the record ([`DropFailRecord`]).
//! - **`DropAndTrimCurve` UV curves.** `rUVCurves` (`SmBSplineCurve*`) holds each
//!   traced UV curve as the object `DoTrace` made (an `SmLine` stays a line, keeping
//!   its overrides), so [`DropAndTrim::uv_curves`] are [`Curve`]s of the B-spline
//!   kinds; a traced curve of another kind (a null `SM_CAST_PTR(SmBSplineCurve, ...)`
//!   upstream, added to `rUVCurves` as a null pointer) is `SM_ERR_NULL_POINTER`.
//!   The surface cache `DoTrace` checks out is the caller's when it passes one
//!   ([`Surface::drop_and_trim_curve_in`]), else built fresh
//!   ([`tracer_surface_cache`]).
//! - **Exact iso-line ends (#18325).** `DropIsoCurve` extrapolates its end from the
//!   Newton start by the measured speed ratio and builds the segment as
//!   `start + (end - start)`, so an edge cut at a side of the face's domain dropped to
//!   ends a few ulps off it (`0.8999999999999999` for `v = 0.9`). A curve that is, by
//!   construction, the surface's iso curve at a side `f` of the domain (equal to
//!   `CreateIsoParametricCurve`'s, trimmed to the domain, as a face's natural edges are)
//!   is `t -> S(f, t)`, so its exact UV ends are `(f, t0)` and `(f, t1)`; the segment now
//!   ends exactly there (`exact_iso_ends`), and the drop quality (`max_approx_dev`,
//!   `max_drop_to_surf`) is measured at stations on that exact line, `(f, t)`, rather than
//!   on the extrapolated one. Other curves are unchanged.
//! - **Not ported here.** The `SM_DEBUG_CODE` blocks, `Dump`, `Draw`,
//!   `my_AssertAndDrawDropCurve` (graphics) and the `SM_ASSERT`s.

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::hermite_curve::HermiteCurve;
use crate::error::intersect::IntersectFailure;
use crate::error::{native_failure, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::line_point_distance;
use crate::geom::point_set::PointContainment;
use crate::geom::solution_array::{ObjectKind, SolutionArray, SolutionObject};
use crate::geom::tol::{are_same, are_same_to_tol};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::surface_drop_curve::SurfaceDropCurve;
use crate::intersect::surface_drop_lib::p3::DropSolveContext;
use crate::intersect::surface_tracer::tracer_surface_cache;
use crate::kernel::Kernel;
use crate::math::{
    max2, rad_to_deg, EFF_ZERO, EFF_ZERO_PARAM, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE,
};
use crate::nurbs::b_spline_curve::{BSplineCurve, ControlPointForm};
use crate::nurbs::b_spline_surface::{IsoCurveOptions, SurfParamType};
use crate::nurbs::knots::Side;
use crate::nurbs::math::NOZ;
use crate::surface::surface::p2::{
    CreateUvTrimCurvePathType, DropCurveFail, DropCurveFailArgs, DropOutcome, UNSURE,
};
use crate::surface::surface::p4::is_point_on_normal as is_point_on_normal_p4;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::surface_cache::p1::SurfaceCache;

/// `SM_BIG_ULONG` (`SmMath.h`): the unset `m_eDropDerivRtn`.
pub const BIG_ULONG: i32 = 99_999_999;

/// `SM_SUCCESS` (`SmMessages.h`).
pub use crate::error::SM_SUCCESS;

/// `SM_ERR_OUTSIDE_OF_DOMAIN` (`SmMessages.h`): `CheckSeamJump` cannot snap a seam
/// jump within tolerance.
pub use crate::error::SM_ERR_OUTSIDE_OF_DOMAIN;

/// `IsMovingAlongBoundary`'s default angle limit (`dAngLimitDeg`, degrees).
pub const DEFAULT_ALONG_ANGLE_DEG: f64 = 5.0;

const OP_SEAM: &str = "intersect::surface_drop_lib::DropPt::check_seam_jump";
const OP_POP: &str = "intersect::surface_drop_lib::pop_stack";
const OP_LOOK: &str = "intersect::surface_drop_lib::stack_look";
pub(super) const OP_FIX_CURVES: &str = "intersect::surface_drop_lib::fix_boundary_curves";
const OP_TRIM: &str = "intersect::surface_drop_lib::drop_and_trim_curve";

/// `SM_DEG2RAD(a)` = `a * (SM_PI / 180.0)`.
fn deg_to_rad(a: f64) -> f64 {
    a * (PI / 180.0)
}

/// The upstream `bUFromLeft` / `bVFromLeft` flag as a span side (`TRUE` is
/// [`Side::Left`]).
const fn side(from_left: bool) -> Side {
    if from_left {
        Side::Left
    } else {
        Side::Right
    }
}

/// A curve point dropped to a surface point, with everything `DropCurve` learns
/// about it (`SmDropPt`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropPt {
    /// `m_dT`: the curve parameter of the dropped point.
    pub t: f64,
    /// `m_bGoodDrop`: the curve point lies within tolerance of the surface normal line
    /// at the drop point.
    pub good_drop: Option<bool>,
    /// `m_CrvPD`: the curve point and its first and second derivatives at `t`.
    pub crv_pd: [Vec3; 3],
    /// `m_UVPD`: the surface drop point and its first derivative.
    pub uv_pd: [Point2; 2],
    /// `m_3dPD`: the surface point and first derivative at `uv_pd[0]`.
    pub pd_3d: [Point3; 2],
    /// `m_SrfNormal`: the unit surface normal at the drop point.
    pub srf_normal: Vec3,
    /// `m_bFromLeftU`: evaluate from the left on a u boundary.
    pub from_left_u: Option<bool>,
    /// `m_bFromLeftV`: evaluate from the left on a v boundary.
    pub from_left_v: Option<bool>,
    /// `m_dDropToSurf`: distance from the curve point to the surface drop point.
    pub drop_to_surf: f64,
    /// `m_dApproxDev`: distance from the curve point to the surface normal line.
    pub approx_dev: f64,
    /// `m_dNormalToCrvAngDeg`: angle between the curve tangent and the surface
    /// normal (should be 90).
    pub normal_to_crv_ang_deg: f64,
    /// `m_dSrfToCrvAngDeg`: angle between the dropped tangent and the surface image
    /// of the UV tangent (should be 0).
    pub srf_to_crv_ang_deg: f64,
    /// `m_dSrfToCrvSpeedRatio`: their speed ratio (should be 1).
    pub srf_to_crv_speed_ratio: f64,
    /// `m_bOnBoundary`: the drop point is on the domain boundary.
    pub on_boundary: Option<bool>,
    /// `m_bOnSeam`: that boundary is a seam.
    pub on_seam: Option<bool>,
    /// `m_bOnPole`: that boundary is a pole.
    pub on_pole: Option<bool>,
    /// `m_bDegenCurve`: the dropped curve is degenerate (a point).
    pub degen_curve: Option<bool>,
    /// `m_bLeavingDomain`: the drop curve leaves the domain here.
    pub leaving_domain: Option<bool>,
    /// `m_bEnteringDomain`: the drop curve enters the domain here.
    pub entering_domain: Option<bool>,
    /// `m_eDropDerivRtn`: the status of the derivative drop ([`BIG_ULONG`] unset).
    pub drop_deriv_rtn: i32,
    /// Not upstream: whether the drop point is on a `u = knot` line and on a `v = knot`
    /// line across which the surface is smooth and only `C0` in its parameters
    /// (`surface_drop_lib::knot_lines`), set by [`DropPt::set_properties`].
    pub on_knot_line: [bool; 2],
    /// Not upstream (#29854): the singularity test reads the drop point as singular, but it
    /// lies off the pole (`DropOffset::on_pole`), set by [`DropPt::set_properties`].
    pub beside_pole: bool,
}

/// What [`DropPt::test_span_accuracy`] measured (`TestSpanAccuracy`'s outputs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpanAccuracy {
    /// `rbSpanPassesTest`.
    pub passes: bool,
    /// `rdMaxDropToSurf`: the largest curve to surface distance seen.
    pub max_drop_to_surf: f64,
    /// `rdMaxDropToSurfParam`: the curve parameter of that distance.
    pub max_drop_to_surf_param: f64,
    /// `rdMaxApproxDev`: the largest deviation from a surface normal line seen.
    pub max_approx_dev: f64,
}

/// The `smsurf_IsPointOnNormal` outputs `TestSpanAccuracy` reads.
struct PointOnNormal {
    is_good: bool,
    drop_to_surf: f64,
    approx_dev: f64,
}

/// `smsurf_IsPointOnNormal(surface, &domain, uv, point, &tangent, ...)`.
fn is_point_on_normal(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    uv: Point2,
    point: Point3,
    tangent: Vec3,
    approx_tol_3d: f64,
) -> Result<PointOnNormal> {
    let r = is_point_on_normal_p4(
        k,
        surface,
        Some(domain),
        uv,
        point,
        Some(tangent),
        approx_tol_3d,
    )?;
    Ok(PointOnNormal {
        is_good: r.good_point,
        drop_to_surf: r.drop_to_surf,
        approx_dev: r.approx_dev,
    })
}

/// The sector of a counter-clockwise angle from a boundary tangent:
/// `(-PI + lim, -lim)` is `first`, `(lim, PI - lim)` the other side, anything else
/// along the boundary.
fn sector(ang: f64, lim: f64, first_inside: bool) -> PointContainment {
    let (first, second) = if first_inside {
        (PointContainment::Inside, PointContainment::Outside)
    } else {
        (PointContainment::Outside, PointContainment::Inside)
    };
    if ang > -PI + lim && ang < 0.0 - lim {
        first
    } else if ang > 0.0 + lim && ang < PI - lim {
        second
    } else {
        PointContainment::OnBoundary
    }
}

impl DropPt {
    /// A drop point at `t`, everything else unset (`SmDropPt(dT, bDegenCurve)`).
    #[must_use]
    pub fn new(t: f64, degen_curve: Option<bool>) -> Self {
        let mut s = Self {
            t: UNDEF_DOUBLE,
            good_drop: None,
            crv_pd: [Vec3::UNDEF; 3],
            uv_pd: [Point2::UNDEF; 2],
            pd_3d: [Point3::UNDEF; 2],
            srf_normal: Vec3::UNDEF,
            from_left_u: None,
            from_left_v: None,
            drop_to_surf: UNDEF_DOUBLE,
            approx_dev: UNDEF_DOUBLE,
            normal_to_crv_ang_deg: UNDEF_DOUBLE,
            srf_to_crv_ang_deg: UNDEF_DOUBLE,
            srf_to_crv_speed_ratio: UNDEF_DOUBLE,
            on_boundary: None,
            on_seam: None,
            on_pole: None,
            degen_curve: None,
            leaving_domain: None,
            entering_domain: None,
            drop_deriv_rtn: BIG_ULONG,
            on_knot_line: [false; 2],
            beside_pole: false,
        };
        s.set_uninitialized();
        s.t = t;
        s.degen_curve = degen_curve;
        s
    }

    /// Copies every member of `other` (`operator=`; the same as `*self = *other`).
    pub fn assign(&mut self, other: &Self) {
        *self = *other;
    }

    /// Resets every member to unset (`SetUninitialized`).
    pub fn set_uninitialized(&mut self) {
        self.t = UNDEF_DOUBLE;
        self.good_drop = None;
        self.crv_pd[0].set_uninitialized();
        self.crv_pd[1].set_uninitialized();
        self.crv_pd[2].set_uninitialized();
        self.uv_pd[0].set_uninitialized();
        self.uv_pd[1].set_uninitialized();
        self.pd_3d[0].set_uninitialized();
        self.pd_3d[1].set_uninitialized();
        self.srf_normal.set_uninitialized();
        self.from_left_u = None;
        self.from_left_v = None;
        self.drop_to_surf = UNDEF_DOUBLE;
        self.approx_dev = UNDEF_DOUBLE;
        self.normal_to_crv_ang_deg = UNDEF_DOUBLE;
        self.srf_to_crv_ang_deg = UNDEF_DOUBLE;
        self.srf_to_crv_speed_ratio = UNDEF_DOUBLE;
        self.on_boundary = None;
        self.on_seam = None;
        self.on_pole = None;
        self.degen_curve = None;
        self.leaving_domain = None;
        self.entering_domain = None;
        self.drop_deriv_rtn = BIG_ULONG;
        self.on_knot_line = [false; 2];
        self.beside_pole = false;
    }

    /// True when the curve tangent drops to the surface within 3 degrees and without
    /// a large speed change (15 degrees and a factor 4 at a pole; any `on_pole` but
    /// `Some(false)` counts as a pole, as upstream's `bOnPole == FALSE` test)
    /// (`IsGoodTangentDrop`).
    #[must_use]
    pub fn is_good_tangent_drop(&self, on_pole: Option<bool>) -> bool {
        if on_pole == Some(false) {
            self.srf_to_crv_ang_deg < 3.0
                && self.srf_to_crv_speed_ratio < 2.0
                && self.srf_to_crv_speed_ratio > 0.5
        } else {
            self.srf_to_crv_ang_deg < 15.0
                && self.srf_to_crv_speed_ratio < 4.0
                && self.srf_to_crv_speed_ratio > 0.25
        }
    }

    /// How the curve tangent `crv_pd[1]` moves at the drop point `uv_pd[0]` when that
    /// is on a boundary of `uv_domain` (`IsMovingAlongBoundary`): into the surface
    /// ([`PointContainment::Inside`]), out of it, along the boundary (within
    /// `ang_limit_deg`, upstream default [`DEFAULT_ALONG_ANGLE_DEG`]), or
    /// [`PointContainment::Unknown`] off the boundary (or, on a u boundary, for a
    /// zero curve or boundary tangent). `test_bdry` selects the u boundaries
    /// ([`SurfParamType::U`]), the v boundaries ([`SurfParamType::V`]) or both (any
    /// other value; upstream default [`SurfParamType::Both`]).
    ///
    /// # Errors
    ///
    /// Those of the surface evaluations (ignored upstream, see the module notes).
    pub fn is_moving_along_boundary(
        &self,
        k: &Kernel,
        surface: &Surface,
        uv_domain: &Extent2d,
        uv_tol_x: f64,
        uv_tol_y: f64,
        ang_limit_deg: f64,
        test_bdry: SurfParamType,
    ) -> Result<PointContainment> {
        let u_range = uv_domain.u_interval();
        let v_range = uv_domain.v_interval();
        let test = if test_bdry != SurfParamType::U && test_bdry != SurfParamType::V {
            SurfParamType::Both
        } else {
            test_bdry
        };

        // Angle limit for 'along': default:[5 degrees]
        let ang_limit_rad = deg_to_rad(ang_limit_deg);
        let uv0 = self.uv_pd[0];
        let crv_tan = self.crv_pd[1];

        // when UVPt is on UMin/UMax boundary
        if (test == SurfParamType::U || test == SurfParamType::Both)
            && u_range.is_value_on_boundary(uv0.x, uv_tol_x).0
        {
            // which surface bdry, Sv 1stDeriv, and m_SrfNorm
            let low = uv0.x < u_range.mid();
            let (_, _, sv) = surface.evaluate_1st_derivatives(k, uv0, low, false)?;
            let srf_norm = surface.evaluate_normal(k, uv0, side(low), side(false))?;

            // when either Crv or SrfBdry is zero length - then not moving along boundary
            if sv.length_squared() < EFF_ZERO_SQ || crv_tan.length_squared() < EFF_ZERO_SQ {
                return Ok(PointContainment::Unknown);
            }

            // curveTangent to Surface Sv angle - [-Pi to Pi]
            let ang = srf_norm.ccw_angle_between(sv, crv_tan)?;
            let mut poc = sector(ang, ang_limit_rad, low);

            // watch out for raindrops (Sv on both sides of the seam classify the
            // CurveTangent as Inside)
            if poc == PointContainment::Inside {
                let other_uv = Point2::new(if low { u_range.max() } else { u_range.min() }, uv0.y);
                let (_, _, other_sv) =
                    surface.evaluate_1st_derivatives(k, other_uv, !low, false)?;
                let other_norm = surface.evaluate_normal(k, other_uv, side(!low), side(false))?;
                let other_ang = other_norm.ccw_angle_between(other_sv, crv_tan)?;
                if sector(other_ang, ang_limit_rad, !low) == PointContainment::Inside {
                    // upstream ignores AngleBetween's status (angle 0 on failure)
                    let other_normal_to_crv = other_norm.angle_between(crv_tan).unwrap_or(0.0);
                    poc = if (self.normal_to_crv_ang_deg - 90.0).abs()
                        < (rad_to_deg(other_normal_to_crv) - 90.0).abs()
                    {
                        PointContainment::Inside
                    } else {
                        PointContainment::Outside
                    };
                }
            }
            return Ok(poc);
        }

        // when UVPt is on VMin/VMax boundary
        if (test == SurfParamType::V || test == SurfParamType::Both)
            && v_range.is_value_on_boundary(uv0.y, uv_tol_y).0
        {
            // which surface bdry, Su 1stDeriv, and m_SrfNorm
            let low = uv0.y < v_range.mid();
            let (_, su, _) = surface.evaluate_1st_derivatives(k, uv0, false, low)?;
            let srf_norm = surface.evaluate_normal(k, uv0, side(false), side(low))?;

            // curveTangent to Surface Su angle - [-Pi to Pi]
            let ang = srf_norm.ccw_angle_between(su, crv_tan)?;
            let mut poc = sector(ang, ang_limit_rad, !low);

            if poc == PointContainment::Inside {
                // (upstream evaluates the other side with the u flag set to !low)
                let other_uv = Point2::new(uv0.x, if low { v_range.max() } else { v_range.min() });
                let (_, other_su, _) =
                    surface.evaluate_1st_derivatives(k, other_uv, !low, false)?;
                let other_norm = surface.evaluate_normal(k, other_uv, side(!low), side(false))?;
                let other_ang = other_norm.ccw_angle_between(other_su, crv_tan)?;
                if sector(other_ang, ang_limit_rad, low) == PointContainment::Inside {
                    let other_normal_to_crv = other_norm.angle_between(crv_tan).unwrap_or(0.0);
                    poc = if (self.normal_to_crv_ang_deg - 90.0).abs()
                        < (rad_to_deg(other_normal_to_crv) - 90.0).abs()
                    {
                        PointContainment::Inside
                    } else {
                        PointContainment::Outside
                    };
                }
            }
            return Ok(poc);
        }

        // arrive here when UV point is not on a surface domain boundary
        Ok(PointContainment::Unknown)
    }

    /// Tests whether the surface image of the cubic Hermite UV span from this drop
    /// point to `end` stays within `approx_tol_3d` of `curve` (`TestSpanAccuracy`):
    /// three interior samples must lie on surface normal lines through the curve
    /// points; spans shorter than a thousandth of their own parameter interval
    /// always pass. `uv_tol_x`, `uv_tol_y` and `do_refinement` are not used
    /// (upstream default `do_refinement = TRUE`).
    ///
    /// # Errors
    ///
    /// Those of the curve and surface evaluations.
    pub fn test_span_accuracy(
        &self,
        k: &Kernel,
        surface: &Surface,
        uv_domain: &Extent2d,
        curve: &Curve,
        end: &Self,
        approx_tol_3d: f64,
        _uv_tol_x: f64,
        _uv_tol_y: f64,
        _do_refinement: bool,
    ) -> Result<SpanAccuracy> {
        // init output
        let mut out = SpanAccuracy {
            passes: true,
            max_drop_to_surf: 0.0,
            max_approx_dev: 0.0,
            max_drop_to_surf_param: self.t,
        };

        let start = self;
        let ivl = Extent1d::from_min_max(start.t, end.t);

        // current parameter step size
        let delta_t = end.t - start.t;

        // Don't let the parameter step get too small
        if delta_t < ivl.length() / 1000.0 {
            out.passes = true;
            return Ok(out);
        }

        // Cubic Hermite approximation to UVCurve
        let hermite = HermiteCurve::from_2d(
            start.uv_pd[0],
            start.uv_pd[1] * delta_t,
            end.uv_pd[0],
            end.uv_pd[1] * delta_t,
            2,
        );

        let num_test_points: u32 = 3;
        for ii in 0..num_test_points {
            // Eval HermiteUVSpanCurve to get next sample UV point
            let normalized_t = (f64::from(ii) + 1.0) / (f64::from(num_test_points) + 1.0);
            let herm_pnt = hermite.evaluate_point(normalized_t);
            let mut uv = Point2::new(herm_pnt.x, herm_pnt.y);

            // If the UVPoint is not in the domain - check 3DDist moved when UVPoint is clamped
            if !uv_domain.contains_point(uv, EFF_ZERO) {
                let clamp_uv = uv_domain.clamp_point(uv);
                let pt_from_uv = surface.evaluate_point(k, uv)?;
                let pt_from_clamp_uv = surface.evaluate_point(k, clamp_uv)?;

                if pt_from_uv.distance(pt_from_clamp_uv) > approx_tol_3d {
                    out.passes = false;
                    return Ok(out);
                }

                // else clamp dist is small - use the clamp sUV value
                uv = clamp_uv;
            }

            // get SpanSmp[CrvPt]
            let crv = curve.evaluate(k, start.t + normalized_t * delta_t, 1, true, true)?;
            let (crv_pnt, crv_tan) = match (crv.first(), crv.get(1)) {
                (Some(p), Some(d)) => (*p, *d),
                _ => {
                    return Err(SolidError::intersect(
                        "intersect::surface_drop_lib::DropPt::test_span_accuracy",
                        IntersectFailure::Defect {
                            why: "the curve's evaluation to the first derivative returned fewer \
                                  than two vectors, though it returns the point and each \
                                  derivative asked for",
                        },
                    ))
                }
            };

            // test SpanSmp[CrvPnt/SurfaceNormal dist] against sApproxTol3d
            let (is_good, drop_to_surf, approx_dev) = match is_point_on_normal(
                k,
                surface,
                uv_domain,
                uv,
                crv_pnt,
                crv_tan,
                approx_tol_3d,
            ) {
                Ok(r) => (r.is_good, r.drop_to_surf, r.approx_dev),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                // when smsurf_IsPointOnNormal fails - it's not a good point
                Err(_) => (false, 0.0, 0.0),
            };

            // When any point is bad - whole span fails check
            if !is_good {
                out.passes = false;
                break;
            }
            if drop_to_surf > out.max_drop_to_surf {
                out.max_drop_to_surf = drop_to_surf;
                out.max_drop_to_surf_param = start.t + normalized_t * delta_t;
            }
            if approx_dev > out.max_approx_dev {
                out.max_approx_dev = approx_dev;
            }
        }

        Ok(out)
    }

    /// Corrects a seam-side choice of `end.uv_pd[0]` when the step from this drop point
    /// jumps more than half the domain across a seam of a closed surface and the
    /// snapped point stays within `approx_tol_3d` in 3D (`CheckSeamJump`).
    ///
    /// # Errors
    ///
    /// [`IntersectFailure::SeamJumpNotSnapped`] ([`SM_ERR_OUTSIDE_OF_DOMAIN`]) for a seam jump that
    /// cannot be snapped within tolerance (`end` unchanged); those of the surface
    /// evaluations.
    pub fn check_seam_jump(
        &self,
        k: &Kernel,
        surface: &Surface,
        srf_closure: SurfParamType,
        approx_tol_3d: f64,
        end: &mut Self,
    ) -> Result<()> {
        // no work - not a closed surface
        if srf_closure == SurfParamType::Neither {
            return Ok(());
        }

        let start = self;
        let along_seam = start.on_seam == Some(true)
            && start.entering_domain == Some(false)
            && start.leaving_domain == Some(false);
        // A crossing keeps the approximation bound. Along a seam the two parameter
        // sides must be the same 3D point, not merely a point within the tolerance,
        // else a wide tolerance would move an end that is not on the seam.
        let seam_bound = |crosses: bool, step: f64| {
            if crosses {
                approx_tol_3d
            } else {
                approx_tol_3d.min(EFF_ZERO_SQRT * (1.0 + step))
            }
        };
        let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
        let outside = || SolidError::intersect(OP_SEAM, IntersectFailure::SeamJumpNotSnapped);

        // Check u-direction when srf is closed in U and span length > 1/2 DomainLength
        let u_domain = uv_domain.u_interval();
        if (srf_closure == SurfParamType::U || srf_closure == SurfParamType::Both)
            && (end.uv_pd[0].x - start.uv_pd[0].x).abs() > u_domain.length() / 2.0
        {
            let (start_3d, start_su, start_sv) = surface.evaluate_1st_derivatives(
                k,
                start.uv_pd[0],
                start.from_left_u != Some(false),
                start.from_left_v != Some(false),
            )?;
            let end_3d = surface.evaluate_point(k, end.uv_pd[0])?;
            let step_3d = end_3d - start_3d;

            // Compare the steps perpendicular to the U seam
            let across_step_3d = step_3d.cross(start_sv);
            let delta_u = end.uv_pd[0].x - start.uv_pd[0].x;
            let across_expected_step_3d = delta_u * start_su.cross(start_sv);
            let numer = across_step_3d.dot(across_expected_step_3d);
            let denom = across_step_3d.dot(across_step_3d);

            // Along the seam the perpendicular step vanishes, so the signed
            // motion test cannot distinguish the two representations. Keep the
            // starting side only when the existing 3D bound permits the move.
            let crosses_seam = numer < denom * -2.0;
            if along_seam || crosses_seam {
                let mut snapped_uv = end.uv_pd[0];
                snapped_uv.x = if end.uv_pd[0].x > u_domain.mid() {
                    u_domain.min()
                } else {
                    u_domain.max()
                };
                let snapped_point = surface.evaluate_point(k, snapped_uv)?;
                if snapped_point.distance(end_3d) <= seam_bound(crosses_seam, step_3d.length()) {
                    end.uv_pd[0] = snapped_uv;
                } else if crosses_seam {
                    return Err(outside());
                }
            }
        }

        // Check v-direction when srf is closed in V and span length > 1/2 DomainLength
        let v_domain = uv_domain.v_interval();
        if (srf_closure == SurfParamType::V || srf_closure == SurfParamType::Both)
            && (end.uv_pd[0].y - start.uv_pd[0].y).abs() > v_domain.length() / 2.0
        {
            let (start_3d, start_su, start_sv) = surface.evaluate_1st_derivatives(
                k,
                start.uv_pd[0],
                start.from_left_u != Some(false),
                start.from_left_v != Some(false),
            )?;
            let end_3d = surface.evaluate_point(k, end.uv_pd[0])?;
            let step_3d = end_3d - start_3d;

            // Compare only motion across the V seam, removing the Su direction.
            let across_step_3d = step_3d.cross(start_su);
            let delta_v = end.uv_pd[0].y - start.uv_pd[0].y;
            let across_expected_step_3d = delta_v * start_sv.cross(start_su);
            let numer = across_step_3d.dot(across_expected_step_3d);
            let denom = across_step_3d.dot(across_step_3d);

            let crosses_seam = numer < denom * -2.0;
            if along_seam || crosses_seam {
                let mut snapped_uv = end.uv_pd[0];
                snapped_uv.y = if end.uv_pd[0].y > v_domain.mid() {
                    v_domain.min()
                } else {
                    v_domain.max()
                };
                let snapped_point = surface.evaluate_point(k, snapped_uv)?;
                if snapped_point.distance(end_3d) <= seam_bound(crosses_seam, step_3d.length()) {
                    end.uv_pd[0] = snapped_uv;
                } else if crosses_seam {
                    return Err(outside());
                }
            }
        }

        Ok(())
    }

    /// When this drop point and `end` both lie on the same domain boundary (within
    /// `uv_tol_x` / `uv_tol_y`) and the step runs mostly along it, zeroes the UV
    /// tangent component across that boundary in both (`FixBoundaryTangents`).
    /// Within the tolerance band but off the boundary, a point whose tangent runs
    /// mostly across it keeps that tangent: zeroing it would fold the span into a
    /// cusp. Returns whether anything changed (`rbFixBTChange`). `approx_tol_3d`
    /// is not used.
    pub fn fix_boundary_tangents(
        &mut self,
        uv_domain: &Extent2d,
        end: &mut Self,
        uv_tol_x: f64,
        uv_tol_y: f64,
        _approx_tol_3d: f64,
    ) -> bool {
        let mut changed = false;
        let start = self;
        let u_step = (end.uv_pd[0].x - start.uv_pd[0].x).abs();
        let v_step = (end.uv_pd[0].y - start.uv_pd[0].y).abs();
        let min = uv_domain.min();
        let max = uv_domain.max();

        // The tangent across a boundary may be dropped when both points touch it, or
        // are within tolerance and their tangents run mostly along it.
        let across_u = |s: &Self, e: &Self, edge: f64, tol: f64| {
            let on = |d: &Self| d.uv_pd[0].x == edge;
            let near = |d: &Self| {
                are_same_to_tol(d.uv_pd[0].x, edge, tol)
                    && d.uv_pd[1].x.abs() <= RUNS_ALONG * d.uv_pd[1].y.abs()
            };
            (on(s) || near(s)) && (on(e) || near(e))
        };
        let across_v = |s: &Self, e: &Self, edge: f64, tol: f64| {
            let on = |d: &Self| d.uv_pd[0].y == edge;
            let near = |d: &Self| {
                are_same_to_tol(d.uv_pd[0].y, edge, tol)
                    && d.uv_pd[1].y.abs() <= RUNS_ALONG * d.uv_pd[1].x.abs()
            };
            (on(s) || near(s)) && (on(e) || near(e))
        };

        // A span whose four Hermite control coordinates stay inside the domain and cross the
        // boundary band strictly monotonically (an oblique arrival or departure) is not an
        // isoline: zeroing its cross-boundary tangents turns it into an S-curve with endpoint
        // radius of curvature `along^2 / (6 * across)`. Keep the traced tangents whenever
        // `across` exceeds 1% of the boundary UV tolerance and flattening would induce a
        // curvature radius below `1e-4` of the along-axis domain extent (Test #13's cusp scale).
        // Apply that radius estimate only when `along` exceeds the parameter zero for its axis,
        // or when both traced tangents cross the boundary at a slope over `CROSSES_CLEARLY`.
        // The two limits keep out a step too short to show which way it runs; a tangent is a
        // derivative and shows it at any length (#32271).
        // Test #13 measures the radius on the surface: there it is `L_along^2 / L_across` times
        // the (u, v) one and the cusp scale `L_along` times (`L` a parameter's speed), so where
        // the surface is faster across the boundary than along it the (u, v) estimate
        // overstates the radius by `L_across / L_along`. The UV tolerances give that ratio
        // (`approx_tol_3d / (L + 1)` each): on a strongly uneven surface (that ratio at least
        // `UNEVEN_SURFACE_RATIO`) the cusp scale is widened by `tol_along / tol_across`;
        // elsewhere the (u, v) estimate stands.
        let h = end.t - start.t;
        let would_cusp_monotone_crossing =
            |c0: f64,
             d0: f64,
             c3: f64,
             d3: f64,
             lo: f64,
             hi: f64,
             tol: f64,
             tol_along: f64,
             along: f64,
             along_dom: f64| {
                if !(h.is_finite() && h > 0.0 && along_dom.is_finite() && along_dom > 0.0) {
                    return false;
                }
                let c1 = c0 + d0 * h / 3.0;
                let c2 = c3 - d3 * h / 3.0;
                let inside = |c: f64| c.is_finite() && lo <= c && c <= hi;
                let monotone = (c0 < c1 && c1 < c2 && c2 < c3) || (c0 > c1 && c1 > c2 && c2 > c3);
                if !(monotone && inside(c0) && inside(c1) && inside(c2) && inside(c3)) {
                    return false;
                }
                let across = (c3 - c0).abs();
                let along_zero = EFF_ZERO_PARAM * (1.0 + along_dom);
                let widen = super::boundary_moves::uneven_widening(tol_along, tol).unwrap_or(1.0);
                let tangents_cross = d0.abs().min(d3.abs()) * h > CROSSES_CLEARLY * along;
                (tangents_cross || (along > along_zero && across > 1e-2 * tol))
                    && along * along < 6.0 * across * (along_dom * 1e-4 * widen)
            };
        let mono_u = would_cusp_monotone_crossing(
            start.uv_pd[0].x,
            start.uv_pd[1].x,
            end.uv_pd[0].x,
            end.uv_pd[1].x,
            min.x,
            max.x,
            uv_tol_x,
            uv_tol_y,
            v_step,
            max.y - min.y,
        );
        let mono_v = would_cusp_monotone_crossing(
            start.uv_pd[0].y,
            start.uv_pd[1].y,
            end.uv_pd[0].y,
            end.uv_pd[1].y,
            min.y,
            max.y,
            uv_tol_y,
            uv_tol_x,
            u_step,
            max.x - min.x,
        );

        // SpanStart and SpanEnd DropUVPts on UMin bdry - moving in V dir
        if !mono_u && across_u(start, end, min.x, uv_tol_x) && v_step > u_step {
            start.uv_pd[1].x = 0.0;
            end.uv_pd[1].x = 0.0;
            changed = true;
        }

        // SpanStart and SpanEnd DropUVPts on UMax bdry - moving in V dir
        if !mono_u && across_u(start, end, max.x, uv_tol_x) && v_step > u_step {
            start.uv_pd[1].x = 0.0;
            end.uv_pd[1].x = 0.0;
            changed = true;
        }

        // SpanStart and SpanEnd DropUVPts on VMin bdry - moving in U dir
        if !mono_v && across_v(start, end, min.y, uv_tol_y) && u_step > v_step {
            start.uv_pd[1].y = 0.0;
            end.uv_pd[1].y = 0.0;
            changed = true;
        }

        // SpanStart and SpanEnd DropUVPts on VMax bdry - moving in U dir
        if !mono_v && across_v(start, end, max.y, uv_tol_y) && u_step > v_step {
            start.uv_pd[1].y = 0.0;
            end.uv_pd[1].y = 0.0;
            changed = true;
        }

        changed
    }

    /// Not upstream (#22816): the tangent fix-up of a span on a surface whose traced UV
    /// jets are kept (`p2::BoundaryPolicy::Preserve`, #17016), made before the span is
    /// tested so that the span stored is the span tested.
    ///
    /// A span end on a boundary line of `uv_domain` (a drop clamped onto the boundary, the
    /// foot of a curve running along the face's edge) whose UV tangent runs along that line
    /// but puts the span's inner control point on its side (`p1 + d1 h / 3` or
    /// `p4 - d2 h / 3`, `h = end.t - start.t`) outside the domain has that tangent's
    /// component across the line zeroed. On a cubic that starts on the line the inner
    /// control point is outside exactly when the span leaves the domain there, so a kept
    /// tangent cannot be proved inside; zeroed, the span starts along the line. A tangent
    /// whose control point stays inside and an oblique crossing (more across the line than
    /// along it, see `RUNS_ALONG`) are left as traced.
    ///
    /// An end off the line but within the drop's UV tolerance of it (`uv_tol_x` across a
    /// line of constant u, `uv_tol_y` across one of constant v: the trace of a curve along
    /// the face's edge comes out up to about 1e-11 off it, by an amount that depends on the
    /// platform's arithmetic) whose tangent runs along it and puts the inner control point
    /// outside by no more than that tolerance has the tangent's component across the line
    /// shortened until the control point is on it. That moves the control point onto the
    /// line, by at most the tolerance, and the span by at most 4/9 of that; the span is
    /// then tested as stored. An end farther from the line, or a control point farther
    /// outside, is left as traced.
    ///
    /// An end is on the line when it lies within the rounding of the domain's coordinates,
    /// [`BOUNDARY_ROUNDING_ULPS`] units in the last place of the axis' largest bound: the
    /// point solves that find the ends clamp them onto the bound, or converge there within
    /// that rounding, by an amount that depends on the platform's arithmetic (one ulp inside
    /// on one, a few outside on another). An end outside the line by that much is put on it,
    /// the clamp the drop applies to a span's ends where it does not keep them
    /// ([`super::p2::add_to_curve`]); the domain proof itself stays exact. Returns whether
    /// an end or a tangent changed.
    pub fn keep_boundary_tangents_inside(
        &mut self,
        uv_domain: &Extent2d,
        end: &mut Self,
        uv_tol_x: f64,
        uv_tol_y: f64,
    ) -> bool {
        let h = end.t - self.t;
        if h.is_nan() || h <= 0.0 {
            return false;
        }
        let min = uv_domain.min();
        let max = uv_domain.max();
        // `sign` 1 for the start (`p1 + d h / 3`), -1 for the end (`p4 - d h / 3`)
        let fix = |p: &mut Self, sign: f64| {
            let [uv, d] = p.uv_pd;
            let along_v = d.x.abs() <= RUNS_ALONG * d.y.abs();
            let along_u = d.y.abs() <= RUNS_ALONG * d.x.abs();
            let step = sign * h;
            let (u, du, cu) = settle_on_bound(uv.x, d.x, [min.x, max.x], step, along_v, uv_tol_x);
            let (v, dv, cv) = settle_on_bound(uv.y, d.y, [min.y, max.y], step, along_u, uv_tol_y);
            p.uv_pd = [Point2::new(u, v), Vec2::new(du, dv)];
            cu || cv
        };
        let changed = fix(self, 1.0);
        fix(end, -1.0) || changed
    }
}

/// How many units in the last place of a domain's largest bound (per axis) a span end may lie
/// from a bound and still be on it ([`DropPt::keep_boundary_tangents_inside`]): the rounding of
/// a point solve's last step onto, or clamp to, the bound.
pub const BOUNDARY_ROUNDING_ULPS: f64 = 4.0;

/// One coordinate `c` of a span end, with its tangent's coordinate `dc`, against the bounds
/// `lo..hi` of its axis, where the tangent runs `along` that axis' bounds and the span's inner
/// control point is `c + dc * step / 3`: the end put on a bound it lies outside by rounding;
/// the tangent's coordinate zeroed where the end is on a bound and the control point outside
/// it, and shortened until the control point is on the bound where the end is inside within
/// `tol` of it and the control point outside it by no more than `tol`. Returns the coordinate,
/// the tangent's coordinate and whether either changed.
fn settle_on_bound(
    c: f64,
    dc: f64,
    [lo, hi]: [f64; 2],
    step: f64,
    along: bool,
    tol: f64,
) -> (f64, f64, bool) {
    let rounding = BOUNDARY_ROUNDING_ULPS * f64::EPSILON * lo.abs().max(hi.abs());
    let on_lo = (c - lo).abs() <= rounding;
    let on_hi = (c - hi).abs() <= rounding;
    let c2 = if on_lo && c < lo {
        lo
    } else if on_hi && c > hi {
        hi
    } else {
        c
    };
    let inside = |x: f64| lo <= x && x <= hi;
    let out = c2 + dc * step / 3.0;
    let dc2 = if !along || inside(out) {
        dc
    } else if (on_lo && out < lo) || (on_hi && out > hi) {
        0.0
    } else {
        let bound = if out < lo { lo } else { hi };
        if inside(c2) && (c2 - bound).abs() <= tol && (out - bound).abs() <= tol {
            shortened_onto(c2, step, bound, inside).unwrap_or(dc)
        } else {
            dc
        }
    };
    (
        c2,
        dc2,
        c2.to_bits() != c.to_bits() || dc2.to_bits() != dc.to_bits(),
    )
}

/// The tangent coordinate that puts the inner control point `c + d * step / 3` of a span
/// end at `c` on `bound`, as the span's polygon rounds it, stepped towards zero by the units
/// in the last place that rounding needs to keep the point `inside`; `None` if a few steps
/// do not.
fn shortened_onto(c: f64, step: f64, bound: f64, inside: impl Fn(f64) -> bool) -> Option<f64> {
    let mut d = (bound - c) * 3.0 / step;
    for _ in 0..8 {
        if !d.is_finite() {
            return None;
        }
        if inside(c + d * step / 3.0) {
            return Some(d);
        }
        // one unit in the last place towards zero (a smaller magnitude has smaller bits);
        // zero puts the point on `c`, which is inside, so it is never stepped from
        d = f64::from_bits(d.to_bits().checked_sub(1)?);
    }
    None
}

// ---- span stack ---------------------------------------------------------------------------

/// Pushes `[t, u, v, du, dv]` (a curve parameter, a UV point and a UV tangent) onto
/// `stack` (`sm_PushPoint`).
pub fn push_point(t: f64, uv: [Point2; 2], stack: &mut Vec<f64>) {
    let [p, d] = uv;
    stack.push(t); // param
    stack.push(p.x); // U position value
    stack.push(p.y); // V position value
    stack.push(d.x); // dU tangent coordinate value
    stack.push(d.y); // dV tangent coordinate value
}

/// The top `[t, u, v, du, dv]` tuple of `stack`.
fn top_of(stack: &[f64], op: &'static str) -> Result<(f64, [Point2; 2])> {
    match stack.len().checked_sub(5).and_then(|i| stack.get(i..)) {
        Some([t, u, v, du, dv]) => Ok((*t, [Point2::new(*u, *v), Vec2::new(*du, *dv)])),
        // the caller's stack (rule 9)
        _ => Err(SolidError::intersect(op, IntersectFailure::EmptyStack)),
    }
}

/// Pops the top `[t, u, v, du, dv]` tuple of `stack` (`sm_PopStack`).
///
/// # Errors
///
/// `SM_ERR` (stack unchanged) when it holds fewer than five values.
pub fn pop_stack(stack: &mut Vec<f64>) -> Result<(f64, [Point2; 2])> {
    let r = top_of(stack, OP_POP)?;
    stack.truncate(stack.len() - 5);
    Ok(r)
}

/// The top `[t, u, v, du, dv]` tuple of `stack`, left in place (`sm_StackLook`).
///
/// # Errors
///
/// `SM_ERR` when it holds fewer than five values.
pub fn stack_look(stack: &[f64]) -> Result<(f64, [Point2; 2])> {
    top_of(stack, OP_LOOK)
}

// ---- control polygon --------------------------------------------------------------------

/// How small the across-boundary offset of a tangent or control point must be,
/// against its offset along the boundary, for the curve to count as running along
/// it. At 1 a curve that passes mostly across the boundary is
/// kept. Even a shallow crossing can form a cusp on a short span, so also
/// check the induced radius before moving the handles.
pub(super) const RUNS_ALONG: f64 = 1.0;

/// The slope across a boundary, against the step along it, over which a span's traced end
/// tangents show that it crosses the boundary, however short the span is.
const CROSSES_CLEARLY: f64 = 1e-2;

/// Keeps the piecewise cubic Bezier UV curve of `ctrl_poly` (knot points at every
/// third point) inside `uv_domain` (`sm_FixBoundaryCurves`): knot points outside are
/// snapped to the boundary. Propose flattening at an exact contact, shortening
/// the outer handle of a crossing along its tangent and clamping the inner
/// neighbour of a terminal point. Even an exact contact must pass the end
/// radius check before the edit is kept. Returns whether a boundary
/// adjustment was made (`rbFixBCChange` is only ever set); fewer than four points
/// change nothing. Check all spans, since projecting the two neighbours
/// leaves the far handles unconstrained. If the proposed changes lose
/// containment, keep the original only when it passes the same check.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for `3k` points (`k >= 2`), which upstream reads past
/// (see the module notes). [`IntersectFailure::UvPolygonNotInDomain`] if neither
/// the original nor a repair can be proved inside the domain with
/// the shortened tangents and opposite ends of the spans preserved.
/// The polygon is then left as given.
pub fn fix_boundary_curves(
    ctrl_poly: &mut [Point3],
    uv_domain: &Extent2d,
    uv_tol_x: f64,
    uv_tol_y: f64,
) -> Result<bool> {
    use super::boundary_moves::{copy_polygon, polygon_inside, valid_repair};
    if ctrl_poly.len() < 4 {
        return Ok(false);
    }
    let traced = ctrl_poly.to_vec();
    if let Some(edit) = propose_boundary_curves(ctrl_poly, &traced, uv_domain, uv_tol_x, uv_tol_y)?
    {
        if valid_repair(None, &traced, ctrl_poly, uv_domain, (uv_tol_x, uv_tol_y))? {
            return Ok(edit.changed);
        }
    }
    copy_polygon(ctrl_poly, &traced)?;
    if polygon_inside(None, &traced, uv_domain)? {
        return Ok(false);
    }
    Err(SolidError::intersect_uv_polygon_not_in_domain(
        OP_FIX_CURVES,
    ))
}

/// A steep crossing can have a handle outside while its whole cubic
/// stays inside. Shortening that handle alone is optional. A moved
/// terminal handle or a move at a boundary contact or shallow arrival
/// is required, even when the cusp check rules out a full projection.
#[derive(Clone, Copy, Default)]
pub(super) struct BoundaryEdit {
    pub(super) changed: bool,
    pub(super) required: bool,
}

/// Shared proposal before proof. The bounded caller checks the whole polygon
/// and can retry with a different repair.
/// `None` if a shortened handle lost its direction.
pub(super) fn propose_boundary_curves(
    ctrl_poly: &mut [Point3],
    traced: &[Point3],
    uv_domain: &Extent2d,
    uv_tol_x: f64,
    uv_tol_y: f64,
) -> Result<Option<BoundaryEdit>> {
    use super::boundary_moves::{
        clamp_uv, coord, flattening_would_cusp, handle_into, runs_along, with_coord, Axis,
    };

    let mut edit = BoundaryEdit::default();
    let num_pts = ctrl_poly.len();

    // curve is expected to have at least one piecewise cubic segment
    if num_pts < 4 {
        return Ok(Some(edit));
    }

    // span count
    let num_spans = num_pts / 3;
    if 3 * num_spans >= num_pts {
        return Err(SolidError::invalid_input(
            OP_FIX_CURVES,
            "control polygon of 3k points reads past its end",
        ));
    }

    let u0 = uv_domain.min().x;
    let v0 = uv_domain.min().y;
    let u1 = uv_domain.max().x;
    let v1 = uv_domain.max().y;
    let u_ivl = uv_domain.u_interval();
    let v_ivl = uv_domain.v_interval();

    let bad = || SolidError::invalid_input(OP_FIX_CURVES, "control point index");
    // for every curve knot
    for ii in 0..=num_spans {
        let this_pt = 3 * ii;
        let point = ctrl_poly.get_mut(this_pt).ok_or_else(bad)?;
        if clamp_uv(point, uv_domain) {
            edit.changed = true;
            edit.required = true;
        }
        let knot = *point;

        // when interior KnotPoint is on (or within tolerance of) a boundary and the
        // curve runs along it - move adjacent points to the bdry. A curve that
        // passes mostly across the boundary keeps its tangent there: flattening
        // it would turn the curve back on itself in a cusp.
        if ii > 0 && ii < num_spans {
            let (prev, next) = (this_pt - 1, this_pt + 1);
            let mut preserves = true;
            for (axis, interval, tol) in [(Axis::U, u_ivl, uv_tol_x), (Axis::V, v_ivl, uv_tol_y)] {
                let c = coord(knot, axis);
                if !(c < interval.min() + tol || c > interval.max() - tol) {
                    continue;
                }
                // The first snap can change the slope on the other axis.
                let handles = [
                    *ctrl_poly.get(prev).ok_or_else(bad)?,
                    knot,
                    *ctrl_poly.get(next).ok_or_else(bad)?,
                ];
                let projects =
                    c == interval.min() || c == interval.max() || runs_along(handles, axis);
                let flatten = projects
                    && !flattening_would_cusp(
                        [
                            *ctrl_poly.get(prev - 1).ok_or_else(bad)?,
                            handles[0],
                            knot,
                            handles[2],
                            *ctrl_poly.get(next + 1).ok_or_else(bad)?,
                        ],
                        axis,
                        uv_domain,
                        (uv_tol_x, uv_tol_y),
                    );
                // A V projection replaces the component rounded by a U clip.
                // Only a retained shortening has to preserve that direction.
                if flatten {
                    preserves = true;
                }
                for i in [prev, next] {
                    let p = ctrl_poly.get_mut(i).ok_or_else(bad)?;
                    // A crossing keeps its tangent's direction: a handle outside is
                    // shortened towards the knot onto the boundary.
                    let new = if flatten {
                        with_coord(*p, axis, c)
                    } else {
                        let (clipped, kept) =
                            handle_into(*p, knot, axis, (interval.min(), interval.max()));
                        preserves &= kept;
                        clipped
                    };
                    edit.changed |= flatten || new != *p;
                    edit.required |= projects && new != *p;
                    *p = new;
                }
            }
            if !preserves {
                return Ok(None);
            }
        }

        if ii == 0 {
            // make sure its neighbour is in/on the boundary so the start 1stDeriv
            // does not go out of the domain
            let next = ctrl_poly.get_mut(this_pt + 1).ok_or_else(bad)?;
            let original = *next;
            if knot.x < u0 + uv_tol_x || knot.x > u1 - uv_tol_x {
                next.x = u_ivl.clamp_value(next.x);
                edit.changed = true;
            }
            if knot.y < v0 + uv_tol_y || knot.y > v1 - uv_tol_y {
                next.y = v_ivl.clamp_value(next.y);
                edit.changed = true;
            }
            edit.required |= *next != original;
        } else if ii == num_spans {
            // make sure its neighbour is in/on the boundary so the end -1stDeriv
            // does not go out of the domain
            let prev = ctrl_poly.get_mut(this_pt - 1).ok_or_else(bad)?;
            let original = *prev;
            if knot.x < u0 + uv_tol_x || knot.x > u1 - uv_tol_x {
                prev.x = u_ivl.clamp_value(prev.x);
                edit.changed = true;
            }
            if knot.y < v0 + uv_tol_y || knot.y > v1 - uv_tol_y {
                prev.y = v_ivl.clamp_value(prev.y);
                edit.changed = true;
            }
            edit.required |= *prev != original;
        }
    }

    Ok(
        super::boundary_moves::check_flattenings(
            ctrl_poly,
            traced,
            uv_domain,
            (uv_tol_x, uv_tol_y),
        )
        .then_some(edit),
    )
}

/// Removes the solutions whose start UV (`start.parameters[0..2]`) is within
/// (`<`) `uv_tol_x` / `uv_tol_y` of an earlier one, keeping the earlier
/// (`sm_RemoveDuplicateDropPointSolutions`).
pub fn remove_duplicate_drop_point_solutions<O: SolutionObject>(
    solutions: &mut SolutionArray<O>,
    uv_tol_x: f64,
    uv_tol_y: f64,
) {
    let uv_of = |s: &SolutionArray<O>, i: usize| {
        s.get(i)
            .map(|x| Point2::new(x.start.parameters[0], x.start.parameters[1]))
    };
    if solutions.len() > 1 {
        let mut ii = 1;
        while ii < solutions.len() {
            let Some(uv) = uv_of(solutions, ii) else {
                break;
            };
            let mut removed = false;
            for jj in (0..ii).rev() {
                let Some(uv2) = uv_of(solutions, jj) else {
                    continue;
                };
                if (uv.x - uv2.x).abs() < uv_tol_x && (uv.y - uv2.y).abs() < uv_tol_y {
                    // remove sol last from ordered solution array
                    solutions.remove_at(ii, 1);
                    removed = true;
                    break;
                }
            }
            if !removed {
                ii += 1;
            }
        }
    }
}

// ---- DropAndTrimCurve / DropIsoCurve ------------------------------------------------------

/// The failure record `DropAndTrimCurve` fills (`pOptDropCurveFail`) and the handles
/// it records for the surface and the curve (`this`, `&cr3dCurve`).
#[derive(Debug)]
pub struct DropFailRecord<'a, O> {
    /// The record.
    pub fail: &'a mut DropCurveFail<O>,
    /// The surface's handle.
    pub surface: Option<O>,
    /// The curve's handle.
    pub curve: Option<O>,
}

impl<O: Copy> DropFailRecord<'_, O> {
    /// A shorter-lived copy of the record, for one of several traces.
    pub(super) fn reborrow(&mut self) -> DropFailRecord<'_, O> {
        DropFailRecord {
            fail: &mut *self.fail,
            surface: self.surface,
            curve: self.curve,
        }
    }
}

/// The outputs of [`Surface::drop_and_trim_curve`].
#[derive(Debug)]
pub struct DropAndTrim {
    /// `rdMaxDropToSurf`: the largest drop distance of the kept curves.
    pub max_drop_to_surf: f64,
    /// `rdMaxApproxDev`: the largest deviation from a surface normal line.
    pub max_approx_dev: f64,
    /// `rUVCurves`: one UV trim curve per piece of the curve over the surface, each
    /// of a B-spline kind (`SmBSplineCurve` or a subclass such as `SmLine`).
    pub uv_curves: Vec<Curve>,
}

/// The object handle of the surface cache `DoTrace` runs on (its solves keep no
/// objects).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TraceCacheObj;

impl SolutionObject for TraceCacheObj {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Surface
    }
}

impl SurfaceDropCurve<'_> {
    /// Trace once and keep the UV trims with their two measured errors.
    pub(in crate::intersect) fn trim_trace<C: SolutionObject>(
        &mut self,
        k: &Kernel,
        cache: Option<&mut SurfaceCache<C>>,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        context: Option<DropSolveContext<'_, C>>,
    ) -> Result<DropAndTrim> {
        let tol = (approx_tol_3d != 0.).then_some(approx_tol_3d);
        // get and checkout surface cache (NER)
        let trace = if let Some(cache) = cache {
            self.drop_trace(k, cache, tol, None, context)?
        } else {
            let mut cache = tracer_surface_cache::<TraceCacheObj>(k, &self.base)?;
            self.drop_trace(k, &mut cache, tol, None, None)?
        };
        // init outputs
        let mut out = DropAndTrim {
            max_drop_to_surf: 0.0,
            max_approx_dev: 0.0,
            uv_curves: Vec::new(),
        };
        for ((uv, &max_drop), &dev) in trace
            .uv_curves
            .into_iter()
            .zip(&trace.max_drop_dists)
            .zip(&trace.deviations)
        {
            // skip curves too far from Surface when bKeepAllDropCurves is FALSE
            if !keep_all_drop_curves && max_drop > approx_tol_3d {
                continue;
            }
            // SM_CAST_PTR(SmBSplineCurve, sUVCurves[ii]): a null cast is not usable
            // a curve kind the trim cannot take (rule 8), keeping the null cast's status
            if !is_bspline_kind(&uv) {
                return Err(Failure::new(OP_TRIM, IntersectFailure::CurveNotBSpline)
                    .with_status(SM_ERR_NULL_POINTER)
                    .into_error());
            }
            out.uv_curves.push(uv);
            out.max_drop_to_surf = max2(out.max_drop_to_surf, max_drop);
            out.max_approx_dev = max2(out.max_approx_dev, dev);
        }

        Ok(out)
    }
}

/// `SM_CAST_PTR(SmBSplineCurve, pCurve) != NULL`: the curve is of a B-spline kind
/// (`SmBSplineCurve` or a subclass: line, ellipse, hyperbola, parabola).
const fn is_bspline_kind(curve: &Curve) -> bool {
    match curve.kind() {
        CurveKind::BSpline(_)
        | CurveKind::Line(_)
        | CurveKind::Ellipse(_)
        | CurveKind::Hyperbola(_)
        | CurveKind::Parabola(_) => true,
        CurveKind::Hermite(_)
        | CurveKind::Conic(_)
        | CurveKind::Projected(_)
        | CurveKind::Iso(_)
        | CurveKind::Offset(_)
        | CurveKind::CrvInVolume(_)
        | CurveKind::CrvOnSurf(_)
        | CurveKind::TangentField(_)
        | CurveKind::Composite(_) => false,
    }
}

/// The outputs of [`Surface::drop_iso_curve`].
#[derive(Debug)]
pub struct IsoDrop {
    /// `rbSuccessfulIsoDrop`: the curve drops to an iso-parameter line.
    pub successful: bool,
    /// `rdMaxDropToSurf`: the largest sampled drop distance.
    pub max_drop_to_surf: f64,
    /// `rpIsoUVCurve`: the UV line, reparameterised to the curve interval.
    pub iso_uv_curve: Option<BSplineCurve>,
    /// `*pdMaxApproxDev`: the largest sampled deviation from a surface normal line.
    pub max_approx_dev: f64,
}

impl IsoDrop {
    /// A boundary intersection spends one spatial tolerance on both components.
    pub(in crate::intersect) fn fits(&self, combined: bool, tol: f64) -> bool {
        self.successful
            && (!combined
                || super::p3::projection_gap(self.max_drop_to_surf, self.max_approx_dev)
                    .is_some_and(|gap| gap <= tol))
    }

    pub(super) const fn none() -> Self {
        Self {
            successful: false,
            max_drop_to_surf: 0.0,
            iso_uv_curve: None,
            max_approx_dev: 0.0,
        }
    }
}

impl Surface {
    /// Drops `curve` over `interval` to UV trim curves, one per piece over the surface
    /// (`DropAndTrimCurve`). With `keep_all_drop_curves` false, pieces farther than
    /// `approx_tol_3d` are dropped (upstream defaults: keep all, curve not on the
    /// surface). On success the optional `record` is set to
    /// [`CreateUvTrimCurvePathType::DropAndTrimCurveOkay`] unless a path was recorded.
    ///
    /// # Errors
    ///
    /// Those of the drop curve trace (`SmSurfaceDropCurve::DoTrace`, which defers
    /// non-plane `SmSurface::DropCurve` to `intersect.surface_drop_lib_p3`).
    /// A failed trace leaves the record unset and returns the cause. The
    /// record describes the whole trim, never a partial trace. To inspect the
    /// pending polygon and knots for one interval, use [`Surface::drop_curve_base`].
    ///
    /// `SM_ERR_NULL_POINTER` for a traced UV curve that is not a B-spline kind.
    pub fn drop_and_trim_curve<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        curve_is_on_surface: bool,
        record: Option<DropFailRecord<'_, O>>,
    ) -> Result<DropAndTrim> {
        self.drop_and_trim_curve_in::<O, TraceCacheObj>(
            k,
            None,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            curve_is_on_surface,
            record,
        )
    }

    /// [`Surface::drop_and_trim_curve`] with the trace on `cache`, this surface's
    /// cache when the caller holds it (upstream's `smsurf_GetSurfaceCache` inside
    /// `DoTrace` hands every caller the one cache of the surface, with whatever tree
    /// its holder set); `None` builds one.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::drop_and_trim_curve`].
    #[allow(clippy::too_many_arguments)]
    pub fn drop_and_trim_curve_in<O: SolutionObject, C: SolutionObject>(
        &self,
        k: &Kernel,
        cache: Option<&mut SurfaceCache<C>>,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        curve_is_on_surface: bool,
        record: Option<DropFailRecord<'_, O>>,
    ) -> Result<DropAndTrim> {
        self.drop_and_trim_curve_in_context::<O, C>(
            k,
            cache,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            curve_is_on_surface,
            record,
            None,
        )
    }

    /// [`Surface::drop_and_trim_curve_in`] whose trace drops under the caller's face
    /// solve `context` (`smsurf_GetSurfaceCache` inside each `DropCurve` of the trace
    /// hands back the face's cache of a face-owned surface); used with a held `cache`.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::drop_and_trim_curve_in`] and the context.
    #[allow(clippy::too_many_arguments)]
    pub fn drop_and_trim_curve_in_context<O: SolutionObject, C: SolutionObject>(
        &self,
        k: &Kernel,
        cache: Option<&mut SurfaceCache<C>>,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        curve_is_on_surface: bool,
        mut record: Option<DropFailRecord<'_, O>>,
        context: Option<DropSolveContext<'_, C>>,
    ) -> Result<DropAndTrim> {
        if let Some(r) = record.as_mut() {
            r.fail.un_init();
        }
        let mut drop = SurfaceDropCurve::new(k, self, uv_domain, curve, interval)?;
        drop.set_curve_is_on_surface(curve_is_on_surface);
        let out = drop.trim_trace(k, cache, approx_tol_3d, keep_all_drop_curves, context)?;

        // capture the output for debug and heal purposes
        if let Some(r) = record {
            let path = r.fail.create_path_type;
            r.fail.set(&DropCurveFailArgs {
                outcome: DropOutcome::Dropped,
                from_call: 2,
                create_path_type: path,
                has_context: true,
                uv_domain: self.natural_uv_domain_with_nurb(k)?,
                surface: r.surface,
                curve: r.curve,
                interval: *interval,
                approx_tol_3d,
                max_drop_to_surf_arg: out.max_drop_to_surf,
                max_approx_dev: out.max_approx_dev,
                uv_curves_arg: None,
                keep_all_drop_curves: i32::from(keep_all_drop_curves),
                degen_curve: UNSURE,
                degen_surf_u: UNSURE,
                degen_surf_v: UNSURE,
                drop_domain_is_contained: UNSURE,
                max_drop_to_surf: out.max_drop_to_surf,
                closed_u: UNSURE,
                closed_v: UNSURE,
                srf_closure: SurfParamType::Unknown,
                ..DropCurveFailArgs::default()
            });
            if r.fail.create_path_type == CreateUvTrimCurvePathType::Unknown {
                r.fail.create_path_type = CreateUvTrimCurvePathType::DropAndTrimCurveOkay;
            }
        }

        Ok(out)
    }

    /// When `curve` over `interval` drops to an iso-parameter line of this surface
    /// starting at `start_uv` with the same parameterisation, the UV line segment
    /// (`DropIsoCurve`): the start tangent must be parallel (within a degree) to a
    /// first derivative, and the curve points at evenly spaced parameters must lie
    /// within `approx_tol_3d` of the surface normal lines along that line. A curve that is
    /// the surface's iso curve at a side of `uv_domain` drops to its exact line, and its
    /// stations are taken on that line (not upstream, #18325: see `exact_iso_ends`).
    ///
    /// # Errors
    ///
    /// Those of the curve and surface evaluations, `AngleBetween` (a curve tangent
    /// normal to the surface) and `CreateLineSegment`.
    pub fn drop_iso_curve(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        start_uv: Point2,
        approx_tol_3d: f64,
    ) -> Result<IsoDrop> {
        let one_deg = 1.0 * PI / 180.0;

        // Check Curve Tangent == one of Surface 1st parametric derivatives
        let left_t = interval.t_left_eval(interval.min());
        let mut pv = curve.evaluate(k, interval.min(), 1, left_t, true)?;
        let tan = |pv: &[Vec3]| pv.get(1).copied().unwrap_or(Vec3::ZERO);

        // when curve StartTangent == 0.0 look for nonDegenerate tangent near StartPoint
        if tan(&pv).length_squared() < EFF_ZERO_SQ {
            pv = curve.evaluate(k, interval.evaluate(EFF_ZERO_SQRT), 1, left_t, true)?;
            if tan(&pv).length_squared() < EFF_ZERO_SQ {
                pv = curve.evaluate(k, interval.evaluate(1.0e-3), 1, left_t, true)?;
                if tan(&pv).length_squared() < EFF_ZERO_SQ {
                    // could not find a nonZero tangent near startPoint - quit
                    return Ok(IsoDrop::none());
                }
            }
        }
        let crv_tan = tan(&pv);

        let mut du = Vec3::ZERO;
        let mut dv = Vec3::ZERO;
        let mut dir_vec = Vec2::new(0.0, 0.0);
        let mut found = false;
        let mut scale = 1.0;

        // for 4 possible surface directions
        for kk in 0..4 {
            let left_u = !(kk == 2 || kk == 3);
            let left_v = !(kk == 1 || kk == 2);

            // evaluate the Surface 1st derivatives
            let (_, su, sv) = self.evaluate_1st_derivatives(k, start_uv, left_u, left_v)?;
            du = su;
            dv = sv;

            // Project crv tan vectors to srf plane before checking angles.
            let mut norm = du.cross(dv);
            let norm_len = norm.length();
            if norm_len > EFF_ZERO {
                norm /= norm_len;
            } else {
                norm = self.evaluate_normal(k, start_uv, side(left_u), side(left_v))?;
            }
            let crv_tan_proj = crv_tan.project_to_plane(norm);

            // get Curve/Surface tangent angles
            let mut ang_u = PI / 2.0;
            let mut ang_v = PI / 2.0;
            if du.length_squared() > EFF_ZERO_SQ {
                ang_u = du.angle_between(crv_tan_proj)?;
            }
            if dv.length_squared() > EFF_ZERO_SQ {
                ang_v = dv.angle_between(crv_tan_proj)?;
            }

            // Note following effectively checks for derivatives being in the same direction.
            if ang_u < one_deg {
                (_, du, dv) = self.evaluate_1st_derivatives(k, start_uv, true, true)?;
                scale = du.length() / crv_tan.length();
                dir_vec = Vec2::new(1.0, 0.0);
                found = true;
                break;
            } else if ang_u > PI - one_deg {
                (_, du, dv) = self.evaluate_1st_derivatives(k, start_uv, false, false)?;
                scale = du.length() / crv_tan.length();
                dir_vec = Vec2::new(-1.0, 0.0);
                found = true;
                break;
            } else if ang_v < one_deg {
                (_, du, dv) = self.evaluate_1st_derivatives(k, start_uv, true, true)?;
                scale = dv.length() / crv_tan.length();
                dir_vec = Vec2::new(0.0, 1.0);
                found = true;
                break;
            } else if ang_v > PI - one_deg {
                (_, du, dv) = self.evaluate_1st_derivatives(k, start_uv, false, false)?;
                scale = dv.length() / crv_tan.length();
                dir_vec = Vec2::new(0.0, -1.0);
                found = true;
                break;
            }
        }

        // when curveTangent is not parallel to a surface 1st Derivative - quit
        if !found {
            return Ok(IsoDrop::none());
        }

        // get Curve knots - trim them to the input interval range
        let (mut knots, _) = curve.knots(k, None)?;
        while knots
            .first()
            .is_some_and(|&k| k < interval.min() - EFF_ZERO_SQRT)
        {
            knots.remove(0);
        }
        while knots
            .last()
            .is_some_and(|&k| k > interval.max() + EFF_ZERO_SQRT)
        {
            knots.pop();
        }

        // make sure to have a knot at the crInterval Min and Max boundaries
        if knots.first().is_none_or(|&k| !are_same(k, interval.min())) {
            knots.insert(0, interval.min());
        }
        if knots.len() == 1 || knots.last().is_some_and(|&k| !are_same(k, interval.max())) {
            knots.push(interval.max());
        }

        // not upstream (#18325): a curve that is this surface's iso curve at a side of the
        // domain drops to its exact parameters. Decided before the stations, so the drop
        // quality below is measured on the line that is returned.
        let exact =
            self.exact_iso_ends(k, uv_domain, curve, interval, dir_vec.x == 0.0, start_uv)?;

        // for every Curve span between knots
        let ivl_size = interval.max() - interval.min();
        let mut max_deviation = 0.0;
        let mut max_drop = 0.0;
        let num_knots = knots.len();
        for i in 1..=num_knots {
            // get Surface UVPoint at even sized param steps along surface isoParameter Curve
            let step = if i < num_knots {
                (i as f64 / num_knots as f64) * ivl_size
            } else {
                ivl_size
            };
            // Clamp dParam to CurveInterval to account for tolerances
            let param = interval.clamp_value(interval.min() + step);

            let uv_test = match exact {
                // not upstream (#18325): the exact line's point at `param` is `(f, param)`
                Some(iso) => iso.at(param),
                None => uv_domain.clamp_point(start_uv + dir_vec * step / scale),
            };

            // get curve/surfaceNormal gap for parameter points
            let c_pnt = curve.evaluate_point(k, param)?;
            let s_pnt = self.evaluate_point(k, uv_test)?;
            let s_nrm = self.evaluate_normal(k, uv_test, Side::Left, Side::Left)?;
            let (drop_line_dist, mut line_param) = line_point_distance(s_pnt, s_nrm, c_pnt);

            // when gap is too large - quit
            if drop_line_dist > approx_tol_3d {
                return Ok(IsoDrop::none());
            }

            // save the largest gap seen
            if line_param < 0.0 {
                line_param = -line_param;
            }
            if max_deviation < drop_line_dist {
                max_deviation = drop_line_dist;
            }
            if max_drop < line_param {
                max_drop = line_param;
            }
        }

        // get the surface parameter start/end points
        let uv_end = uv_domain.clamp_point(start_uv + dir_vec * ivl_size / scale);
        let (uv_start, uv_end) = match exact {
            Some(iso) => (Point3::from(iso.at(iso.t0)), Point3::from(iso.at(iso.t1))),
            None => (Point3::from(start_uv), Point3::from(uv_end)),
        };

        // skip degenerate parameter space curves
        let uv_size = uv_start.distance(uv_end);
        if uv_size < EFF_ZERO_SQRT
            && (du.length_squared() <= EFF_ZERO || dv.length_squared() <= EFF_ZERO)
        {
            return Ok(IsoDrop::none());
        }

        // Passed all tests - make and output a parameter space line.
        let mut line = BSplineCurve::create_line_segment(2, uv_start, uv_end)?;
        if exact.is_some() {
            // not upstream (#18325): the segment's end is `start + (end - start)`, which
            // rounds (`0.2 + 0.7 = 0.8999999999999999`); exact ends are written as they
            // are (`z` stays absent, as `create_line_segment`'s `to_2d`)
            for (i, p) in [(0, uv_start), (1, uv_end)] {
                let p = Point3::new(p.x, p.y, NOZ);
                line.set_control_point(ControlPointForm::NonRational, i, p, 1.0)?;
            }
        }
        line.edit_parameterization(interval)?;
        Ok(IsoDrop {
            successful: true,
            max_drop_to_surf: max_drop,
            iso_uv_curve: Some(line),
            max_approx_dev: max_deviation,
        })
    }

    /// Not upstream (#18325): the exact ends of [`Surface::drop_iso_curve`]'s UV line
    /// when `curve` is, by construction, this surface's iso curve at a side of
    /// `uv_domain`; `None` otherwise (the computed ends stay).
    ///
    /// The line's computed ends are not inversions of the curve's end points: the start is
    /// the Newton point solve's and the end extrapolates it by the measured speed ratio
    /// `|S_w| / |C'|`, so both carry a few ulps of error (`0.8999999999999999` for an edge
    /// cut at `v = 0.9`).
    ///
    /// The premise that makes the answer exact is checked, not inferred from distances:
    /// the surface is a B-spline and `curve` is a B-spline equal, control point for control
    /// point and knot for knot, to the iso curve
    /// [`BSplineSurface::create_iso_parametric_curve`](crate::nurbs::b_spline_surface::BSplineSurface::create_iso_parametric_curve)
    /// makes at the side `f` nearest the computed start (the fixed coordinate: `u` when
    /// `iso_u`), trimmed to `uv_domain`, as `CreateNaturalUVTrimCurves` makes a face's
    /// natural edges. That curve is defined as `t -> S(f, t)` (extraction and trimming keep
    /// the surface's parameter along it), so the curve point at `t` is the surface point at
    /// `(f, t)` by construction and the exact UV ends are `(f, t0)` and `(f, t1)` for the
    /// interval `[t0, t1]`, both doubles. Both must lie in `uv_domain` (the computed ends
    /// are clamped to it). A curve made any other way (another surface or side, a split or
    /// reparameterised edge, a different domain) is not equal and keeps the computed ends.
    fn exact_iso_ends(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        iso_u: bool,
        start: Point2,
    ) -> Result<Option<ExactIsoLine>> {
        let SurfaceKind::BSpline(surface) = self.kind() else {
            return Ok(None);
        };
        let CurveKind::BSpline(b) = curve.kind() else {
            return Ok(None);
        };
        let Some(nurb) = b.gw_nurb() else {
            return Ok(None);
        };
        let (fixed, lo, hi, moving, param) = if iso_u {
            (
                start.x,
                uv_domain.u_min(),
                uv_domain.u_max(),
                uv_domain.v_interval(),
                SurfParamType::U,
            )
        } else {
            (
                start.y,
                uv_domain.v_min(),
                uv_domain.v_max(),
                uv_domain.u_interval(),
                SurfParamType::V,
            )
        };
        let side = if (fixed - lo).abs() <= (hi - fixed).abs() {
            lo
        } else {
            hi
        };
        let (t0, t1) = (interval.min(), interval.max());
        let inside = |t: f64| moving.min() <= t && t <= moving.max();
        if !inside(t0) || !inside(t1) {
            return Ok(None);
        }
        let options = IsoCurveOptions {
            domain: Some(*uv_domain),
            uv_iso_curve: false,
        };
        // an iso curve the surface cannot make is not this curve: the computed ends stay
        // (a cancel or a port defect still propagates)
        let Some(iso) =
            native_failure(surface.create_iso_parametric_curve(k, param, side, options))?
        else {
            return Ok(None);
        };
        let Some(made) = iso.curve.gw_nurb() else {
            return Ok(None);
        };
        let same = made.degree() == nurb.degree()
            && made.cpts() == nurb.cpts()
            && made.knots() == nurb.knots();
        Ok(same.then_some(ExactIsoLine {
            iso_u,
            side,
            t0,
            t1,
        }))
    }
}

/// Not upstream (#18325): the exact UV line of an iso-curve drop,
/// `t -> (side, t)` (`iso_u`) or `t -> (t, side)`, over `[t0, t1]`.
#[derive(Debug, Clone, Copy)]
struct ExactIsoLine {
    iso_u: bool,
    side: f64,
    t0: f64,
    t1: f64,
}

impl ExactIsoLine {
    /// The line's UV point at curve parameter `t`: the surface point there is the curve
    /// point at `t` by construction.
    fn at(&self, t: f64) -> Point2 {
        if self.iso_u {
            Point2::new(self.side, t)
        } else {
            Point2::new(t, self.side)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::plane::Plane;

    fn plane() -> Surface {
        Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    #[test]
    fn new_is_uninitialised() {
        let p = DropPt::new(0.5, Some(false));
        assert_eq!(p.t, 0.5);
        assert_eq!(p.degen_curve, Some(false));
        assert_eq!(p.good_drop, None);
        assert!(p.crv_pd[2].is_undef());
        assert_eq!(p.drop_deriv_rtn, BIG_ULONG);
        let mut q = DropPt::new(1.0, None);
        q.assign(&p);
        assert_eq!(q, p);
    }

    #[test]
    fn good_tangent_drop_limits() {
        let mut p = DropPt::new(0.0, None);
        p.srf_to_crv_ang_deg = 5.0;
        p.srf_to_crv_speed_ratio = 1.0;
        assert!(!p.is_good_tangent_drop(Some(false)));
        assert!(p.is_good_tangent_drop(Some(true)));
        assert!(p.is_good_tangent_drop(None));
    }

    #[test]
    fn stack_round_trip() {
        let mut s = Vec::new();
        assert!(pop_stack(&mut s).is_err());
        push_point(1.0, [Point2::new(2.0, 3.0), Vec2::new(4.0, 5.0)], &mut s);
        push_point(6.0, [Point2::new(7.0, 8.0), Vec2::new(9.0, 10.0)], &mut s);
        let (t, uv) = stack_look(&s).expect("look");
        assert_eq!((t, uv[0].x, uv[1].y), (6.0, 7.0, 10.0));
        assert_eq!(s.len(), 10);
        let (t, _) = pop_stack(&mut s).expect("pop");
        assert_eq!(t, 6.0);
        let (t, _) = pop_stack(&mut s).expect("pop");
        assert_eq!(t, 1.0);
        assert!(s.is_empty());
    }

    #[test]
    fn fix_boundary_curves_snaps() {
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut poly = vec![
            Point3::new(-0.1, 0.5, 0.0),
            Point3::new(-0.2, 0.6, 0.0),
            Point3::new(0.3, 0.7, 0.0),
            Point3::new(0.5, 0.5, 0.0),
        ];
        assert!(fix_boundary_curves(&mut poly, &d, 1e-9, 1e-9).expect("fix"));
        assert_eq!(poly[0].x, 0.0);
        assert_eq!(poly[1].x, 0.0);
        let mut bad = vec![Point3::ZERO; 6];
        assert!(fix_boundary_curves(&mut bad, &d, 1e-9, 1e-9).is_err());
        let mut short = vec![Point3::ZERO; 3];
        assert!(!fix_boundary_curves(&mut short, &d, 1e-9, 1e-9).expect("short"));
    }

    #[test]
    fn near_a_boundary_only_a_curve_running_along_it_is_flattened() {
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);

        // Within tolerance of the V minimum, tangents running along it are flattened
        // as upstream does.
        let mut start = DropPt::new(0.0, None);
        let mut end = DropPt::new(1.0, None);
        start.uv_pd = [Point2::new(0.2, 0.004), Vec2::new(1.0, -0.002)];
        end.uv_pd = [Point2::new(0.8, 0.002), Vec2::new(1.0, -0.002)];
        assert!(start.fix_boundary_tangents(&domain, &mut end, 0.01, 0.01, 1e-3));
        assert_eq!(start.uv_pd[1].y, 0.0);
        assert_eq!(end.uv_pd[1].y, 0.0);

        // An oblique tangent (across less than along) still flattens, as upstream.
        start.uv_pd = [Point2::new(0.2, 0.004), Vec2::new(1.0, -0.5)];
        end.uv_pd = [Point2::new(0.8, 0.002), Vec2::new(1.0, -0.5)];
        assert!(start.fix_boundary_tangents(&domain, &mut end, 0.01, 0.01, 1e-3));
        assert_eq!(start.uv_pd[1].y, 0.0);
        assert_eq!(end.uv_pd[1].y, 0.0);

        // A tangent running mostly across the boundary is kept: zeroing it would
        // fold the span into a cusp where the curve only passes near the boundary.
        start.uv_pd = [Point2::new(0.2, 0.004), Vec2::new(0.5, -1.0)];
        end.uv_pd = [Point2::new(0.8, 0.002), Vec2::new(0.5, -1.0)];
        assert!(!start.fix_boundary_tangents(&domain, &mut end, 0.01, 0.01, 1e-3));
        assert_eq!(start.uv_pd[1].y, -1.0);
        assert_eq!(end.uv_pd[1].y, -1.0);

        // A short oblique monotone arrival onto a boundary (staying inside the domain) where
        // zeroing the cross-boundary tangents would induce a cusp-scale radius of curvature
        // (`along^2 / (6 * across) < 1e-4 * along_dom`) keeps its traced tangents.
        let mut s_oblique = DropPt::new(0.0, None);
        let mut e_oblique = DropPt::new(2e-5, None);
        s_oblique.uv_pd = [Point2::new(2e-7, 0.999_998_6), Vec2::new(-0.01, 0.07)];
        e_oblique.uv_pd = [Point2::new(0.0, 1.0), Vec2::new(-0.01, 0.07)];
        assert!(!s_oblique.fix_boundary_tangents(&domain, &mut e_oblique, 1e-6, 1e-6, 1e-5));
        assert_eq!(s_oblique.uv_pd[1].x, -0.01);
        assert_eq!(e_oblique.uv_pd[1].x, -0.01);

        // A span leaving a C0 knot line of a face whose surface is 24 times faster across its
        // u max than along v (T-5017's shell, the drop's UV tolerances 2.6e-7 in u and 6.4e-6
        // in v): it moves 8.5e-8 across over 1.15e-5 along, a radius of 2.6e-4 in (u, v)
        // against a cusp scale of 2.2e-4 there (v range 2.16), so the (u, v) estimate alone
        // flattens it. Measured on the surface the radius's ratio to the cusp scale is 24
        // times smaller (1.2 / 24 = 0.05): the traced tangents stay. With equal UV tolerances
        // (an isotropic surface) it is flattened as before, and so it is on a mildly uneven
        // surface (ratio 3.9, below `UNEVEN_SURFACE_RATIO`), where widening would have kept it.
        let leaving = || {
            let dom = Extent2d::from_bounds(
                1.903_438_645_633e-3,
                49.417_920_425_33,
                0.997_492_337_207_1,
                51.582_055_205_03,
            );
            let mut s = DropPt::new(0.0, None);
            let mut e = DropPt::new(1.404_719_4e-5, None);
            s.uv_pd = [
                Point2::new(0.997_492_285_485_9, 50.0),
                Vec2::new(-6.095_279_6e-3, 0.824_578_66),
            ];
            e.uv_pd = [
                Point2::new(0.997_492_200_156_2, 50.000_011_543_58),
                Vec2::new(-6.095_057_7e-3, 0.824_565_59),
            ];
            (dom, s, e)
        };
        let (dom, mut s_leave, mut e_leave) = leaving();
        assert!(!s_leave.fix_boundary_tangents(&dom, &mut e_leave, 2.611e-7, 6.353e-6, 1e-4));
        assert_eq!(s_leave.uv_pd[1].x, -6.095_279_6e-3);
        assert_eq!(e_leave.uv_pd[1].x, -6.095_057_7e-3);
        let (dom, mut s_iso, mut e_iso) = leaving();
        assert!(s_iso.fix_boundary_tangents(&dom, &mut e_iso, 2.611e-7, 2.611e-7, 1e-4));
        assert_eq!(s_iso.uv_pd[1].x, 0.0);
        assert_eq!(e_iso.uv_pd[1].x, 0.0);
        let (dom, mut s_mild, mut e_mild) = leaving();
        assert!(s_mild.fix_boundary_tangents(&dom, &mut e_mild, 2.611e-7, 3.9 * 2.611e-7, 1e-4));
        assert_eq!(s_mild.uv_pd[1].x, 0.0);
        assert_eq!(e_mild.uv_pd[1].x, 0.0);

        // The first piece of a circle cut from a ball close beside its poles (#32271): it leaves
        // the v maximum at a slope of 0.76 / 1.12 = 0.68, but is only 1.3e-8 long in u, under
        // the parameter zero of 2.4e-8. Its tangents show that it crosses, so they stay.
        let short = |dv: f64| {
            let h = 1.115_873_5e-8;
            let (u, v, du) = (0.780_731_775_5, 0.733_194_870_6, 1.124_209_6);
            let mut s = DropPt::new(0.0, None);
            let mut e = DropPt::new(h, None);
            s.uv_pd = [Point2::new(u, v), Vec2::new(du, dv)];
            e.uv_pd = [Point2::new(u + du * h, v + dv * h), Vec2::new(du, dv)];
            (Extent2d::from_bounds(0.0, 0.0, 1.0, v), s, e)
        };
        let (dom, mut s_short, mut e_short) = short(-0.764_031_5);
        assert!(!s_short.fix_boundary_tangents(&dom, &mut e_short, 2.265e-8, 3.091e-8, 1e-4));
        assert_eq!(s_short.uv_pd[1].y, -0.764_031_5);
        assert_eq!(e_short.uv_pd[1].y, -0.764_031_5);
        // As short a piece that runs along the boundary (a slope of 0.001) is still flattened.
        let (dom, mut s_along, mut e_along) = short(-1e-3);
        assert!(s_along.fix_boundary_tangents(&dom, &mut e_along, 2.265e-8, 3.091e-8, 1e-4));
        assert_eq!(s_along.uv_pd[1].y, 0.0);
        assert_eq!(e_along.uv_pd[1].y, 0.0);

        // Likewise a two-span polygon whose interior knot is within tolerance of
        // the boundary but whose neighbours lie mostly across it stays as it is.
        let mut polygon: Vec<_> = (0..=6)
            .map(|i| {
                let d = f64::from(i) - 3.0;
                Point3::new(0.5 + 0.0001 * d, 0.004 - 0.0005 * d, 0.0)
            })
            .collect();
        let before = polygon.clone();
        let _ = fix_boundary_curves(&mut polygon, &domain, 0.01, 0.01).unwrap();
        assert_eq!(polygon, before);

        // The same knot with neighbours running along the boundary is flattened.
        let mut along: Vec<_> = (0..=6)
            .map(|i| {
                let d = f64::from(i) - 3.0;
                Point3::new(0.5 + 0.1 * d, 0.004 - 0.0005 * d, 0.0)
            })
            .collect();
        assert!(fix_boundary_curves(&mut along, &domain, 0.01, 0.01).unwrap());
        assert_eq!(along[2].y, 0.004);
        assert_eq!(along[4].y, 0.004);
    }

    /// The knot on v = 0 has both handles before it in u: projecting them onto v = 0 would
    /// reverse the tangent, so the guard keeps them. Handles inside prove nothing of the
    /// first span, whose other inner control point (v = 1.75) takes it to v = 4345/4096 at
    /// t = 3/8: the flush refuses the curve, its polygon and breakpoints kept as given.
    /// Control: with that point inside (v = 0.75) the same handles are kept and the curve
    /// is stored.
    #[test]
    fn shortening_in_v_cannot_push_a_contained_span_out_in_u() {
        let domain = Extent2d::from_bounds(0., 0., 1., 1.);
        let traced = [
            (0.9, 0.25),
            (1.12, 0.9),
            (0.5, -0.004),
            (0.95, 0.00005),
            (0.951, 0.0041),
            (0.75, 0.5),
            (0.5, 0.75),
        ]
        .map(|(x, y)| Point3::new(x, y, 0.));
        for reverse in [false, true] {
            let mut poly = traced;
            if reverse {
                poly.reverse();
            }
            let original = poly;
            let changed = fix_boundary_curves(&mut poly, &domain, 1e-4, 1e-4).unwrap();
            assert!(!changed);
            assert_eq!(poly, original);
        }
    }

    #[test]
    fn a_kept_projection_proves_its_spans_inside_or_refuses() {
        use super::super::p2::flush_curve;
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let polygon = |far_v: f64| -> Vec<Point3> {
            [
                (0.1, 0.25),
                (0.2, far_v),
                (0.4, 0.875),
                (0.5, 0.0),
                (0.45, 0.25),
                (0.8, 0.25),
                (0.9, 0.25),
            ]
            .iter()
            .map(|&(u, v)| Point3::new(u, v, 0.0))
            .collect()
        };
        let flush = |traced: &[Point3]| {
            let (mut p, mut knots) = (traced.to_vec(), vec![0.0, 1.0, 2.0]);
            let (mut curves, mut changed) = (Vec::new(), false);
            let r = flush_curve(
                &domain,
                &mut p,
                &mut knots,
                1e-6,
                1e-6,
                &mut curves,
                &mut changed,
            );
            (r, p, knots, curves)
        };

        // A projection that succeeds locally still needs a proof
        // for its far handle. At t = 1/3 the first span reaches 29/27.
        let mut projected = polygon(2.25);
        projected[4].x = 0.55;
        let (r, p, knots, curves) = flush(&projected);
        assert_eq!(
            r.unwrap_err().intersect_failure(),
            Some(&IntersectFailure::UvPolygonNotInDomain)
        );
        assert!(curves.is_empty());
        assert_eq!(p, projected);
        assert_eq!(knots, [0., 1., 2.]);

        for knot_v in [0.0, 5e-7] {
            let mut outside = polygon(1.75);
            outside[3].y = knot_v;
            let (r, p, knots, curves) = flush(&outside);
            assert_eq!(
                r.unwrap_err().intersect_failure(),
                Some(&IntersectFailure::UvPolygonNotInDomain)
            );
            assert!(curves.is_empty());
            assert_eq!(p, outside);
            assert_eq!(knots, [0.0, 1.0, 2.0]);
        }

        // Its first half has a handle at 1.01, but the maximum is below 0.95.
        let mut valid = polygon(1.12);
        valid[0].y = 0.9;
        valid[2].y = 0.5;
        let (r, _, _, curves) = flush(&valid);
        r.expect("a loose half-span hull does not imply an excursion");
        assert_eq!(curves.len(), 1);

        let inside = polygon(0.75);
        let mut kept = inside.clone();
        assert!(!fix_boundary_curves(&mut kept, &domain, 1e-6, 1e-6).unwrap());
        assert_eq!(kept, inside);
        let (r, _, knots, curves) = flush(&inside);
        r.unwrap();
        assert!(knots.is_empty() && curves.len() == 1);
    }

    /// #22816: the spans of a variable round's drop, both ends clamped onto v = 0 (the
    /// round's tangent edge), whose kept tangents put an inner control point 7e-7 and 2e-16
    /// outside; zeroed across v = 0 they lie on it. The same holds for an end one ulp inside
    /// the bound (the seam span's, as Windows computes it) and for one outside it by
    /// rounding, which is put on it. An end within the UV tolerance above v = 0 whose control
    /// point is outside by less than it (GNU's trace) has its tangent shortened onto v = 0. A
    /// tangent whose control point stays inside, an oblique crossing, a control point farther
    /// outside than the tolerance, an end farther from the boundary than the tolerance and a
    /// span not in increasing parameter are left as traced.
    #[test]
    fn a_kept_tangent_that_takes_a_span_out_of_the_domain_at_a_boundary_end_is_zeroed() {
        let d = Extent2d::from_bounds(0.5, 0.0, 1.0, 1.0);
        let span = |s: [f64; 4], e: [f64; 4], t: [f64; 2]| {
            let mut a = DropPt::new(t[0], None);
            let mut b = DropPt::new(t[1], None);
            a.uv_pd = [Point2::new(s[0], s[1]), Vec2::new(s[2], s[3])];
            b.uv_pd = [Point2::new(e[0], e[1]), Vec2::new(e[2], e[3])];
            let changed = a.keep_boundary_tangents_inside(&d, &mut b, 1e-6, 1e-6);
            (changed, a.uv_pd[1], b.uv_pd[1])
        };
        let t = [0.518_016_868_798_480_3, 0.532_832_611_179_682_4];
        // the hole at (-0.8, 0.3): the start's tangent leaves across v = 0, the end's
        // (6e-15) arrives from outside it
        let (changed, a, b) = span(
            [
                0.518_016_878_431_237_4,
                0.0,
                1.000_013_664_067_842_5,
                -1.369_515_977_017_373_7e-4,
            ],
            [
                0.532_832_611_179_682_4,
                0.0,
                0.999_999_999_999_999_4,
                6.365_276_386_181_530_4e-15,
            ],
            t,
        );
        assert!(changed);
        assert_eq!((a.y, b.y), (0.0, 0.0));
        assert_eq!(
            (a.x, b.x),
            (1.000_013_664_067_842_5, 0.999_999_999_999_999_4)
        );
        // a start tangent into the domain and an end tangent arriving from inside are kept
        let (changed, a, b) = span([0.6, 0.0, 1.0, 1e-4], [0.7, 0.0, 1.0, -1e-4], [0.0, 0.1]);
        assert!(!changed);
        assert_eq!((a.y, b.y), (1e-4, -1e-4));
        // an oblique crossing (more across than along) keeps its tangent, though its
        // control point is outside: the end of a span arriving across v = 0, the start of
        // one leaving across it
        let (changed, _, b) = span([0.6, 0.2, 1.0, 0.0], [0.7, 0.0, 0.5, 1.0], [0.0, 0.1]);
        assert!(!changed);
        assert_eq!(b.y, 1.0);
        let (changed, a, _) = span([0.6, 0.0, 0.5, -1.0], [0.7, 0.2, 1.0, 0.0], [0.0, 0.1]);
        assert!(!changed);
        assert_eq!(a.y, -1.0);
        // an end near the boundary whose control point is farther outside than the tolerance
        // (3.3e-6) is not this fix-up's
        let (changed, ..) = span([0.6, 1e-12, 1.0, -1e-4], [0.7, 0.1, 1.0, 0.0], [0.0, 0.1]);
        assert!(!changed);
        // the drop's span along v = 0 as GNU's arithmetic traces it: the start 1.7e-15 above
        // v = 0 (eight ulps of 1), its inner control point 1.9e-16 below; the tangent is
        // shortened until the point is on v = 0, the end's (on v = 0) zeroed
        let t = [0.253_214_321_856_804_15, 0.268_922_181_002_524];
        let (v0, dv0) = (1.735_596_012_556_707_6e-15, -3.670_976_706_021_079_7e-13);
        let (changed, a, b) = span(
            [0.253_214_321_856_804_04, v0, 1.000_000_000_000_000_9, dv0],
            [
                0.268_922_181_002_524_1,
                0.0,
                0.999_999_999_999_998_4,
                6.348_862_810_947_376e-14,
            ],
            t,
        );
        assert!(changed);
        let inner = v0 + a.y * (t[1] - t[0]) / 3.0;
        assert!((0.0..=1e-30).contains(&inner), "{inner}");
        assert!(dv0 < a.y && a.y < 0.0, "{}", a.y);
        assert_eq!((a.x, b.y), (1.000_000_000_000_000_9, 0.0));
        // with a tolerance below the end's offset the span is left as traced
        let mut a = DropPt::new(t[0], None);
        let mut b = DropPt::new(t[1], None);
        a.uv_pd = [Point2::new(0.6, v0), Vec2::new(1.0, dv0)];
        b.uv_pd = [Point2::new(0.7, 0.5), Vec2::new(1.0, 0.0)];
        assert!(!a.keep_boundary_tangents_inside(&d, &mut b, 1e-6, 1e-15));
        // the drop's span along the round's seam: its end, the corner (1, 0), came out one
        // ulp inside u = 1 and its tangent took the inner control point to u = 1.0001
        let one_ulp_in = 1.0 - f64::EPSILON / 2.0;
        let (changed, a, b) = span(
            [1.0, 0.124_730_763_878_196_57, 0.0, -0.998_203_770_030_139_6],
            [
                one_ulp_in,
                0.0,
                -0.002_548_544_537_326_095_8,
                -0.996_855_994_290_722_5,
            ],
            [0.875, 1.0],
        );
        assert!(changed);
        assert_eq!((a.x, b.x), (0.0, 0.0));
        assert_eq!(b.y, -0.996_855_994_290_722_5);
        // an end outside v = 0 by rounding is put on it, and its tangent kept inside
        let mut a = DropPt::new(0.0, None);
        let mut b = DropPt::new(0.1, None);
        a.uv_pd = [Point2::new(0.6, -1e-17), Vec2::new(1.0, -1e-4)];
        b.uv_pd = [Point2::new(0.7, 0.0), Vec2::new(1.0, 0.0)];
        assert!(a.keep_boundary_tangents_inside(&d, &mut b, 1e-6, 1e-6));
        assert_eq!(a.uv_pd, [Point2::new(0.6, 0.0), Vec2::new(1.0, 0.0)]);
        // an end farther outside than rounding is not this fix-up's (the proof refuses it)
        a.uv_pd = [Point2::new(0.6, -1e-12), Vec2::new(1.0, -1e-4)];
        assert!(!a.keep_boundary_tangents_inside(&d, &mut b, 1e-6, 1e-6));
        assert_eq!(a.uv_pd[0].y, -1e-12);
        // the u maximum: the start's tangent leaves across u = 1, the end's stays inside
        let (changed, a, b) = span([1.0, 1.0, 2e-3, -1.0], [1.0, 0.9, 2e-3, -1.0], [0.0, 0.1]);
        assert!(changed);
        assert_eq!((a.x, b.x), (0.0, 2e-3));
        // no span to keep inside
        let (changed, ..) = span([0.6, 0.0, 1.0, -1e-4], [0.7, 0.0, 1.0, 0.0], [0.1, 0.1]);
        assert!(!changed);
    }

    #[test]
    fn fix_boundary_tangents_on_umin() {
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut a = DropPt::new(0.0, None);
        let mut b = DropPt::new(1.0, None);
        a.uv_pd = [Point2::new(0.0, 0.1), Vec2::new(0.2, 1.0)];
        b.uv_pd = [Point2::new(0.0, 0.9), Vec2::new(0.3, 1.0)];
        assert!(a.fix_boundary_tangents(&d, &mut b, 1e-9, 1e-9, 1e-6));
        assert_eq!(a.uv_pd[1].x, 0.0);
        assert_eq!(b.uv_pd[1].x, 0.0);
    }

    #[test]
    fn moving_along_plane_boundary() {
        let k = &Kernel::default();
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut p = DropPt::new(0.0, None);
        p.uv_pd[0] = Point2::new(0.0, 0.5);
        p.crv_pd[1] = Vec3::new(0.0, 1.0, 0.0);
        p.normal_to_crv_ang_deg = 90.0;
        let r = p
            .is_moving_along_boundary(k, &s, &d, 1e-9, 1e-9, 5.0, SurfParamType::Both)
            .expect("along");
        assert_eq!(r, PointContainment::OnBoundary);
        p.uv_pd[0] = Point2::new(0.5, 0.5);
        let r = p
            .is_moving_along_boundary(k, &s, &d, 1e-9, 1e-9, 5.0, SurfParamType::Both)
            .expect("interior");
        assert_eq!(r, PointContainment::Unknown);
    }

    #[test]
    fn iso_drop_on_plane() {
        let k = &Kernel::default();
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let c = Curve::from(crate::curve::line::Line::from_points(
            Vec3::new(0.0, 0.5, 0.0),
            Vec3::new(1.0, 0.5, 0.0),
            3,
        ));
        let r = s
            .drop_iso_curve(
                k,
                &d,
                &c,
                &Extent1d::from_min_max(0.0, 1.0),
                Point2::new(0.0, 0.5),
                1e-6,
            )
            .expect("iso");
        assert!(r.successful);
        assert!(r.iso_uv_curve.is_some());
    }

    #[test]
    fn drop_and_trim_iso_line() {
        // the flat bilinear patch P(u, v) = (u, v, 0) and the u-iso line v = 0.3
        let w =
            |x: f64, y: f64| crate::nurbs::math::CPoint::new(x, y, 0.0, crate::nurbs::math::NOW);
        let net = vec![
            vec![w(0.0, 0.0), w(0.0, 1.0)],
            vec![w(1.0, 0.0), w(1.0, 1.0)],
        ];
        let kn = vec![0.0, 0.0, 1.0, 1.0];
        let n = crate::nurbs::srf_basic::Surface::new(net, 1, 1, kn.clone(), kn).unwrap();
        let s = Surface::from(crate::nurbs::b_spline_surface::BSplineSurface::from_nurb(
            n, false,
        ));
        let c = Curve::from(crate::curve::line::Line::from_points(
            Vec3::new(0.0, 0.3, 0.0),
            Vec3::new(1.0, 0.3, 0.0),
            3,
        ));
        let r = s.drop_and_trim_curve::<crate::topology::ObjectHandle>(
            &Kernel::default(),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
            &c,
            &Extent1d::from_min_max(0.0, 1.0),
            1e-6,
            true,
            true,
            None,
        );
        let r = r.expect("drop and trim");
        assert_eq!(r.uv_curves.len(), 1);
        assert!(r.max_drop_to_surf < 1e-9);
        assert!(r.max_approx_dev < 1e-9);
        let uv = &r.uv_curves[0];
        let ivl = uv.natural_interval();
        let a = uv
            .evaluate_point(&Kernel::default(), ivl.min())
            .expect("start");
        let b = uv
            .evaluate_point(&Kernel::default(), ivl.max())
            .expect("end");
        assert!(
            (a.x - 0.0).abs() < 1e-9 && (a.y - 0.3).abs() < 1e-9,
            "{a:?}"
        );
        assert!(
            (b.x - 1.0).abs() < 1e-9 && (b.y - 0.3).abs() < 1e-9,
            "{b:?}"
        );
    }

    #[test]
    fn motion_along_a_seam_keeps_one_parameter_side_in_both_directions() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        // A triangular tube: S(u, 0) == S(u, 3) == (1, 0, u).
        // Its seam is straight, so motion along it has zero perpendicular step.
        let ring = [(1.0, 0.0), (-0.5, 1.0), (-0.5, -1.0), (1.0, 0.0)];
        let net: Vec<Vec<_>> = [0.0, 1.0]
            .into_iter()
            .map(|z| {
                ring.iter()
                    .map(|&(x, y)| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect();
        let open = vec![0.0, 0.0, 1.0, 1.0];
        let closed = vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0];
        for transpose in [false, true] {
            let (points, u_knots, v_knots) = if transpose {
                let transposed = (0..4)
                    .map(|v| (0..2).map(|u| net[u][v]).collect())
                    .collect();
                (transposed, closed.clone(), open.clone())
            } else {
                (net.clone(), open.clone(), closed.clone())
            };
            let nurb =
                crate::nurbs::srf_basic::Surface::new(points, 1, 1, u_knots, v_knots).unwrap();
            let surface = Surface::from(BSplineSurface::from_nurb(nurb, false));
            for (low, high) in [(0.0, 3.0), (3.0, 0.0)] {
                let uv = |along, side| {
                    if transpose {
                        Point2::new(side, along)
                    } else {
                        Point2::new(along, side)
                    }
                };
                let mut start = DropPt::new(0.0, None);
                let mut end = DropPt::new(1.0, None);
                start.uv_pd[0] = uv(0.2, low);
                start.on_seam = Some(true);
                start.entering_domain = Some(false);
                start.leaving_domain = Some(false);
                end.uv_pd[0] = uv(0.8, high);
                let before = surface.evaluate_point(&k, end.uv_pd[0]).unwrap();
                let direction = if transpose {
                    SurfParamType::U
                } else {
                    SurfParamType::V
                };
                start
                    .check_seam_jump(&k, &surface, direction, 1e-9, &mut end)
                    .unwrap();
                assert_eq!(end.uv_pd[0], uv(0.8, low));
                let after = surface.evaluate_point(&k, end.uv_pd[0]).unwrap();
                assert!(before.distance(after) < 1e-12);

                // An approximated seam can project slightly inside the opposite
                // boundary. The same 3D correction bound still governs its side.
                let near_high = if high == 3.0 {
                    high - 1e-8
                } else {
                    high + 1e-8
                };
                end.uv_pd[0] = uv(0.8, near_high);
                start
                    .check_seam_jump(&k, &surface, direction, 1e-6, &mut end)
                    .unwrap();
                assert_eq!(end.uv_pd[0], uv(0.8, low));

                // A curve can leave tangentially and then enter the interior.
                // An unbounded along-seam correction must leave this candidate
                // available for the existing span-accuracy refinement.
                let interior = if low == 0.0 { 2.0 } else { 1.0 };
                end.uv_pd[0] = uv(0.8, interior);
                start
                    .check_seam_jump(&k, &surface, direction, 1e-9, &mut end)
                    .unwrap();
                assert_eq!(end.uv_pd[0], uv(0.8, interior));

                // A full winding may have tangential ends on the seam. Snapping
                // its ambiguous endpoint cannot make the flattened span pass:
                // the source curve's interior still forces subdivision.
                let tangent = if transpose {
                    Vec2::new(0.0, 0.6)
                } else {
                    Vec2::new(0.6, 0.0)
                };
                let winding_uv = Curve::from(HermiteCurve::from_2d(
                    uv(0.2, low),
                    tangent,
                    uv(0.8, high),
                    tangent,
                    2,
                ));
                let winding = Curve::from(
                    crate::curve::crv_on_surf::CrvOnSurf::new(
                        &k,
                        winding_uv,
                        surface.clone(),
                        None,
                        0,
                    )
                    .unwrap(),
                );
                start.uv_pd[1] = tangent;
                end.uv_pd[0] = uv(0.8, high);
                end.uv_pd[1] = tangent;
                start
                    .check_seam_jump(&k, &surface, direction, 1e-9, &mut end)
                    .unwrap();
                let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
                assert!(
                    !start
                        .test_span_accuracy(
                            &k, &surface, &domain, &winding, &end, 1e-6, 1e-6, 1e-6, true,
                        )
                        .unwrap()
                        .passes
                );

                // A transverse crossing can make a full turn between equal 3D
                // endpoints. Retain its parameter winding.
                start.entering_domain = Some(true);
                end.uv_pd[0] = uv(0.2, high);
                start
                    .check_seam_jump(&k, &surface, direction, 1e-9, &mut end)
                    .unwrap();
                assert_eq!(end.uv_pd[0], uv(0.2, high));
            }
        }
    }

    #[test]
    fn an_along_seam_hint_cannot_move_a_point_beyond_the_3d_bound() {
        let k = Kernel::default();
        let surface = plane();
        let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let mut start = DropPt::new(0.0, None);
        let mut end = DropPt::new(1.0, None);
        start.uv_pd[0] = Point2::new(domain.mid().x, domain.min().y);
        start.on_seam = Some(true);
        start.entering_domain = Some(false);
        start.leaving_domain = Some(false);
        end.uv_pd[0] = Point2::new(domain.mid().x, domain.max().y);
        let before = end.uv_pd[0];
        // Even an incorrect closure hint cannot snap distinct 3D boundaries.
        start
            .check_seam_jump(&k, &surface, SurfParamType::V, 1e-9, &mut end)
            .unwrap();
        assert_eq!(end.uv_pd[0], before);
    }
}
