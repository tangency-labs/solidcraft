//! `SmSurfaceDropLib`, part 3: the general curve drop `SmSurface::DropCurve`
//! ([`Surface::drop_curve_base`]): the curve start point is dropped to the surface
//! (one start per seam side and pole direction), then every span of the curve cache is
//! walked with [`DropPt::get_next_point`], tested with [`DropPt::test_span_accuracy`]
//! and subdivided until it passes, and the passing spans are collected into UV
//! B-spline curves ([`super::p2::add_to_curve`], [`super::p2::flush_curve`]).
//!
//! Upstream: `source/SMLib/src/SmSurfaceDropLib.cpp`.
//!
//! | Rust                                  | Upstream                                  |
//! |---------------------------------------|-------------------------------------------|
//! | [`Surface::drop_curve`] | `SmSurface::DropCurve` (the virtual call: plane override, else the base body) |
//! | [`Surface::drop_curve_face_tested`] | `SmSurface::DropCurve` of a face-owned surface (the start drop's `PointClassify` trim test on the caller's face) |
//! | [`Surface::drop_curve_base`], [`DropCurveOut`] | `SmSurface::DropCurve` (the base body, called non-virtually) |
//!
//! Deviations:
//! - **Outputs.** `rdMaxDropToSurf`, `rdMaxApproxDev` and `rUVCurves` are returned in a
//!   [`DropCurveOut`] (on an error upstream deletes the curves and leaves both
//!   distances at their initial `0.0`, so nothing is lost). The optional failure
//!   record `pOptDropCurveFail` is a [`DropFailRecord`] (the record with the handles
//!   of the surface and the curve), filled as upstream on every path, also before an
//!   error is returned; `pUVCurvesArg` has no handle and stays `None`. Without a
//!   record nothing is recorded (upstream fills a local one nobody reads).
//!   `bCreatingUVTrimCurve` is not used upstream and is dropped.
//! - **Virtual call.** This is the base body: the `SmPlane` override is
//!   [`crate::surface::plane::Plane::drop_curve`], which calls this one for the curves
//!   it does not handle itself. [`Surface::drop_curve`] dispatches on the surface kind.
//! - **Statuses.** Checked (`SER`) as upstream: the start evaluation, the global point
//!   solve, `DropIsoCurve`, the span evaluations, `TestSpanAccuracy`, the span stack
//!   and `sm_FlushCrv`. Ignored as upstream: both `SetProperties` calls,
//!   `sm_AddToCurve` (`SE`), `FindDegenParamForDirection` (a failure, or a solve that
//!   did not converge, only records `SM_ERR_BAD_FIND_DEGEN_PARAM`),
//!   `EditParameterization` of the pole line, `SetMinMax` of the span intervals and
//!   `SurfaceCurveMaxDistanceBetween` (its outputs are `0.0` after a failure, as
//!   upstream initialises them). `GetNextPoint` returns a status upstream keeps
//!   (see [`DropPt::get_next_point`]); a Rust error from it becomes its code
//!   ([`SolidError::Upstream`]'s code, `SM_ERR_INVALID_INPUT` for
//!   [`SolidError::InvalidInput`], else `SM_ERR`). [`SolidError::Unported`] always
//!   propagates. `IsClosed` answers `false` when it fails (upstream returns a
//!   boolean).
//! - **Undefined upstream.** `SmBSplineCurve::CreateLineSegment`'s status is ignored
//!   before the new curve is dereferenced (a degenerate natural domain makes it
//!   `NULL`), and two curve `EvaluatePoint`s (the curve's scaled zero and the end gap
//!   check) are read after an ignored failure (uninitialised points): here those
//!   errors propagate (UB-129).
//! - **`bDegenSurfV`** tests the domain's `YLength`; upstream tests its `XLength`
//!   again, so a domain degenerate only in V is not caught (WR-100).
//! - **Exact UV curve on a cylinder.** A curve lying on a cylinder (a plane section)
//!   gets its exact rational UV curve in its own parameter
//!   (`surface_drop_lib::cylinder_section`, WR-680) once the domain checks pass, before
//!   the start point is dropped, where upstream traces and fits a cubic to it; the
//!   outputs and the record are those of a successful drop of that one curve. A curve
//!   it does not apply to is traced as upstream.
//! - **A start near a pole.** Not upstream (#32208): a start point the singularity test
//!   reads as singular is on the pole only when its surface point lies within the larger
//!   of the drop's tolerance and the zone tolerance of the pole ([`start_at_a_pole`]),
//!   the zone tolerance being the one a body's pole vertex is placed within. The test
//!   also reads one by its derivatives alone, in a band that does not shrink with the
//!   tolerance, and upstream then replaced the start's parameter by the pole direction
//!   of the curve's tangent: a circle 2.5e-5 from a cone's apex did not drop at 1e-5,
//!   and dropped at 1e-4 to a generator a quarter turn off.
//! - **A start where an open surface's ends meet.** Not upstream (#26782): a start point
//!   on an end of a direction the surface is not closed in, where the opposite end is the
//!   same 3D point but the point halfway between them is not (a round whose radius law has
//!   a corner on its rim's seam; not a pole, where a whole edge is one point), starts on the
//!   end the curve runs into the domain from ([`meeting_end_entered`]), as a start on a
//!   closed seam does. Upstream keeps the end the point solve gave, and a trace from the
//!   end the curve leaves from opens with a span across the whole domain.
//! - **Temporary state.** The out-of-bounds convergence upstream enables on the surface
//!   for the call (`SmTemporaryChangeValue`) runs on an evaluation copy with the flag
//!   set. The surface cache flags (`m_bPointTestEnabled` off, `m_bProcessBoundaryCurves`
//!   on) are modelled by the start point drop keeping every solution
//!   ([`Surface::global_point_solve_point_test_off`], `SmSurfaceDropLib.cpp:4310-4316`;
//!   through the caller's context, its point-test-off variant) unless the caller's face
//!   test replaces it. The
//!   curve cache is built fresh (`make_curve_cache`); a failed build is
//!   `SM_ERR_NULL_POINTER` (`NER`), an [`IntersectFailure::CurveCacheNotBuilt`] with the
//!   build's error as its cause.
//! - **Offset surface.** `SmOffsetSurface(1.0, *this, FALSE, lSingularities)` is a
//!   [`DropOffset`]; its evaluations (unit `surface.offset_surface`) return
//!   [`SolidError::Unported`], so every drop that reaches a non-degenerate curve tangent
//!   in `SetProperties` is unported.
//! - **Curve on surface.** The final distance check builds an `SmCrvOnSurf` of each UV
//!   curve on an evaluation copy of the surface (`clone_for_evaluation`, which keeps
//!   the owner and so the face tolerance).
//! - **Subdivision endpoint state.** A pending endpoint keeps its complete drop
//!   point, but, as upstream, only its parameter and UV point and tangent are taken
//!   back when it becomes the span end. Once a split point changes the start and the
//!   new span jumps more than half a closed parameter domain, the endpoint is dropped
//!   again from that start, so its seam branch is resolved from the actual start,
//!   under the initial endpoint's pole, exit and approximation checks. A failed
//!   redrop falls back, once, to the saved endpoint and does not end the trace: a
//!   rejected point is never retried, so subdivision cannot loop on it.
//!   An unresolved closed-direction seam jump cannot use
//!   the inaccurate-short-span escape: subdivision must resolve its branch.
//! - **A span proved off the curve fails.** On an analytic sphere a span that passes the
//!   sampled test, or the short-span escape, fails when its UV image is proved farther
//!   than the tolerance from the 3D Hermite span of the curve's drop (`span_proved_off`,
//!   the certificate of `surface_intersector::sphere_span`), and is subdivided: near a
//!   pole the clamped samples missed a span 5e-4 off its circle. Upstream accepts it.
//! - **Clamped sliver at a trace end.** A first or last span whose clamped UV image
//!   is one point (its clamped Hermite polygon fits in the UV tolerance box) and whose
//!   curve piece is certified within the 3D tolerance is not added
//!   ([`super::clamped_sliver`]); the neighbouring span is stretched over its range
//!   where the stretched span is proved within the tolerance of the curve at every
//!   parameter by certified boxes, with no sampling (else the sliver is kept).
//!   Upstream adds it with the unclamped end tangents, and the span folds into an S.
//! - **Bounded subdivision.** The span stack of the subdivision loop is at most
//!   [`MAX_SPAN_DEPTH`] drop points deep (upstream fixtures reach about 15: a span
//!   passes once shorter than `1/8000` of the interval; upstream is unbounded,
//!   HANG-38); deeper is
//!   [`SolidError::NotConverged`]. The depth alone does not end the loop: a failing
//!   span whose midpoint rounds onto its start is split there, its empty half passes
//!   without moving the start, and the span comes back at the same depth. Once, that
//!   can settle a seam branch (the start dropped again lands on the other side of the
//!   seam); a span that comes back unchanged loops for ever (#21092: a span one ulp long
//!   across a closed seam). Not upstream: more spans of no length passed in a row than
//!   [`MAX_SPAN_DEPTH`] are [`SolidError::NotConverged`] too. No compared case reaches
//!   the second `GetNextPoint` of a span yet (the offset surface defers first), so the bound, the span stack and
//!   `sm_AddToCurve` are untested until `surface.offset_surface` lands.
//! - **C0 knot lines.** Not upstream: the UV curve turns its corner on a `C0` knot line
//!   of a B-spline surface across which the surface is smooth ([`KnotLines`]). A span with such a line between its ends is
//!   split where the dropped curve crosses it ([`knot_line_crossing`]), before it is
//!   tested; a span that ends on a line keeps the tangent of the side it came from; and
//!   the next span's start there is dropped again looking forward, for the tangent of
//!   the side it runs to. A crossing within `Test #15`'s pole tolerance of a span end is
//!   not split off: the piece between them would be a span the check refuses as
//!   `Bad Repeated CPts` (#29195), and the corner it turns sits that close to the span
//!   end. Upstream's spans share one tangent at every joint, so a span
//!   across a line, or ending a rounding error past one, turns the corner inside itself:
//!   a notch a fraction of the tolerance deep whose radius of curvature is far below the
//!   curve's. Where the two sides' tangents agree the joint is as upstream's.
//! - **Curve knots.** Not upstream: at a knot of the dropped curve where its first
//!   derivative jumps (the knot lines' own test, `knot_lines::derivative_jumps`), the span
//!   leaving the knot starts with the UV tangent of the derivative ahead: a copy of the
//!   start is dropped again with it, and only its tangent is taken (the point and the
//!   boundary state stay the walk's). The start keeps its tangent where the copy does not
//!   drop, and on a side of the domain, where the boundary fix-up of the flushed polygon
//!   moves the control points beside the knot onto the side. Upstream keeps the tangent the span before arrived with, made from the
//!   derivative behind. Where the curve is much faster behind the knot than ahead, the
//!   Hermite leaving it runs back inside itself (its UV derivative's Bernstein coefficients
//!   are `T0`, `3 (P1 - P0) - T0 - T1`, `T1`, with `T0` too long) at any length, and is kept
//!   once short enough to pass the distance test: a fold whose radius of curvature is far
//!   below the curve's. Where the two sides agree the joint is as upstream's.
//! - **Procedural boundary crossings.** The traced Hermite jets on a procedural
//!   definition are preserved: neither a near-boundary tangent flattening nor a
//!   polygon fix-up has a bound on that definition (#17016). Every emitted cubic's
//!   full control polygon must be finite and inside the UV domain, proving the
//!   entire polynomial stays there; otherwise the construction fails. Intermediate
//!   flushes obey the same rule. The trace's existing accuracy checks are retained.
//! - **Closed-face seam crossings.** Not upstream: through
//!   [`Surface::drop_trace_interval`] (called by
//!   `SurfaceDropCurve::interior_curves_in` for [`Surface::drop_and_trim_curve`]), when the
//!   drop domain spans the full natural range of a closed parameter direction (both seam
//!   sides lie on the domain boundary), a curve whose normal drop crosses the seam is split
//!   at the exact seam crossing ([`seam_crossing`], using Illinois false position on the
//!   unwrapped cyclic offset outside the seam tolerance band and exact 2x2 seam-orthogonality
//!   Newton refinement inside it, bounded by [`MAX_CROSSING_DROPS`] drops per crossing and
//!   [`MAX_SEAM_CROSSINGS`] crossings per curve span). The arriving piece ends on the arriving seam side and the trace continues
//!   from the opposite seam side as a new UV curve piece (`add_to_curve_with_policy` flushes
//!   on the UV jump). Leaving a non-wrappable boundary still abandons the whole trace
//!   atomically (truncating any partial seam pieces from that start point). Single-piece
//!   callers of [`Surface::drop_curve`] / [`Surface::drop_curve_base`] keep
//!   `split_at_seams = false` because they assume each returned UV curve spans the whole
//!   interval.
//! - **Not ported here.** The `SM_DEBUG_CODE` blocks, the `SM_ASSERT`s and the
//!   messages.

use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p5::make_curve_cache;
use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::topology::DropStop;
use crate::error::{ignore_status, ignored, Failure, Result, SolidError};
use crate::geom::assert_array::ObjectKey;
use crate::geom::extent1d::{Extent1d, ExtentPointType};
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::line_point_distance;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::point_set::PointContainment;
use crate::geom::solution_array::{SolutionArray, SolutionObject};
use crate::geom::tol::{approx_tol3d, scaled_zero_of_curve, ZONE_TOL_3D};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::surface_intersector::sphere_span;
use crate::kernel::{Kernel, PoleReading};
use crate::math::{max2, min2, EFF_ZERO, EFF_ZERO_PARAM, EFF_ZERO_SQ, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::knots::Side;
use crate::surface::plane::PlaneDropCurve;
use crate::surface::surface::p1::{map_to_2d_dir, zone_tol_3d, SurfaceSolveContext};
use crate::surface::surface::p2::{
    CreateUvTrimCurvePathType, DropCurveFail, DropCurveFailArgs, DropOutcome, SurfaceKind, UNSURE,
};
use crate::surface::surface::p4::FaceTest;
use crate::surface::surface::p5::within_a_pole;
use crate::surface::surface::Surface;
use crate::surface::surface_point_solve::p2::with_out_of_bounds_enabled;
use crate::topology::ObjectHandle;

use super::boundary_moves::{uneven_widening, MoveBound};
use super::clamped_sliver::{
    gap_bound, is_clamped_sliver, is_knot_line_pole_sliver, refine_boundary_span, restored_pole,
    span_exceeds_budget, stays_at_corner, Span,
};
use super::knot_lines::{derivative_jumps, KnotLine, KnotLines};
use super::p1::{remove_duplicate_drop_point_solutions, DropFailRecord, DropPt, IsoDrop};
use super::p2::{
    add_span_with_policy, add_to_curve_with_policy, flush_curve_with_policy, near_pole_polygon,
    seam_uv_tols, BoundaryPolicy, DropOffset, PointOutcome, SS_NONE,
};

/// `SM_ERR_NOT_CONVERGING` (`SmMessages.h`).
pub use crate::error::SM_ERR_NOT_CONVERGING;

/// `SM_ERR_DEGENERATE_SURFACE` (`SmMessages.h`): the drop domain is degenerate.
pub use crate::error::SM_ERR_DEGENERATE_SURFACE;

/// `SM_ERR_BAD_FIND_DEGEN_PARAM` (`SmMessages.h`): `FindDegenParamForDirection` failed
/// for a start point on a pole (recorded only).
pub use crate::error::SM_ERR_BAD_FIND_DEGEN_PARAM;

/// Most drop points the span subdivision stack of [`Surface::drop_curve_base`] holds
/// (upstream: unbounded).
pub const MAX_SPAN_DEPTH: usize = 64;

/// A span shorter than `1/SHORT_SPAN_DIVISOR` of the drop interval passes the accuracy test
/// whatever its samples say (upstream), unless [`span_proved_off`] proves it off the curve.
const SHORT_SPAN_DIVISOR: f64 = 8000.0;

/// Most short steps the trace may add through subdivision or by accepting a
/// failed accuracy test at the floor: as many as would cover the interval
/// at the floor's length (not upstream, #30139).
const MAX_SHORT_SPANS: usize = 8000;

/// The operation of a drop the boundary fix-up refused (`boundary_moves`).
const OP_REFUSED: &str = "intersect::surface_drop_lib::fix_boundary_curves_bounded";
const OP: &str = "intersect::surface_drop_lib::Surface::drop_curve_base";

/// The caller's face-aware solving service for a drop: the context that builds the
/// surface's cache (and classifies against its face) and the surface's handle in it.
pub struct DropSolveContext<'a, O: SolutionObject> {
    /// The operation-scoped cache and face service.
    pub solver: &'a mut dyn SurfaceSolveContext<O>,
    /// The handle naming the dropped-onto surface in its cache.
    pub handle: Option<O>,
}

impl<O: SolutionObject> DropSolveContext<'_, O> {
    /// A shorter-lived copy of the context, for one of several traces.
    pub(in crate::intersect) fn reborrow(&mut self) -> DropSolveContext<'_, O> {
        DropSolveContext {
            solver: &mut *self.solver,
            handle: self.handle,
        }
    }
}

/// What [`Surface::drop_curve_base`] made (`DropCurve`'s outputs).
#[derive(Debug, Clone)]
pub struct DropCurveOut {
    /// `rdMaxDropToSurf`: the largest distance between the curve and the surface along
    /// the dropped curves.
    pub max_drop_to_surf: f64,
    /// `rdMaxApproxDev`: the largest deviation of the curve from the surface normal
    /// lines through the dropped curves.
    pub max_approx_dev: f64,
    /// `rUVCurves`: the UV curves (usually one; two for a curve along a seam).
    pub uv_curves: Vec<BSplineCurve>,
}

/// How many drops [`knot_line_crossing`] / [`seam_crossing`] makes at most: the false
/// position step with the Illinois rule at least halves the bracket every second step, so
/// this is past what a bracket of doubles holds.
const MAX_CROSSING_DROPS: usize = 128;

/// Not upstream: the share of the drop's UV tolerances within which the drop point of a
/// curve knot counts as beside a `C0` knot line of the surface ([`knot_beside_line`]): half,
/// as far as the walk lets a span end sit off the line it folds onto.
const KNOT_FOLD_SHARE: f64 = 0.5;

/// Most seam crossings [`Surface::drop_curve_base`] follows inside one curve cache span.
const MAX_SEAM_CROSSINGS: usize = 128;

/// Which closed-surface seam axis(es) a solved span endpoint actually crossed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CrossedSeam {
    u: bool,
    v: bool,
}

impl CrossedSeam {
    const fn from_axis(axis: SurfParamType) -> Self {
        Self {
            u: matches!(axis, SurfParamType::U),
            v: matches!(axis, SurfParamType::V),
        }
    }
}

/// Which closed-surface seam directions are interior to the drop's UV domain (both sides
/// of the natural domain's seam lie on the boundary of the drop domain, so a trace exiting
/// across the seam continues from the opposite seam boundary as a new UV curve piece).
#[derive(Debug, Clone, Copy)]
struct SeamWrap {
    u: bool,
    v: bool,
    nat: Extent2d,
}

impl SeamWrap {
    fn new(closed_u: bool, closed_v: bool, uv_domain: &Extent2d, nat: &Extent2d) -> Self {
        let tol_u = EFF_ZERO_PARAM * (1.0 + nat.x_length());
        let tol_v = EFF_ZERO_PARAM * (1.0 + nat.y_length());
        // Require both natural seam edges to lie inside `uv_domain` (never inset from them)
        // so wrapping to the opposite natural seam edge never places a point outside the
        // working drop domain.
        Self {
            u: closed_u
                && uv_domain.min().x <= nat.min().x
                && (nat.min().x - uv_domain.min().x) <= tol_u
                && uv_domain.max().x >= nat.max().x
                && (uv_domain.max().x - nat.max().x) <= tol_u,
            v: closed_v
                && uv_domain.min().y <= nat.min().y
                && (nat.min().y - uv_domain.min().y) <= tol_v
                && uv_domain.max().y >= nat.max().y
                && (uv_domain.max().y - nat.max().y) <= tol_v,
            nat: *nat,
        }
    }

    const fn any(self) -> bool {
        self.u || self.v
    }

    /// If `pt` is leaving `uv_domain` strictly across a wrappable seam (not at a pole, and
    /// not simultaneously leaving a non-wrappable boundary — including transverse crossings
    /// inside `DropPt::set_properties`'s 30-degree dead band), returns `(arriving_uv,
    /// departing_uv, crossed)`: the snapped point on the arriving seam side, the matching
    /// point on the opposite seam side, and which axis(es) actually crossed at `pt.t`. On a
    /// doubly closed surface, both axes wrap together only when both axes' linear root
    /// parameters `t_u`, `t_v` coincide with `pt.t` within `t_zero` (and both coordinates lie
    /// within parameter zero of their seam); otherwise only the axis whose crossing occurs
    /// earlier along the curve wraps so `arriving_uv` and `departing_uv` always name the same
    /// 3D point and later roots stay unwrapped until their own parameter.
    #[allow(clippy::too_many_arguments)]
    fn exit_crossing(
        self,
        k: &Kernel,
        surface: &Surface,
        pt: &DropPt,
        uv_domain: &Extent2d,
        uv_tol_x: f64,
        uv_tol_y: f64,
        t_zero: f64,
    ) -> Result<Option<(Point2, Point2, CrossedSeam)>> {
        if !self.any() || truthy(pt.on_pole) {
            return Ok(None);
        }
        let uv = pt.uv_pd[0];
        let tan = pt.uv_pd[1];
        let zero_tan = EFF_ZERO * (1.0 + tan.length());
        let zone_tol = zone_tol_3d(k, surface)?;
        let tol_u = max2(
            uv_tol_x,
            map_to_2d_dir(k, zone_tol, uv, Vec2::new(1.0, 0.0), surface)?,
        );
        let tol_v = max2(
            uv_tol_y,
            map_to_2d_dir(k, zone_tol, uv, Vec2::new(0.0, 1.0), surface)?,
        );

        let u_min = uv_domain.min().x;
        let u_max = uv_domain.max().x;
        let u_hit = if uv.x <= u_min + tol_u && tan.x < -zero_tan {
            if !self.u {
                return Ok(None);
            }
            Some(((uv.x - u_min).abs(), self.nat.min().x, self.nat.max().x))
        } else if uv.x >= u_max - tol_u && tan.x > zero_tan {
            if !self.u {
                return Ok(None);
            }
            Some(((u_max - uv.x).abs(), self.nat.max().x, self.nat.min().x))
        } else {
            None
        };

        let v_min = uv_domain.min().y;
        let v_max = uv_domain.max().y;
        let v_hit = if uv.y <= v_min + tol_v && tan.y < -zero_tan {
            if !self.v {
                return Ok(None);
            }
            Some(((uv.y - v_min).abs(), self.nat.min().y, self.nat.max().y))
        } else if uv.y >= v_max - tol_v && tan.y > zero_tan {
            if !self.v {
                return Ok(None);
            }
            Some(((v_max - uv.y).abs(), self.nat.max().y, self.nat.min().y))
        } else {
            None
        };

        let (wrap_u, wrap_v) = match (u_hit, v_hit) {
            (Some((du, _, _)), Some((dv, _, _))) => {
                let eps_u = EFF_ZERO_PARAM * (1.0 + self.nat.x_length());
                let eps_v = EFF_ZERO_PARAM * (1.0 + self.nat.y_length());
                // Compare source-parameter distance to each seam root (`dt_u = du / |u'|`,
                // `dt_v = dv / |v'|`, cross-multiplied without division). Both axes cross at
                // the same curve parameter only when both roots fall within `t_zero` of `pt.t`
                // and within parameter zero of their seam edges; otherwise wrap the axis whose
                // crossing occurs earlier along the curve.
                let u_at_t = du <= eps_u && du <= tan.x.abs() * t_zero;
                let v_at_t = dv <= eps_v && dv <= tan.y.abs() * t_zero;
                if u_at_t && v_at_t {
                    (true, true)
                } else if du * tan.y.abs() <= dv * tan.x.abs() {
                    (true, false)
                } else {
                    (false, true)
                }
            }
            (Some(_), None) => (true, false),
            (None, Some(_)) => (false, true),
            (None, None) => return Ok(None),
        };

        let mut arriving = uv;
        let mut departing = uv;
        if wrap_u {
            if let Some((_, arr_u, dep_u)) = u_hit {
                arriving.x = arr_u;
                departing.x = dep_u;
            }
        }
        if wrap_v {
            if let Some((_, arr_v, dep_v)) = v_hit {
                arriving.y = arr_v;
                departing.y = dep_v;
            }
        }
        Ok(Some((
            arriving,
            departing,
            CrossedSeam {
                u: wrap_u,
                v: wrap_v,
            },
        )))
    }

    /// Classifies `pt` via [`Self::exit_crossing`] and re-evaluates [`DropPt::set_properties`]
    /// at the snapped `arriving_uv` before accepting it. Returns `Ok(None)` if the stored UV
    /// does not drop ([`PointOutcome::Success`]), lands on a pole, or violates the normal-line gate
    /// `max(1, drop_to_surf) * approx_tol_3d`.
    #[allow(clippy::too_many_arguments)]
    fn snapped_exit_crossing(
        self,
        k: &Kernel,
        surface: &Surface,
        offset: &mut DropOffset,
        singularities: u32,
        pt: &DropPt,
        uv_domain: &Extent2d,
        uv_tol_x: f64,
        uv_tol_y: f64,
        approx_tol_3d: f64,
        t_zero: f64,
    ) -> Result<Option<(DropPt, CrossedSeam)>> {
        let Some((arriving_uv, _, axes)) =
            self.exit_crossing(k, surface, pt, uv_domain, uv_tol_x, uv_tol_y, t_zero)?
        else {
            return Ok(None);
        };
        let mut snapped = *pt;
        snapped.uv_pd[0] = arriving_uv;
        snapped.crv_pd[1] = -snapped.crv_pd[1];
        let ret = match snapped.set_properties(
            k,
            surface,
            offset,
            singularities,
            approx_tol_3d,
            uv_domain,
            false,
        ) {
            Ok(code) => code,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => status_of(&e),
        };
        if !ret.is_success() || truthy(snapped.on_pole) {
            return Ok(None);
        }
        snapped.crv_pd[1] = -snapped.crv_pd[1];
        snapped.uv_pd[1] = -snapped.uv_pd[1];
        if snapped.on_boundary != Some(false) {
            if snapped.leaving_domain != Some(false) {
                snapped.leaving_domain = Some(false);
                snapped.entering_domain = Some(true);
            } else if snapped.entering_domain != Some(false) {
                snapped.leaving_domain = Some(true);
                snapped.entering_domain = Some(false);
            }
        }
        let scaled_limit = max2(1.0, snapped.drop_to_surf) * approx_tol_3d;
        if !(snapped.approx_dev.is_finite()
            && scaled_limit.is_finite()
            && snapped.approx_dev < scaled_limit)
        {
            return Ok(None);
        }
        if axes.u {
            snapped.uv_pd[0].x = arriving_uv.x;
        }
        if axes.v {
            snapped.uv_pd[0].y = arriving_uv.y;
        }
        snapped.on_boundary = Some(true);
        snapped.on_seam = Some(true);
        snapped.leaving_domain = Some(true);
        snapped.entering_domain = Some(false);
        Ok(Some((snapped, axes)))
    }

    /// Maps the arriving seam point `uv` to the opposite seam side for each axis in `crossed`
    /// where the outgoing branch leaves across that seam. Uses the outgoing first-order UV
    /// tangent when nonzero across the seam; when that tangent component is zero (a
    /// higher-order tangent crossing vs. a mirror-image bounce at a curve knot), probes the
    /// outgoing curve position on `(t_start, t_max]` with [`drop_point_near_seam`] to select
    /// the actual departing seam side. Returns `None` when the outgoing branch stays on the
    /// arriving chart.
    #[allow(clippy::too_many_arguments)]
    fn wrap_for_outgoing(
        self,
        k: &Kernel,
        surface: &Surface,
        uv_domain: &Extent2d,
        curve: &Curve,
        t_start: f64,
        t_max: f64,
        uv: Point2,
        out_tan: Vec2,
        uv_tol_x: f64,
        uv_tol_y: f64,
        approx_tol_3d: f64,
        crossed: CrossedSeam,
    ) -> Result<Option<Point2>> {
        let zero_tan = EFF_ZERO * (1.0 + out_tan.length());
        let mut departing = uv;
        let mut wrapped = false;

        let probe_axis_crosses =
            |axis: SurfParamType, at_max: bool, uv_tol_across: f64| -> Result<bool> {
                if t_max <= t_start + EFF_ZERO {
                    return Ok(false);
                }
                let (min_p, max_p, mid_p, len_p) = if axis == SurfParamType::U {
                    (
                        self.nat.min().x,
                        self.nat.max().x,
                        self.nat.mid().x,
                        self.nat.x_length(),
                    )
                } else {
                    (
                        self.nat.min().y,
                        self.nat.max().y,
                        self.nat.mid().y,
                        self.nat.y_length(),
                    )
                };
                // Wait until the probed foot moves past `near_seam_band` so boundary clamping
                // on the wrong seam edge exceeds `approx_tol_3d` and cannot mask the true side.
                let band = max2(uv_tol_across, EFF_ZERO_SQRT * (1.0 + len_p));
                // Start at the second-order scale `dt^2 ~ EFF_ZERO_SQRT` and double up to
                // `t_max` for higher-order tangencies.
                let mut dt = (t_max - t_start) * EFF_ZERO_SQRT.sqrt();
                for _ in 0..16 {
                    let t_probe = min2(t_max, t_start + dt);
                    if let Some(uv_probe) = drop_point_near_seam(
                        k,
                        surface,
                        uv_domain,
                        self,
                        curve,
                        t_probe,
                        uv,
                        approx_tol_3d,
                    )? {
                        let p = if axis == SurfParamType::U {
                            uv_probe.x
                        } else {
                            uv_probe.y
                        };
                        let signed_off = if at_max {
                            if p >= mid_p {
                                p - max_p
                            } else {
                                (p + len_p) - max_p
                            }
                        } else if p <= mid_p {
                            p - min_p
                        } else {
                            (p - len_p) - min_p
                        };
                        if signed_off.is_finite() && signed_off.abs() > band {
                            return Ok(if at_max {
                                signed_off > 0.0
                            } else {
                                signed_off < 0.0
                            });
                        }
                    }
                    if t_probe >= t_max {
                        break;
                    }
                    dt *= 2.0;
                }
                Ok(false)
            };

        if crossed.u && self.u {
            let eps_u = EFF_ZERO_PARAM * (1.0 + self.nat.x_length());
            if (uv.x - self.nat.min().x).abs() <= eps_u {
                let crosses = if out_tan.x < -zero_tan {
                    true
                } else if out_tan.x > zero_tan {
                    false
                } else {
                    probe_axis_crosses(SurfParamType::U, false, uv_tol_x)?
                };
                if crosses {
                    departing.x = self.nat.max().x;
                    wrapped = true;
                }
            } else if (uv.x - self.nat.max().x).abs() <= eps_u {
                let crosses = if out_tan.x > zero_tan {
                    true
                } else if out_tan.x < -zero_tan {
                    false
                } else {
                    probe_axis_crosses(SurfParamType::U, true, uv_tol_x)?
                };
                if crosses {
                    departing.x = self.nat.min().x;
                    wrapped = true;
                }
            }
        }
        if crossed.v && self.v {
            let eps_v = EFF_ZERO_PARAM * (1.0 + self.nat.y_length());
            if (uv.y - self.nat.min().y).abs() <= eps_v {
                let crosses = if out_tan.y < -zero_tan {
                    true
                } else if out_tan.y > zero_tan {
                    false
                } else {
                    probe_axis_crosses(SurfParamType::V, false, uv_tol_y)?
                };
                if crosses {
                    departing.y = self.nat.max().y;
                    wrapped = true;
                }
            } else if (uv.y - self.nat.max().y).abs() <= eps_v {
                let crosses = if out_tan.y > zero_tan {
                    true
                } else if out_tan.y < -zero_tan {
                    false
                } else {
                    probe_axis_crosses(SurfParamType::V, true, uv_tol_y)?
                };
                if crosses {
                    departing.y = self.nat.min().y;
                    wrapped = true;
                }
            }
        }

        Ok(wrapped.then_some(departing))
    }

    /// Which wrappable seam axis (`U` or `V`) jumped by more than half the natural domain
    /// between `start_uv` (strictly inside the domain away from that seam) and `end_uv`.
    fn jumped_axis(self, start_uv: Point2, end_uv: Point2) -> Option<SurfParamType> {
        if self.u {
            let u_len = self.nat.x_length();
            let u_min = self.nat.min().x;
            let u_max = self.nat.max().x;
            let u_mid = self.nat.mid().x;
            let eps = EFF_ZERO_PARAM * (1.0 + u_len);
            if (end_uv.x - start_uv.x).abs() > u_len / 2.0
                && ((start_uv.x > u_mid && start_uv.x < u_max - eps && end_uv.x < u_mid)
                    || (start_uv.x < u_mid && start_uv.x > u_min + eps && end_uv.x > u_mid))
            {
                return Some(SurfParamType::U);
            }
        }
        if self.v {
            let v_len = self.nat.y_length();
            let v_min = self.nat.min().y;
            let v_max = self.nat.max().y;
            let v_mid = self.nat.mid().y;
            let eps = EFF_ZERO_PARAM * (1.0 + v_len);
            if (end_uv.y - start_uv.y).abs() > v_len / 2.0
                && ((start_uv.y > v_mid && start_uv.y < v_max - eps && end_uv.y < v_mid)
                    || (start_uv.y < v_mid && start_uv.y > v_min + eps && end_uv.y > v_mid))
            {
                return Some(SurfParamType::V);
            }
        }
        None
    }
}

/// Drops a single curve point at `t` onto `surface` near `uv_guess` using one branch-aware
/// `Normalize` local solve (also seeded on the opposite wrappable seam boundary when
/// `uv_guess` lies near a seam), picking the valid normal foot closest in cyclic UV distance
/// to `uv_guess` so a closed surface stays on the active trace branch. Returns `None` if no
/// valid normal-line foot is found on that branch.
#[allow(clippy::too_many_arguments)]
fn drop_point_near_seam(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    seam_wrap: SeamWrap,
    curve: &Curve,
    t: f64,
    uv_guess: Point2,
    approx_tol_3d: f64,
) -> Result<Option<Point2>> {
    let pt_3d = curve.evaluate_point(k, t)?;
    let u_len = seam_wrap.nat.x_length();
    let v_len = seam_wrap.nat.y_length();

    let cyclic_uv_dist = |uv: Point2| {
        let du = (uv.x - uv_guess.x).abs();
        let du = if seam_wrap.u {
            min2(du, (u_len - du).abs())
        } else {
            du
        };
        let dv = (uv.y - uv_guess.y).abs();
        let dv = if seam_wrap.v {
            min2(dv, (v_len - dv).abs())
        } else {
            dv
        };
        du + dv
    };

    let mut seeds = [Some(uv_guess), None];
    let tol_u = EFF_ZERO_SQRT * (1.0 + u_len);
    let tol_v = EFF_ZERO_SQRT * (1.0 + v_len);
    if seam_wrap.u {
        if (uv_guess.x - seam_wrap.nat.min().x).abs() <= tol_u {
            seeds[1] = Some(Point2::new(seam_wrap.nat.max().x, uv_guess.y));
        } else if (uv_guess.x - seam_wrap.nat.max().x).abs() <= tol_u {
            seeds[1] = Some(Point2::new(seam_wrap.nat.min().x, uv_guess.y));
        }
    }
    if seeds[1].is_none() && seam_wrap.v {
        if (uv_guess.y - seam_wrap.nat.min().y).abs() <= tol_v {
            seeds[1] = Some(Point2::new(uv_guess.x, seam_wrap.nat.max().y));
        } else if (uv_guess.y - seam_wrap.nat.max().y).abs() <= tol_v {
            seeds[1] = Some(Point2::new(uv_guess.x, seam_wrap.nat.min().y));
        }
    }

    let mut best: Option<(Point2, f64)> = None;
    for seed in seeds.into_iter().flatten() {
        let r = surface.local_point_solve::<ObjectHandle>(
            k,
            uv_domain,
            SolverOperation::Normalize,
            pt_3d,
            seed,
        )?;
        if !r.found {
            continue;
        }
        let s = &r.solution.start;
        let uv = Point2::new(
            s.parameters.first().copied().unwrap_or(0.0),
            s.parameters.get(1).copied().unwrap_or(0.0),
        );
        if !(uv.x.is_finite() && uv.y.is_finite()) {
            continue;
        }
        let p = surface.evaluate_point(k, uv)?;
        let n = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        // Match `DropPt::set_properties`'s normal-line tolerance (`max(1, drop_param) *
        // approx_tol_3d`, keeping the sign of `drop_param`) so every accepted bracket point
        // obeys the exact same gate as `set_properties`.
        let (dev, drop_param) = line_point_distance(p, n, pt_3d);
        let scaled_limit = max2(1.0, drop_param) * approx_tol_3d;
        let d = cyclic_uv_dist(uv);
        if !(dev.is_finite() && scaled_limit.is_finite() && d.is_finite() && dev <= scaled_limit) {
            continue;
        }
        if best.is_none_or(|(_, best_d)| d < best_d) {
            best = Some((uv, d));
        }
    }

    Ok(best.map(|(uv, _)| uv))
}

/// Finds the exact drop point where the dropped curve crosses a closed seam (`axis`, `U` or
/// `V`) between `start` and `(end_t, end_uv)`.
///
/// The crossing regime is chosen from the bracket geometry before any solve:
/// - While either bracket end lies outside `near_seam_band = max(uv_tol_across,
///   EFF_ZERO_SQRT * (1 + len_p))` (the parameter width of `approx_tol_3d` from
///   [`seam_uv_tols`] and `local_point_solve`'s `EFF_ZERO_SQRT` boundary floor), Illinois
///   false position narrows the bracket with [`drop_point_near_seam`] alone (returning `None`
///   if any probe has no valid normal foot within `approx_tol_3d`).
/// - Once a bracket or probe enters `near_seam_band`, exact 2x2 Newton solves the normal-foot
///   seam-orthogonality system `(C(t) - S(seam, q)) . S_along = 0`,
///   `(C(t) - S(seam, q)) . S_across = 0` inside the verified `[before.0, after.0]` bracket to
///   full parameter precision, avoiding the quadratic `dist^2` precision loss of boundary-clamped
///   distance minimization.
///
/// Returns `(crossing, crossed_seam)` where `crossing` is a `DropPt` lying on the arriving
/// seam side with its arriving tangent (pointing forward along the curve, `leaving_domain =
/// Some(true)`), and `crossed_seam` records which seam axis(es) actually crossed at `t_cross`
/// (both axes on a doubly closed surface only when the crossing hits the seam corner within
/// parameter zero), or `None` if no valid crossing is found.
#[allow(clippy::too_many_arguments)]
fn seam_crossing(
    k: &Kernel,
    surface: &Surface,
    offset: &mut DropOffset,
    singularities: u32,
    uv_domain: &Extent2d,
    seam_wrap: SeamWrap,
    axis: SurfParamType,
    curve: &Curve,
    approx_tol_3d: f64,
    keep_all_drop_curves: bool,
    start: &DropPt,
    end_t: f64,
    end_uv: Point2,
) -> Result<Option<(DropPt, CrossedSeam)>> {
    let (min_p, max_p, mid_p, len_p) = if axis == SurfParamType::U {
        (
            seam_wrap.nat.min().x,
            seam_wrap.nat.max().x,
            seam_wrap.nat.mid().x,
            seam_wrap.nat.x_length(),
        )
    } else {
        (
            seam_wrap.nat.min().y,
            seam_wrap.nat.max().y,
            seam_wrap.nat.mid().y,
            seam_wrap.nat.y_length(),
        )
    };
    let coord = |uv: Point2| if axis == SurfParamType::U { uv.x } else { uv.y };
    let other_coord = |uv: Point2| if axis == SurfParamType::U { uv.y } else { uv.x };
    let make_uv = |p: f64, q: f64| {
        if axis == SurfParamType::U {
            Point2::new(p, q)
        } else {
            Point2::new(q, p)
        }
    };

    let start_p = coord(start.uv_pd[0]);
    let crossing_high = start_p >= mid_p;
    let arriving_p = if crossing_high { max_p } else { min_p };
    let signed_offset = |p: f64| -> f64 {
        if crossing_high {
            if p >= mid_p {
                p - max_p
            } else {
                (p + len_p) - max_p
            }
        } else if p <= mid_p {
            p - min_p
        } else {
            (p - len_p) - min_p
        }
    };

    let off0 = signed_offset(start_p);
    let off1 = signed_offset(coord(end_uv));
    if !off0.is_finite() || !off1.is_finite() || off0 == 0.0 || off1 == 0.0 {
        return Ok(None);
    }
    if (off0 < 0.0) == (off1 < 0.0) {
        return Ok(None);
    }

    let mut before = (start.t, off0, other_coord(start.uv_pd[0]));
    let mut after = (end_t, off1, other_coord(end_uv));
    let mut moved_before: Option<bool> = None;
    let t_zero = EFF_ZERO_PARAM * (1.0 + start.t.abs() + end_t.abs());

    let (other_min, other_max) = if axis == SurfParamType::U {
        (uv_domain.min().y, uv_domain.max().y)
    } else {
        (uv_domain.min().x, uv_domain.max().x)
    };
    let other_len = other_max - other_min;
    let other_zero = EFF_ZERO_PARAM * (1.0 + other_len);
    let from_left_u = if axis == SurfParamType::U {
        !crossing_high
    } else {
        true
    };
    let from_left_v = if axis == SurfParamType::V {
        !crossing_high
    } else {
        true
    };

    // Parameter width around the seam where `approx_tol_3d` (`seam_uv_tols`) or
    // `local_point_solve`'s `EFF_ZERO_SQRT` floor limits boundary-clamped distance drops.
    let (uv_tol_u, uv_tol_v) = seam_uv_tols(k, surface, &seam_wrap.nat, approx_tol_3d)?;
    let uv_tol_across = if axis == SurfParamType::U {
        uv_tol_u
    } else {
        uv_tol_v
    };
    let near_seam_band = max2(uv_tol_across, EFF_ZERO_SQRT * (1.0 + len_p));

    let secant_seed = |b: (f64, f64, f64), a: (f64, f64, f64)| -> (f64, f64) {
        let mut t = (b.0 * a.1 - a.0 * b.1) / (a.1 - b.1);
        if !(b.0 < t && t < a.0) {
            t = 0.5 * (b.0 + a.0);
        }
        let span = a.0 - b.0;
        let alpha = if span > 0.0 { (t - b.0) / span } else { 0.5 };
        let q = min2(max2(b.2 + alpha * (a.2 - b.2), other_min), other_max);
        (t, q)
    };

    // Choose construction from the bracket geometry before attempting any surface solve.
    let seed = if before.1.abs() <= near_seam_band && after.1.abs() <= near_seam_band {
        Some(secant_seed(before, after))
    } else {
        let mut localized = None;
        for _ in 0..MAX_CROSSING_DROPS {
            let mut t = (before.0 * after.1 - after.0 * before.1) / (after.1 - before.1);
            if !(before.0 < t && t < after.0) {
                t = 0.5 * (before.0 + after.0);
            }
            if !(before.0 < t && t < after.0) {
                localized = Some((0.5 * (before.0 + after.0), 0.5 * (before.2 + after.2)));
                break;
            }
            let alpha = (t - before.0) / (after.0 - before.0);
            let off_guess = before.1 + alpha * (after.1 - before.1);
            let other_guess = before.2 + alpha * (after.2 - before.2);
            let mut p_guess = arriving_p + off_guess;
            if p_guess < min_p {
                p_guess += len_p;
            } else if p_guess > max_p {
                p_guess -= len_p;
            }
            let uv_guess = uv_domain.clamp_point(make_uv(p_guess, other_guess));

            let Some(uv) = drop_point_near_seam(
                k,
                surface,
                uv_domain,
                seam_wrap,
                curve,
                t,
                uv_guess,
                approx_tol_3d,
            )?
            else {
                return Ok(None);
            };
            let off = signed_offset(coord(uv));
            let other = other_coord(uv);
            if !off.is_finite() || !other.is_finite() {
                return Ok(None);
            }
            if off.abs() <= near_seam_band || (after.0 - before.0) <= t_zero {
                localized = Some((t, other));
                break;
            }

            let on_starts_side = (off < 0.0) == (before.1 < 0.0);
            if on_starts_side {
                before = (t, off, other);
                if moved_before == Some(true) {
                    after.1 *= 0.5;
                }
            } else {
                after = (t, off, other);
                if moved_before == Some(false) {
                    before.1 *= 0.5;
                }
            }
            moved_before = Some(on_starts_side);
        }
        localized
    };

    let Some((mut t_cross, mut cross_other)) = seed else {
        return Ok(None);
    };
    cross_other = min2(max2(cross_other, other_min), other_max);

    // Exact 2x2 Newton refinement of the seam normal-foot equations inside `[before.0, after.0]`:
    //   F1(t, q) = (C(t) - S(seam, q)) . S_along(seam, q) = 0
    //   F2(t, q) = (C(t) - S(seam, q)) . S_across(seam, q) = 0
    // Both vanish iff `C(t) - S(seam, q)` lies on the surface normal line at `(arriving_p, q)`.
    for _ in 0..8 {
        let crv = curve.evaluate(k, t_cross, 1, false, true)?;
        let (Some(&c_pt), Some(&c_vel)) = (crv.first(), crv.get(1)) else {
            break;
        };
        let seam_uv = uv_domain.clamp_point(make_uv(arriving_p, cross_other));
        let [p_seam, su, sv, suv, suu, svv] =
            surface.evaluate_2nd_derivatives(k, seam_uv, from_left_u, from_left_v)?;
        let (across, along, along_2) = if axis == SurfParamType::U {
            (su, sv, svv)
        } else {
            (sv, su, suu)
        };
        let r = c_pt - p_seam;
        let f2 = r.dot(across);
        let j21 = c_vel.dot(across);

        let (dt, dq) = if other_len <= EFF_ZERO_PARAM {
            if !j21.is_finite() || j21.abs() <= EFF_ZERO_SQ {
                break;
            }
            (-f2 / j21, 0.0)
        } else {
            let f1 = r.dot(along);
            let j11 = c_vel.dot(along);
            let j12 = -along.length_squared() + r.dot(along_2);
            let j22 = -along.dot(across) + r.dot(suv);
            let det = j11 * j22 - j12 * j21;
            // Unit-invariant relative singularity test: `j11*j22` and `j12*j21` share units
            // `[L^4 / (T * Q)]` with `det`.
            let det_scale = (j11 * j22).abs() + (j12 * j21).abs();
            if !det.is_finite() || det.abs() <= max2(EFF_ZERO * det_scale, EFF_ZERO_SQ) {
                break;
            }
            ((j12 * f2 - j22 * f1) / det, (j21 * f1 - j11 * f2) / det)
        };

        if !(dt.is_finite() && dq.is_finite()) {
            break;
        }
        let t_next = min2(max2(t_cross + dt, before.0), after.0);
        let q_next = min2(max2(cross_other + dq, other_min), other_max);
        let converged =
            (t_next - t_cross).abs() <= t_zero && (q_next - cross_other).abs() <= other_zero;
        t_cross = t_next;
        cross_other = q_next;
        if converged {
            break;
        }
    }

    if !(start.t + EFF_ZERO < t_cross && t_cross < end_t - EFF_ZERO) {
        return Ok(None);
    }

    let mut crossing = DropPt::new(t_cross, start.degen_curve);
    let crv = curve.evaluate(k, t_cross, 2, false, true)?;
    for (dst, src) in crossing.crv_pd.iter_mut().zip(crv.iter()) {
        *dst = *src;
    }
    crossing.uv_pd[0] = uv_domain.clamp_point(make_uv(arriving_p, cross_other));

    // Evaluate arriving properties with tangent reversed (as `DropPt::get_next_point` does).
    crossing.crv_pd[1] = -crossing.crv_pd[1];
    let ret = match crossing.set_properties(
        k,
        surface,
        offset,
        singularities,
        approx_tol_3d,
        uv_domain,
        false,
    ) {
        Ok(code) => code,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(e) => status_of(&e),
    };
    if ret == PointOutcome::Failed {
        return Ok(None);
    }
    crossing.crv_pd[1] = -crossing.crv_pd[1];
    crossing.uv_pd[1] = -crossing.uv_pd[1];
    if crossing.on_boundary != Some(false) {
        if crossing.leaving_domain != Some(false) {
            crossing.leaving_domain = Some(false);
            crossing.entering_domain = Some(true);
        } else if crossing.entering_domain != Some(false) {
            crossing.leaving_domain = Some(true);
            crossing.entering_domain = Some(false);
        }
    }

    let ok = ret.is_success()
        || (keep_all_drop_curves && ret.is_approximate() && crossing.approx_dev < approx_tol_3d);
    if !ok || truthy(crossing.on_pole) {
        return Ok(None);
    }
    if !ret.is_success() {
        crossing.good_drop = Some(true);
    }
    // Pin exact arriving seam coordinate and mark the transverse crossing as leaving so
    // shallow crossings (< 30 deg, inside `set_properties`'s dead band) still wrap cleanly.
    // On a doubly closed surface, mark the other closed axis crossed only when its own linear
    // root parameter coincides with `t_cross` within `t_zero` (`|other - edge| <= |other'| *
    // t_zero` and within `other_zero`), never by coordinate proximity alone.
    let mut crossed = CrossedSeam::from_axis(axis);
    if axis == SurfParamType::U {
        crossing.uv_pd[0].x = arriving_p;
        if seam_wrap.v {
            let dv_dt = crossing.uv_pd[1].y;
            let d_min = (crossing.uv_pd[0].y - seam_wrap.nat.min().y).abs();
            let d_max = (seam_wrap.nat.max().y - crossing.uv_pd[0].y).abs();
            if dv_dt < 0.0 && d_min <= other_zero && d_min <= dv_dt.abs() * t_zero {
                crossing.uv_pd[0].y = seam_wrap.nat.min().y;
                crossed.v = true;
            } else if dv_dt > 0.0 && d_max <= other_zero && d_max <= dv_dt.abs() * t_zero {
                crossing.uv_pd[0].y = seam_wrap.nat.max().y;
                crossed.v = true;
            }
        }
    } else {
        crossing.uv_pd[0].y = arriving_p;
        if seam_wrap.u {
            let du_dt = crossing.uv_pd[1].x;
            let d_min = (crossing.uv_pd[0].x - seam_wrap.nat.min().x).abs();
            let d_max = (seam_wrap.nat.max().x - crossing.uv_pd[0].x).abs();
            if du_dt < 0.0 && d_min <= other_zero && d_min <= du_dt.abs() * t_zero {
                crossing.uv_pd[0].x = seam_wrap.nat.min().x;
                crossed.u = true;
            } else if du_dt > 0.0 && d_max <= other_zero && d_max <= du_dt.abs() * t_zero {
                crossing.uv_pd[0].x = seam_wrap.nat.max().x;
                crossed.u = true;
            }
        }
    }
    let across = if axis == SurfParamType::U {
        crossing.uv_pd[1].x
    } else {
        crossing.uv_pd[1].y
    };
    if (crossing_high && across > 0.0) || (!crossing_high && across < 0.0) {
        crossing.on_boundary = Some(true);
        crossing.on_seam = Some(true);
        crossing.leaving_domain = Some(true);
        crossing.entering_domain = Some(false);
    }
    Ok(Some((crossing, crossed)))
}

/// Not upstream: the drop point, dropped from `start`, where the dropped curve crosses the
/// surface's `C0` knot line `line` between `start` and `end`, which are on its two sides:
/// the root of the drop's offset from the line ([`KnotLine::offset`]) over the curve
/// parameter, bracketed by the two ends and found by false position with the Illinois
/// rule. The root is a drop point on the line ([`KnotLines::settle`], through
/// [`DropPt::set_properties`]), its UV tangent that of the side `start` is on.
///
/// `None` when the surface is creased where the curve crosses the line (the drop point
/// there is not put on it), when the bracket closes without a drop point on the line
/// (the drop jumps across it), or when the point on the line does not drop
/// ([`PointOutcome::Success`]) as a split point has to: the span is then left to the accuracy test,
/// as upstream.
#[allow(clippy::too_many_arguments)] // `GetNextPoint`'s, the span and the line
fn knot_line_crossing(
    k: &Kernel,
    surface: &Surface,
    offset: &mut DropOffset,
    singularities: u32,
    pole_points: &[Point3],
    uv_domain: &Extent2d,
    srf_closure: SurfParamType,
    curve: &Curve,
    approx_tol_3d: f64,
    start: &DropPt,
    end: &DropPt,
    line: KnotLine,
) -> Result<Option<DropPt>> {
    let mut before = (start.t, line.offset(start.uv_pd[0]));
    let mut after = (end.t, line.offset(end.uv_pd[0]));
    let mut moved_before: Option<bool> = None;
    for _ in 0..MAX_CROSSING_DROPS {
        let mut t = (before.0 * after.1 - after.0 * before.1) / (after.1 - before.1);
        if !(before.0 < t && t < after.0) {
            t = 0.5 * (before.0 + after.0);
        }
        if !(before.0 < t && t < after.0) {
            return Ok(None);
        }
        let mut point = *end;
        let status = match start.get_next_point(
            k,
            surface,
            offset,
            singularities,
            Some(pole_points),
            uv_domain,
            srf_closure,
            curve,
            approx_tol_3d,
            t,
            &mut point,
        ) {
            Ok(code) => code,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        let off = line.offset(point.uv_pd[0]);
        let [on_u_line, on_v_line] = point.on_knot_line;
        let on_line = if line.direction == SurfParamType::U {
            on_u_line
        } else {
            on_v_line
        };
        if on_line {
            return Ok(status.is_success().then_some(point));
        }
        // (an end that was not dropped has no UV point; one within the parameter zero
        // of the line that was not put on it is on a crease of the surface)
        if status == PointOutcome::BadSurfacePoint
            || !off.is_finite()
            || offset.knot_lines().is_within_zero(line, point.uv_pd[0])
        {
            return Ok(None);
        }
        // the Illinois rule: an end kept twice running has its offset halved
        let on_starts_side = (off < 0.0) == (before.1 < 0.0);
        if on_starts_side {
            before = (t, off);
            if moved_before == Some(true) {
                after.1 *= 0.5;
            }
        } else {
            after = (t, off);
            if moved_before == Some(false) {
                before.1 *= 0.5;
            }
        }
        moved_before = Some(on_starts_side);
    }
    Ok(None)
}

/// Not upstream (#29195): whether the piece of the dropped curve a knot-line crossing at
/// `crossing` would split off at a span end is no longer than the pole tolerance of
/// `SmBSplineCurve::Test #15` (`ZONE_TOL_3D / 10`): a span of that length, flushed as a
/// cubic Hermite, has its four control points within the tolerance of one another and is
/// refused as `Bad Repeated CPts`. The piece is measured in the surface's (u, v): the
/// space of the 2D trim whose control points the check compares, so a surface whose
/// parameter runs slower than its 3D size is measured by what the check sees. A restored
/// end's `crv_pd` is not taken back from the span stack, and a sliver's control points
/// lie in its chord's hull, so a chord within the tolerance keeps the whole polygon
/// there.
fn crossing_leaves_a_sliver(start: &DropPt, end: &DropPt, crossing: &DropPt) -> bool {
    let pole_tol = ZONE_TOL_3D / 10.0;
    let at_crossing = crossing.uv_pd[0];
    [start, end]
        .iter()
        .any(|pt| at_crossing.distance(pt.uv_pd[0]) <= pole_tol)
}

/// Not upstream: whether the span from `start` to `end`, the drop points of two knots of the
/// dropped curve, is so short that the two knots are one but for rounding: a tenth of the pole
/// tolerance of `SmBSplineCurve::Test #15`, which refuses it as `Bad Repeated CPts` as it does
/// the pieces of [`crossing_leaves_a_sliver`]. A round's contact line has such knots, 2e-9 to
/// 7e-9 apart, where the net it is made on has them.
///
/// Two knots about the pole tolerance apart stay (solidcraft#39078): on the rim of a plate cut
/// by an ellipse and chamfered all round, two lie 0.99999e-6 apart, and with a span over both
/// the chamfer is refused as not a closed solid, where it builds with them kept.
fn knots_leave_a_sliver(start: &DropPt, end: &DropPt) -> bool {
    end.uv_pd[0].distance(start.uv_pd[0]) <= ZONE_TOL_3D / 100.0
}

/// Not upstream: whether `end`, the drop point of a curve knot reached from `start`, lies
/// beside a `C0` knot line of the surface, within `reach` of it (in u for a `u = knot` line,
/// in v for a `v = knot` line) but not on it (farther than the parameter zero): past the
/// line the span from `start` crosses first, or before the line its UV tangent heads for
/// ([`KnotLines::ahead_within`]). The span walk ends a span on every line it crosses
/// ([`knot_line_crossing`]) and every curve knot, so such a knot leaves a sliver span between
/// it and the line, its control points closer together than a coincident-point test allows
/// and its tangents those of a corner a fraction of the tolerance away (T-5017).
///
/// Not where `start` is within `reach` of that line too: the span then crosses it right
/// where it starts (a trace starting beside the line), and the sliver between the start and
/// the line is not the knot's to fold.
fn knot_beside_line(lines: &KnotLines, start: &DropPt, end: &DropPt, reach: [f64; 2]) -> bool {
    let uv = end.uv_pd[0];
    let within = |line: KnotLine, at: Point2| {
        let reach = if line.direction == SurfParamType::U {
            reach[0]
        } else {
            reach[1]
        };
        line.offset(at).abs() <= reach
    };
    let beside = |line: KnotLine| {
        within(line, uv) && !lines.is_within_zero(line, uv) && !within(line, start.uv_pd[0])
    };
    lines.crossed(start.uv_pd[0], uv).is_some_and(beside)
        || lines
            .ahead_within(uv, end.uv_pd[1], reach)
            .is_some_and(beside)
}

/// The outcome upstream stores for a failed `GetNextPoint` (see the module notes).
fn status_of(e: &SolidError) -> PointOutcome {
    if let Some(code) = e.upstream_status() {
        return PointOutcome::from_status(code);
    }
    match e {
        SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. } => {
            PointOutcome::InvalidInput
        }
        SolidError::NotConverged { .. } => PointOutcome::NotConverging,
        _ => PointOutcome::Failed,
    }
}

/// An `SmBoolean` member read as a truth value (`UNSURE` is true).
const fn truthy(b: Option<bool>) -> bool {
    !matches!(b, Some(false))
}

/// A successful drop may still leave the surface or hit a pole in the
/// curve's interior. Initial and restored endpoints obey the same rule.
fn checked_endpoint_status(
    status: PointOutcome,
    end: &DropPt,
    interval: &Extent1d,
) -> PointOutcome {
    if (truthy(end.on_pole) || truthy(end.leaving_domain))
        && !interval.is_value_on_boundary(end.t, EFF_ZERO).0
    {
        PointOutcome::OutsideOfDomain
    } else {
        status
    }
}

/// Apply the same geometric rejection and approximation recovery to both an
/// initial endpoint and one restored after subdivision. A numerical normal-line
/// solve failure may be kept only under the caller's existing approximation
/// policy; an interior pole or domain exit is never recovered this way.
fn accepted_endpoint_status(
    status: PointOutcome,
    end: &mut DropPt,
    interval: &Extent1d,
    keep_all_drop_curves: bool,
    approx_tol_3d: f64,
) -> PointOutcome {
    let status = checked_endpoint_status(status, end, interval);
    if status.is_approximate() && keep_all_drop_curves && end.approx_dev < approx_tol_3d {
        end.good_drop = Some(true);
        PointOutcome::Success
    } else {
        status
    }
}

/// The endpoint a redrop from the actual start gives, when the redrop is accepted: the same
/// rule as the initial endpoint's, so a redrop that lands on an interior pole or leaves the
/// domain is a failed redrop (the caller keeps the saved point), however its solve ended.
fn accepted_redrop(
    status: PointOutcome,
    mut redrop: DropPt,
    interval: &Extent1d,
    keep_all_drop_curves: bool,
    approx_tol_3d: f64,
) -> Option<DropPt> {
    let status = accepted_endpoint_status(
        status,
        &mut redrop,
        interval,
        keep_all_drop_curves,
        approx_tol_3d,
    );
    status.is_success().then_some(redrop)
}

/// An `SmBoolean` argument of `SmDropCurveFail::Set`.
fn sm_bool(b: bool) -> i32 {
    i32::from(b)
}

/// A solution index past the drop's solutions: its loops run over the solutions found, after
/// the check that there is one (`SM_ERR`).
fn no_such_solution() -> SolidError {
    SolidError::intersect(
        OP,
        IntersectFailure::Defect {
            why: "the drop read a solution past those it found, though its loops run over \
                  the solutions found",
        },
    )
}

/// The start UV of solution `i` (`sSolutions[i].m_vStart[0..2]`).
fn start_uv<O: SolutionObject>(sols: &SolutionArray<O>, i: usize) -> Result<Point2> {
    sols.get(i)
        .map(|s| Point2::new(s.start.parameters[0], s.start.parameters[1]))
        .ok_or_else(no_such_solution)
}

/// Sets parameter `p` of solution `i`'s start.
fn set_start_param<O: SolutionObject>(
    sols: &mut SolutionArray<O>,
    i: usize,
    p: usize,
    value: f64,
) -> Result<()> {
    let s = sols.get_mut(i).ok_or_else(no_such_solution)?;
    let slot = s.start.parameters.get_mut(p).ok_or_else(|| {
        SolidError::intersect(
            OP,
            IntersectFailure::Defect {
                why: "a drop solution has no u or v start parameter, though a surface \
                      solution's start holds both",
            },
        )
    })?;
    *slot = value;
    Ok(())
}

/// `sSolutions.Add(sSolutions[i])`: the index of the copy.
fn add_copy<O: SolutionObject>(sols: &mut SolutionArray<O>, i: usize) -> Result<usize> {
    let s = sols.get_at(i)?;
    sols.add(&s);
    Ok(sols.len() - 1)
}

/// Not upstream (#32208): whether the surface point at `uv` lies within `tol_3d` of the
/// pole of one of the singular sides `singularities`, whose points are `poles`
/// ([`within_a_pole`]). A drop point the singularity test reads as singular by its
/// derivatives alone, farther than the tolerance from the pole, keeps its solved
/// parameters: given the pole direction of the curve's tangent instead, a circle 2.5e-5
/// from a cone's apex did not drop at 1e-5, and dropped at 1e-4 to a generator a quarter
/// turn off it.
///
/// A point that cannot be evaluated keeps the singularity test's answer, and so does one
/// the test calls singular in no direction (its derivatives could not be evaluated).
///
/// # Errors
///
/// Those of the surface evaluation: [`SolidError::Unported`] and cancellation.
pub(super) fn start_at_a_pole(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    singularities: u32,
    poles: &[Point3; 4],
    tol_3d: f64,
) -> Result<bool> {
    let Some(point) = ignored(surface.evaluate_point(k, uv))? else {
        return Ok(true);
    };
    Ok(within_a_pole(
        point,
        u64::from(singularities),
        poles,
        tol_3d,
    ))
}

/// Not upstream (#26782): where `start`'s drop point is on an end of a direction
/// `surface` is not closed in (`closed` as the drop found it for u and v) and the opposite
/// end of `nat`, the natural domain, is the same 3D point within `tol_3d` and in the drop
/// domain `uv_domain`, the point halfway between them is not (the ends meet at the start,
/// not along an edge collapsed to a pole), and the curve tangent leaves the domain across `start`'s end
/// ([`DropPt::is_moving_along_boundary`]), the direction (0 for u, 1 for v) and the
/// opposite end's parameter: the start the trace runs into the domain from. Otherwise
/// `None`.
///
/// # Errors
///
/// Those of the surface evaluations: [`SolidError::Unported`] and cancellation; a point
/// that cannot be evaluated answers `None`.
#[allow(clippy::too_many_arguments)] // the drop's start, its domains, closures and tolerances
fn meeting_end_entered(
    k: &Kernel,
    surface: &Surface,
    start: &DropPt,
    nat: &Extent2d,
    uv_domain: &Extent2d,
    closed: (bool, bool),
    (uv_tol_x, uv_tol_y): (f64, f64),
    tol_3d: f64,
) -> Result<Option<(usize, f64)>> {
    let uv = start.uv_pd[0];
    let (u_type, v_type) = nat.classify_point(uv, uv_tol_x, Some(uv_tol_y));
    for (axis, kind, is_closed, test) in [
        (0, u_type, closed.0, SurfParamType::U),
        (1, v_type, closed.1, SurfParamType::V),
    ] {
        let (lo, hi) = if axis == 0 {
            (nat.min().x, nat.max().x)
        } else {
            (nat.min().y, nat.max().y)
        };
        let other = match kind {
            _ if is_closed => continue,
            ExtentPointType::Start => hi,
            ExtentPointType::End => lo,
            _ => continue,
        };
        let opposite = if axis == 0 {
            Point2::new(other, uv.y)
        } else {
            Point2::new(uv.x, other)
        };
        if !uv_domain.contains_point(opposite, if axis == 0 { uv_tol_x } else { uv_tol_y }) {
            continue;
        }
        let (Some(here), Some(there)) = (
            ignored(surface.evaluate_point(k, uv))?,
            ignored(surface.evaluate_point(k, opposite))?,
        ) else {
            continue;
        };
        if here.distance(there) > tol_3d {
            continue;
        }
        // the ends meet at the start, not along a collapsed edge (a pole), where every
        // point of the edge is the start and the end the solve gave is as good as the other
        let halfway = if axis == 0 {
            Point2::new(0.5 * (lo + hi), uv.y)
        } else {
            Point2::new(uv.x, 0.5 * (lo + hi))
        };
        match ignored(surface.evaluate_point(k, halfway))? {
            Some(mid) if here.distance(mid) > tol_3d => {}
            _ => continue,
        }
        let leaves = start.is_moving_along_boundary(k, surface, nat, uv_tol_x, uv_tol_y, 5.0, test);
        if ignored(leaves)? == Some(PointContainment::Outside) {
            return Ok(Some((axis, other)));
        }
    }
    Ok(None)
}

/// The locals the `SM_SET*_DROP_CURVE_FAIL` macros record.
struct FailState<'a, O> {
    uv_domain: Extent2d,
    interval: Extent1d,
    approx_tol_3d: f64,
    keep_all: i32,
    degen_curve: i32,
    degen_surf_u: i32,
    degen_surf_v: i32,
    contained: i32,
    closed_u: i32,
    closed_v: i32,
    closure: SurfParamType,
    pole_points: Option<&'a [Point3]>,
    pole_normals: Option<&'a [Vec3]>,
    singularities: u64,
    approx_singularities: u64,
    surface: Option<O>,
    curve: Option<O>,
}

/// The output values the macros record at the time of the call.
struct FailOut<'a, O> {
    rd_max_drop: f64,
    rd_max_dev: f64,
    max_drop: f64,
    solutions: Option<&'a SolutionArray<O>>,
    ctrl_poly: Option<&'a [Point3]>,
    knots: Option<&'a [f64]>,
    uv_curves: Option<&'a [BSplineCurve]>,
}

impl<O: SolutionObject> FailState<'_, O> {
    /// A discontinuity can flush the polygon before the final trace
    /// step. A failed domain proof must stop either flush with the same
    /// pending geometry. Keep the upstream handling of other statuses.
    fn trace_status(
        &self,
        result: Result<()>,
        record: &mut Option<DropFailRecord<'_, O>>,
        out: &FailOut<'_, O>,
        propagate: bool,
    ) -> Result<()> {
        let Err(error) = result else {
            return Ok(());
        };
        let boundary = super::boundary_moves::refused_move(&error);
        if boundary
            || matches!(
                error.intersect_failure(),
                Some(IntersectFailure::UvPolygonNotInDomain)
            )
        {
            // An inconclusive proof need not mean that the curve left
            // the domain. Retain the step's status in the record and the typed cause in the error.
            let path = path_of(record.as_ref());
            let status = error.sm_status().unwrap_or(crate::error::SM_ERR);
            self.set(record, 3, DropOutcome::from_status(status), path, out);
            if boundary && !propagate {
                return Err(
                    Failure::new(OP_REFUSED, IntersectFailure::BoundaryFixRefused)
                        .caused_by(error)
                        .into_error(),
                );
            }
            return Err(error);
        }
        if propagate {
            Err(error)
        } else {
            ignore_status(Err::<(), _>(error))
        }
    }

    /// `SM_SET<level>_DROP_CURVE_FAIL(status, path)`: level 1 records the inputs and the
    /// degeneracy checks, level 2 adds the surface closure and poles, levels 3 and 4 add
    /// the solutions and UV curves (level 3 also the growing polygon and knots).
    fn set(
        &self,
        record: &mut Option<DropFailRecord<'_, O>>,
        level: u8,
        outcome: DropOutcome,
        path: CreateUvTrimCurvePathType,
        out: &FailOut<'_, O>,
    ) {
        let Some(r) = record.as_mut() else {
            return;
        };
        let mut args = DropCurveFailArgs {
            outcome,
            from_call: 1,
            create_path_type: path,
            has_context: true,
            uv_domain: self.uv_domain,
            surface: self.surface,
            curve: self.curve,
            interval: self.interval,
            approx_tol_3d: self.approx_tol_3d,
            max_drop_to_surf_arg: out.rd_max_drop,
            max_approx_dev: out.rd_max_dev,
            uv_curves_arg: None,
            keep_all_drop_curves: self.keep_all,
            degen_curve: self.degen_curve,
            degen_surf_u: self.degen_surf_u,
            degen_surf_v: self.degen_surf_v,
            drop_domain_is_contained: self.contained,
            max_drop_to_surf: out.max_drop,
            ..DropCurveFailArgs::default()
        };
        if level >= 2 {
            args.closed_u = self.closed_u;
            args.closed_v = self.closed_v;
            args.srf_closure = self.closure;
            args.srf_pole_points = self.pole_points;
            args.srf_pole_normals = self.pole_normals;
            args.singularities = self.singularities;
            args.approx_singularities = self.approx_singularities;
        }
        if level >= 3 {
            args.solutions = out.solutions;
            args.uv_curves = out.uv_curves;
        }
        if level == 3 {
            args.ctrl_poly = out.ctrl_poly;
            args.knots = out.knots;
        }
        r.fail.set(&args);
    }
}

/// The current path type of the record (`pDropCurveFail->m_eCreatePathType`).
fn path_of<O>(record: Option<&DropFailRecord<'_, O>>) -> CreateUvTrimCurvePathType {
    record.map_or(CreateUvTrimCurvePathType::Unknown, |r| {
        r.fail.create_path_type
    })
}

/// Sets the record's path type when it is still unknown.
fn default_path<O>(record: &mut Option<DropFailRecord<'_, O>>, path: CreateUvTrimCurvePathType) {
    if let Some(r) = record.as_mut() {
        if r.fail.create_path_type == CreateUvTrimCurvePathType::Unknown {
            r.fail.create_path_type = path;
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(in crate::intersect) struct TraceOptions {
    /// Interior drops continue from the opposite side of a closed seam.
    pub split_at_seams: bool,
    /// Only intersection trims have one shared spatial error limit.
    pub combined_error: bool,
    /// The trace made first: without the refinements for the proof that it stays in the domain,
    /// and with the fix-ups from before that proof
    /// ([`super::boundary_moves::before`]).
    pub before: bool,
}

fn boundary_policy<'a>(
    k: &'a Kernel,
    before: bool,
    bound: Option<&'a MoveBound>,
) -> BoundaryPolicy<'a> {
    match bound {
        _ if before => BoundaryPolicy::Before(bound.map(|b| (k, b))),
        Some(b) => BoundaryPolicy::Bounded(k, b),
        None => BoundaryPolicy::Unbounded,
    }
}

// The normal and transverse maxima may occur at different points.
// Their norm covers both even when the intervals already agree.
pub(in crate::intersect) fn projection_gap(normal: f64, lateral: f64) -> Option<f64> {
    if !normal.is_finite() || !lateral.is_finite() {
        return None;
    }
    if normal == 0. || lateral == 0. {
        return Some(normal.abs().max(lateral.abs()));
    }
    crate::nurbs::crv_deviation::norm_up(normal, lateral, 0.)
}

/// `SmCrvOnSurf(*pBSC, *this, NULL, 0).SurfaceCurveMaxDistanceBetween(ivl, curve,
/// ivl.min, ivl.max, 20, tol, NULL, ..)` (status ignored: `0.0, 0.0` after a failure).
fn uv_curve_gap(
    k: &Kernel,
    surface: &Surface,
    uv_curve: &BSplineCurve,
    curve: &Curve,
    approx_tol_3d: f64,
) -> Result<(f64, f64)> {
    let ivl = uv_curve.natural_interval();
    let crv_on_surf = CrvOnSurf::new(
        k,
        Curve::from(uv_curve.clone()),
        surface.clone_for_evaluation()?,
        None,
        0,
    )?;
    let gap = ignored(crv_on_surf.surface_curve_max_distance_between(
        k,
        &ivl,
        curve,
        ivl.min(),
        ivl.max(),
        20,
        approx_tol_3d,
        None,
    ))?;
    Ok(gap.map_or((0.0, 0.0), |g| (g.max_dist, g.max_dev)))
}

/// Enclose the gap on the emitted cubics. The normal and transverse
/// maxima alone need not occur at the same parameter.
/// Check the raw knots: grouping nearby knots could change the polynomial.
pub(in crate::intersect) fn trace_gap(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    domain: &Extent2d,
    uv: &Curve,
    tol: f64,
) -> Result<Option<f64>> {
    let crate::curve::curve::CurveKind::BSpline(spline) = uv.kind() else {
        return Ok(None);
    };
    let Some(net) = spline.gw_nurb() else {
        return Ok(None);
    };
    if net.degree() != 3
        || net.is_rational()
        || net.cpts().len() < 4
        || net.knots().first() != net.knots().get(3)
        || net.knots().last() != net.knots().get(net.cpts().len())
        || net.n() % 3 != 0
        || net.knots().len() != net.cpts().len() + 4
    {
        return Ok(None);
    }
    // Successive cubics share one control point. Each active interval
    // must have multiplicity at least three at both ends.
    let mut gap = 0f64;
    let spans = net.knots().windows(8).zip(net.cpts().windows(4)).step_by(3);
    for (knots, points) in spans {
        let ([_, a, b, lo, hi, c, d, _], [p, q, r, s]) = (knots, points) else {
            return Ok(None);
        };
        if a != lo || b != lo || c != hi || d != hi {
            return Ok(None);
        }
        let polygon = [p, q, r, s].map(|pt| Point2::new(pt.x, pt.y));
        let Some(bound) = contained_span_gap(k, surface, curve, domain, polygon, (*lo, *hi), tol)?
        else {
            return Ok(None);
        };
        gap = gap.max(bound);
    }
    Ok(Some(gap))
}

/// Prove a cubic span against the exact input curve, including the
/// ends. The control hull must lie in the domain for the gap enclosure to apply.
fn contained_span_gap(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    domain: &Extent2d,
    polygon: [Point2; 4],
    (from, to): (f64, f64),
    tol: f64,
) -> Result<Option<f64>> {
    if !polygon.iter().all(|&p| domain.contains_point(p, 0.0)) {
        return Ok(None);
    }
    Ok(gap_bound(k, surface, curve, domain, polygon, from, to, tol)?.upper())
}

/// Whether a straightened pole `polygon` for the span from `start` to `end` can be emitted
/// as it is: the straightening moves its pole end along the side in UV, so a moved end may
/// only be an end of the curve. A moved start must begin a new curve (`starts_curve`), and a
/// moved end must be the interval's end (`ends_interval`). Elsewhere the next or previous
/// span would meet it off that point and split the drop into pieces that don't span the
/// interval.
fn pole_polygon_fits(
    polygon: &[Point2; 4],
    start: &DropPt,
    end: &DropPt,
    starts_curve: bool,
    ends_interval: bool,
) -> bool {
    (polygon[0] == start.uv_pd[0] || starts_curve) && (polygon[3] == end.uv_pd[0] || ends_interval)
}

/// The proved gap of a straightened pole span whose last knot runs on from its own end to
/// `to`, the curve's end at `curve_end`: its end as emitted, `S(polygon[3])`, within `tol`
/// of `curve_end`, and its polygon re-proved over `(from, to)` (the proof compares the
/// surface image and the curve at the same parameter, so a longer range re-parameterizes
/// the span). `None` where either fails.
#[allow(clippy::too_many_arguments)] // the geometry, the polygon, the range and the end
fn pole_tail_gap(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    domain: &Extent2d,
    polygon: [Point2; 4],
    range: (f64, f64),
    curve_end: Point3,
    tol: f64,
) -> Result<Option<f64>> {
    if surface.evaluate_point(k, polygon[3])?.distance(curve_end) >= tol {
        return Ok(None);
    }
    contained_span_gap(k, surface, curve, domain, polygon, range, tol)
}

/// Not upstream: whether, on an analytic sphere, the surface image of the UV Hermite span
/// [`DropPt::test_span_accuracy`] builds from `start` to `end` is proved farther than
/// `approx_tol_3d` from the 3D Hermite span of the curve's drop at some parameter
/// ([`sphere_span::sphere_span_image`] refuses with [`sphere_span::Refusal::Off`]): the
/// Hermite runs between the surface points of the span's two UV ends with the derivatives
/// of the radial drop there (`curve`'s tangents projected into the surface's tangent planes
/// and scaled by `R / |C - c|`), so a curve that lies off the surface, within the drop's own
/// tests or by an offset, is compared with its drop, not with itself (at a span shrunk to a
/// point the two ends agree and nothing is proved off).
/// `false` on any other surface kind, and where the distance is not proved over the
/// tolerance (certified, or not decided).
///
/// The span test samples three interior points, clamped into the domain, and a span shorter
/// than 1/8000 of the interval passes whatever its samples say. Near a sphere's pole the UV
/// span turns through much of the domain within a short stretch of the curve: a circle 3e-5
/// from a unit sphere's pole had a first span 1/8192 of the circle long whose UV cubic reached
/// u = 1.42 of a `[0, 1]` domain and whose image missed the circle by 5e-4 against a 1e-5
/// tolerance; the trim curve made from it jumped across the seam and its face failed the
/// check. Such a span is subdivided, as the samples would have it subdivided had they seen
/// the miss.
///
/// # Errors
///
/// Those of the curve evaluations.
fn span_proved_off(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    start: &DropPt,
    end: &DropPt,
    approx_tol_3d: f64,
) -> Result<bool> {
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return Ok(false);
    };
    let centre = sphere.base().position().origin();
    let radius = sphere.radius();
    let delta_t = end.t - start.t;
    // the drop of the curve at `t`: the surface point at `uv` and the derivative of the
    // radial drop `c + R (C - c) / |C - c|`, the curve's tangent in the surface's tangent
    // plane there times `R / |C - c|`, scaled to the span (a curve off the sphere moves its
    // drop slower or faster than itself; unscaled, every span of an offset circle was
    // proved off down to the shortest)
    let at = |t: f64, uv: Point2| -> Result<Option<(Vec3, Vec3)>> {
        let pd = curve.evaluate(k, t, 1, true, true)?;
        let (Some(&c), Some(&d)) = (pd.first(), pd.get(1)) else {
            return Err(SolidError::intersect(
                OP,
                IntersectFailure::Defect {
                    why: "the curve's evaluation at a parameter of its own span, asked for the                           point and the first derivative, returned fewer than two vectors;                           the evaluator builds both for every parameter of the curve",
                },
            ));
        };
        let dist = (c - centre).length();
        if !(dist.is_finite() && dist > EFF_ZERO) {
            return Ok(None);
        }
        let p = surface.evaluate_point(k, uv)?;
        let n = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        Ok(Some((p, d.project_to_plane(n) * (radius / dist * delta_t))))
    };
    // a curve point at the centre has no drop: nothing is proved
    let (Some((p0, d0)), Some((p1, d1))) = (at(start.t, start.uv_pd[0])?, at(end.t, end.uv_pd[0])?)
    else {
        return Ok(false);
    };
    let lift = |p: Point2| Vec3::new(p.x, p.y, 0.0);
    let uv = [
        lift(start.uv_pd[0]),
        lift(start.uv_pd[1]) * delta_t,
        lift(end.uv_pd[0]),
        lift(end.uv_pd[1]) * delta_t,
    ];
    Ok(matches!(
        sphere_span::sphere_span_image_kept(k, surface, uv, [p0, d0, p1, d1], approx_tol_3d),
        sphere_span::SpanImage::NotCertified(sphere_span::Refusal::Off)
    ))
}

impl Surface {
    /// `SmSurface::DropCurve(context, uv_domain, curve, interval, approx_tol_3d,
    /// rdMaxDropToSurf, rdMaxApproxDev, rUVCurves, bKeepAllDropCurves,
    /// pOptDropCurveFail, bCreatingUVTrimCurve)`, the virtual call dispatched on this
    /// surface's kind: `SmPlane` overrides it ([`crate::surface::plane::Plane::drop_curve`],
    /// run with this surface's [`Surface::owner`]; it ignores `record`, passing `NULL` on
    /// to the general body), every other kind runs the base body
    /// ([`Surface::drop_curve_base`]; `creating_uv_trim_curve` is unused there, as
    /// upstream). The declaration's defaults are `keep_all_drop_curves = true`,
    /// `record = None` and `creating_uv_trim_curve = true`.
    ///
    /// The UV curves are returned as [`Curve`]s: a plane's drop can give an `SmLine`
    /// (upstream keeps the `SmLine` behind the `SmBSplineCurve*`), the base body's are
    /// B-splines.
    ///
    /// # Errors
    ///
    /// Those of [`crate::surface::plane::Plane::drop_curve`] and
    /// [`Surface::drop_curve_base`].
    pub fn drop_curve<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        record: Option<DropFailRecord<'_, O>>,
        creating_uv_trim_curve: bool,
    ) -> Result<PlaneDropCurve> {
        if let SurfaceKind::Plane(p) = self.kind() {
            return p.drop_curve_owned_by(
                k,
                uv_domain,
                curve,
                interval,
                approx_tol_3d,
                keep_all_drop_curves,
                creating_uv_trim_curve,
                self,
            );
        }
        let d = self.drop_curve_base::<O>(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            record,
        )?;
        Ok(PlaneDropCurve {
            max_drop_to_surf: d.max_drop_to_surf,
            max_approx_dev: d.max_approx_dev,
            uv_curves: d.uv_curves.into_iter().map(Curve::from).collect(),
        })
    }

    /// Drops `curve` over `interval` onto this surface within `uv_domain`
    /// (`SmSurface::DropCurve`, the base body): UV B-spline curves with about the
    /// curve's parameterisation, one per start point the curve start drops to (two for
    /// a curve along a seam), and the largest drop distance and normal-line deviation
    /// seen. Curves that wander off the surface give no curve; with
    /// `keep_all_drop_curves` false and more than one curve, only those within
    /// `approx_tol_3d` are kept. `record` receives the failure (or success) data.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a degenerate surface domain, a domain outside the natural domain
    /// or a start point that drops nowhere; those of the checked callees (see the
    /// module notes); [`SolidError::NotConverged`] past [`MAX_SPAN_DEPTH`];
    /// [`SolidError::Unported`] (the offset surface, a face-owned surface).
    pub fn drop_curve_base<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        record: Option<DropFailRecord<'_, O>>,
    ) -> Result<DropCurveOut> {
        self.drop_curve_base_in(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            record,
            None,
            None,
            TraceOptions::default(),
        )
    }

    /// [`Surface::drop_curve_base`] whose start point drop's trim test is `classify`.
    ///
    /// # Errors
    ///
    /// As [`Surface::drop_curve_base`], and those of `classify`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn drop_curve_base_face_tested<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        record: Option<DropFailRecord<'_, O>>,
        classify: FaceTest<'_>,
    ) -> Result<DropCurveOut> {
        self.drop_curve_base_in(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            record,
            Some(classify),
            None,
            TraceOptions::default(),
        )
    }

    /// [`Surface::drop_curve_base`] under the caller's face context: the start point
    /// drop's cache lookup (`smsurf_GetSurfaceCache` of a face-owned surface) is built
    /// by `context`, so the face's trim boundary test is available.
    ///
    /// # Errors
    ///
    /// As [`Surface::drop_curve_base`], and those of the context.
    #[allow(clippy::too_many_arguments)]
    pub fn drop_curve_base_with_context<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        record: Option<DropFailRecord<'_, O>>,
        context: DropSolveContext<'_, O>,
    ) -> Result<DropCurveOut> {
        self.drop_curve_base_in(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            record,
            None,
            Some(context),
            TraceOptions::default(),
        )
    }

    /// Trace a trim interval under the caller's face context. For an interior
    /// trace, continue across a closed seam, splitting the UV curve there.
    /// A boundary trace returns only curves that span its entire interval.
    /// # Errors
    ///
    /// As [`Surface::drop_curve`], and those of `context`.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::intersect) fn drop_trace_interval<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        context: Option<DropSolveContext<'_, O>>,
        options: TraceOptions,
    ) -> Result<PlaneDropCurve> {
        if let SurfaceKind::Plane(p) = self.kind() {
            return match context {
                Some(ctx) => p.drop_curve_owned_by_with_context(
                    k,
                    uv_domain,
                    curve,
                    interval,
                    approx_tol_3d,
                    keep_all_drop_curves,
                    !options.split_at_seams,
                    self,
                    Some(ctx),
                ),
                None => p.drop_curve_owned_by_face_tested(
                    k,
                    uv_domain,
                    curve,
                    interval,
                    approx_tol_3d,
                    keep_all_drop_curves,
                    !options.split_at_seams,
                    self,
                    None,
                ),
            };
        }
        let d = self.drop_curve_base_in::<O>(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            None,
            // The boundary trace without a face context has a face
            // test with no classifier. An interior drop leaves it off.
            (!options.split_at_seams && context.is_none()).then_some(None),
            context,
            options,
        )?;
        Ok(PlaneDropCurve {
            max_drop_to_surf: d.max_drop_to_surf,
            max_approx_dev: d.max_approx_dev,
            uv_curves: d.uv_curves.into_iter().map(Curve::from).collect(),
        })
    }

    /// [`Surface::drop_curve`] under the caller's face context (see
    /// [`Surface::drop_curve_base_with_context`]); the plane override runs with the
    /// same context for its general fallback.
    ///
    /// # Errors
    ///
    /// As [`Surface::drop_curve`], and those of the context.
    #[allow(clippy::too_many_arguments)]
    pub fn drop_curve_with_context<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        record: Option<DropFailRecord<'_, O>>,
        creating_uv_trim_curve: bool,
        context: DropSolveContext<'_, O>,
    ) -> Result<PlaneDropCurve> {
        if let SurfaceKind::Plane(p) = self.kind() {
            return p.drop_curve_owned_by_with_context(
                k,
                uv_domain,
                curve,
                interval,
                approx_tol_3d,
                keep_all_drop_curves,
                creating_uv_trim_curve,
                self,
                Some(context),
            );
        }
        let d = self.drop_curve_base_with_context::<O>(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            record,
            context,
        )?;
        Ok(PlaneDropCurve {
            max_drop_to_surf: d.max_drop_to_surf,
            max_approx_dev: d.max_approx_dev,
            uv_curves: d.uv_curves.into_iter().map(Curve::from).collect(),
        })
    }

    /// [`Surface::drop_curve`] of a face's surface by a caller that holds the face: the
    /// start point drop's trim boundary test (`pFace->PointClassify` in
    /// `GlobalPointSolve`'s fast drop) is `classify`, as in
    /// [`Surface::global_point_solve_face_tested`].
    ///
    /// # Errors
    ///
    /// As [`Surface::drop_curve`], and those of `classify`.
    #[allow(clippy::too_many_arguments)]
    pub fn drop_curve_face_tested<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        record: Option<DropFailRecord<'_, O>>,
        creating_uv_trim_curve: bool,
        classify: FaceTest<'_>,
    ) -> Result<PlaneDropCurve> {
        if let SurfaceKind::Plane(p) = self.kind() {
            return p.drop_curve_owned_by_face_tested(
                k,
                uv_domain,
                curve,
                interval,
                approx_tol_3d,
                keep_all_drop_curves,
                creating_uv_trim_curve,
                self,
                classify,
            );
        }
        let d = self.drop_curve_base_in::<O>(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            record,
            Some(classify),
            None,
            TraceOptions::default(),
        )?;
        Ok(PlaneDropCurve {
            max_drop_to_surf: d.max_drop_to_surf,
            max_approx_dev: d.max_approx_dev,
            uv_curves: d.uv_curves.into_iter().map(Curve::from).collect(),
        })
    }

    /// [`Surface::drop_curve_base`] whose start point drop's trim test is `face_test`
    /// (`None`: the surface's own, as [`Surface::global_point_solve`]).
    ///
    /// Not upstream (#29854): a point beside a pole keeps its place there
    /// ([`PoleReading::ByDistance`]). A curve passing a large sphere's pole that closely turns
    /// through up to half the period in the trim over a few times its distance from the pole,
    /// and a cubic trim's rounding there can bend more sharply on the surface than a trim may.
    /// Where such a trim fails the trim checks on this surface, the drop is the one with the
    /// trim's end put at the pole's tangent longitude ([`PoleReading::ByDerivatives`], as
    /// upstream), unless a trim of that one fails them as well. That drop may hold no trim (they
    /// are out of tolerance) or fail: the callers then try the curve reversed, or a wider
    /// tolerance.
    #[allow(clippy::too_many_arguments)]
    fn drop_curve_base_in<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        mut record: Option<DropFailRecord<'_, O>>,
        mut face_test: Option<FaceTest<'_>>,
        mut context: Option<DropSolveContext<'_, O>>,
        options: TraceOptions,
    ) -> Result<DropCurveOut> {
        let reading = k.contact_readings().poles().reading();
        let (out, beside_pole) = self.drop_curve_traced(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            record.as_mut().map(|r| DropFailRecord {
                fail: &mut *r.fail,
                surface: r.surface,
                curve: r.curve,
            }),
            face_test
                .as_mut()
                .map(|test| test.as_mut().map(|f| &mut **f as _)),
            context.as_mut().map(|c| DropSolveContext {
                solver: &mut *c.solver,
                handle: c.handle,
            }),
            options,
            reading,
        )?;
        if beside_pole {
            k.contact_readings().poles().note_beside();
        }
        if !beside_pole || trims_pass(k, self, &out.uv_curves)? {
            return Ok(out);
        }
        // its own record: the caller's keeps the drop that is returned
        let mut fail = DropCurveFail::default();
        let (surface, curve_handle) = record
            .as_ref()
            .map_or((None, None), |r| (r.surface, r.curve));
        let at_pole = self.drop_curve_traced(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            Some(DropFailRecord {
                fail: &mut fail,
                surface,
                curve: curve_handle,
            }),
            face_test,
            context,
            options,
            PoleReading::ByDerivatives,
        );
        if let Ok((at_pole, _)) = &at_pole {
            if !trims_pass(k, self, &at_pole.uv_curves)? {
                return Ok(out);
            }
        }
        if let Some(r) = record {
            // the B-rep is the caller's
            fail.brep = r.fail.brep;
            *r.fail = fail;
        }
        Ok(at_pole?.0)
    }

    /// [`Surface::drop_curve_base_in`] with the points near a pole read by `reading`: the trace
    /// as before the proof of its fix-ups, or the proved one where that one has a kink or a cusp,
    /// with what [`Surface::drop_curve_base_read`] says of the one returned.
    #[allow(clippy::too_many_arguments)]
    fn drop_curve_traced<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        mut record: Option<DropFailRecord<'_, O>>,
        mut face_test: Option<FaceTest<'_>>,
        mut context: Option<DropSolveContext<'_, O>>,
        options: TraceOptions,
        reading: PoleReading,
    ) -> Result<(DropCurveOut, bool)> {
        let as_before = self.drop_curve_base_read(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            record.as_mut().map(DropFailRecord::reborrow),
            face_test.as_mut().map(|test| {
                test.as_mut()
                    .map(|f| &mut **f as &mut dyn FnMut(&Kernel, Point2, f64) -> Result<bool>)
            }),
            context.as_mut().map(DropSolveContext::reborrow),
            TraceOptions {
                before: true,
                ..options
            },
            reading,
        );
        // Not upstream: the trace with the fix-ups from before their proof stands wherever it
        // leaves no kink and no cusp, which the check of a trim refuses. Where it does, or runs
        // out of work, the curve is traced with the proved fix-ups, and that trace is taken if it
        // has neither. Where it is refused, the refusal stands and the caller goes on to its other
        // ways to a trim: a smooth trace put in there left the walls of turned tools in pieces.
        let bends = |d: &DropCurveOut| {
            d.uv_curves.iter().fold((0, 0), |(kinks, bends), c| {
                let (k, b) = super::boundary_moves::before::bad_bends(c, uv_domain);
                (kinks + k, bends + b)
            })
        };
        let stands = match &as_before {
            Ok((d, _)) => bends(d) == (0, 0),
            Err(e) => !e.is_drop_work_limit(),
        };
        if stands {
            return as_before;
        }
        let first_record = record.as_mut().map(|r| core::mem::take(&mut *r.fail));
        let proved = self.drop_curve_base_read(
            k,
            uv_domain,
            curve,
            interval,
            approx_tol_3d,
            keep_all_drop_curves,
            record.as_mut().map(DropFailRecord::reborrow),
            face_test,
            context,
            options,
            reading,
        );
        let better = match (&as_before, &proved) {
            (_, Err(e)) => e.is_cancelled(),
            (Err(e), Ok((d, _))) => e.is_drop_work_limit() && bends(d) == (0, 0),
            (Ok((a, _)), Ok((b, _))) => {
                a.uv_curves.len() == b.uv_curves.len() && bends(b) == (0, 0)
            }
        };
        if better {
            return proved;
        }
        if let (Some(r), Some(fail)) = (record, first_record) {
            *r.fail = fail;
        }
        as_before
    }

    /// [`Surface::drop_curve_base_in`] with the points near a pole read by `reading`, and
    /// whether one the singularity test reads as singular was taken as off the pole.
    #[allow(clippy::too_many_arguments)]
    fn drop_curve_base_read<O: SolutionObject>(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        keep_all_drop_curves: bool,
        mut record: Option<DropFailRecord<'_, O>>,
        face_test: Option<FaceTest<'_>>,
        context: Option<DropSolveContext<'_, O>>,
        options: TraceOptions,
        reading: PoleReading,
    ) -> Result<(DropCurveOut, bool)> {
        let TraceOptions {
            split_at_seams,
            combined_error,
            before,
        } = options;
        // `SmApproxTol3d sApproxTol3d`: the constructor maps SM_USE_DEFAULT to zone/2
        // and stores fabs (SmTol.cpp:109, SmTol.h:167-168), so upstream runs with |tol|.
        let approx_tol_3d = approx_tol3d(k, approx_tol_3d);

        // init output
        let mut out = DropCurveOut {
            max_drop_to_surf: 0.0,
            max_approx_dev: 0.0,
            uv_curves: Vec::new(),
        };
        if let Some(r) = record.as_mut() {
            r.fail.un_init();
        }

        // locals
        let s_interval = *interval;
        let curve_scaled_zero = scaled_zero_of_curve(k, curve)?;
        let degen_curve = curve.is_degenerate(k, curve_scaled_zero, Some(interval))?;
        let mut start = DropPt::new(s_interval.min(), Some(degen_curve));
        let mut end = DropPt::new(s_interval.max(), Some(degen_curve));
        let mut max_drop_to_surf = 0.0;
        let mut max_approx_dev = 0.0;

        // watch out for degenerate UVDomains
        let s_uv_domain = if uv_domain.x_length() >= EFF_ZERO && uv_domain.y_length() >= EFF_ZERO {
            *uv_domain
        } else {
            self.natural_uv_domain_with_nurb(k)?
        };
        let degen_surf_u = s_uv_domain.x_length() < EFF_ZERO;
        // Not upstream (WR-100): upstream tests `XLength` again here.
        let degen_surf_v = s_uv_domain.y_length() < EFF_ZERO;
        let contained =
            s_uv_domain.is_contained_by(&self.natural_uv_domain_with_nurb(k)?, EFF_ZERO);

        let mut fs: FailState<'_, O> = FailState {
            uv_domain: *uv_domain,
            interval: *interval,
            approx_tol_3d,
            keep_all: sm_bool(keep_all_drop_curves),
            degen_curve: sm_bool(degen_curve),
            degen_surf_u: sm_bool(degen_surf_u),
            degen_surf_v: sm_bool(degen_surf_v),
            contained: sm_bool(contained),
            closed_u: UNSURE,
            closed_v: UNSURE,
            closure: SurfParamType::Unknown,
            pole_points: None,
            pole_normals: None,
            singularities: 0,
            approx_singularities: 0,
            surface: record.as_ref().and_then(|r| r.surface),
            curve: record.as_ref().and_then(|r| r.curve),
        };
        let early = FailOut {
            rd_max_drop: 0.0,
            rd_max_dev: 0.0,
            max_drop: 0.0,
            solutions: None,
            ctrl_poly: None,
            knots: None,
            uv_curves: None,
        };

        // no work - degen surf domain
        if degen_surf_u || degen_surf_v {
            fs.set(
                &mut record,
                1,
                DropOutcome::Stopped(DropStop::DegenerateSurface),
                CreateUvTrimCurvePathType::DegenSurfaceFail,
                &early,
            );
            return Err(SolidError::intersect(
                OP,
                IntersectFailure::DegenerateDomain,
            ));
        }

        // check state - given UVDomain must fit within the Surface's Natural UVDomain
        if !contained {
            fs.set(
                &mut record,
                1,
                DropOutcome::Stopped(DropStop::OutsideDomain),
                CreateUvTrimCurvePathType::DropDomainUncontainedFail,
                &early,
            );
            // the caller's domain (rule 9)
            return Err(SolidError::intersect(
                OP,
                IntersectFailure::DomainOutsideSurface,
            ));
        }

        // UV Tolerances - proportional to surface 3d/UV mapping size
        let srf_nat_domain = self.natural_uv_domain_with_nurb(k)?;
        let (uv_tol_x, uv_tol_y) = seam_uv_tols(k, self, &srf_nat_domain, approx_tol_3d)?;

        // temporarily enable slight out-of-bounds convergence (on an evaluation copy)
        let oob = with_out_of_bounds_enabled(self)?;
        let this = oob.as_ref().unwrap_or(self);
        // not upstream: a B-spline surface's net bounds the boundary fix-up's moves
        // (`boundary_moves`); its budget is set before each use
        let mut move_bound = MoveBound::of(k, this, approx_tol_3d);
        // A net cannot bound a move on a surface evaluated from its definition.
        // Keep its traced Hermite jets instead of flattening a merely nearby,
        // oblique boundary crossing into a tiny-radius UV bend (#17016).
        let preserve_uv = this.procedural_definition().is_some()
            || matches!(this.kind(), SurfaceKind::OffsetSurface(o)
                if o.base_surface().procedural_definition().is_some());

        // surface singularities and their pole points
        let sings = this.get_singularities(k, true, true)?;
        let singularities = sings.singular;
        let pole_points: [Point3; 4] = sings.pole_points.unwrap_or([Point3::UNDEF; 4]);
        let pole_normals: [Vec3; 4] = sings.pole_normals.unwrap_or([Vec3::UNDEF; 4]);

        // to reduce tolerances - define an offset surface
        let mut offset = DropOffset::new(1.0, singularities);
        offset.set_pole_reading(reading);
        // not upstream: the surface's C0 knot lines, which the spans below end on
        offset.set_knot_lines(KnotLines::of(this, &s_uv_domain)?);

        // Characterize Surface seams and singularities
        let mut singular_direction = SurfParamType::Neither;
        let closed_u = ignored(this.is_closed(
            k,
            &srf_nat_domain,
            SurfParamType::U,
            Some(approx_tol_3d),
            false,
        ))?
        .is_some_and(|r| r.0);
        let closed_v = ignored(this.is_closed(
            k,
            &srf_nat_domain,
            SurfParamType::V,
            Some(approx_tol_3d),
            false,
        ))?
        .is_some_and(|r| r.0);
        let srf_closure = if closed_u && closed_v {
            SurfParamType::Both
        } else if closed_u {
            SurfParamType::U
        } else if closed_v {
            SurfParamType::V
        } else {
            SurfParamType::Neither
        };
        // Only wrap across seams where the surface itself is geometrically closed
        // (`opt_tol = None`, within `scaled_zero`), not merely within a coarse caller
        // `approx_tol_3d` (e.g. `SmApiDropCurveToSrf`'s `10.0`, which can exceed the whole
        // extent of a small open patch).
        let seam_closed_u = split_at_seams
            && closed_u
            && ignored(this.is_closed(k, &srf_nat_domain, SurfParamType::U, None, false))?
                .is_some_and(|r| r.0);
        let seam_closed_v = split_at_seams
            && closed_v
            && ignored(this.is_closed(k, &srf_nat_domain, SurfParamType::V, None, false))?
                .is_some_and(|r| r.0);
        let seam_wrap = SeamWrap::new(seam_closed_u, seam_closed_v, &s_uv_domain, &srf_nat_domain);
        fs.closed_u = sm_bool(closed_u);
        fs.closed_v = sm_bool(closed_v);
        fs.closure = srf_closure;
        fs.pole_points = Some(&pole_points);
        fs.pole_normals = Some(&pole_normals);
        fs.singularities = u64::from(singularities);
        fs.approx_singularities = u64::from(sings.approx_singular);

        // WR-680: a curve lying on a cylinder (a plane section) gets its exact rational
        // UV curve in its own parameter instead of the traced fit; one that does not
        // check out is traced below as upstream.
        if let Some(uv_curve) =
            super::cylinder_section::exact_uv_curve(k, this, &s_uv_domain, curve, &s_interval)?
        {
            let (drop_to_surf, approx_dev) =
                uv_curve_gap(k, this, &uv_curve, curve, approx_tol_3d)?;
            out.max_drop_to_surf = drop_to_surf;
            out.max_approx_dev = approx_dev;
            out.uv_curves.push(uv_curve);
            let path = path_of(record.as_ref());
            fs.set(
                &mut record,
                4,
                DropOutcome::Dropped,
                path,
                &FailOut {
                    rd_max_drop: out.max_drop_to_surf,
                    rd_max_dev: out.max_approx_dev,
                    max_drop: out.max_drop_to_surf,
                    solutions: None,
                    ctrl_poly: None,
                    knots: None,
                    uv_curves: Some(&out.uv_curves),
                },
            );
            default_path(&mut record, CreateUvTrimCurvePathType::DropCurveOkay);
            return Ok((out, offset.passed_beside_pole()));
        }

        // set sStart's Curve Start Point, 1stDeriv, and 2nd Deriv
        let pd = curve.evaluate(k, start.t, 2, true, true)?;
        for (dst, src) in start.crv_pd.iter_mut().zip(pd.iter()) {
            *dst = *src;
        }

        // Drop curve StartPoint to surface (SM_SO_MINIMIZE, all solutions; the cache's
        // point testing is off for the whole call, `sChange1`, SmSurfaceDropLib.cpp:4315:
        // the face's cache comes from the context, its trims are not tested)
        let mut solutions: SolutionArray<O> = if let Some(ctx) = context {
            let mut solutions = SolutionArray::new();
            this.global_point_solve_into_with_context_point_test_off(
                k,
                ctx.handle,
                None,
                ctx.solver,
                &s_uv_domain,
                SolverOperation::Minimize,
                start.crv_pd[0],
                max2(approx_tol_3d / 100.0, EFF_ZERO),
                None,
                SolutionRequested::All,
                &mut solutions,
            )?;
            solutions
        } else if let Some(classify) = face_test {
            this.global_point_solve_face_tested(
                k,
                fs.surface,
                &s_uv_domain,
                SolverOperation::Minimize,
                start.crv_pd[0],
                max2(approx_tol_3d / 100.0, EFF_ZERO),
                None,
                SolutionRequested::All,
                classify,
            )?
        } else {
            // the cache's point testing is off for the whole call (`sChange1`,
            // SmSurfaceDropLib.cpp:4315): GlobalPointSolve keeps every solution
            this.global_point_solve_point_test_off(
                k,
                fs.surface, // `this`'s handle when the caller gave a record (minimize ignores it)
                &s_uv_domain,
                SolverOperation::Minimize,
                start.crv_pd[0],
                max2(approx_tol_3d / 100.0, EFF_ZERO),
                None,
                SolutionRequested::All,
            )?
        };

        // there should always be at least one solution (none found: rule 7)
        if solutions.is_empty() {
            return Err(SolidError::intersect(OP, IntersectFailure::NoFoot));
        }

        // Classify the 1st start DropSolution point (status ignored upstream)
        start.uv_pd[0] = start_uv(&solutions, 0)?;
        ignore_status(start.set_properties(
            k,
            this,
            &mut offset,
            singularities,
            approx_tol_3d,
            &s_uv_domain,
            true,
        ))?;

        // the first drop point is not over the surface
        if start.good_drop == Some(false) {
            fs.set(
                &mut record,
                2,
                DropOutcome::Stopped(DropStop::OutsideDomain),
                CreateUvTrimCurvePathType::FirstDropUncontainedFail,
                &early,
            );
            return Ok((out, offset.passed_beside_pole()));
        }

        // remove duplicate solutions
        remove_duplicate_drop_point_solutions(&mut solutions, uv_tol_x, uv_tol_y);

        // load 1st solution into sStart
        start.uv_pd[0] = start_uv(&solutions, 0)?;

        // Characterize DropPoint loc: bOnPole (not upstream, #32208: only a start within
        // the larger of the drop's and the zone tolerance of a pole, `start_at_a_pole`; a
        // drop tighter than the zone tolerance still takes a start the zone tolerance
        // from an apex vertex for the apex)
        let on_pole = singularities != SS_NONE && {
            let s = this.is_singularity_with_poles(
                k,
                start.uv_pd[0],
                u64::from(singularities),
                Some(&pole_points),
                approx_tol_3d,
                false,
            )?;
            singular_direction = s.direction;
            s.singular
                && (s.direction == SurfParamType::Neither
                    || start_at_a_pole(
                        k,
                        this,
                        start.uv_pd[0],
                        singularities,
                        &pole_points,
                        max2(approx_tol_3d, ZONE_TOL_3D),
                    )?)
        };

        // For DropToPolePts, finish setting sSolutions[ii].m_vStart UV values
        if on_pole {
            if degen_curve {
                // Drop DegenCurve to Pole: the UV line along the singular boundary
                let uv_min = srf_nat_domain.min();
                let uv_mid = srf_nat_domain.mid();
                let uv_max = srf_nat_domain.max();
                let (uv_start, uv_end) = if singular_direction == SurfParamType::U
                    || singular_direction == SurfParamType::Both
                {
                    if start.uv_pd[0].y < uv_mid.y {
                        (
                            Point3::new(uv_min.x, uv_min.y, 0.0),
                            Point3::new(uv_max.x, uv_min.y, 0.0),
                        )
                    } else {
                        (
                            Point3::new(uv_max.x, uv_max.y, 0.0),
                            Point3::new(uv_min.x, uv_max.y, 0.0),
                        )
                    }
                } else if start.uv_pd[0].x > uv_mid.x {
                    (
                        Point3::new(uv_max.x, uv_min.y, 0.0),
                        Point3::new(uv_max.x, uv_max.y, 0.0),
                    )
                } else {
                    (
                        Point3::new(uv_min.x, uv_max.y, 0.0),
                        Point3::new(uv_min.x, uv_min.y, 0.0),
                    )
                };

                // (upstream ignores this status and dereferences the curve)
                let mut uv_trim_curve = BSplineCurve::create_line_segment(2, uv_start, uv_end)?;
                ignore_status(uv_trim_curve.edit_parameterization(interval))?;

                // set output (no record: upstream returns before the success record)
                out.uv_curves.push(uv_trim_curve);
                out.max_drop_to_surf = start.drop_to_surf;
                out.max_approx_dev = start.approx_dev;
                return Ok((out, offset.passed_beside_pole()));
            }

            // Drop NonDegen Curve to Pole
            for ii in 0..solutions.len() {
                start.uv_pd[0] = start_uv(&solutions, ii)?;

                // find degenParam value at a singularity that matches the dropCurve UV
                // direction
                let found = match this.find_degen_param_for_direction(
                    k,
                    start.uv_pd[0],
                    start.crv_pd[1],
                    true,
                    singular_direction,
                    0.0001,
                ) {
                    Ok(d) => {
                        start.uv_pd[0] = d.uv;
                        d.converged
                    }
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => false,
                };

                if found {
                    if singular_direction == SurfParamType::U {
                        set_start_param(&mut solutions, ii, 0, start.uv_pd[0].x)?;
                    }
                    if singular_direction == SurfParamType::V {
                        set_start_param(&mut solutions, ii, 1, start.uv_pd[0].y)?;
                    }
                } else {
                    fs.set(
                        &mut record,
                        4,
                        DropOutcome::Stopped(DropStop::NoDegenerateParameter),
                        CreateUvTrimCurvePathType::BadFindDegenParamWarning,
                        &FailOut {
                            solutions: Some(&solutions),
                            uv_curves: Some(&out.uv_curves),
                            ..early
                        },
                    );
                }
            }

            // remove duplicate solutions
            remove_duplicate_drop_point_solutions(&mut solutions, uv_tol_x, uv_tol_y);

            // load 1st solution into sStart
            start.uv_pd[0] = start_uv(&solutions, 0)?;
        }

        // Characterize DropPoint loc: eOnSeam
        let (mut u_type, mut v_type) =
            srf_nat_domain.classify_point(start.uv_pd[0], uv_tol_x, Some(uv_tol_y));
        let on_end = |t: ExtentPointType| t == ExtentPointType::Start || t == ExtentPointType::End;
        let on_seam = if on_end(u_type) && closed_u && on_end(v_type) && closed_v {
            SurfParamType::Both
        } else if on_end(u_type) && closed_u {
            SurfParamType::U
        } else if on_end(v_type) && closed_v {
            SurfParamType::V
        } else {
            SurfParamType::Neither
        };

        // For DropToSeamPts, copy the solution across the seam when the curve runs
        // along it
        if on_seam != SurfParamType::Neither {
            let n_orig_sols = solutions.len();
            for ii in 0..n_orig_sols {
                start.uv_pd[0] = start_uv(&solutions, ii)?;
                (u_type, v_type) =
                    s_uv_domain.classify_point(start.uv_pd[0], uv_tol_x, Some(uv_tol_y));
                let mut poc_u = if on_seam == SurfParamType::U || on_seam == SurfParamType::Both {
                    start.is_moving_along_boundary(
                        k,
                        this,
                        &srf_nat_domain,
                        uv_tol_x,
                        uv_tol_y,
                        5.0,
                        SurfParamType::U,
                    )?
                } else {
                    PointContainment::Unknown
                };
                let mut poc_v = if on_seam == SurfParamType::V || on_seam == SurfParamType::Both {
                    start.is_moving_along_boundary(
                        k,
                        this,
                        &srf_nat_domain,
                        uv_tol_x,
                        uv_tol_y,
                        5.0,
                        SurfParamType::V,
                    )?
                } else {
                    PointContainment::Unknown
                };

                // leaving across the seam: start on the other side
                if poc_u == PointContainment::Outside {
                    let u = if u_type == ExtentPointType::Start {
                        srf_nat_domain.max().x
                    } else {
                        srf_nat_domain.min().x
                    };
                    set_start_param(&mut solutions, ii, 0, u)?;
                }
                if poc_v == PointContainment::Outside {
                    let v = if v_type == ExtentPointType::Start {
                        srf_nat_domain.max().y
                    } else {
                        srf_nat_domain.min().y
                    };
                    set_start_param(&mut solutions, ii, 1, v)?;
                }

                // unclassified: treat as moving along the seam
                if poc_u == PointContainment::Unknown
                    && (on_seam == SurfParamType::U || on_seam == SurfParamType::Both)
                {
                    poc_u = PointContainment::OnBoundary;
                }
                if poc_v == PointContainment::Unknown
                    && (on_seam == SurfParamType::V || on_seam == SurfParamType::Both)
                {
                    poc_v = PointContainment::OnBoundary;
                }

                // moving along the seam: one start on each side
                if poc_u == PointContainment::OnBoundary {
                    let jj = add_copy(&mut solutions, ii)?;
                    set_start_param(&mut solutions, ii, 0, srf_nat_domain.min().x)?;
                    set_start_param(&mut solutions, jj, 0, srf_nat_domain.max().x)?;
                }
                if poc_v == PointContainment::OnBoundary {
                    let jj = add_copy(&mut solutions, ii)?;
                    set_start_param(&mut solutions, ii, 1, srf_nat_domain.min().y)?;
                    set_start_param(&mut solutions, jj, 1, srf_nat_domain.max().y)?;
                }
            }

            // remove duplicate solutions
            remove_duplicate_drop_point_solutions(&mut solutions, uv_tol_x, uv_tol_y);
            start.uv_pd[0] = start_uv(&solutions, 0)?;
        }

        // Not upstream (#26782): a start on an end of a direction the surface is not closed
        // in, where the opposite end meets it in 3D (a round whose radius law has its corner
        // on the seam of the rim it follows: its ends meet along the rim, not across the
        // round), is on both ends, and the solve hands back either. The trace runs into the
        // domain from one of them only: where the curve leaves the domain across this end,
        // it starts on the opposite one, as a start on a closed seam does above. The other
        // way the trace's first span ran from one end to the other, a polygon the boundary
        // fix-up refuses, and the drop at a larger tolerance kept a trim that jumps across
        // the domain.
        if on_seam == SurfParamType::Neither {
            for ii in 0..solutions.len() {
                start.uv_pd[0] = start_uv(&solutions, ii)?;
                if let Some((axis, other)) = meeting_end_entered(
                    k,
                    this,
                    &start,
                    &srf_nat_domain,
                    &s_uv_domain,
                    (closed_u, closed_v),
                    (uv_tol_x, uv_tol_y),
                    max2(approx_tol_3d / 100.0, EFF_ZERO),
                )? {
                    set_start_param(&mut solutions, ii, axis, other)?;
                }
            }
            // a start moved onto another start (both ends of a surface closed over part of
            // the drop domain were solutions) would trace the same UV curve twice
            remove_duplicate_drop_point_solutions(&mut solutions, uv_tol_x, uv_tol_y);
            start.uv_pd[0] = start_uv(&solutions, 0)?;
        }

        // Trace a UVTrimCurve for every start drop point
        let num_drop_points = solutions.len();
        let mut curve_cache = None;
        for ii in 0..num_drop_points {
            // a trace from this start point that is abandoned must not leave its drop
            // distances or partial seam pieces in the reported outputs
            let max_drop_to_surf_before_trace = max_drop_to_surf;
            let max_approx_dev_before_trace = max_approx_dev;
            let uv_curves_before_trace = out.uv_curves.len();

            // set Start
            start.t = s_interval.min();
            start.uv_pd[0] = start_uv(&solutions, ii)?;

            // skip start points outside the drop domain
            let uv_tol = EFF_ZERO_PARAM
                * (1.0
                    + min2(
                        s_uv_domain.u_interval().length(),
                        s_uv_domain.v_interval().length(),
                    ));
            if !s_uv_domain.contains_point(start.uv_pd[0], uv_tol) {
                continue;
            }

            // try the iso curve shortcut. Not upstream: a curve it cannot judge is no iso curve
            // (one that starts along the surface's normal has no direction in the surface to
            // compare, "zero-length vector"), and the trace below drops it like any other.
            let iso = match this.drop_iso_curve(
                k,
                &s_uv_domain,
                curve,
                &s_interval,
                start.uv_pd[0],
                approx_tol_3d,
            ) {
                Ok(iso) => iso,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => IsoDrop::none(),
            };
            if iso.fits(combined_error, approx_tol_3d) {
                if let Some(c) = iso.iso_uv_curve {
                    out.uv_curves.push(c);
                }
                max_drop_to_surf = iso.max_drop_to_surf.max(max_drop_to_surf);
                max_approx_dev = iso.max_approx_dev.max(max_approx_dev);
                continue;
            }

            // This start may reuse storage from an abandoned trace. A rejected
            // shortcut contributes neither its residuals nor earlier ones.
            start.drop_to_surf = 0.;
            start.approx_dev = 0.;
            // the UV curve being built
            let mut ctrl_poly: Vec<Point3> = Vec::new();
            let mut knots: Vec<f64> = Vec::new();
            // Borrow the buffers after each trace step, while a refused
            // polygon and its knots are still available to the caller.
            macro_rules! trace_out {
                () => {
                    FailOut {
                        rd_max_drop: out.max_drop_to_surf,
                        rd_max_dev: out.max_approx_dev,
                        max_drop: max_drop_to_surf,
                        solutions: Some(&solutions),
                        ctrl_poly: Some(&ctrl_poly),
                        knots: Some(&knots),
                        uv_curves: Some(&out.uv_curves),
                    }
                };
            }
            // (not upstream: a first span left out as a clamped sliver, which the next
            // span added stretches back over or, where the stretched span is not proved
            // within the tolerance, adds back first; and the last span added, which a last span left out
            // stretches; see `clamped_sliver`)
            let mut lead: Option<(DropPt, DropPt)> = None;
            let mut last_span: Option<Span> = None;
            // not upstream: the last curve cache span the walk ran through to fold a curve
            // knot beside a knot line of the surface (`knot_beside_line`)
            let mut folded_through: Option<usize> = None;
            let mut have_start_uv_tan = false;
            let mut fix_bc_change = false;
            // A held first span belongs to the trace even when the next
            // step stops at a seam or an error. Borrow the current buffers
            // only for the restore, then report any refused polygon intact.
            macro_rules! restore_lead {
                ($from:expr, $to:expr) => {
                    let lead_policy = boundary_policy(k, before, move_bound.as_ref());
                    fs.trace_status(
                        add_to_curve_with_policy(
                            k,
                            this,
                            &s_uv_domain,
                            &$from,
                            &$to,
                            &mut ctrl_poly,
                            &mut knots,
                            approx_tol_3d,
                            uv_tol_x,
                            uv_tol_y,
                            &mut out.uv_curves,
                            &mut fix_bc_change,
                            lead_policy,
                        ),
                        &mut record,
                        &trace_out!(),
                        false,
                    )?;
                };
            }
            let seam_t_zero =
                EFF_ZERO_PARAM * (1.0 + s_interval.min().abs() + s_interval.max().abs());

            // the curve cache (made once; the build's error stays the cause, rule 6)
            let cache = match &mut curve_cache {
                Some(c) => &*c,
                slot => &*slot.insert(match make_curve_cache::<()>(k, curve, None) {
                    Ok(c) => c,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(e) => {
                        return Err(Failure::new(OP, IntersectFailure::CurveCacheNotBuilt)
                            .caused_by(e)
                            .into_error())
                    }
                }),
            };
            let span_count = cache.span_count();
            // spans added shorter than the floor of the accuracy test (`MAX_SHORT_SPANS`)
            let mut short_spans = 0usize;

            // drop every curve cache span
            for jj in 0..span_count {
                // (not upstream: a span the walk already ran through, folding the knot
                // before it)
                if folded_through.is_some_and(|f| jj <= f) {
                    continue;
                }
                let cached_span = *cache.span(jj)?.interval();
                let mut ivl = cached_span;

                // skip spans before the start
                if ivl.max() <= start.t {
                    continue;
                }

                // start the span at the start (bNULLIvl stays FALSE: `&=`)
                let null_ivl = false;
                if ivl.min() > start.t {
                    ignore_status(ivl.set_min_max(start.t, ivl.max()))?;
                }

                // skip spans outside the interval
                if null_ivl || s_interval.are_disjoint(&ivl, 0.0) {
                    continue;
                }

                // trim spans to the interval
                if !ivl.is_contained_by(&s_interval, EFF_ZERO) {
                    let Ok(tmp_ivl) = ivl.intersect(&s_interval) else {
                        continue;
                    };

                    // skip tiny pieces
                    if curve.approximate_length(k, &tmp_ivl, 5, false)?.0 < approx_tol_3d {
                        continue;
                    }
                    ivl = tmp_ivl;
                }

                // span ends
                start.t = ivl.min();
                let mut span_max_t = ivl.max();
                let mut last_jj = jj;
                let mut abort_trace = false;
                let mut seam_crossings = 0usize;

                while start.t < span_max_t - EFF_ZERO {
                    end.t = span_max_t;

                    // span start curve point and derivatives
                    let pd = curve.evaluate(k, start.t, 2, true, true)?;
                    for (dst, src) in start.crv_pd.iter_mut().zip(pd.iter()) {
                        *dst = *src;
                    }

                    // drop the span start (status ignored upstream)
                    if !have_start_uv_tan {
                        ignore_status(start.set_properties(
                            k,
                            this,
                            &mut offset,
                            singularities,
                            approx_tol_3d,
                            &s_uv_domain,
                            true,
                        ))?;
                        if start.drop_to_surf.abs() > max_drop_to_surf {
                            max_drop_to_surf = start.drop_to_surf.abs();
                        }
                        if start.approx_dev > max_approx_dev {
                            max_approx_dev = start.approx_dev;
                        }
                    }
                    if have_start_uv_tan {
                        // not upstream: the start kept the UV tangent the span before arrived
                        // with, made from the curve's derivative behind this knot. Where the
                        // curve's first derivative jumps here, the span from here runs with
                        // the derivative ahead: a copy of the start is dropped again with it,
                        // and its UV tangent taken. Only the tangent: the rest of the start
                        // (its point, its boundary state) is the walk's. A copy that does not
                        // drop has no tangent to give, and the start keeps the one it has. So
                        // does a start on a side of the domain: there the fix-up of the flushed
                        // polygon moves the control points beside the knot onto the side, so
                        // the tangent is not the one the trim keeps, and a long span that the
                        // right tangent lets pass would be moved by it, past the tolerance
                        let behind = curve.evaluate(k, start.t, 1, false, true)?;
                        if let (Some(&behind), Some(&ahead)) = (behind.get(1), pd.get(1)) {
                            if derivative_jumps(behind, ahead) {
                                let mut again = start;
                                match again.set_properties(
                                    k,
                                    this,
                                    &mut offset,
                                    singularities,
                                    approx_tol_3d,
                                    &s_uv_domain,
                                    false,
                                ) {
                                    Ok(_) if again.on_boundary == Some(true) => {}
                                    Ok(_) => start.uv_pd[1] = again.uv_pd[1],
                                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                                    Err(_) => {}
                                }
                            }
                        }
                    }

                    // drop the span end
                    let raw_status = match start.get_next_point(
                        k,
                        this,
                        &mut offset,
                        singularities,
                        Some(&pole_points),
                        &s_uv_domain,
                        srf_closure,
                        curve,
                        approx_tol_3d,
                        end.t,
                        &mut end,
                    ) {
                        Ok(c) => c,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(e) => status_of(&e),
                    };

                    // not upstream: a curve knot whose drop point lies beside a C0 knot line
                    // of the surface (`knot_beside_line`; T-5017's edge curve has knots 1e-8..2e-6
                    // in v off the lines of the face it was made on) would leave a sliver span
                    // between the knot and the line. Where the curve is smooth at the knot the
                    // walk runs on to the next knot: the span then ends where the curve crosses
                    // the line (`knot_line_crossing`, with the arriving side's UV tangent) and
                    // the next span leaves it with the other side's, so the sliver folds into it.
                    // Only on a strongly uneven surface (`uneven_widening`, as the boundary
                    // fix-ups' cusp guard; T-5017's faces are 24 times faster in u than in v),
                    // not across a seam, at a boundary or at the end of the trace; a knot whose
                    // next one does not drop stays.
                    let mut raw_status = raw_status;
                    let uneven = uneven_widening(uv_tol_x, uv_tol_y)
                        .or_else(|| uneven_widening(uv_tol_y, uv_tol_x))
                        .is_some();
                    // Two knots of the curve all but on one another leave a sliver between
                    // themselves, on any surface (`knots_leave_a_sliver`): the walk runs on
                    // past the second the same way. Not at the start of the trace, whose
                    // slivers `clamped_sliver` leaves out.
                    let inside = !knots.is_empty();
                    if (uneven || inside) && !seam_wrap.any() {
                        let reach = [KNOT_FOLD_SHARE * uv_tol_x, KNOT_FOLD_SHARE * uv_tol_y];
                        while raw_status == PointOutcome::Success
                            && last_jj + 1 < span_count
                            && span_max_t < s_interval.max()
                            && end.on_boundary != Some(true)
                            && ((uneven
                                && knot_beside_line(offset.knot_lines(), &start, &end, reach))
                                || (inside && knots_leave_a_sliver(&start, &end)))
                        {
                            let behind = curve.evaluate(k, span_max_t, 1, false, true)?;
                            let ahead = curve.evaluate(k, span_max_t, 1, true, true)?;
                            match (behind.get(1), ahead.get(1)) {
                                (Some(&b), Some(&a)) if !derivative_jumps(b, a) => {}
                                _ => break,
                            }
                            let next_max = cache
                                .span(last_jj + 1)?
                                .interval()
                                .max()
                                .min(s_interval.max());
                            if next_max <= span_max_t {
                                break;
                            }
                            let mut far = end;
                            let status = match start.get_next_point(
                                k,
                                this,
                                &mut offset,
                                singularities,
                                Some(&pole_points),
                                &s_uv_domain,
                                srf_closure,
                                curve,
                                approx_tol_3d,
                                next_max,
                                &mut far,
                            ) {
                                Ok(c) => c,
                                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                                Err(_) => break,
                            };
                            if status != PointOutcome::Success {
                                break;
                            }
                            end = far;
                            raw_status = status;
                            span_max_t = next_max;
                            last_jj += 1;
                            folded_through = Some(last_jj);
                        }
                    }
                    let mut ret_status = raw_status;
                    if ret_status == PointOutcome::Success {
                        if end.drop_to_surf.abs() > max_drop_to_surf {
                            max_drop_to_surf = end.drop_to_surf.abs();
                        }
                        if end.approx_dev > max_approx_dev {
                            max_approx_dev = end.approx_dev;
                        }
                    }

                    // leaving the domain or hitting a pole in the middle of the curve
                    ret_status = accepted_endpoint_status(
                        ret_status,
                        &mut end,
                        interval,
                        keep_all_drop_curves,
                        approx_tol_3d,
                    );

                    // Not upstream (#20836): when a closed face's seam is interior to the
                    // drop domain, either `end` landed directly on that seam leaving across
                    // it (e.g. a curve knot on the seam), or `end` jumped across the seam
                    // inside this span. In the first case keep `end` on the arriving seam
                    // side; in the second find the exact seam crossing `t_cross` and finish
                    // the piece ending there so the next pass of the loop continues from the
                    // opposite seam side.
                    let mut end_crossed_seam: Option<CrossedSeam> = None;
                    if seam_wrap.any() {
                        if raw_status == PointOutcome::Success
                            && (ret_status == PointOutcome::OutsideOfDomain
                                || (ret_status == PointOutcome::Success
                                    && end.on_boundary == Some(true)
                                    && !s_interval.is_value_on_boundary(end.t, EFF_ZERO).0))
                        {
                            if let Some((snapped_end, axes)) = seam_wrap.snapped_exit_crossing(
                                k,
                                this,
                                &mut offset,
                                singularities,
                                &end,
                                &s_uv_domain,
                                uv_tol_x,
                                uv_tol_y,
                                approx_tol_3d,
                                seam_t_zero,
                            )? {
                                end = snapped_end;
                                end_crossed_seam = Some(axes);
                                if end.drop_to_surf.abs() > max_drop_to_surf {
                                    max_drop_to_surf = end.drop_to_surf.abs();
                                }
                                if end.approx_dev > max_approx_dev {
                                    max_approx_dev = end.approx_dev;
                                }
                                ret_status = PointOutcome::Success;
                            }
                        } else if ret_status == PointOutcome::OutsideOfDomain {
                            if let Some(axis) = seam_wrap.jumped_axis(start.uv_pd[0], end.uv_pd[0])
                            {
                                if let Some((crossing, axes)) = seam_crossing(
                                    k,
                                    this,
                                    &mut offset,
                                    singularities,
                                    &s_uv_domain,
                                    seam_wrap,
                                    axis,
                                    curve,
                                    approx_tol_3d,
                                    keep_all_drop_curves,
                                    &start,
                                    end.t,
                                    end.uv_pd[0],
                                )? {
                                    end = crossing;
                                    end_crossed_seam = Some(axes);
                                    if end.drop_to_surf.abs() > max_drop_to_surf {
                                        max_drop_to_surf = end.drop_to_surf.abs();
                                    }
                                    if end.approx_dev > max_approx_dev {
                                        max_approx_dev = end.approx_dev;
                                    }
                                    ret_status = PointOutcome::Success;
                                }
                            }
                        }
                    }

                    if ret_status != PointOutcome::Success {
                        // (not upstream: a first span left out is added back before the end
                        // point's status is acted on, so the curve is the one the trace built
                        // without the left-out span: the end shortcut below extends its last
                        // knot and a failure records it, as with every span kept)
                        if let Some((sliver_start, sliver_end)) = lead.take() {
                            restore_lead!(sliver_start, sliver_end);
                            last_span = Some(Span::new(sliver_start, sliver_end));
                        }

                        // walked off the edge of the surface close to the curve end
                        if ret_status == PointOutcome::OutsideOfDomain
                            && start.on_boundary == Some(true)
                            && start.leaving_domain == Some(true)
                            && knots.len() > 1
                        {
                            let end_ivl = Extent1d::from_min_max(start.t, s_interval.max());
                            let approx_length = curve.approximate_length(k, &end_ivl, 5, false)?.0;
                            if approx_length < approx_tol_3d {
                                let curve_end = curve.evaluate_point(k, s_interval.max())?;
                                let end_gap_length = start.pd_3d[0].distance(curve_end);
                                // (not upstream: a stretched last span runs on to the end only
                                // where its stretch is proved over the longer range, else it
                                // ends where it was proved; see `clamped_sliver`)
                                // (a straightened pole span was proved over its own range at
                                // the same parameter, so running its knot on to the end
                                // re-parameterizes it: it is proved again over the longer
                                // range, from the end it emits, and the gap counted)
                                let pole_tail = match last_span {
                                    Some(s)
                                        if knots.last() == Some(&s.end.t)
                                            && s.end.t < s_interval.max() =>
                                    {
                                        s.pole_polygon.map(|p| (s.start.t, p))
                                    }
                                    _ => None,
                                };
                                let proved = if let Some((from, polygon)) = pole_tail {
                                    let gap = pole_tail_gap(
                                        k,
                                        this,
                                        curve,
                                        &s_uv_domain,
                                        polygon,
                                        (from, s_interval.max()),
                                        curve_end,
                                        approx_tol_3d,
                                    )?;
                                    if let Some(gap) = gap {
                                        max_approx_dev = max_approx_dev.max(gap);
                                    }
                                    gap.is_some()
                                } else {
                                    end_gap_length < approx_tol_3d
                                        && match last_span {
                                            Some(s)
                                                if s.stretched
                                                    && knots.last() == Some(&s.end.t)
                                                    && s.end.t < s_interval.max() =>
                                            {
                                                s.stretch(
                                                    k,
                                                    this,
                                                    curve,
                                                    &s_uv_domain,
                                                    s.start.t,
                                                    s_interval.max(),
                                                    (uv_tol_x, uv_tol_y),
                                                    approx_tol_3d,
                                                )?
                                                .is_some()
                                            }
                                            _ => true,
                                        }
                                };
                                if proved {
                                    if let Some(last) = knots.last_mut() {
                                        *last = s_interval.max();
                                    }
                                } else if out.uv_curves.len() > uv_curves_before_trace {
                                    ctrl_poly.clear();
                                    knots.clear();
                                    lead = None;
                                    out.uv_curves.truncate(uv_curves_before_trace);
                                    max_drop_to_surf = max_drop_to_surf_before_trace;
                                    max_approx_dev = max_approx_dev_before_trace;
                                }
                                abort_trace = true;
                                break;
                            }
                        }

                        // a drop point not quite on the surface normal line
                        if ret_status.is_approximate() {
                            fs.set(
                                &mut record,
                                3,
                                DropOutcome::Stopped(DropStop::NotWithinTolerance),
                                CreateUvTrimCurvePathType::KeptBeyondTolDrop,
                                &trace_out!(),
                            );
                        }

                        // still failing: give up on this start point
                        if ret_status != PointOutcome::Success {
                            let path = path_of(record.as_ref());
                            fs.set(
                                &mut record,
                                3,
                                DropOutcome::from_status(ret_status.status()),
                                path,
                                &trace_out!(),
                            );
                            default_path(
                                &mut record,
                                CreateUvTrimCurvePathType::DropStartPointFail,
                            );
                            ctrl_poly.clear();
                            knots.clear();
                            lead = None;
                            out.uv_curves.truncate(uv_curves_before_trace);
                            max_drop_to_surf = max_drop_to_surf_before_trace;
                            max_approx_dev = max_approx_dev_before_trace;
                            abort_trace = true;
                            break;
                        }
                    }

                    // subdivide the span until every piece passes the accuracy test
                    let mut stack = vec![(start.t, end, end_crossed_seam)];
                    let mut stop_spans = false;
                    let mut span_failure_path = CreateUvTrimCurvePathType::DropStartPointFail;
                    // not upstream: spans passed in a row without moving the start on (#21092)
                    let mut stalled = 0usize;
                    while let Some(&(queued_start_t, saved_end, mut saved_crossed_seam)) =
                        stack.last()
                    {
                        // not upstream: a curve that lies farther off the surface than the
                        // tolerance fails the accuracy test at every halving, down to an
                        // eight-thousandth of the curve, so the walk is stopped by the caller's
                        // token (a work limit, or a cancelled job)
                        k.check_cancelled(OP)?;
                        // A pending endpoint was dropped relative to an earlier start. Its
                        // parameter and UV point and tangent are taken from the stack, as
                        // upstream. Only when the new span makes a closed-surface seam
                        // branch ambiguous is the endpoint dropped again from the actual
                        // start; a failed redrop falls back, once, to the saved point
                        // (the path of the initial endpoint), and never ends the trace.
                        end.t = saved_end.t;
                        end.uv_pd = saved_end.uv_pd;
                        // (not upstream: with the knot lines and seam-exit state of its UV point)
                        end.on_knot_line = saved_end.on_knot_line;
                        // (not upstream: nor may a midpoint's reading beside a pole stay on it)
                        end.beside_pole = saved_end.beside_pole;
                        if seam_wrap.any() {
                            end.on_boundary = saved_end.on_boundary;
                            end.on_seam = saved_end.on_seam;
                            end.leaving_domain = saved_end.leaving_domain;
                            end.entering_domain = saved_end.entering_domain;
                        }
                        let ambiguous_seam = ((srf_closure == SurfParamType::U
                            || srf_closure == SurfParamType::Both)
                            && (end.uv_pd[0].x - start.uv_pd[0].x).abs()
                                > srf_nat_domain.u_interval().length() / 2.0)
                            || ((srf_closure == SurfParamType::V
                                || srf_closure == SurfParamType::Both)
                                && (end.uv_pd[0].y - start.uv_pd[0].y).abs()
                                    > srf_nat_domain.v_interval().length() / 2.0);
                        if queued_start_t != start.t && ambiguous_seam {
                            let mut redrop = saved_end;
                            let status = match start.get_next_point(
                                k,
                                this,
                                &mut offset,
                                singularities,
                                Some(&pole_points),
                                &s_uv_domain,
                                srf_closure,
                                curve,
                                approx_tol_3d,
                                saved_end.t,
                                &mut redrop,
                            ) {
                                Ok(code) => code,
                                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                                Err(e) => status_of(&e),
                            };
                            if let Some(accepted) = accepted_redrop(
                                status,
                                redrop,
                                interval,
                                keep_all_drop_curves,
                                approx_tol_3d,
                            ) {
                                end = accepted;
                                saved_crossed_seam = None;
                                if seam_wrap.any()
                                    && status == PointOutcome::Success
                                    && end.on_boundary == Some(true)
                                    && !s_interval.is_value_on_boundary(end.t, EFF_ZERO).0
                                {
                                    if let Some((snapped_end, axes)) = seam_wrap
                                        .snapped_exit_crossing(
                                            k,
                                            this,
                                            &mut offset,
                                            singularities,
                                            &end,
                                            &s_uv_domain,
                                            uv_tol_x,
                                            uv_tol_y,
                                            approx_tol_3d,
                                            seam_t_zero,
                                        )?
                                    {
                                        end = snapped_end;
                                        saved_crossed_seam = Some(axes);
                                    }
                                }
                            } else if status == PointOutcome::Success && seam_wrap.any() {
                                if let Some((snapped_end, axes)) = seam_wrap.snapped_exit_crossing(
                                    k,
                                    this,
                                    &mut offset,
                                    singularities,
                                    &redrop,
                                    &s_uv_domain,
                                    uv_tol_x,
                                    uv_tol_y,
                                    approx_tol_3d,
                                    seam_t_zero,
                                )? {
                                    end = snapped_end;
                                    saved_crossed_seam = Some(axes);
                                }
                            }
                        }
                        ignore_status(ivl.set_min_max(start.t, end.t))?;

                        // not upstream: a span with a C0 knot line of the surface between its
                        // ends ends on the line (`knot_lines`): the point where the dropped
                        // curve crosses it becomes the pending end, as a split point does
                        if let Some(line) =
                            offset.knot_lines().crossed(start.uv_pd[0], end.uv_pd[0])
                        {
                            let crossing = knot_line_crossing(
                                k,
                                this,
                                &mut offset,
                                singularities,
                                &pole_points,
                                &s_uv_domain,
                                srf_closure,
                                curve,
                                approx_tol_3d,
                                &start,
                                &end,
                                line,
                            )?;
                            // not upstream (#29195): a crossing within the check's pole
                            // tolerance of a span end would leave the piece between them as
                            // a span whose four cubic control points lie within
                            // `SmBSplineCurve::Test #15`'s tolerance: the split is skipped,
                            // the span keeps its whole range
                            let crossing =
                                crossing.filter(|c| !crossing_leaves_a_sliver(&start, &end, c));
                            if let Some(crossing) = crossing {
                                if stack.len() >= MAX_SPAN_DEPTH {
                                    return Err(SolidError::NotConverged {
                                        operation: OP,
                                        iterations: MAX_SPAN_DEPTH as u32,
                                    });
                                }
                                end = crossing;
                                if max_drop_to_surf < end.drop_to_surf {
                                    max_drop_to_surf = end.drop_to_surf;
                                }
                                if max_approx_dev < end.approx_dev {
                                    max_approx_dev = end.approx_dev;
                                }
                                stack.push((start.t, end, None));
                                continue;
                            }
                        }

                        // fix boundary tangents (not upstream: with the traced jets kept, only
                        // a tangent at an end on the boundary, or within the UV tolerance of
                        // it, that would take the span out of the domain, before the span is
                        // tested, #22816)
                        if preserve_uv {
                            let _fix_bt_change = start.keep_boundary_tangents_inside(
                                &s_uv_domain,
                                &mut end,
                                uv_tol_x,
                                uv_tol_y,
                            );
                        } else {
                            let _fix_bt_change = start.fix_boundary_tangents(
                                &s_uv_domain,
                                &mut end,
                                uv_tol_x,
                                uv_tol_y,
                                approx_tol_3d,
                            );
                        }

                        // Test the polynomial that will be emitted. On a nearly collapsed
                        // side the original Hermite jet can send a control far out of the
                        // domain. Use the straightened polygon only with a whole-span
                        // proof, and leave the remainder of the tolerance for the flush.
                        let pole_polygon = if !preserve_uv
                            && move_bound.is_some()
                            && matches!(
                                this.kind(),
                                SurfaceKind::BSpline(_) | SurfaceKind::SurfOfRevolution(_)
                            ) {
                            // The straightened end moves along the side in UV, so it may
                            // only be an end of the curve: a moved start must begin a new
                            // curve, a moved end must be the interval's end. Elsewhere the
                            // next span would start off it and split the drop into pieces
                            // that don't span the interval.
                            near_pole_polygon(k, this, &s_uv_domain, &start, &end, approx_tol_3d)?
                                .filter(|p| {
                                    pole_polygon_fits(
                                        p,
                                        &start,
                                        &end,
                                        knots.is_empty() && lead.is_none(),
                                        end.t >= s_interval.max(),
                                    )
                                })
                        } else {
                            None
                        };
                        let mut used_floor = false;
                        let (span_passes, drop_to_surf, approx_dev) =
                            if let Some(polygon) = pole_polygon {
                                match contained_span_gap(
                                    k,
                                    this,
                                    curve,
                                    &s_uv_domain,
                                    polygon,
                                    (start.t, end.t),
                                    approx_tol_3d,
                                )? {
                                    Some(gap) => (true, gap, gap),
                                    None => (false, 0.0, 0.0),
                                }
                            } else {
                                // test the span
                                let acc = start.test_span_accuracy(
                                    k,
                                    this,
                                    &s_uv_domain,
                                    curve,
                                    &end,
                                    approx_tol_3d,
                                    uv_tol_x,
                                    uv_tol_y,
                                    true,
                                )?;
                                // Refine the same trace while a smaller span can
                                // still fit the space left by the normal offset.
                                let normal = max_drop_to_surf.max(acc.max_drop_to_surf);
                                let mut span_passes = acc.passes
                                    && (!combined_error
                                        || normal >= approx_tol_3d
                                        || projection_gap(normal, acc.max_approx_dev)
                                            .is_some_and(|g| g <= approx_tol_3d));
                                // An ordinary projection can have a large normal
                                // offset. Splitting its clamped part cannot remove
                                // that offset. Only pursue a closer trace where
                                // its measured gap fits the spatial tolerance.
                                if span_passes
                                    && !before
                                    && move_bound.is_some()
                                    && (combined_error
                                        || projection_gap(acc.max_drop_to_surf, acc.max_approx_dev)
                                            .is_some_and(|g| g <= approx_tol_3d))
                                    && refine_boundary_span(
                                        &start,
                                        &end,
                                        &s_uv_domain,
                                        Vec2::new(uv_tol_x, uv_tol_y),
                                        combined_error,
                                    )
                                {
                                    span_passes = false;
                                }
                                let drop_to_surf = acc.max_drop_to_surf;
                                let approx_dev = acc.max_approx_dev;

                                // accept very short spans
                                let crosses_closed_seam = ((srf_closure == SurfParamType::U
                                    || srf_closure == SurfParamType::Both)
                                    && (end.uv_pd[0].x - start.uv_pd[0].x).abs()
                                        > srf_nat_domain.u_interval().length() / 2.0)
                                    || ((srf_closure == SurfParamType::V
                                        || srf_closure == SurfParamType::Both)
                                        && (end.uv_pd[0].y - start.uv_pd[0].y).abs()
                                            > srf_nat_domain.v_interval().length() / 2.0);
                                if !span_passes
                                    && !crosses_closed_seam
                                    && (end.t - start.t).abs()
                                        < s_interval.length() / SHORT_SPAN_DIVISOR
                                {
                                    used_floor = true;
                                    span_passes = true;
                                }
                                // (not upstream: a span whose image is proved off the curve fails,
                                // however short, see `span_proved_off`)
                                // (the search is long, and only a proved miss counts: where the
                                // measured gap is at most half the tolerance it is not made)
                                let room = || {
                                    projection_gap(normal, acc.max_approx_dev)
                                        .is_some_and(|g| g <= 0.5 * approx_tol_3d)
                                };
                                if span_passes
                                    && combined_error
                                    && normal <= approx_tol_3d
                                    && !room()
                                    && span_exceeds_budget(
                                        k,
                                        this,
                                        curve,
                                        &s_uv_domain,
                                        &start,
                                        &end,
                                        approx_tol_3d,
                                    )?
                                {
                                    span_passes = false;
                                }
                                if span_passes
                                    && span_proved_off(k, this, curve, &start, &end, approx_tol_3d)?
                                {
                                    span_passes = false;
                                }
                                (span_passes, drop_to_surf, approx_dev)
                            };

                        if span_passes {
                            if max_drop_to_surf < drop_to_surf {
                                max_drop_to_surf = drop_to_surf;
                            }
                            if max_approx_dev < approx_dev {
                                max_approx_dev = approx_dev;
                            }

                            // (not upstream: a first or last span that clamping into the
                            // domain collapses to one point is left out, and its neighbour
                            // stretched over its range where its polygon lies in the domain and
                            // it is proved within the tolerance of the curve; see
                            // `clamped_sliver`)
                            let at_trace_end = end.t >= s_interval.max();
                            // the end's pole flag is the saved point's where the end was
                            // restored from the stack: the restore takes its parameter and UV
                            // point but leaves the flag of the last point dropped
                            // (`restored_pole`)
                            let mut gate_end = end;
                            gate_end.on_pole = restored_pole(&end, &saved_end);
                            let at_curve_end = knots.is_empty() != at_trace_end;
                            let clamped_sliver = !preserve_uv
                                && move_bound.is_none()
                                && at_curve_end
                                && is_clamped_sliver(
                                    k,
                                    curve,
                                    &s_uv_domain,
                                    &start,
                                    &gate_end,
                                    uv_tol_x,
                                    uv_tol_y,
                                    approx_tol_3d,
                                )?;
                            let knot_pole_sliver = !preserve_uv
                                && !clamped_sliver
                                && at_curve_end
                                && is_knot_line_pole_sliver(
                                    k,
                                    curve,
                                    &s_uv_domain,
                                    &start,
                                    &gate_end,
                                    knots.is_empty(),
                                    uv_tol_x,
                                    uv_tol_y,
                                    approx_tol_3d,
                                )?;
                            let sliver = clamped_sliver || knot_pole_sliver;
                            let skip_lead = sliver && knots.is_empty() && lead.is_none();
                            // a last span left out: the last span added, still the end of the
                            // curve being built, stretched to the sliver's end
                            let tail = match last_span {
                                Some(last)
                                    if sliver
                                        && last.end.t == start.t
                                        && knots.len() >= 2
                                        && knots.last() == Some(&last.end.t)
                                        && knots
                                            .len()
                                            .checked_sub(2)
                                            .and_then(|i| knots.get(i))
                                            == Some(&last.start.t) =>
                                {
                                    last.stretch(
                                        k,
                                        this,
                                        curve,
                                        &s_uv_domain,
                                        last.start.t,
                                        end.t,
                                        (uv_tol_x, uv_tol_y),
                                        approx_tol_3d,
                                    )?
                                }
                                _ => None,
                            };
                            if skip_lead {
                                lead = Some((start, end));
                            } else if let Some(s2) = tail {
                                // the last span is built again over the sliver's range: the
                                // curve is put back as it was before that span was added
                                // (that span was the latest appended to `knots`/`ctrl_poly`
                                // without flushing)
                                if knots.len() == 2 {
                                    knots.clear();
                                    ctrl_poly.clear();
                                } else {
                                    knots.pop();
                                    ctrl_poly.truncate(ctrl_poly.len().saturating_sub(3));
                                }
                                if let Some(b) = move_bound.as_mut() {
                                    b.budget = approx_tol_3d - max_approx_dev;
                                }
                                let tail_policy = boundary_policy(k, before, move_bound.as_ref());
                                let added = add_span_with_policy(
                                    k,
                                    this,
                                    &s_uv_domain,
                                    &s2.start,
                                    &s2.end,
                                    s2.tangent_scale,
                                    s2.pole_polygon,
                                    &mut ctrl_poly,
                                    &mut knots,
                                    approx_tol_3d,
                                    uv_tol_x,
                                    uv_tol_y,
                                    &mut out.uv_curves,
                                    &mut fix_bc_change,
                                    tail_policy,
                                );
                                let refusal = added.as_ref().err().cloned();
                                fs.trace_status(added, &mut record, &trace_out!(), false)?;
                                if let Some(b) = move_bound.as_ref() {
                                    if b.refused() {
                                        let stop = Failure::new(
                                            OP_REFUSED,
                                            IntersectFailure::BoundaryFixRefused,
                                        );
                                        return Err(match refusal {
                                            Some(cause) => stop.caused_by(cause),
                                            None => stop,
                                        }
                                        .into_error());
                                    }
                                    max_approx_dev += b.spent();
                                }
                                last_span = Some(s2);
                            } else {
                                // a first span left out before this one: this span is
                                // stretched back over it where it is proved within the
                                // tolerance of the curve, else the first span is added back
                                // ahead of it
                                let mut this_span = Span::new(start, end);
                                this_span.pole_polygon = pole_polygon;
                                let spans = match lead.take() {
                                    Some((from, to)) => {
                                        let stretch = if to.t == start.t && end.t > start.t {
                                            this_span.stretch(
                                                k,
                                                this,
                                                curve,
                                                &s_uv_domain,
                                                from.t,
                                                end.t,
                                                (uv_tol_x, uv_tol_y),
                                                approx_tol_3d,
                                            )?
                                        } else {
                                            None
                                        };
                                        match stretch {
                                            Some(s2) => vec![s2],
                                            None => vec![Span::new(from, to), this_span],
                                        }
                                    }
                                    None => vec![this_span],
                                };
                                for mut span in spans {
                                    // At an interior corner the constrained foot can be
                                    // constant even when the infinite plane's tangent
                                    // would fold the trace back into the domain. Do this
                                    // only on the emitted span. A terminal sliver may be
                                    // absorbed, and its neighbour still needs its own jet.
                                    if !preserve_uv
                                        && !before
                                        && !knots.is_empty()
                                        && span.end.t < s_interval.max()
                                        && !span.stretched
                                        && stays_at_corner(
                                            k,
                                            this,
                                            curve,
                                            &s_uv_domain,
                                            &span.start,
                                            &span.end,
                                        )
                                    {
                                        span.start.uv_pd[1] = Vec2::ZERO;
                                        span.end.uv_pd[1] = Vec2::ZERO;
                                    }
                                    // add the span to the curve (status ignored, SE)
                                    // (not upstream: on a B-spline surface or an offset of one, the
                                    // boundary fix-up of a curve it flushes keeps the curve in the
                                    // domain and moves each span by a proved bound within the
                                    // tolerance the trace left, or refuses the curve; the bound is
                                    // added to the deviation, see `boundary_moves`)
                                    if let Some(b) = move_bound.as_mut() {
                                        b.budget = approx_tol_3d - max_approx_dev;
                                    }
                                    let policy = if preserve_uv {
                                        BoundaryPolicy::Preserve
                                    } else {
                                        boundary_policy(k, before, move_bound.as_ref())
                                    };
                                    let added = add_span_with_policy(
                                        k,
                                        this,
                                        &s_uv_domain,
                                        &span.start,
                                        &span.end,
                                        span.tangent_scale,
                                        span.pole_polygon,
                                        &mut ctrl_poly,
                                        &mut knots,
                                        approx_tol_3d,
                                        uv_tol_x,
                                        uv_tol_y,
                                        &mut out.uv_curves,
                                        &mut fix_bc_change,
                                        policy,
                                    );
                                    let refusal = added.as_ref().err().cloned();
                                    fs.trace_status(
                                        added,
                                        &mut record,
                                        &trace_out!(),
                                        preserve_uv,
                                    )?;
                                    if let Some(b) = move_bound.as_ref() {
                                        if b.refused() {
                                            let stop = Failure::new(
                                                OP_REFUSED,
                                                IntersectFailure::BoundaryFixRefused,
                                            );
                                            return Err(match refusal {
                                                Some(cause) => stop.caused_by(cause),
                                                None => stop,
                                            }
                                            .into_error());
                                        }
                                        max_approx_dev += b.spent();
                                    }
                                    last_span = Some(span);
                                }
                            }

                            // not upstream: a span of no length moves the trace nowhere. More of
                            // them in a row than the stack is deep can only be a span coming back
                            // unchanged, so the trace does not converge (#21092)
                            stalled = if (end.t - start.t).abs() > 0.0 {
                                0
                            } else {
                                stalled + 1
                            };
                            if stalled > MAX_SPAN_DEPTH {
                                return Err(SolidError::NotConverged {
                                    operation: OP,
                                    iterations: u32::try_from(stalled).unwrap_or(u32::MAX),
                                });
                            }

                            // not upstream (#30139): a curve that `span_proved_off` keeps
                            // failing below the floor is walked in spans far shorter than it,
                            // each only passing once too short to prove anything: a grazing
                            // sphere's drop moved 4e-9 of its interval a span, hours of spans.
                            // A complete, accurate span of the input cache can itself be
                            // shorter than the floor (8192 equal spans cover a parabola).
                            // It advances the outer loop without any extra work. Exempt
                            // only that step, at most once per cache span. Every split,
                            // seam step or use of the short-span escape still counts.
                            if (end.t - start.t).abs() < s_interval.length() / SHORT_SPAN_DIVISOR
                                && (before
                                    || used_floor
                                    || start.t != cached_span.min()
                                    || end.t != cached_span.max())
                            {
                                short_spans += 1;
                                if short_spans > MAX_SHORT_SPANS {
                                    return Err(SolidError::NotConverged {
                                        operation: crate::error::OP_DROP_SHORT_SPANS,
                                        iterations: u32::try_from(short_spans).unwrap_or(u32::MAX),
                                    });
                                }
                            }

                            // next span starts at this end
                            start = end;
                            start.from_left_u = Some(!truthy(end.from_left_u));
                            start.from_left_v = Some(!truthy(end.from_left_v));
                            have_start_uv_tan = true;

                            // not upstream (#20836): when an interior span ends on a closed
                            // seam leaving across it, classify the outgoing right-hand tangent
                            // before wrapping: a curve knot that touches the seam and turns
                            // back into the same chart stays on the arriving side; only axes
                            // that both crossed at `end` and still leave across the seam wrap
                            // to the opposite seam side so `add_to_curve_with_policy` flushes
                            // the arriving piece and starts the continuing piece cleanly.
                            let checked_outgoing_on_seam = if let Some(crossed) = saved_crossed_seam
                                .filter(|_| {
                                    seam_wrap.any()
                                        && !s_interval.is_value_on_boundary(start.t, EFF_ZERO).0
                                }) {
                                let mut outgoing = start;
                                let pd = curve.evaluate(k, start.t, 2, true, true)?;
                                for (dst, src) in outgoing.crv_pd.iter_mut().zip(pd.iter()) {
                                    *dst = *src;
                                }
                                ignore_status(outgoing.set_properties(
                                    k,
                                    this,
                                    &mut offset,
                                    singularities,
                                    approx_tol_3d,
                                    &s_uv_domain,
                                    false,
                                ))?;
                                // Never let a held lead sliver span across a seam wrap or
                                // touch-and-turn flush: restore it onto the arriving piece first.
                                if let Some((sliver_start, sliver_end)) = lead.take() {
                                    restore_lead!(sliver_start, sliver_end);
                                }
                                last_span = None;
                                if let Some(departing_uv) = seam_wrap.wrap_for_outgoing(
                                    k,
                                    this,
                                    &s_uv_domain,
                                    curve,
                                    start.t,
                                    s_interval.max(),
                                    start.uv_pd[0],
                                    outgoing.uv_pd[1],
                                    uv_tol_x,
                                    uv_tol_y,
                                    approx_tol_3d,
                                    crossed,
                                )? {
                                    start.uv_pd[0] = departing_uv;
                                    start.crv_pd = outgoing.crv_pd;
                                    ignore_status(start.set_properties(
                                        k,
                                        this,
                                        &mut offset,
                                        singularities,
                                        approx_tol_3d,
                                        &s_uv_domain,
                                        false,
                                    ))?;
                                } else {
                                    // Touch-and-turn on the seam at a curve knot: flush the
                                    // arriving piece here so the corner knot sits at piece
                                    // ends rather than as an interior knot on `u0`/`u1` (where
                                    // `fix_boundary_curves` would flatten both transverse
                                    // tangents onto the seam), and continue on the arriving
                                    // chart with the outgoing right-hand tangent.
                                    if let Some(b) = move_bound.as_mut() {
                                        b.budget = approx_tol_3d - max_approx_dev;
                                    }
                                    let flush_policy = if preserve_uv {
                                        BoundaryPolicy::Preserve
                                    } else {
                                        boundary_policy(k, before, move_bound.as_ref())
                                    };
                                    let flushed = flush_curve_with_policy(
                                        &s_uv_domain,
                                        &mut ctrl_poly,
                                        &mut knots,
                                        uv_tol_x,
                                        uv_tol_y,
                                        &mut out.uv_curves,
                                        &mut fix_bc_change,
                                        flush_policy,
                                    );
                                    let flush_refusal = flushed.as_ref().err().cloned();
                                    fs.trace_status(
                                        flushed,
                                        &mut record,
                                        &trace_out!(),
                                        preserve_uv,
                                    )?;
                                    if let Some(b) = move_bound.as_ref() {
                                        if b.refused() {
                                            let stop = Failure::new(
                                                OP_REFUSED,
                                                IntersectFailure::BoundaryFixRefused,
                                            );
                                            return Err(match flush_refusal {
                                                Some(cause) => stop.caused_by(cause),
                                                None => stop,
                                            }
                                            .into_error());
                                        }
                                        max_approx_dev += b.spent();
                                    }
                                    start = outgoing;
                                }
                                true
                            } else {
                                false
                            };

                            // not upstream: on a C0 knot line of the surface the UV tangent
                            // the span arrived with is that of the side it came from. The
                            // next span leaves on the side the curve runs to, so its start
                            // is dropped again looking forward (status ignored, as the span
                            // start's)
                            if !checked_outgoing_on_seam && start.on_knot_line.contains(&true) {
                                let pd = curve.evaluate(k, start.t, 2, true, true)?;
                                for (dst, src) in start.crv_pd.iter_mut().zip(pd.iter()) {
                                    *dst = *src;
                                }
                                ignore_status(start.set_properties(
                                    k,
                                    this,
                                    &mut offset,
                                    singularities,
                                    approx_tol_3d,
                                    &s_uv_domain,
                                    false,
                                ))?;
                            }
                            let _ = stack.pop();
                            continue;
                        }

                        // the span fails: find a split point that drops
                        let mut found_good_one = false;
                        let mut split_crossed_seam: Option<CrossedSeam> = None;
                        for _kk in 0..6 {
                            end.t = (start.t + end.t) / 2.0;
                            ret_status = match start.get_next_point(
                                k,
                                this,
                                &mut offset,
                                singularities,
                                Some(&pole_points),
                                &s_uv_domain,
                                srf_closure,
                                curve,
                                approx_tol_3d,
                                end.t,
                                &mut end,
                            ) {
                                Ok(c) => c,
                                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                                Err(e) => status_of(&e),
                            };
                            if ret_status == PointOutcome::Success {
                                if seam_wrap.any()
                                    && end.on_boundary == Some(true)
                                    && !s_interval.is_value_on_boundary(end.t, EFF_ZERO).0
                                {
                                    if let Some((snapped_end, axes)) = seam_wrap
                                        .snapped_exit_crossing(
                                            k,
                                            this,
                                            &mut offset,
                                            singularities,
                                            &end,
                                            &s_uv_domain,
                                            uv_tol_x,
                                            uv_tol_y,
                                            approx_tol_3d,
                                            seam_t_zero,
                                        )?
                                    {
                                        end = snapped_end;
                                        split_crossed_seam = Some(axes);
                                    }
                                }
                                found_good_one = true;
                                break;
                            }
                            if ret_status == PointOutcome::OutsideOfDomain && seam_wrap.any() {
                                if let Some(axis) =
                                    seam_wrap.jumped_axis(start.uv_pd[0], end.uv_pd[0])
                                {
                                    if let Some((crossing, axes)) = seam_crossing(
                                        k,
                                        this,
                                        &mut offset,
                                        singularities,
                                        &s_uv_domain,
                                        seam_wrap,
                                        axis,
                                        curve,
                                        approx_tol_3d,
                                        keep_all_drop_curves,
                                        &start,
                                        end.t,
                                        end.uv_pd[0],
                                    )? {
                                        end = crossing;
                                        split_crossed_seam = Some(axes);
                                        ret_status = PointOutcome::Success;
                                        found_good_one = true;
                                        break;
                                    }
                                }
                            }
                        }

                        // no split point drops: give up on this start point
                        if !found_good_one {
                            span_failure_path = CreateUvTrimCurvePathType::SplitDropStepFail;
                            stop_spans = true;
                            break;
                        }

                        if max_drop_to_surf < end.drop_to_surf {
                            max_drop_to_surf = end.drop_to_surf;
                        }
                        if max_approx_dev < end.approx_dev {
                            max_approx_dev = end.approx_dev;
                        }

                        // the split point becomes the new span end
                        if stack.len() >= MAX_SPAN_DEPTH {
                            return Err(SolidError::NotConverged {
                                operation: OP,
                                iterations: MAX_SPAN_DEPTH as u32,
                            });
                        }
                        stack.push((start.t, end, split_crossed_seam));
                    }
                    if stop_spans {
                        // (not upstream: a first span left out is added back, so the failure
                        // records the curve the trace built, as above)
                        if let Some((sliver_start, sliver_end)) = lead.take() {
                            restore_lead!(sliver_start, sliver_end);
                        }
                        fs.set(
                            &mut record,
                            3,
                            DropOutcome::from_status(ret_status.status()),
                            span_failure_path,
                            &trace_out!(),
                        );
                        ctrl_poly.clear();
                        knots.clear();
                        lead = None;
                        out.uv_curves.truncate(uv_curves_before_trace);
                        max_drop_to_surf = max_drop_to_surf_before_trace;
                        max_approx_dev = max_approx_dev_before_trace;
                        abort_trace = true;
                        break;
                    }
                    if start.t < span_max_t - EFF_ZERO {
                        seam_crossings += 1;
                        if seam_crossings >= MAX_SEAM_CROSSINGS {
                            return Err(SolidError::NotConverged {
                                operation: OP,
                                iterations: MAX_SEAM_CROSSINGS as u32,
                            });
                        }
                    }
                }
                if abort_trace {
                    break;
                }
            }

            // (not upstream: a first span left out that no span followed is added back,
            // so the curve keeps it, see `clamped_sliver`)
            if let Some((sliver_start, sliver_end)) = lead.take() {
                restore_lead!(sliver_start, sliver_end);
            }

            // output the curve built for this start point (not upstream: the bounded
            // boundary fix-up, as above; a refusal fails the drop)
            if let Some(b) = move_bound.as_mut() {
                b.budget = approx_tol_3d - max_approx_dev;
            }
            let policy = if preserve_uv {
                BoundaryPolicy::Preserve
            } else {
                boundary_policy(k, before, move_bound.as_ref())
            };
            let flushed = flush_curve_with_policy(
                &s_uv_domain,
                &mut ctrl_poly,
                &mut knots,
                uv_tol_x,
                uv_tol_y,
                &mut out.uv_curves,
                &mut fix_bc_change,
                policy,
            );
            fs.trace_status(flushed, &mut record, &trace_out!(), true)?;
            if let Some(b) = move_bound.as_ref() {
                max_approx_dev += b.spent();
            }
        }

        // no curves (no record, as upstream)
        if out.uv_curves.is_empty() {
            return Ok((out, offset.passed_beside_pole()));
        }

        // set output
        out.max_drop_to_surf = max_drop_to_surf;
        out.max_approx_dev = max_approx_dev;

        // measure every curve against the 3D curve
        let mut distances: Vec<f64> = Vec::new();
        let mut deviations: Vec<f64> = Vec::new();
        for uv_curve in &out.uv_curves {
            let (drop_to_surf, approx_dev) = uv_curve_gap(k, this, uv_curve, curve, approx_tol_3d)?;
            if drop_to_surf > out.max_drop_to_surf {
                out.max_drop_to_surf = drop_to_surf;
            }
            if approx_dev > out.max_approx_dev {
                out.max_approx_dev = approx_dev;
            }
            distances.push(drop_to_surf);
            deviations.push(approx_dev);
        }

        // keep only the curves within tolerance
        if !keep_all_drop_curves
            && (out.max_drop_to_surf > approx_tol_3d || out.max_approx_dev > approx_tol_3d)
            && out.uv_curves.len() > 1
        {
            let mut better = Vec::new();
            let mut drop_to_surf = 0.0;
            let mut approx_dev = 0.0;
            let trims = std::mem::take(&mut out.uv_curves);
            for ((c, &dist), &dev) in trims.into_iter().zip(&distances).zip(&deviations) {
                if dist < approx_tol_3d {
                    better.push(c);
                    if drop_to_surf < dist {
                        drop_to_surf = dist;
                    }
                    if approx_dev < dev {
                        approx_dev = dev;
                    }
                }
            }
            out.max_drop_to_surf = drop_to_surf;
            out.max_approx_dev = approx_dev;
            out.uv_curves = better;
        }

        // capture the output for debug and heal purposes
        let path = path_of(record.as_ref());
        fs.set(
            &mut record,
            4,
            DropOutcome::Dropped,
            path,
            &FailOut {
                rd_max_drop: out.max_drop_to_surf,
                rd_max_dev: out.max_approx_dev,
                max_drop: max_drop_to_surf,
                solutions: Some(&solutions),
                ctrl_poly: None,
                knots: None,
                uv_curves: Some(&out.uv_curves),
            },
        );
        default_path(&mut record, CreateUvTrimCurvePathType::DropCurveOkay);
        Ok((out, offset.passed_beside_pole()))
    }
}

/// Not upstream (#29854): whether every one of a drop's UV trims passes the trim checks on
/// `surface`, among them that it bends nowhere more sharply than a trim may.
fn trims_pass(k: &Kernel, surface: &Surface, trims: &[BSplineCurve]) -> Result<bool> {
    for trim in trims {
        let checked = trim.assert_valid_on(k, None, true, ObjectKey(0), Some(surface));
        if ignored(checked)? == Some(false) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SM_ERR;
    use crate::geom::vector2d::Vec2;
    use crate::math::det;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::plane::Plane;
    use crate::surface::surface::p2::DropCurveFail;
    use crate::surface::surface::p4::NoObject;

    fn plane() -> Surface {
        Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    /// A parabola on a flat patch. Its edge cache is finer than the
    /// short-span floor before the drop takes even one step. The trace
    /// can use the cache as it stands, without any subdivision.
    #[test]
    fn a_fine_curve_cache_does_not_spend_the_drops_subdivision_budget() {
        use crate::curve::hermite_curve::HermiteCurve;

        let k = Kernel::default();
        let size = 1_048_576.;
        let pt = |u, v| CPoint::new(size * u, size * v, 0., 1.);
        let net = [vec![pt(0., 0.), pt(0., 1.)], vec![pt(1., 0.), pt(1., 1.)]];
        let knots = [0., 0., 1., 1.];
        let surface = Surface::from(
            BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &knots, &knots).unwrap(),
        );
        let mut curve = Curve::from(HermiteCurve::new(
            Vec3::new(0.25, 0.5, 0.) * size,
            Vec3::new(0.5, 0.5, 0.) * size,
            Vec3::new(0.75, 0.5, 0.) * size,
            Vec3::new(0.5, -0.5, 0.) * size,
            3,
        ));
        curve.set_owner_zone_tol_3d(Some(1e-10));
        let cache = make_curve_cache::<()>(&k, &curve, None).unwrap();
        assert!(cache.span_count() > MAX_SHORT_SPANS);
        let domain = Extent2d::from_bounds(0., 0., 1., 1.);
        let interval = Extent1d::from_min_max(0., 1.);
        let tol = 1e-8;
        let drop = surface
            .drop_curve::<NoObject>(&k, &domain, &curve, &interval, tol, false, None, true)
            .unwrap();
        assert_eq!(drop.uv_curves.len(), 1);
        let uv = drop.uv_curves.first().unwrap();
        assert!(drop.max_drop_to_surf <= tol && drop.max_approx_dev <= tol);
        // x(t) = 1/4 + t/2 and y(t) = 1/2 + t(1-t)/2, including both ends.
        for t in [0., 0.25, 0.5, 0.75, 1.] {
            let at = uv.evaluate_point(&k, t).unwrap();
            let expected = Vec3::new(0.25 + 0.5 * t, 0.5 + 0.5 * t * (1. - t), 0.);
            assert!(at.distance(expected) * size <= tol);
        }
    }

    /// A discontinuity flushes the pending polygon. A previously finished
    /// piece cannot turn a failed domain proof into a successful drop.
    #[test]
    fn a_discontinuity_propagates_a_refused_uv_span() {
        let domain = Extent2d::from_bounds(0., 0., 1., 1.);
        let mut curves = Vec::new();
        let mut changed = false;
        let mut points = vec![
            Point3::new(0.1, 0.25, 0.),
            Point3::new(0.2, 0.25, 0.),
            Point3::new(0.3, 0.25, 0.),
            Point3::new(0.4, 0.25, 0.),
        ];
        let mut knots = vec![0., 1.];
        flush_curve_with_policy(
            &domain,
            &mut points,
            &mut knots,
            1e-6,
            1e-6,
            &mut curves,
            &mut changed,
            BoundaryPolicy::Unbounded,
        )
        .unwrap();
        let pending = [
            (0.1, 0.25),
            (0.2, 1.75),
            (0.4, 0.875),
            (0.5, 0.),
            (0.45, 0.25),
            (0.8, 0.25),
            (0.9, 0.25),
        ]
        .map(|(x, y)| Point3::new(x, y, 0.));
        points.extend(pending);
        knots.extend([1., 2., 3.]);
        let mut a = DropPt::new(4., Some(false));
        a.on_pole = Some(false);
        let mut b = a;
        b.t = 5.;
        let added = add_to_curve_with_policy(
            &Kernel::default(),
            &plane(),
            &domain,
            &a,
            &b,
            &mut points,
            &mut knots,
            1e-6,
            1e-6,
            1e-6,
            &mut curves,
            &mut changed,
            BoundaryPolicy::Unbounded,
        );
        assert_eq!(
            added.unwrap_err().intersect_failure(),
            Some(&IntersectFailure::UvPolygonNotInDomain)
        );
        assert_eq!(curves.len(), 1);
        assert_eq!(points, pending);
        assert_eq!(knots, [1., 2., 3.]);
    }

    /// A degree 1 B-spline collapsed to the point `p`.
    fn point_curve(p: Point3) -> Curve {
        let pw = vec![
            CPoint::new(p.x, p.y, p.z, NOW),
            CPoint::new(p.x, p.y, p.z, NOW),
        ];
        let nurb = NurbCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
    }

    #[test]
    fn uncontained_domain_is_recorded() {
        let k = Kernel::default();
        let mut fail: DropCurveFail<NoObject> = DropCurveFail::default();
        let r = plane().drop_curve_base(
            &k,
            &Extent2d::from_bounds(-1.0, 0.0, 1.0, 1.0),
            &point_curve(Point3::new(0.5, 0.5, 0.0)),
            &Extent1d::from_min_max(0.0, 1.0),
            1e-4,
            true,
            Some(DropFailRecord {
                fail: &mut fail,
                surface: None,
                curve: None,
            }),
        );
        assert!(
            matches!(&r, Err(e) if e.intersect_failure().is_some() && e.sm_status() == Some(SM_ERR))
        );
        assert_eq!(fail.outcome, DropOutcome::Stopped(DropStop::OutsideDomain));
        assert_eq!(
            fail.create_path_type,
            CreateUvTrimCurvePathType::DropDomainUncontainedFail
        );
        assert_eq!(fail.drop_domain_is_contained, 0);
        assert_eq!(fail.closed_u, UNSURE);
    }

    /// The start drops along the normal (a good first drop), but a point curve's
    /// `GetNextPoint` never succeeds, so no curve is made (the C++ agrees: difftest
    /// fixture `plane_point_above`).
    #[test]
    fn point_off_the_plane_gives_no_curve() {
        let k = Kernel::default();
        let mut fail: DropCurveFail<NoObject> = DropCurveFail::default();
        let out = plane()
            .drop_curve_base(
                &k,
                &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
                &point_curve(Point3::new(0.5, 0.25, 0.5)),
                &Extent1d::from_min_max(0.0, 1.0),
                1e-4,
                true,
                Some(DropFailRecord {
                    fail: &mut fail,
                    surface: None,
                    curve: None,
                }),
            )
            .unwrap();
        assert!(out.uv_curves.is_empty());
        assert_eq!(
            fail.create_path_type,
            CreateUvTrimCurvePathType::DropStartPointFail
        );
        assert_eq!(fail.degen_curve, 1);
        assert_eq!(fail.srf_closure, SurfParamType::Neither);
    }

    /// `SmApproxTol3d` takes `fabs` (and maps `SM_USE_DEFAULT`) on entry
    /// (SmTol.cpp:109, SmTol.h:167-168): a negative tolerance runs as its absolute
    /// value (review of PR #136).
    #[test]
    fn negative_tolerance_runs_as_its_absolute_value() {
        let k = Kernel::default();
        let run = |tol: f64| {
            let mut fail: DropCurveFail<NoObject> = DropCurveFail::default();
            let r = plane().drop_curve_base(
                &k,
                &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
                &point_curve(Point3::new(0.5, 0.5, 0.1)),
                &Extent1d::from_min_max(0.0, 1.0),
                tol,
                true,
                Some(DropFailRecord {
                    fail: &mut fail,
                    surface: None,
                    curve: None,
                }),
            );
            let o = r.map(|o| (o.uv_curves.len(), o.max_drop_to_surf, o.max_approx_dev));
            (format!("{o:?}"), fail.outcome, fail.create_path_type)
        };
        assert_eq!(run(-1.0), run(1.0));
        assert_eq!(run(-1.0e-4), run(1.0e-4));
        assert_eq!(
            run(crate::geom::tol::USE_DEFAULT),
            run(k.tolerances.zone_tol_3d / 2.0)
        );
    }

    #[test]
    fn restored_endpoints_keep_the_initial_approximation_recovery_policy() {
        let interval = Extent1d::from_min_max(0.0, 1.0);
        for code in [
            PointOutcome::NotConverging,
            PointOutcome::NotWithinTolerance,
        ] {
            for keep_all in [false, true] {
                let mut endpoint = DropPt::new(0.5, Some(false));
                endpoint.on_pole = Some(false);
                endpoint.leaving_domain = Some(false);
                endpoint.approx_dev = 0.5e-4;
                assert_eq!(
                    accepted_endpoint_status(code, &mut endpoint, &interval, keep_all, 1e-4,),
                    if keep_all {
                        PointOutcome::Success
                    } else {
                        code
                    }
                );
                assert_eq!(endpoint.good_drop == Some(true), keep_all);
                endpoint.good_drop = Some(false);
                endpoint.approx_dev = 1e-4;
                assert_eq!(
                    accepted_endpoint_status(code, &mut endpoint, &interval, keep_all, 1e-4,),
                    code,
                    "the existing strict approximation bound is retained"
                );
            }
            for (pole, leaving) in [(true, false), (false, true)] {
                let mut endpoint = DropPt::new(0.5, Some(false));
                endpoint.on_pole = Some(pole);
                endpoint.leaving_domain = Some(leaving);
                endpoint.approx_dev = 0.0;
                assert_eq!(
                    accepted_endpoint_status(code, &mut endpoint, &interval, true, 1e-4,),
                    PointOutcome::OutsideOfDomain,
                    "approximation recovery cannot accept an interior pole or exit"
                );
                assert_ne!(endpoint.good_drop, Some(true));
            }
        }
    }

    #[test]
    fn successful_redrops_reject_interior_poles_and_domain_exits() {
        let interval = Extent1d::from_min_max(0.0, 1.0);
        for (pole, leaving, expected) in [
            (Some(false), Some(false), PointOutcome::Success),
            (Some(true), Some(false), PointOutcome::OutsideOfDomain),
            (Some(false), Some(true), PointOutcome::OutsideOfDomain),
            (Some(true), Some(true), PointOutcome::OutsideOfDomain),
            (None, Some(false), PointOutcome::OutsideOfDomain),
            (Some(false), None, PointOutcome::OutsideOfDomain),
            (None, None, PointOutcome::OutsideOfDomain),
        ] {
            let mut end = DropPt::new(0.5, Some(false));
            end.on_pole = pole;
            end.leaving_domain = leaving;
            assert_eq!(
                checked_endpoint_status(PointOutcome::Success, &end, &interval),
                expected
            );
            // Reaching a pole or leaving at a curve endpoint remains allowed,
            // including the initial path's existing boundary roundoff allowance.
            for t in [0.0, EFF_ZERO / 2.0, 1.0] {
                end.t = t;
                assert_eq!(
                    checked_endpoint_status(PointOutcome::Success, &end, &interval),
                    PointOutcome::Success
                );
            }
        }
        // Checking an ordinary endpoint must not turn a failed solve into success.
        let mut end = DropPt::new(0.5, Some(false));
        end.on_pole = Some(false);
        end.leaving_domain = Some(false);
        assert_eq!(
            checked_endpoint_status(PointOutcome::NotConverging, &end, &interval),
            PointOutcome::NotConverging
        );
    }

    /// The redrop's own decision: a redrop that succeeded in its solve but landed on an
    /// interior pole or left the domain is refused (the caller then keeps the saved
    /// endpoint), and one at the curve's end or off both is taken.
    #[test]
    fn a_redrop_at_an_interior_pole_or_domain_exit_is_not_taken() {
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let redrop = |t: f64, pole: bool, leaving: bool| {
            let mut end = DropPt::new(t, Some(false));
            end.on_pole = Some(pole);
            end.leaving_domain = Some(leaving);
            end
        };
        let take =
            |end: DropPt| accepted_redrop(PointOutcome::Success, end, &interval, false, 1e-4);
        let ordinary = take(redrop(0.5, false, false)).expect("an ordinary redrop is taken");
        assert_eq!(ordinary.t, 0.5);
        assert!(take(redrop(0.5, true, false)).is_none());
        assert!(take(redrop(0.5, false, true)).is_none());
        assert!(take(redrop(1.0, true, true)).is_some());
        // the approximation recovery never takes an interior pole either
        assert!(accepted_redrop(
            PointOutcome::NotConverging,
            redrop(0.5, true, false),
            &interval,
            true,
            1e-4
        )
        .is_none());
    }

    #[test]
    fn subdivided_tolerant_seam_traces_keep_their_parameter_side() {
        // A closed, nonperiodic triangular tube. The source crosses its seam
        // tangentially within the drop tolerance, but its initial three-degree
        // departure defeats the one-degree iso-curve shortcut.
        let k = Kernel::default();
        let ring = [(1.0, 0.0), (-0.5, 1.0), (-0.5, -1.0), (1.0, 0.0)];
        let net = [0.0, 1.0]
            .into_iter()
            .map(|z| {
                ring.iter()
                    .map(|&(x, y)| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect();
        let nurb = crate::nurbs::srf_basic::Surface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let source = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(1.0, 0.0, 0.0, NOW),
                    CPoint::new(1.0, 0.02, 1.0 / 3.0, NOW),
                    CPoint::new(1.0, -0.02, 2.0 / 3.0, NOW),
                    CPoint::new(1.0, 0.0, 1.0, NOW),
                ],
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let out = surface
            .drop_curve_base::<NoObject>(
                &k,
                &Extent2d::from_bounds(0.0, 0.0, 1.0, 3.0),
                &source,
                &Extent1d::from_min_max(0.0, 1.0),
                0.01,
                true,
                None,
            )
            .unwrap();
        assert_eq!(out.uv_curves.len(), 2, "both seam sides remain available");
        for curve in &out.uv_curves {
            let (points, _) = curve.control_polygon().unwrap();
            assert!(
                points.windows(2).all(|p| (p[1].y - p[0].y).abs() < 1.5),
                "an arbitrarily short span must not carry a full seam jump: {points:?}"
            );
        }
        assert!(out.max_drop_to_surf <= 0.01, "{out:?}");
        assert!(out.max_approx_dev <= 0.01, "{out:?}");
    }

    /// The span walk polls the kernel's token once per step (#20575), so a drop stopped by a
    /// poll limit is stopped by the walk's own poll. A curve on a flat B-spline patch is
    /// dropped under a counting token: the unbounded drop gives a curve and a count of polls,
    /// and the same drop under a limit at each of those polls is refused as cancelled where it polls. The
    /// refusal at the walk's poll names this operation; the other polls of the drop (the start
    /// solve, the next-point solve) name their own. Without the walk's poll no limit would
    /// name this operation, so the assertion fails.
    #[test]
    fn a_poll_limit_stops_the_span_walk_with_its_own_refusal() {
        use crate::kernel::CancelToken;

        let net = [0.0, 1.0]
            .into_iter()
            .map(|u| {
                [0.0, 1.0]
                    .into_iter()
                    .map(|v| CPoint::new(u, v, 0.0, NOW))
                    .collect()
            })
            .collect();
        let nurb = crate::nurbs::srf_basic::Surface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let source = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(0.1, 0.1, 0.0, NOW),
                    CPoint::new(0.4, 0.9, 0.0, NOW),
                    CPoint::new(0.6, 0.1, 0.0, NOW),
                    CPoint::new(0.9, 0.9, 0.0, NOW),
                ],
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let drop = |k: &Kernel| {
            surface.drop_curve_base::<NoObject>(
                k,
                &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
                &source,
                &Extent1d::from_min_max(0.0, 1.0),
                1.0e-3,
                true,
                None,
            )
        };

        // no token: the drop makes its curve
        let free = drop(&Kernel::default()).unwrap();
        assert!(!free.uv_curves.is_empty());

        // a token that only counts: the polls the whole drop makes
        let counting = CancelToken::after_polls(u64::MAX);
        let mut k = Kernel::default();
        k.set_cancel_token(counting.clone());
        let counted = drop(&k).unwrap();
        assert_eq!(counted.uv_curves.len(), free.uv_curves.len());
        let total = counting.polls().unwrap();
        assert!(total > 0);

        // a limit at each poll stops the drop; one past the last lets it finish
        let mut refused_by_the_walk = 0;
        for limit in 1..=total {
            let mut k = Kernel::default();
            k.set_cancel_token(CancelToken::after_polls(limit));
            if let Err(SolidError::Cancelled { operation }) = drop(&k) {
                if operation == OP {
                    refused_by_the_walk += 1;
                }
            }
        }
        assert!(
            refused_by_the_walk > 0,
            "no limit stopped the drop at the span walk's own poll"
        );
        let mut k = Kernel::default();
        k.set_cancel_token(CancelToken::after_polls(total + 1));
        assert_eq!(drop(&k).unwrap().uv_curves.len(), free.uv_curves.len());
    }

    // ---- WR-100: the V degeneracy test ------------------------------------------------

    const WR100_NORMAL_KNOTS: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    const WR100_TINY_KNOTS: [f64; 6] = [0.0, 0.0, 0.0, 1.0e-15, 1.0e-15, 1.0e-15];

    /// The WR-100 witness surface (fixture `natural_domain_degeneracy.json`): a
    /// non-rational degree 2x2 B-spline over a 3x3 net, its `u`/`v` knot vectors given.
    fn wr100_surface(u: [f64; 6], v: [f64; 6]) -> Surface {
        let net = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.0, 0.5, 0.1, NOW),
                CPoint::new(0.0, 1.0, 0.0, NOW),
            ],
            vec![
                CPoint::new(0.5, 0.0, 0.1, NOW),
                CPoint::new(0.5, 0.5, 0.2, NOW),
                CPoint::new(0.5, 1.0, 0.1, NOW),
            ],
            vec![
                CPoint::new(1.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, 0.5, 0.1, NOW),
                CPoint::new(1.0, 1.0, 0.0, NOW),
            ],
        ];
        Surface::from(
            BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &net, &u, &v).expect("witness surface"),
        )
    }

    /// [`Surface::drop_curve`] (the public dispatch, not the private base) with the
    /// witness point curve at `(10, 10, 10)` over `domain` and a failure record.
    fn wr100_drop(
        k: &Kernel,
        surface: &Surface,
        domain: [f64; 4],
    ) -> (Result<PlaneDropCurve>, DropCurveFail<NoObject>) {
        let mut fail: DropCurveFail<NoObject> = DropCurveFail::default();
        let r = surface.drop_curve::<NoObject>(
            k,
            &Extent2d::from_bounds(domain[0], domain[1], domain[2], domain[3]),
            &point_curve(Point3::new(10.0, 10.0, 10.0)),
            &Extent1d::from_min_max(0.0, 1.0),
            1.0e-4,
            true,
            Some(DropFailRecord {
                fail: &mut fail,
                surface: None,
                curve: None,
            }),
            true,
        );
        (r, fail)
    }

    /// The V-degenerate witness: `sm_FixupKnotVector` collapses the `1e-15` span, so the
    /// natural domain is `[0,0,1,0]` (U length 1, V length 0), not a `1e-15` span. The
    /// natural lengths classify the degeneracy independently of the record's flags.
    #[test]
    fn wr100_v_domain_degeneracy_flag_reports_a_degenerate_v_surface() {
        let k = Kernel::default();
        let srf = wr100_surface(WR100_NORMAL_KNOTS, WR100_TINY_KNOTS);
        let nat = srf.natural_uv_domain_with_nurb(&k).expect("natural domain");
        assert_eq!((nat.x_length(), nat.y_length()), (1.0, 0.0));
        assert!(nat.x_length() >= EFF_ZERO);
        assert!(nat.y_length() < EFF_ZERO);

        let (r, fail) = wr100_drop(&k, &srf, [0.0, 1.0, 1.0, 1.0]);
        assert!(
            matches!(&r, Err(e) if e.intersect_failure().is_some() && e.sm_status() == Some(SM_ERR))
        );
        assert_eq!(
            fail.outcome,
            DropOutcome::Stopped(DropStop::DegenerateSurface)
        );
        assert_eq!(
            fail.create_path_type,
            CreateUvTrimCurvePathType::DegenSurfaceFail
        );
        assert_eq!((fail.degen_surf_u, fail.degen_surf_v), (0, 1));
    }

    /// The U-degenerate counterpart: U length 0 (degenerate) and V length 1, so with the
    /// fix the record's V flag is 0. The status and path were already `1034 / 17`:
    /// the U flag alone triggered the early exit; the wrong V flag only coincided.
    #[test]
    fn wr100_u_domain_degeneracy_keeps_its_status_and_clears_the_v_flag() {
        let k = Kernel::default();
        let srf = wr100_surface(WR100_TINY_KNOTS, WR100_NORMAL_KNOTS);
        let nat = srf.natural_uv_domain_with_nurb(&k).expect("natural domain");
        assert_eq!((nat.x_length(), nat.y_length()), (0.0, 1.0));
        assert!(nat.x_length() < EFF_ZERO);
        assert!(nat.y_length() >= EFF_ZERO);

        let (r, fail) = wr100_drop(&k, &srf, [1.0, 0.0, 1.0, 1.0]);
        assert!(
            matches!(&r, Err(e) if e.intersect_failure().is_some() && e.sm_status() == Some(SM_ERR))
        );
        assert_eq!(
            fail.outcome,
            DropOutcome::Stopped(DropStop::DegenerateSurface)
        );
        assert_eq!(
            fail.create_path_type,
            CreateUvTrimCurvePathType::DegenSurfaceFail
        );
        assert_eq!((fail.degen_surf_u, fail.degen_surf_v), (1, 0));
    }

    /// The positive control: both natural lengths are 1, so neither degeneracy applies
    /// (`1020 / 19` first-drop failure, both flags 0).
    #[test]
    fn wr100_normal_domain_is_unaffected_by_the_v_domain_fix() {
        let srf = wr100_surface(WR100_NORMAL_KNOTS, WR100_NORMAL_KNOTS);
        let k = Kernel::default();
        let nat = srf.natural_uv_domain_with_nurb(&k).expect("natural domain");
        assert_eq!((nat.x_length(), nat.y_length()), (1.0, 1.0));
        let (r, fail) = wr100_drop(&k, &srf, [0.0, 0.0, 1.0, 1.0]);
        // `FirstDropUncontainedFail` returns the (empty) output, not an error.
        assert!(r
            .expect("first drop failure returns the output")
            .uv_curves
            .is_empty());
        assert_eq!(
            (
                fail.outcome,
                fail.create_path_type,
                fail.degen_surf_u,
                fail.degen_surf_v,
            ),
            (
                DropOutcome::Stopped(DropStop::OutsideDomain),
                CreateUvTrimCurvePathType::FirstDropUncontainedFail,
                0,
                0
            )
        );
    }

    /// A plane patch over `[0, 2]^2` that is only `C0` in u across `u = 1`: the point
    /// `(x(u) + v / 2, stretch v, 0)` with `x = u` up to `u = 1` and `x = 1 + 3 (u - 1)`
    /// past it (cubic in u, the knot 1 three times; linear in v). `Su` is `(1, 0, 0)` before
    /// the line and `(3, 0, 0)` past it, and `Sv = (1/2, stretch, 0)` is not perpendicular
    /// to it.
    fn sheared_plane_with_a_c0_knot_line(stretch: f64) -> Surface {
        let net: Vec<Vec<CPoint>> = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 2.0, 3.0, 4.0]
            .iter()
            .map(|&x| {
                vec![
                    CPoint::new(x, 0.0, 0.0, NOW),
                    CPoint::new(x + 1.0, 2.0 * stretch, 0.0, NOW),
                ]
            })
            .collect();
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        let v = [0.0, 0.0, 2.0, 2.0];
        Surface::from(BSplineSurface::from_data(6, 1, 3, 1, 10, 3, &net, &u, &v).unwrap())
    }

    /// The straight line `(1.6 + 0.05 t, 0.2 + 0.5 t, 1e-7)`, `t` in `[0, 3]`, 1e-7 above
    /// [`sheared_plane_with_a_c0_knot_line`], and its exact UV curve there: `v = 0.2 +
    /// 0.5 t` and `x - v / 2 = 1.5 - 0.2 t`, which is `1` at `t = 2.5`. Before that the
    /// line is past `u = 1`, `u = 1 + (0.5 - 0.2 t) / 3`; after it `u = 1.5 - 0.2 t`.
    /// So the UV curve is two straight pieces that meet on the knot line at a corner:
    /// its tangent is `(-0.2 / 3, 0.5)` before `t = 2.5` and `(-0.2, 0.5)` after.
    /// On the surface stretched in v (`stretch`) the line is stretched with it, and its UV
    /// curve is the same.
    fn line_across_the_knot_line(t: f64, stretch: f64) -> (Point3, Point2) {
        let w = 1.5 - 0.2 * t;
        let u = if w > 1.0 { 1.0 + (w - 1.0) / 3.0 } else { w };
        (
            Point3::new(1.6 + 0.05 * t, stretch * (0.2 + 0.5 * t), 1e-7),
            Point2::new(u, 0.2 + 0.5 * t),
        )
    }

    /// [`line_across_the_knot_line`] at a third of the speed, `(1.35 - 0.05 t, 0.2 +
    /// 0.1 t, 1e-7)`, `t` in `[0, 3]`: its exact UV curve is `v = 0.2 + 0.1 t` and
    /// `x - v / 2 = 1.25 - 0.1 t`, which is `1` at `t = 2.5`. The 3D speed is
    /// `sqrt(0.05^2 + 0.1^2)`, so a `t` step of a few `1e-6` moves the line by well
    /// under the pole tolerance.
    fn slow_line_across_the_knot_line(t: f64) -> (Point3, Point2) {
        let u = 1.25 - 0.1 * t;
        let v = 0.2 + 0.1 * t;
        (Point3::new(1.35 - 0.05 * t, v, 1e-7), Point2::new(u, v))
    }

    /// WR-753 in the drop: where the dropped curve crosses a `C0` knot line of the
    /// surface its UV curve turns a corner, so the pieces end on the line, the one that
    /// arrives with the tangent of the side it came from and the one that leaves with
    /// that of the side it runs to. The line of [`line_across_the_knot_line`] is dropped
    /// as one span (the crossing is found inside it) and as two spans that meet at the
    /// crossing (its drop point there is a rounding error off the line). Either way the
    /// UV curve is the exact one: two straight pieces, their joint on `u = 1` at `t =
    /// 2.5`, with the two closed-form tangents there. The line is off the surface (by a
    /// tenth of the tolerance), so each tangent is dropped onto an offset of the surface,
    /// which has to answer from the side asked; and `Su . C'` is positive where the line
    /// runs to smaller u, so the side cannot be read from its sign.
    ///
    /// Upstream's pieces share one tangent at every joint. Dropped as one span, the
    /// line was halved towards the crossing and left a piece 1.8e-4 long across it;
    /// dropped as two, the second span started with the first one's tangent, and was
    /// halved the same way.
    ///
    /// On the surface stretched 20 times in v (strongly uneven: its UV tolerance in u is
    /// about 7 times the one in v), a curve knot whose drop point lies beside the line,
    /// within half the UV tolerance but past the parameter zero (1e-7 in u, 1.5e-6 in t
    /// before the crossing or 5e-7 after it; T-5017's edge curve has such knots), is folded:
    /// the walk runs on past it, so the UV curve is the same two pieces. Ending a span at
    /// that knot left a sliver piece between it and the line.
    #[test]
    fn a_dropped_curve_turns_its_corner_on_the_surfaces_c0_knot_line() {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 0.0, 2.0, 2.0);
        let interval = Extent1d::from_min_max(0.0, 3.0);
        let polyline = |knots: &[f64], stretch: f64| {
            let points: Vec<Point3> = knots
                .iter()
                .map(|&t| line_across_the_knot_line(t, stretch).0)
                .collect();
            let mut multiplicities = vec![1; knots.len()];
            multiplicities[0] = 2;
            multiplicities[knots.len() - 1] = 2;
            Curve::from(
                BSplineCurve::create_canonical(&CanonicalData {
                    dim: 3,
                    degree: 1,
                    control_points: &points,
                    form: BSplineCurveForm::Unspecified,
                    knot_multiplicities: &multiplicities,
                    knots,
                    knot_type: KnotType::Unspecified,
                    weights: None,
                    trim: None,
                })
                .unwrap(),
            )
        };
        for (what, stretch, knots) in [
            ("one span", 1.0, &[0.0, 3.0][..]),
            ("two spans", 1.0, &[0.0, 2.5, 3.0][..]),
            ("one span, stretched", 20.0, &[0.0, 3.0][..]),
            (
                "a knot just before the line",
                20.0,
                &[0.0, 2.5 - 1.5e-6, 3.0][..],
            ),
            (
                "a knot just past the line",
                20.0,
                &[0.0, 2.5 + 5e-7, 3.0][..],
            ),
        ] {
            let surface = sheared_plane_with_a_c0_knot_line(stretch);
            let curve = polyline(knots, stretch);
            let dropped = surface
                .drop_curve::<NoObject>(&k, &domain, &curve, &interval, 1e-6, true, None, true)
                .unwrap();
            assert_eq!(dropped.uv_curves.len(), 1, "{what}");
            assert!(dropped.max_approx_dev < 1e-6, "{what}: {dropped:?}");
            let uv = &dropped.uv_curves[0];

            // two pieces, their joint at the crossing and on the knot line
            let (knots, _) = uv.knots(&k, None).unwrap();
            assert_eq!(knots.len(), 3, "{what}: {knots:?}");
            let joint = knots[1];
            assert!((joint - 2.5).abs() < 1e-6, "{what}: {joint}");
            assert_eq!(uv.evaluate_point(&k, joint).unwrap().x, 1.0, "{what}");

            // the tangent of each side, in closed form
            let arriving = uv.evaluate(&k, joint, 1, false, true).unwrap()[1];
            let leaving = uv.evaluate(&k, joint, 1, true, true).unwrap()[1];
            for (side, got, want) in [
                ("arriving", arriving, [-0.2 / 3.0, 0.5]),
                ("leaving", leaving, [-0.2, 0.5]),
            ] {
                assert!(
                    (got.x - want[0]).abs() < 1e-9 && (got.y - want[1]).abs() < 1e-9,
                    "{what}, {side}: {got:?}"
                );
            }

            // the exact UV curve, to the parameter zero the joint is placed within
            for i in 0..=3000 {
                let t = f64::from(i) * 1e-3;
                let got = uv.evaluate_point(&k, t).unwrap();
                let want = line_across_the_knot_line(t, stretch).1;
                assert!(
                    (got.x - want.x).abs() < 1e-7 && (got.y - want.y).abs() < 1e-7,
                    "{what} at {t}: {got:?}, exact {want:?}"
                );
            }
        }
    }

    /// A closed rational B-spline cylinder of radius `r` about Z from `z = 0` to `h`,
    /// closed in U (`[0, 1]`) or V (`[0, 1]`) depending on `closed_in_v`, seam at
    /// `(r, 0, z)`.
    fn closed_cylinder_surface(r: f64, h: f64, closed_in_v: bool) -> Surface {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let ring = [
            (r, 0.0, 1.0),
            (r, r, w),
            (0.0, r, 1.0),
            (-r, r, w),
            (-r, 0.0, 1.0),
            (-r, -r, w),
            (0.0, -r, 1.0),
            (r, -r, w),
            (r, 0.0, 1.0),
        ];
        let closed_knots = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        let open_knots = vec![0.0, 0.0, h, h];
        let (net, p, q, u_knots, v_knots) = if closed_in_v {
            let net = [0.0, h]
                .into_iter()
                .map(|z| {
                    ring.iter()
                        .map(|&(x, y, wt)| CPoint::new(x * wt, y * wt, z * wt, wt))
                        .collect()
                })
                .collect();
            (net, 1, 2, open_knots, closed_knots)
        } else {
            let net = ring
                .iter()
                .map(|&(x, y, wt)| {
                    vec![
                        CPoint::new(x * wt, y * wt, 0.0, wt),
                        CPoint::new(x * wt, y * wt, h * wt, wt),
                    ]
                })
                .collect();
            (net, 2, 1, closed_knots, open_knots)
        };
        let nurb = crate::nurbs::srf_basic::Surface::new(net, p, q, u_knots, v_knots).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    #[test]
    fn crossing_a_closed_seam_splits_into_two_pieces_in_both_directions_and_axes() {
        let k = Kernel::default();
        let (r, h, d, a, tol) = (10.0, 40.0, 20.0, 3.0, 1e-6);

        for closed_in_v in [false, true] {
            let surface = closed_cylinder_surface(r, h, closed_in_v);
            let dom = surface.natural_uv_domain_with_nurb(&k).unwrap();
            for (y0, y1) in [(-a, a), (a, -a)] {
                let line = Curve::from(
                    BSplineCurve::create_line_segment(
                        3,
                        Point3::new(d, y0, 20.0),
                        Point3::new(d, y1, 20.0),
                    )
                    .unwrap(),
                );
                let ivl = line.natural_interval();
                let dropped = surface
                    .drop_and_trim_curve::<NoObject>(&k, &dom, &line, &ivl, tol, true, false, None)
                    .unwrap();
                assert_eq!(
                    dropped.uv_curves.len(),
                    2,
                    "closed_in_v={closed_in_v}, y={y0}->{y1}: expected 2 UV pieces"
                );
                let c0 = &dropped.uv_curves[0];
                let c1 = &dropped.uv_curves[1];
                let ivl0 = c0.natural_interval();
                let ivl1 = c1.natural_interval();
                assert!(
                    (ivl0.min() - ivl.min()).abs() < 1e-9
                        && (ivl0.max() - ivl1.min()).abs() < 1e-9
                        && (ivl1.max() - ivl.max()).abs() < 1e-9,
                    "pieces partition interval: {ivl0:?} and {ivl1:?}"
                );
                let end0 = c0.evaluate_point(&k, ivl0.max()).unwrap();
                let start1 = c1.evaluate_point(&k, ivl1.min()).unwrap();
                let (seam0, other0, seam1, other1) = if closed_in_v {
                    (end0.y, end0.x, start1.y, start1.x)
                } else {
                    (end0.x, end0.y, start1.x, start1.y)
                };
                assert!(
                    (seam0 - seam1).abs() > 0.99,
                    "opposite seam sides: end0={end0:?}, start1={start1:?}"
                );
                assert!(
                    (other0 - other1).abs() < 1e-6 && (other0 - 20.0).abs() < 1e-6,
                    "same height at seam: {other0} vs {other1}"
                );
                // Every sampled point lifts to the exact radial foot on the cylinder.
                for uv_c in &dropped.uv_curves {
                    let uivl = uv_c.natural_interval();
                    for i in 0..=10 {
                        let t = uivl.min() + (uivl.max() - uivl.min()) * (f64::from(i) / 10.0);
                        let uv = uv_c.evaluate_point(&k, t).unwrap();
                        let srf_pt = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                        let crv_pt = line.evaluate_point(&k, t).unwrap();
                        let rad = det::hypot(crv_pt.x, crv_pt.y);
                        let want = Point3::new(r * crv_pt.x / rad, r * crv_pt.y / rad, crv_pt.z);
                        assert!(
                            srf_pt.distance(want) < 5.0 * tol,
                            "closed_in_v={closed_in_v} at t={t}: {srf_pt:?} vs {want:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn crossing_a_closed_seam_twice_produces_three_pieces() {
        let k = Kernel::default();
        let surface = closed_cylinder_surface(10.0, 40.0, false);
        let dom = surface.natural_uv_domain_with_nurb(&k).unwrap();
        // Cubic curve in x = 20 with y control points (-2, +5, +5, -2): crosses y = 0 twice.
        let wave = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(20.0, -2.0, 10.0, NOW),
                    CPoint::new(20.0, 5.0, 16.0, NOW),
                    CPoint::new(20.0, 5.0, 24.0, NOW),
                    CPoint::new(20.0, -2.0, 30.0, NOW),
                ],
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let dropped = surface
            .drop_and_trim_curve::<NoObject>(
                &k,
                &dom,
                &wave,
                &wave.natural_interval(),
                1e-6,
                true,
                false,
                None,
            )
            .unwrap();
        assert_eq!(dropped.uv_curves.len(), 3, "two seam crossings -> 3 pieces");
        let ivls: Vec<_> = dropped
            .uv_curves
            .iter()
            .map(Curve::natural_interval)
            .collect();
        assert!(
            (ivls[0].min() - 0.0).abs() < 1e-9
                && (ivls[0].max() - ivls[1].min()).abs() < 1e-9
                && (ivls[1].max() - ivls[2].min()).abs() < 1e-9
                && (ivls[2].max() - 1.0).abs() < 1e-9,
            "pieces must partition [0, 1]: {ivls:?}"
        );
        // A refusal at the second seam or final flush must stop
        // the enclosing trace and preserve all pending diagnostics.
        let movement = IntersectFailure::MoveNotProved { budget: 0. };
        for (pieces, reason) in [
            (1, IntersectFailure::UvPolygonNotInDomain),
            (1, movement),
            (2, movement),
        ] {
            let mut fail = DropCurveFail::default();
            super::super::p2::REFUSE_AFTER_PIECE.set(Some((pieces, reason)));
            let refused = surface.drop_curve_base_in::<NoObject>(
                &k,
                &dom,
                &wave,
                &wave.natural_interval(),
                1e-6,
                true,
                Some(DropFailRecord {
                    fail: &mut fail,
                    surface: None,
                    curve: None,
                }),
                None,
                None,
                TraceOptions {
                    split_at_seams: true,
                    ..TraceOptions::default()
                },
            );
            assert_eq!(super::super::p2::REFUSE_AFTER_PIECE.take(), None);
            let err = refused.err().unwrap();
            let cause = if pieces == 1 && reason == movement {
                assert_eq!(
                    err.intersect_failure(),
                    Some(&IntersectFailure::BoundaryFixRefused)
                );
                err.cause().unwrap()
            } else {
                &err
            };
            assert_eq!(cause.intersect_failure(), Some(&reason));
            assert_eq!(fail.outcome.status(), cause.sm_status().unwrap());
            assert_ne!(fail.outcome, DropOutcome::Stopped(DropStop::OutsideDomain));
            assert!(matches!(fail.outcome, DropOutcome::Stopped(_)));
            assert_eq!(fail.create_path_type, CreateUvTrimCurvePathType::Unknown);
            assert!(fail.knots.len() >= 2);
            assert_eq!(fail.ctrl_poly.len(), 3 * (fail.knots.len() - 1) + 1);
            assert_eq!(fail.uv_curves.len(), pieces);
            assert_eq!(fail.knots.first(), Some(&ivls[pieces].min()));
            assert_eq!(fail.knots.last(), Some(&ivls[pieces].max()));
        }
        for pair in dropped.uv_curves.windows(2) {
            let end_prev = pair[0]
                .evaluate_point(&k, pair[0].natural_interval().max())
                .unwrap();
            let start_next = pair[1]
                .evaluate_point(&k, pair[1].natural_interval().min())
                .unwrap();
            assert!(
                (end_prev.x - start_next.x).abs() > 0.99
                    && (end_prev.y - start_next.y).abs() < 1e-6,
                "crossing must jump seam at matching height: {end_prev:?} -> {start_next:?}"
            );
        }
        for uv_c in &dropped.uv_curves {
            let uivl = uv_c.natural_interval();
            for i in 0..=10 {
                let t = uivl.min() + (uivl.max() - uivl.min()) * (f64::from(i) / 10.0);
                let uv = uv_c.evaluate_point(&k, t).unwrap();
                let srf_pt = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                let crv_pt = wave.evaluate_point(&k, t).unwrap();
                let rad = det::hypot(crv_pt.x, crv_pt.y);
                let want = Point3::new(10.0 * crv_pt.x / rad, 10.0 * crv_pt.y / rad, crv_pt.z);
                assert!(
                    srf_pt.distance(want) < 5e-6,
                    "double-crossing lift mismatch at t={t}: {srf_pt:?} vs {want:?}"
                );
            }
        }
    }

    #[test]
    fn sub_domain_and_non_seam_exit_do_not_wrap_or_leak_partial_pieces() {
        let k = Kernel::default();
        let surface = closed_cylinder_surface(10.0, 40.0, false);
        let full_dom = surface.natural_uv_domain_with_nurb(&k).unwrap();

        // 1. Half-cylinder sub-domain [0, 0.5]: u = 0 is a face boundary, not an interior seam.
        let half_dom = Extent2d::from_bounds(0.0, 0.0, 0.5, 40.0);
        let across_zero = Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(20.0, 2.0, 20.0),
                Point3::new(20.0, -2.0, 20.0),
            )
            .unwrap(),
        );
        let out_half = surface
            .drop_and_trim_curve::<NoObject>(
                &k,
                &half_dom,
                &across_zero,
                &across_zero.natural_interval(),
                1e-6,
                true,
                false,
                None,
            )
            .unwrap();
        assert!(
            out_half.uv_curves.is_empty(),
            "half-cylinder must not wrap across u = 0"
        );

        // 1b. Slightly inset domain [1e-8, 1.0]: u = 0 lies outside the working drop domain,
        // so wrapping must stay disabled (while the full-domain control still splits).
        let inset_dom = Extent2d::from_bounds(1e-8, 0.0, 1.0, 40.0);
        let out_inset = surface
            .drop_and_trim_curve::<NoObject>(
                &k,
                &inset_dom,
                &across_zero,
                &across_zero.natural_interval(),
                1e-6,
                true,
                false,
                None,
            )
            .unwrap();
        assert!(
            out_inset.uv_curves.is_empty(),
            "inset drop domain [1e-8, 1] must not wrap to u = 0 outside the domain"
        );
        let out_full_ctrl = surface
            .drop_and_trim_curve::<NoObject>(
                &k,
                &full_dom,
                &across_zero,
                &across_zero.natural_interval(),
                1e-6,
                true,
                false,
                None,
            )
            .unwrap();
        assert_eq!(
            out_full_ctrl.uv_curves.len(),
            2,
            "full-domain control must still split into 2 pieces across the seam"
        );

        // 2. Full cylinder, curve crosses the U seam and then exits the top (z = 45 > 40):
        // abandoning the trace must not leave the pre-seam piece behind.
        let exits_top = Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(20.0, -2.0, 25.0),
                Point3::new(20.0, 2.0, 45.0),
            )
            .unwrap(),
        );
        let out_exit = surface
            .drop_and_trim_curve::<NoObject>(
                &k,
                &full_dom,
                &exits_top,
                &exits_top.natural_interval(),
                1e-6,
                true,
                false,
                None,
            )
            .unwrap();
        assert!(
            out_exit.uv_curves.is_empty(),
            "exiting a non-seam boundary after crossing a seam must abandon atomically"
        );

        // 3. Full cylinder, curve crosses the U seam, reaches the top boundary (z = 40) at a
        // knot, and exits past z = 40 by less than `approx_tol_3d` (with 3D end gap >> tol):
        // the short-tail exit allowance must also roll back the pre-seam piece atomically.
        let short_exit_top = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(20.0, -2.0, 30.0, NOW),
                    CPoint::new(20.0, 2.0, 40.0, NOW),
                    CPoint::new(20.0, 2.0, 40.0 + 5e-7, NOW),
                ],
                1,
                vec![0.0, 0.0, 0.999_999, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let out_short_exit = surface
            .drop_and_trim_curve::<NoObject>(
                &k,
                &full_dom,
                &short_exit_top,
                &short_exit_top.natural_interval(),
                1e-6,
                true,
                false,
                None,
            )
            .unwrap();
        assert!(
            out_short_exit.uv_curves.is_empty(),
            "short-tail non-seam exit after crossing a seam must roll back partial pieces"
        );

        // 4. Single-piece `drop_curve_base` keeps its contract of never returning partial-interval
        // seam-split pieces (callers such as `srf_srf_intersection` expect each UV curve to cover
        // the whole interval).
        let out_base = surface
            .drop_curve_base::<NoObject>(
                &k,
                &full_dom,
                &across_zero,
                &across_zero.natural_interval(),
                1e-6,
                true,
                None,
            )
            .unwrap();
        assert!(
            out_base.uv_curves.is_empty(),
            "single-piece drop_curve_base must not split across a closed seam"
        );
    }

    #[test]
    fn seam_crossing_refuses_no_foot_probe_and_enforces_approx_tol_3d() {
        let k = Kernel::default();
        let surface = closed_cylinder_surface(10.0, 40.0, false);
        let dom = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let seam_wrap = SeamWrap::new(true, false, &dom, &dom);
        let tol = 1e-4;

        // 1. `drop_point_near_seam` holds every probe to `approx_tol_3d` (matching
        // `DropPt::set_properties`), rejecting a point displaced past the top rim by 2 * tol
        // along the cylinder axis (normal-line deviation = 2 * tol, drop distance = 0).
        let above_rim = Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(10.0, 0.0, 40.0 + 2.0 * tol),
                Point3::new(10.0, 0.1, 40.0 + 2.0 * tol),
            )
            .unwrap(),
        );
        let no_foot = drop_point_near_seam(
            &k,
            &surface,
            &dom,
            seam_wrap,
            &above_rim,
            0.0,
            Point2::new(0.0, 40.0),
            tol,
        )
        .unwrap();
        assert!(
            no_foot.is_none(),
            "normal-line deviation 2*tol must be rejected under approx_tol_3d: {no_foot:?}"
        );

        // 1b. Negative signed drop (`drop_param = -9` on the inward side of the radius-10
        // cylinder) keeps the same signed `max(1, drop_param) * approx_tol_3d = tol` gate
        // as `DropPt::set_properties`, rejecting a `2 * tol` residual.
        let inward_above_rim = Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(1.0, 0.0, 40.0 + 2.0 * tol),
                Point3::new(1.0, 0.1, 40.0 + 2.0 * tol),
            )
            .unwrap(),
        );
        let no_inward_foot = drop_point_near_seam(
            &k,
            &surface,
            &dom,
            seam_wrap,
            &inward_above_rim,
            0.0,
            Point2::new(0.0, 40.0),
            tol,
        )
        .unwrap();
        assert!(
            no_inward_foot.is_none(),
            "negative signed drop with 2*tol residual must be rejected: {no_inward_foot:?}"
        );

        // 2. A curve whose endpoints lie on opposite sides of the U seam at z = 20, but whose
        // midpoint probe (t = 0.5) rises to z = 45 above the cylinder top before returning to
        // cross the seam at z = 20: `drop_point_near_seam` returns `None` at t = 0.5, and
        // `seam_crossing` must return `None` rather than falling back to an unchecked residual.
        let detour = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(20.0, -1.0, 20.0, NOW),
                    CPoint::new(20.0, -0.4, 45.0, NOW),
                    CPoint::new(20.0, 0.0, 20.0, NOW),
                    CPoint::new(20.0, 1.0, 20.0, NOW),
                ],
                1,
                vec![0.0, 0.0, 0.5, 0.75, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let start_uv = drop_point_near_seam(
            &k,
            &surface,
            &dom,
            seam_wrap,
            &detour,
            0.0,
            Point2::new(0.99, 20.0),
            tol,
        )
        .unwrap()
        .expect("start endpoint must drop cleanly");
        let end_uv = drop_point_near_seam(
            &k,
            &surface,
            &dom,
            seam_wrap,
            &detour,
            1.0,
            Point2::new(0.01, 20.0),
            tol,
        )
        .unwrap()
        .expect("end endpoint must drop cleanly");
        let mut start = DropPt::new(0.0, Some(false));
        let crv0 = detour.evaluate(&k, 0.0, 2, false, true).unwrap();
        for (dst, src) in start.crv_pd.iter_mut().zip(crv0.iter()) {
            *dst = *src;
        }
        start.uv_pd[0] = start_uv;
        let mut offset = DropOffset::new(0.0, SS_NONE);
        let status = start
            .set_properties(&k, &surface, &mut offset, SS_NONE, tol, &dom, false)
            .unwrap();
        assert_eq!(status, PointOutcome::Success);

        let crossing = seam_crossing(
            &k,
            &surface,
            &mut offset,
            SS_NONE,
            &dom,
            seam_wrap,
            SurfParamType::U,
            &detour,
            tol,
            true,
            &start,
            1.0,
            end_uv,
        )
        .unwrap();
        assert!(
            crossing.is_none(),
            "seam_crossing must reject a bracket whose probe has no normal foot: {crossing:?}"
        );
    }

    #[test]
    fn seam_touch_at_knot_and_doubly_closed_single_axis_wrap() {
        let k = Kernel::default();
        let surface = closed_cylinder_surface(10.0, 40.0, false);
        let dom = surface.natural_uv_domain_with_nurb(&k).unwrap();

        // 1. V-shaped polyline approaching the U seam transversely (~76 deg > 30 deg dead
        // band) from y < 0 (u near 1.0), touching the seam at its interior knot t = 0.5, and
        // turning back into y < 0: the incoming tangent classifies the knot as leaving, but
        // the outgoing tangent points back into the arriving chart, so the drop must stay on
        // the arriving side without wrapping to u = 0.
        let bounce = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(20.0, -4.0, 19.0, NOW),
                    CPoint::new(20.0, 0.0, 20.0, NOW),
                    CPoint::new(20.0, -4.0, 21.0, NOW),
                ],
                1,
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let out_bounce = surface
            .drop_and_trim_curve::<NoObject>(
                &k,
                &dom,
                &bounce,
                &bounce.natural_interval(),
                1e-6,
                true,
                false,
                None,
            )
            .unwrap();
        assert_eq!(
            out_bounce.uv_curves.len(),
            2,
            "touch-and-turn at seam knot flushes at the corner knot on the arriving chart: {:?}",
            out_bounce.uv_curves.len()
        );
        let ivl0 = out_bounce.uv_curves[0].natural_interval();
        let ivl1 = out_bounce.uv_curves[1].natural_interval();
        assert!(
            (ivl0.min() - 0.0).abs() < 1e-9
                && (ivl0.max() - 0.5).abs() < 1e-9
                && (ivl1.min() - 0.5).abs() < 1e-9
                && (ivl1.max() - 1.0).abs() < 1e-9,
            "touch-and-turn must partition [0, 1] at the corner knot 0.5: {ivl0:?}, {ivl1:?}"
        );
        let arrive_uv = out_bounce.uv_curves[0]
            .evaluate_point(&k, ivl0.max())
            .unwrap();
        let depart_uv = out_bounce.uv_curves[1]
            .evaluate_point(&k, ivl1.min())
            .unwrap();
        assert!(
            (arrive_uv.x - 1.0).abs() < 1e-9
                && (depart_uv.x - 1.0).abs() < 1e-9
                && (arrive_uv.y - depart_uv.y).abs() < 1e-6,
            "touch-and-turn must stay on u = 1.0 without wrapping to u = 0: {arrive_uv:?} -> {depart_uv:?}"
        );
        for uv_c in &out_bounce.uv_curves {
            let uivl = uv_c.natural_interval();
            for i in 0..=10 {
                let t = uivl.min() + (uivl.max() - uivl.min()) * (f64::from(i) / 10.0);
                let uv = uv_c.evaluate_point(&k, t).unwrap();
                assert!(
                    uv.x > 0.5,
                    "touch-and-turn at t={t} must stay on the u -> 1 side, got {uv:?}"
                );
                let srf_pt = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                let crv_pt = bounce.evaluate_point(&k, t).unwrap();
                let rad = det::hypot(crv_pt.x, crv_pt.y);
                let want = Point3::new(10.0 * crv_pt.x / rad, 10.0 * crv_pt.y / rad, crv_pt.z);
                assert!(
                    srf_pt.distance(want) < 5e-6,
                    "touch-and-turn lift mismatch at t={t}: {srf_pt:?} vs {want:?}"
                );
            }
        }

        // 2. Doubly closed seam wrap: a U-seam event at (UMax, VMax - delta) where V's root
        // occurs at a later source parameter (even when `delta <= other_zero` with small `v'`,
        // or inside V's zone band) must wrap ONLY U, leaving V unchanged so arriving and
        // departing UVs name the same 3D point; only a simultaneous corner crossing (both
        // roots within `t_zero` of `pt.t`) wraps both axes.
        let both_wrap = SeamWrap::new(true, true, &dom, &dom);
        let t_zero = EFF_ZERO_PARAM * 2.0;
        let delta = 1e-4;
        let mut pt = DropPt::new(0.5, Some(false));
        pt.uv_pd[0] = Point2::new(1.0, 40.0 - delta);
        pt.uv_pd[1] = Vec2::new(1.0, 1.0);
        pt.on_pole = Some(false);
        pt.leaving_domain = Some(true);
        let (arr, dep, crossed) = both_wrap
            .exit_crossing(&k, &surface, &pt, &dom, 1e-3, 1e-3, t_zero)
            .unwrap()
            .expect("U exit must be recognized");
        assert_eq!(crossed, CrossedSeam { u: true, v: false });
        assert_eq!(arr, Point2::new(1.0, 40.0 - delta));
        assert_eq!(dep, Point2::new(0.0, 40.0 - delta));
        assert_eq!(
            both_wrap
                .wrap_for_outgoing(
                    &k,
                    &surface,
                    &dom,
                    &bounce,
                    0.5,
                    1.0,
                    arr,
                    Vec2::new(1.0, 1.0),
                    1e-6,
                    1e-6,
                    1e-6,
                    crossed,
                )
                .unwrap(),
            Some(Point2::new(0.0, 40.0 - delta))
        );
        // Outgoing tangent turning back into the arriving chart must not wrap.
        assert_eq!(
            both_wrap
                .wrap_for_outgoing(
                    &k,
                    &surface,
                    &dom,
                    &bounce,
                    0.5,
                    1.0,
                    arr,
                    Vec2::new(-1.0, 1.0),
                    1e-6,
                    1e-6,
                    1e-6,
                    crossed,
                )
                .unwrap(),
            None
        );

        // 2b. Proximity-only trap: V lies within `other_zero` (`1e-8`) of VMax with positive
        // `dv/dt = 1e-6`, so V's actual crossing parameter is `t + 0.01 >> t + t_zero`.
        // `exit_crossing` must wrap ONLY U and leave V unwrapped until its own crossing.
        pt.uv_pd[0] = Point2::new(1.0, 40.0 - 1e-8);
        pt.uv_pd[1] = Vec2::new(1.0, 1e-6);
        let (arr_later, dep_later, crossed_later) = both_wrap
            .exit_crossing(&k, &surface, &pt, &dom, 1e-3, 1e-3, t_zero)
            .unwrap()
            .expect("U exit must be recognized");
        assert_eq!(crossed_later, CrossedSeam { u: true, v: false });
        assert_eq!(arr_later, Point2::new(1.0, 40.0 - 1e-8));
        assert_eq!(dep_later, Point2::new(0.0, 40.0 - 1e-8));

        // 3. Zero first-order outgoing U tangent at a curve knot: distinguish a second-order
        // crossing (`y = +(t - 0.5)^2`, crosses to the `u = 0` side) from its mirror-image
        // second-order bounce (`y = -(t - 0.5)^2`, stays on the `u = 1` side).
        for (is_crossing, end_y) in [(true, 4.0_f64), (false, -4.0_f64)] {
            let curve_2nd = Curve::from(BSplineCurve::from_nurb(
                NurbCurve::new(
                    vec![
                        CPoint::new(20.0, -4.0, 19.0, NOW),
                        CPoint::new(20.0, -2.0, 19.5, NOW),
                        CPoint::new(20.0, 0.0, 20.0, NOW),
                        CPoint::new(20.0, 0.0, 21.0, NOW),
                        CPoint::new(20.0, end_y, 22.0, NOW),
                    ],
                    2,
                    vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
                )
                .unwrap(),
                3,
                false,
            ));
            let dropped = surface
                .drop_and_trim_curve::<NoObject>(
                    &k,
                    &dom,
                    &curve_2nd,
                    &curve_2nd.natural_interval(),
                    1e-6,
                    true,
                    false,
                    None,
                )
                .unwrap();
            assert_eq!(
                dropped.uv_curves.len(),
                2,
                "is_crossing={is_crossing}: expected 2 UV pieces split at knot 0.5"
            );
            let ivl0 = dropped.uv_curves[0].natural_interval();
            let ivl1 = dropped.uv_curves[1].natural_interval();
            assert!(
                (ivl0.min() - 0.0).abs() < 1e-9
                    && (ivl0.max() - 0.5).abs() < 1e-9
                    && (ivl1.min() - 0.5).abs() < 1e-9
                    && (ivl1.max() - 1.0).abs() < 1e-9,
                "is_crossing={is_crossing}: pieces must partition [0, 1] at 0.5: {ivl0:?}, {ivl1:?}"
            );
            let arrive = dropped.uv_curves[0].evaluate_point(&k, ivl0.max()).unwrap();
            let depart = dropped.uv_curves[1].evaluate_point(&k, ivl1.min()).unwrap();
            assert!(
                (arrive.x - 1.0).abs() < 1e-9,
                "is_crossing={is_crossing}: arriving piece must end on u = 1.0, got {arrive:?}"
            );
            if is_crossing {
                assert!(
                    depart.x.abs() < 1e-9,
                    "second-order crossing must wrap departing piece to u = 0.0, got {depart:?}"
                );
                let after = dropped.uv_curves[1].evaluate_point(&k, 0.75).unwrap();
                assert!(
                    after.x < 0.5,
                    "second-order crossing must stay on the u > 0 side, got {after:?}"
                );
            } else {
                assert!(
                    (depart.x - 1.0).abs() < 1e-9,
                    "second-order bounce must stay on u = 1.0, got {depart:?}"
                );
                let after = dropped.uv_curves[1].evaluate_point(&k, 0.75).unwrap();
                assert!(
                    after.x > 0.5,
                    "second-order bounce must stay on the u < 1 side, got {after:?}"
                );
            }
            for uv_c in &dropped.uv_curves {
                let uivl = uv_c.natural_interval();
                for i in 0..=10 {
                    let t = uivl.min() + (uivl.max() - uivl.min()) * (f64::from(i) / 10.0);
                    let uv = uv_c.evaluate_point(&k, t).unwrap();
                    let srf_pt = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                    let crv_pt = curve_2nd.evaluate_point(&k, t).unwrap();
                    let rad = det::hypot(crv_pt.x, crv_pt.y);
                    let want = Point3::new(10.0 * crv_pt.x / rad, 10.0 * crv_pt.y / rad, crv_pt.z);
                    assert!(
                        srf_pt.distance(want) < 5e-6,
                        "is_crossing={is_crossing} lift mismatch at t={t}: {srf_pt:?} vs {want:?}"
                    );
                }
            }
        }

        // 4. Shallow transverse crossing (~26.6 deg, inside `DropPt::set_properties`'s 30 deg
        // dead band) whose interior curve knot lands directly on the seam at t = 0.5: must
        // split into 2 UV pieces meeting on opposite seam sides just like a crossing between
        // knots.
        let shallow_knot = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(20.0, -0.5, 19.0, NOW),
                    CPoint::new(20.0, 0.0, 20.0, NOW),
                    CPoint::new(20.0, 0.5, 21.0, NOW),
                ],
                1,
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let out_shallow = surface
            .drop_and_trim_curve::<NoObject>(
                &k,
                &dom,
                &shallow_knot,
                &shallow_knot.natural_interval(),
                1e-6,
                true,
                false,
                None,
            )
            .unwrap();
        assert_eq!(
            out_shallow.uv_curves.len(),
            2,
            "shallow crossing at knot t=0.5 must split into 2 pieces"
        );
        let sivl0 = out_shallow.uv_curves[0].natural_interval();
        let sivl1 = out_shallow.uv_curves[1].natural_interval();
        assert!(
            (sivl0.min() - 0.0).abs() < 1e-9
                && (sivl0.max() - 0.5).abs() < 1e-9
                && (sivl1.min() - 0.5).abs() < 1e-9
                && (sivl1.max() - 1.0).abs() < 1e-9,
            "shallow knot crossing must partition [0, 1] at 0.5: {sivl0:?}, {sivl1:?}"
        );
        let s_arr = out_shallow.uv_curves[0]
            .evaluate_point(&k, sivl0.max())
            .unwrap();
        let s_dep = out_shallow.uv_curves[1]
            .evaluate_point(&k, sivl1.min())
            .unwrap();
        assert!(
            (s_arr.x - 1.0).abs() < 1e-9
                && s_dep.x.abs() < 1e-9
                && (s_arr.y - 20.0).abs() < 1e-6
                && (s_dep.y - 20.0).abs() < 1e-6,
            "shallow knot crossing must jump seam cleanly: {s_arr:?} -> {s_dep:?}"
        );

        // 5. `snapped_exit_crossing` must re-check `max(1, drop_to_surf) * approx_tol_3d` at
        // the snapped seam UV and reject an endpoint whose snap violates that gate.
        let seam_wrap = SeamWrap::new(true, false, &dom, &dom);
        let mut off_seam_pt = DropPt::new(0.5, Some(false));
        off_seam_pt.crv_pd[0] = Point3::new(20.0, -0.05, 20.0);
        off_seam_pt.crv_pd[1] = Vec3::new(0.0, 1.0, 0.0);
        off_seam_pt.uv_pd[0] = Point2::new(1.0 - 4e-4, 20.0);
        off_seam_pt.uv_pd[1] = Vec2::new(1.0, 0.0);
        off_seam_pt.on_pole = Some(false);
        off_seam_pt.leaving_domain = Some(true);
        let mut offset = DropOffset::new(0.0, SS_NONE);
        let rejected = seam_wrap
            .snapped_exit_crossing(
                &k,
                &surface,
                &mut offset,
                SS_NONE,
                &off_seam_pt,
                &dom,
                1e-3,
                1e-3,
                1e-6,
                t_zero,
            )
            .unwrap();
        assert!(
            rejected.is_none(),
            "snapped_exit_crossing must reject a snap whose stored UV fails approx_tol_3d: {rejected:?}"
        );
    }

    /// The plane `(u, v, 0)` over `[0, 3] x [0, 1]` as a bilinear B-spline patch, so its
    /// drop is the general one (a `Plane` maps a curve onto itself without tracing it).
    fn bilinear_plane() -> Surface {
        let net: Vec<Vec<CPoint>> = [0.0, 3.0]
            .iter()
            .map(|&x| vec![CPoint::new(x, 0.0, 0.0, NOW), CPoint::new(x, 1.0, 0.0, NOW)])
            .collect();
        let u = [0.0, 0.0, 3.0, 3.0];
        let v = [0.0, 0.0, 1.0, 1.0];
        Surface::from(BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &u, &v).unwrap())
    }

    /// The B-spline of `degree` through the Bezier pieces of `points` over `knots`, each
    /// interior knot of multiplicity `degree`.
    fn bezier_pieces(degree: usize, points: &[Point3], knots: &[f64]) -> Curve {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let mut multiplicities = vec![degree; knots.len()];
        multiplicities[0] = degree + 1;
        multiplicities[knots.len() - 1] = degree + 1;
        Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree,
                control_points: points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &multiplicities,
                knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        )
    }

    #[test]
    fn equal_corner_drops_do_not_prove_a_constant_foot() {
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0., 0., 1., 1.);
        for upper in [false, true] {
            let corner = if upper { domain.max() } else { domain.min() };
            let at = |t| {
                let mut p = DropPt::new(t, Some(false));
                p.uv_pd[0] = corner;
                p
            };
            let behind = |middle: f64| {
                let point = |x: f64, y: f64| {
                    if upper {
                        Point3::new(1. - x, 1. - y, 0.)
                    } else {
                        Point3::new(x, y, 0.)
                    }
                };
                let c = bezier_pieces(
                    2,
                    &[point(-1., -2.), point(middle, -1.5), point(-1., -1.)],
                    &[0., 1.],
                );
                stays_at_corner(&k, &plane(), &c, &domain, &at(0.), &at(1.))
            };
            assert!(behind(-1.));
            // x(.5) = 1 for the lower corner. The foot leaves the
            // corner and runs along the edge before coming back.
            assert!(!behind(3.));
        }
    }

    /// A span leaving a knot where the curve slows down. The polyline `(0, 0.5, 0)`,
    /// `(1, 0.5, 0)`, `(2, 0.5, 0)` with knots `0`, `0.2`, `1.2` runs at speed 5, then at
    /// speed 1: one straight line whose parameterisation is not `C1` at `t = 0.2`. On
    /// [`bilinear_plane`] its exact UV curve is `u = 5 t`, then `u = 0.8 + t`, with `v = 0.5`,
    /// and each span's Hermite is that curve once its end tangents are the curve's own.
    /// Upstream started the span after the knot with the tangent the span before arrived
    /// with, `u' = 5` against `1`. A Hermite with `u' = 5` at its start, `1` at its end and a
    /// chord of `1` per unit parameter has the derivative `12 s^2 - 16 s + 5` (Bernstein
    /// coefficients `5`, `-3`, `1`), least `-1/3` at `s = 2/3`: it runs back inside itself at
    /// any length, and is kept once short enough to pass the distance test.
    #[test]
    fn a_drop_span_leaving_a_curve_knot_where_the_curve_slows_starts_with_the_speed_ahead() {
        let k = Kernel::default();
        let surface = bilinear_plane();
        let domain = Extent2d::from_bounds(0.0, 0.0, 3.0, 1.0);
        let interval = Extent1d::from_min_max(0.0, 1.2);
        let points = [0.0, 1.0, 2.0].map(|x| Point3::new(x, 0.5, 0.0));
        let curve = bezier_pieces(1, &points, &[0.0, 0.2, 1.2]);
        let dropped = surface
            .drop_curve::<NoObject>(&k, &domain, &curve, &interval, 1e-3, true, None, true)
            .unwrap();
        assert_eq!(dropped.uv_curves.len(), 1, "{dropped:?}");
        let uv = &dropped.uv_curves[0];
        let exact = |t: f64| if t <= 0.2 { 5.0 * t } else { 0.8 + t };
        let (mut least, mut worst) = (f64::MAX, 0.0_f64);
        for i in 0..=12_000 {
            let t = f64::from(i) * 1e-4;
            let d = uv.evaluate(&k, t, 1, true, true).unwrap();
            least = least.min(d[1].x);
            worst = worst
                .max((d[0].x - exact(t)).abs())
                .max((d[0].y - 0.5).abs());
        }
        assert!(
            least > 0.0 && worst < 1e-12,
            "least u' {least} (the fold's is -1/3), {worst} off the exact UV curve"
        );
        assert_eq!(uv.knots(&k, None).unwrap().0, vec![0.0, 0.2, 1.2]);
    }

    /// Two knots of the dropped curve all but on one another, inside it: the parabola
    /// `u = t`, `v = t^2 / 8` on [`bilinear_plane`], in pieces with knots at `1` and `1 + gap`.
    /// A span between them has its four control points within `gap`, which
    /// `SmBSplineCurve::Test #15` refuses under its pole tolerance of `1e-6`: where the two are
    /// one but for rounding, a tenth of that, the walk runs on past the second knot. Farther
    /// apart both knots stay, also just inside the pole tolerance (solidcraft#39078), and so do
    /// two close ones where the curve changes speed at the second.
    #[test]
    fn two_curve_knots_all_but_on_one_another_leave_no_sliver_span() {
        let k = Kernel::default();
        let surface = bilinear_plane();
        let domain = Extent2d::from_bounds(0.0, 0.0, 3.0, 1.0);
        let interval = Extent1d::from_min_max(0.0, 2.0);
        let trim = |gap: f64, end: f64| {
            // `t^2` over `[a, b]` has the Bernstein coefficients `a^2`, `a b`, `b^2`
            let at = |x: f64, a: f64, b: f64| Point3::new(x, a * b / 8.0, 0.0);
            let near = 1.0 + gap;
            let points = [
                at(0.0, 0.0, 0.0),
                at(0.5, 0.0, 1.0),
                at(1.0, 1.0, 1.0),
                at(1.0 + gap / 2.0, 1.0, near),
                at(near, near, near),
                at((near + end) / 2.0, near, 2.0),
                at(end, 2.0, 2.0),
            ];
            let curve = bezier_pieces(2, &points, &[0.0, 1.0, near, 2.0]);
            let dropped = surface
                .drop_curve::<NoObject>(&k, &domain, &curve, &interval, 1e-5, true, None, true)
                .unwrap();
            assert_eq!(dropped.uv_curves.len(), 1, "{dropped:?}");
            let uv = &dropped.uv_curves[0];
            let worst = (0..=2000)
                .map(|i| {
                    let t = f64::from(i) * 1e-3;
                    let u = if t <= near {
                        t
                    } else {
                        end - (end - near) * (2.0 - t) / (2.0 - near)
                    };
                    let p = uv.evaluate_point(&k, t).unwrap();
                    (p.x - u).abs().max((p.y - t * t / 8.0).abs())
                })
                .fold(0.0_f64, f64::max);
            assert!(worst < 1e-6, "{worst} off the exact UV curve");
            uv.knots(&k, None).unwrap().0
        };
        for gap in [4e-9, 5e-8] {
            let knots = trim(gap, 2.0);
            assert!(knots.contains(&1.0), "{gap}: {knots:?}");
            assert!(
                knots.windows(2).all(|w| w[1] - w[0] > 1e-6),
                "{gap}: {knots:?}"
            );
        }
        for (gap, end) in [(1e-3, 2.0), (9.7e-7, 2.0), (5e-7, 2.0), (5e-8, 3.0)] {
            let knots = trim(gap, end);
            assert!(
                knots.contains(&1.0) && knots.contains(&(1.0 + gap)),
                "{gap}: {knots:?}"
            );
        }
    }

    /// Guards the start's boundary state, which stays the walk's: a full re-drop of the start
    /// loses the trim. A curve along the side `v = 0` of
    /// [`bilinear_plane`]: the straight quadratic `(0, 0)` to `(1, 0)` over `t` in `[0, 1]`,
    /// speed 1, then the quadratic `(1, 0)`, `(1.002, -1.4e-3)`, `(2, 0)` over `[1, 2]`, which
    /// leaves the knot at velocity `(4e-3, -2.8e-3)`, 35 degrees out of the domain, and stays
    /// within `7e-4` of the side (`y = -2.8e-3 s (1 - s)`), inside the tolerance of `1e-3`. Its
    /// trim runs along the side over the whole interval, to `(2, 0)`. Taking the boundary
    /// state of the start dropped again with the derivative ahead, and not only its tangent,
    /// marks it as leaving the domain, and the walk gives the whole curve up.
    #[test]
    fn a_drop_along_the_domains_side_goes_on_past_a_curve_knot_that_turns_out_of_it() {
        let k = Kernel::default();
        let surface = bilinear_plane();
        let domain = Extent2d::from_bounds(0.0, 0.0, 3.0, 1.0);
        let interval = Extent1d::from_min_max(0.0, 2.0);
        let points = [
            (0.0, 0.0),
            (0.5, 0.0),
            (1.0, 0.0),
            (1.002, -1.4e-3),
            (2.0, 0.0),
        ]
        .map(|(x, y)| Point3::new(x, y, 0.0));
        let curve = bezier_pieces(2, &points, &[0.0, 1.0, 2.0]);
        let tol = 1e-3;
        let dropped = surface
            .drop_curve::<NoObject>(&k, &domain, &curve, &interval, tol, true, None, true)
            .unwrap();
        assert_eq!(dropped.uv_curves.len(), 1, "{dropped:?}");
        let uv = &dropped.uv_curves[0];
        let ivl = uv.natural_interval();
        assert_eq!((ivl.min(), ivl.max()), (0.0, 2.0));
        let end = uv.evaluate_point(&k, 2.0).unwrap();
        assert!(
            (end.x - 2.0).abs() < 1e-9 && end.y.abs() < 1e-9,
            "ends at {end:?}"
        );
        for i in 0..=2000 {
            let t = f64::from(i) * 1e-3;
            let p = uv.evaluate_point(&k, t).unwrap();
            let c = curve.evaluate_point(&k, t).unwrap();
            assert!(
                det::hypot(p.x - c.x, p.y - c.y) <= tol,
                "at {t}: uv {p:?}, curve {c:?}"
            );
        }
    }

    /// A knot on a side of the domain keeps its tangent. The polyline `(0, 0, 0)`, `(1, 0, 0)`,
    /// `(1, 0, 1)` with knots `0`, `1`, `2` on the plane `(u, 0, v)` over `[0, 3] x [0, 2]` made
    /// by extrusion, a surface whose boundary fix-up has no bound (`boundary_moves`), runs along
    /// the side `v = 0` and turns 90 degrees into the domain at `t = 1`, at speed 1 throughout.
    /// With the derivative ahead the one span from the knot is exact, so it is not halved, and
    /// the fix-up then moves the control point beside the knot, `(1, 1/3)`, onto the side: the
    /// trim starts at speed 0 and is `s (1 - s)^2` behind the curve, `4/27` at `s = 1/3`, against
    /// a tolerance of `1e-3`. With the tangent the span arrives with, `(1, 0)`, the Hermite of a
    /// span of length `L` is off by `L s (1 - s)^2` in both `u` and `v` before the fix-up and
    /// the same after it: halving stops at `L = 1/256`, where that is `sqrt(2) 4/27/256`,
    /// `8.2e-4`.
    #[test]
    fn a_drop_turning_off_the_domains_side_at_a_curve_knot_stays_within_the_tolerance() {
        use crate::surface::surf_of_extrusion::SurfOfExtrusion;
        let k = Kernel::default();
        let points = [0.0, 3.0].map(|x| Point3::new(x, 0.0, 0.0));
        let domain = Extent2d::from_bounds(0.0, 0.0, 3.0, 2.0);
        let mut extrusion = SurfOfExtrusion::new(
            &k,
            bezier_pieces(1, &points, &[0.0, 3.0]),
            Point3::ZERO,
            Vec3::new(0.0, 0.0, 1.0),
            domain,
            false,
        )
        .unwrap();
        extrusion.make_nurb(&k).unwrap();
        let surface = Surface::from(extrusion);
        let interval = Extent1d::from_min_max(0.0, 2.0);
        let points = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)].map(|(x, z)| Point3::new(x, 0.0, z));
        let curve = bezier_pieces(1, &points, &[0.0, 1.0, 2.0]);
        let tol = 1e-3;
        let dropped = surface
            .drop_curve::<NoObject>(&k, &domain, &curve, &interval, tol, true, None, true)
            .unwrap();
        assert_eq!(dropped.uv_curves.len(), 1, "{dropped:?}");
        let uv = &dropped.uv_curves[0];
        let mut worst = (0.0_f64, 0.0);
        for i in 0..=40_000 {
            let t = f64::from(i) * 5e-5;
            let p = uv.evaluate_point(&k, t).unwrap();
            let c = curve.evaluate_point(&k, t).unwrap();
            let s = surface.evaluate_point(&k, Point2::new(p.x, p.y)).unwrap();
            if s.distance(c) > worst.0 {
                worst = (s.distance(c), t);
            }
        }
        assert!(worst.0 <= tol, "{} off the curve at {}", worst.0, worst.1);
    }

    /// A rational patch that runs out to a point: cubic in u over `[0, 1]`, a rational
    /// quadratic in v over `[0, 1]`, its column at `u = 0` collapsed to `(0, 0, 5)` but for
    /// a spread of `2 * spread` across v (the rounding a fillet that runs out to a point
    /// keeps in its control points), so its first v derivative there is tiny but not zero.
    /// Its side `v = 0` is the straight line `(2 u, -u, 5)` from the collapsed side.
    fn run_out_patch(spread: f64) -> Surface {
        let w = 0.8;
        let net: Vec<Vec<CPoint>> = (0..4)
            .map(|i| {
                let s = f64::from(i) / 3.0;
                let x = 2.0 * s;
                let (a, h) = if i == 0 { (spread, 0.0) } else { (s, 0.3 * s) };
                vec![
                    CPoint::new(x, -a, 5.0, 1.0),
                    CPoint::new(x * w, 0.0, (5.0 + h) * w, w),
                    CPoint::new(x, a, 5.0, 1.0),
                ]
            })
            .collect();
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let v = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let nurb = crate::nurbs::srf_basic::Surface::new(net, 3, 2, u, v).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// A trim edge into a collapsed side that is not exactly one point (B13). The side
    /// `v = 0` of [`run_out_patch`], as the straight line from the collapsed point
    /// `(0, 0, 5)` to `(2, -1, 5)`, is dropped both ways. At the collapsed side every v is
    /// the same point within the spread, and the v component of the UV tangent there is
    /// unbounded (`S_v` is about the spread), so a span's Hermite polygon at that end ran
    /// hundreds of domains out in v while only its ends were clamped. Every control point
    /// of the dropped UV curve lies in the domain, and the curve maps onto the line within
    /// the tolerance.
    #[test]
    fn a_drop_from_a_nearly_collapsed_side_keeps_its_polygon_in_the_domain() {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let k = Kernel::default();
        let tol = 1e-6;
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let pole = Point3::new(0.0, 0.0, 5.0);
        let far = Point3::new(2.0, -1.0, 5.0);
        let surface = run_out_patch(2e-12);
        for (what, a, b) in [("from the side", pole, far), ("into the side", far, pole)] {
            let line = Curve::from(
                BSplineCurve::create_canonical(&CanonicalData {
                    dim: 3,
                    degree: 1,
                    control_points: &[a, b],
                    form: BSplineCurveForm::Unspecified,
                    knot_multiplicities: &[2, 2],
                    knots: &[0.0, 1.0],
                    knot_type: KnotType::Unspecified,
                    weights: None,
                    trim: None,
                })
                .unwrap(),
            );
            let dropped = surface
                .drop_curve::<NoObject>(&k, &domain, &line, &interval, tol, true, None, true)
                .unwrap();
            assert!(!dropped.uv_curves.is_empty(), "{what}: {dropped:?}");
            for uv in &dropped.uv_curves {
                let crate::curve::curve::CurveKind::BSpline(bsp) = uv.kind() else {
                    panic!("{what}: {uv:?}");
                };
                for p in bsp.control_points().unwrap() {
                    let w = if p.w == NOW { 1.0 } else { p.w };
                    let (u, v) = (p.x / w, p.y / w);
                    assert!(
                        (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v),
                        "{what}: control point ({u}, {v}) outside the domain"
                    );
                }
                let (t0, t1) = {
                    let (knots, _) = uv.knots(&k, None).unwrap();
                    (knots[0], knots[knots.len() - 1])
                };
                for i in 0..=1000 {
                    let t = t0 + (t1 - t0) * f64::from(i) / 1000.0;
                    let q = uv.evaluate_point(&k, t).unwrap();
                    let s = surface.evaluate_point(&k, Point2::new(q.x, q.y)).unwrap();
                    // distance to the segment a b
                    let ab = b - a;
                    let f = ((s - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
                    let off = s.distance(a + ab * f);
                    assert!(off <= tol, "{what}: {off} off the line at t = {t} ({q:?})");
                }
            }
        }
    }

    #[test]
    fn accepted_pole_span_stays_within_the_tested_tolerance_after_emission() {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;

        use super::super::p2::{add_to_curve_bounded, flush_curve_bounded};

        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let eps = 2e-12;
        let tol = 1e-6;

        // S(u,v)=(u,(eps+u)*v,0), so the u=0 side is nearly collapsed.
        let net = [0.0, 0.5, 1.0]
            .map(|u| {
                [0.0, 0.5, 1.0]
                    .map(|v| CPoint::new(u, (eps + u) * v, 0.0, 1.0))
                    .to_vec()
            })
            .to_vec();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let nurbs = crate::nurbs::srf_basic::Surface::new(net, 2, 2, knots.clone(), knots).unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(nurbs, false));

        // u(t)=t and v(t) has cubic Bézier controls [0.5, -0.05, 0.4, 0.5].
        // The curve stays inside: B0+B3 >= 0.25 and B1 <= 4/9.
        // Multiply v(t) by (eps+t) in Bernstein form to make its exact 3D image.
        let v = [0.5, -0.05, 0.4, 0.5];
        let points = [0_usize, 1, 2, 3, 4].map(|i| {
            let t = i as f64 / 4.0;
            let left = v.get(i).copied().unwrap_or(0.0) * (1.0 - t) * eps;
            let right = i.checked_sub(1).map_or(0.0, |j| v[j] * t * (1.0 + eps));
            Vec3::new(t, left + right, 0.0)
        });
        let curve = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 4,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[5, 5],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );

        let drop_point = |t: f64, y: f64, dy: f64| {
            let mut point = DropPt::new(t, Some(false));
            point.uv_pd = [Point2::new(t, y), Vec2::new(1.0, dy)];
            point.on_pole = Some(false);
            point
        };
        let start = drop_point(0.0, v[0], 3.0 * (v[1] - v[0]));
        let end = drop_point(1.0, v[3], 3.0 * (v[3] - v[2]));
        let tested = start
            .test_span_accuracy(&k, &surface, &domain, &curve, &end, tol, 1e-9, 1e-9, true)
            .unwrap();
        assert!(tested.passes);
        let candidate = near_pole_polygon(&k, &surface, &domain, &start, &end, tol)
            .unwrap()
            .unwrap();
        assert_eq!(candidate.map(|p| p.y), [0.5, 0.4, 0.4, 0.5]);
        assert!(
            contained_span_gap(&k, &surface, &curve, &domain, candidate, (0.0, 1.0), tol)
                .unwrap()
                .is_none()
        );

        let mut polygon = Vec::new();
        let mut knots = Vec::new();
        let mut curves = Vec::new();
        let mut changed = false;
        let bound = MoveBound::of(&k, &surface, tol - tested.max_approx_dev).unwrap();
        add_to_curve_bounded(
            &k,
            &surface,
            &domain,
            &start,
            &end,
            &mut polygon,
            &mut knots,
            tol,
            1e-9,
            1e-9,
            &mut curves,
            &mut changed,
            Some(&bound),
        )
        .unwrap();
        assert_eq!(polygon.len(), 4);
        if let Err(error) = flush_curve_bounded(
            &domain,
            &mut polygon,
            &mut knots,
            1e-9,
            1e-9,
            &mut curves,
            &mut changed,
            Some((&k, &bound)),
        ) {
            assert!(bound.refused(), "{error}");
            assert!(curves.is_empty());
            return;
        }
        assert_eq!(curves.len(), 1);
        let emitted = Curve::from(curves.pop().unwrap());
        let midpoint = emitted.evaluate_point(&k, 0.5).unwrap();
        let mapped = surface
            .evaluate_point(&k, Point2::new(midpoint.x, midpoint.y))
            .unwrap();
        let expected = curve.evaluate_point(&k, 0.5).unwrap();
        let error = mapped.distance(expected);
        assert!(
            error <= tol,
            "{error} mm off the input curve with a {tol} mm tolerance"
        );
    }

    /// `S(u, v) = (u, (eps + u) v, 0)` over `[0, 1]^2`: its side `u = 0` is collapsed to a
    /// point within `eps` but not to one point.
    fn nearly_collapsed_sheet(eps: f64) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        let net = [0.0, 0.5, 1.0]
            .map(|u| {
                [0.0, 0.5, 1.0]
                    .map(|v| CPoint::new(u, (eps + u) * v, 0.0, 1.0))
                    .to_vec()
            })
            .to_vec();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let nurbs = crate::nurbs::srf_basic::Surface::new(net, 2, 2, knots.clone(), knots).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurbs, false))
    }

    /// A span starting on the nearly collapsed side whose tangent runs out of the domain
    /// gets a straightened polygon that moves its start along the side, from v = 0.3 to
    /// v = 0.5. That polygon is emitted only where its start begins a new curve: after
    /// another span, the previous span would end at v = 0.3 and this one start at v = 0.5,
    /// so the flush would split a single-piece drop at that point.
    /// Its end is not moved, so where the interval goes on past it doesn't matter.
    #[test]
    fn a_straightened_pole_start_is_kept_only_where_it_begins_a_curve() {
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let surface = nearly_collapsed_sheet(2e-12);
        let drop_point = |t: f64, uv: (f64, f64), d: (f64, f64)| {
            let mut point = DropPt::new(t, Some(false));
            point.uv_pd = [Point2::new(uv.0, uv.1), Vec2::new(d.0, d.1)];
            point.on_pole = Some(false);
            point
        };
        // p2 = p1 + d / 3 = (1/3, 0.3 - 1): below the domain, beside the collapsed side
        let start = drop_point(0.0, (0.0, 0.3), (1.0, -3.0));
        let end = drop_point(1.0, (1.0, 0.5), (1.0, 0.0));
        let polygon = near_pole_polygon(&k, &surface, &domain, &start, &end, 1e-6)
            .unwrap()
            .unwrap();
        assert_eq!(polygon.map(|p| p.y), [0.5, 0.5, 0.5, 0.5]);
        assert_eq!(
            polygon[0],
            Point2::new(0.0, 0.5),
            "the start moved along the side"
        );
        assert_eq!(polygon[3], end.uv_pd[0], "the end is where it was dropped");
        assert!(
            !pole_polygon_fits(&polygon, &start, &end, false, true),
            "after a span"
        );
        assert!(
            !pole_polygon_fits(&polygon, &start, &end, false, false),
            "mid-curve"
        );
        assert!(
            pole_polygon_fits(&polygon, &start, &end, true, false),
            "a new curve"
        );
        assert!(
            pole_polygon_fits(&polygon, &start, &end, true, true),
            "the whole curve"
        );
    }

    /// A straightened pole span runs its knot on to the curve's end at a short-tail exit
    /// only where it is proved again over the longer range. The
    /// curve runs in from `S(0.5, 0.5)` to `S(0, 0.5)` over `t` in `[0, 1/2]`, then along the
    /// nearly collapsed side to `S(0, 0.9)` over `[1/2, 1]`: that tail is `0.4 eps` long, so
    /// its end is within the tolerance of the span's emitted end, which was all the old
    /// check asked. The span's polygon is the exact first half. Over its own range its
    /// image is on the curve, while run on to `t = 1` it is compared with the curve at
    /// twice the parameter: at its middle `S(0.25, 0.5)` against `C(1/2) = S(0, 0.5)`,
    /// 0.25 mm apart, far past the tolerance, so the knot is not run on.
    #[test]
    fn a_straightened_pole_span_is_proved_again_before_its_knot_runs_on() {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let eps = 2e-12;
        let tol = 1e-6;
        let surface = nearly_collapsed_sheet(eps);
        let at = |u: f64, v: f64| surface.evaluate_point(&k, Point2::new(u, v)).unwrap();
        let points = [at(0.5, 0.5), at(0.0, 0.5), at(0.0, 0.9)];
        let curve = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[2, 1, 2],
                knots: &[0.0, 0.5, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );
        // u from 0.5 to 0 at v = 0.5, linear in its parameter: the first half exactly
        let polygon = [0.5, 1.0 / 3.0, 1.0 / 6.0, 0.0].map(|u| Point2::new(u, 0.5));
        let own = pole_tail_gap(
            &k,
            &surface,
            &curve,
            &domain,
            polygon,
            (0.0, 0.5),
            curve.evaluate_point(&k, 0.5).unwrap(),
            tol,
        )
        .unwrap();
        assert!(own.is_some_and(|gap| gap <= tol), "{own:?}");
        let curve_end = curve.evaluate_point(&k, 1.0).unwrap();
        let end_gap = at(0.0, 0.5).distance(curve_end);
        assert!(end_gap < tol, "the old check passes: {end_gap}");
        let run_on = pole_tail_gap(
            &k,
            &surface,
            &curve,
            &domain,
            polygon,
            (0.0, 1.0),
            curve_end,
            tol,
        )
        .unwrap();
        assert_eq!(run_on, None);
    }

    /// #29195: an edge whose own knot lies within `Test #15`'s pole tolerance
    /// (`ZONE_TOL_3D / 10`) of the surface's `C0` knot line it crosses is not split at
    /// the crossing: the piece between the crossing and the knot would be flushed as a
    /// cubic Hermite span whose four control points lie within the tolerance of one
    /// another, which `SmBSplineCurve::Test #15` refuses as `Bad Repeated CPts`. The
    /// span keeps its whole range, and the trim still follows the exact UV curve.
    #[test]
    fn a_crossing_within_the_pole_tolerance_of_a_knot_is_not_split_off() {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let k = Kernel::default();
        let surface = sheared_plane_with_a_c0_knot_line(1.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 2.0, 2.0);
        let interval = Extent1d::from_min_max(0.0, 3.0);

        // the line crosses the knot line at t = 2.5, and carries its own knot a
        // `1e-6 mm` step past it: the piece between the crossing and the knot is about
        // `0.14 * delta` long in (u, v), under the pole tolerance the check compares
        // the trim's control points in
        let delta = 2.0e-6;
        let knot = 2.5 + delta;
        let points: Vec<Point3> = [0.0, knot, 3.0]
            .iter()
            .map(|&t| slow_line_across_the_knot_line(t).0)
            .collect();
        let curve = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[2, 1, 2],
                knots: &[0.0, knot, 3.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );

        let dropped = surface
            .drop_curve::<NoObject>(&k, &domain, &curve, &interval, 1e-6, true, None, true)
            .unwrap();
        assert_eq!(dropped.uv_curves.len(), 1);
        let CurveKind::BSpline(uv) = dropped.uv_curves[0].kind() else {
            unreachable!()
        };

        // the crossing was not split off: no knot between the crossing at `2.5` and
        // the curve's own knot at `2.5 + delta` (the drop, without the skip, ends the
        // trace at the crossing)
        let (knots, _) = uv.knots(None).unwrap();
        assert!(
            knots
                .iter()
                .all(|&kn| !((2.499_999..2.5 + delta).contains(&kn))),
            "the crossing was split off: {knots:?}"
        );

        // and `SmBSplineCurve::Test #15` passes on the trim: every span of the
        // piecewise curve, taken alone, has its control points farther than the pole
        // tolerance apart. The flush's interior knots carry multiplicity 3, so each
        // span's four control points are consecutive in the canonical data; each run
        // of four, taken as its own Bezier, is refused exactly as the check refuses a
        // flushed span (the check that refused the sliver before the skip).
        let canonical = uv.canonical().unwrap();
        assert_eq!(canonical.degree, 3);
        assert_eq!(canonical.dim, 2);
        for (i, span) in canonical.control_points.windows(4).step_by(3).enumerate() {
            let piece = BSplineCurve::create_canonical(&CanonicalData {
                dim: 2,
                degree: 3,
                control_points: span,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[4, 4],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap();
            assert!(
                !piece
                    .has_repeated_end_control_points(&k, ZONE_TOL_3D)
                    .unwrap(),
                "span {i} of the trim has control points within the pole tolerance"
            );
        }

        // and still follows the exact UV curve: mapped onto the surface, the trim runs
        // along the line
        let (p0, p3) = (
            slow_line_across_the_knot_line(0.0).0,
            slow_line_across_the_knot_line(3.0).0,
        );
        let dir = (p3 - p0).unitize_or_z();
        for i in 0..=2000 {
            let t = f64::from(i) * 1.5e-3;
            let on_trim = surface
                .evaluate_point(
                    &k,
                    Point2::new(
                        uv.evaluate_point(t).unwrap().x,
                        uv.evaluate_point(t).unwrap().y,
                    ),
                )
                .unwrap();
            let off = on_trim - p0;
            let dist = (off - dir * (off.dot(dir))).length();
            assert!(dist <= 1e-6, "at {t}: {on_trim:?} is {dist} off the line");
        }
    }

    /// A crossing far from a span end is still split at, as upstream: the trace of the
    /// same line with its knot a visible step past the knot line ends at the crossing.
    #[test]
    fn a_crossing_clear_of_a_span_end_is_split_at() {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let k = Kernel::default();
        let surface = sheared_plane_with_a_c0_knot_line(1.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 2.0, 2.0);
        let interval = Extent1d::from_min_max(0.0, 3.0);

        let delta = 0.1;
        let knot = 2.5 + delta;
        let points: Vec<Point3> = [0.0, knot, 3.0]
            .iter()
            .map(|&t| slow_line_across_the_knot_line(t).0)
            .collect();
        let curve = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[2, 1, 2],
                knots: &[0.0, knot, 3.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );

        let dropped = surface
            .drop_curve::<NoObject>(&k, &domain, &curve, &interval, 1e-6, true, None, true)
            .unwrap();
        let CurveKind::BSpline(uv) = dropped.uv_curves[0].kind() else {
            unreachable!()
        };
        // the crossing at `2.5` was split at
        let (knots, _) = uv.knots(None).unwrap();
        assert!(
            knots.iter().any(|&kn| (2.4999..2.5001).contains(&kn)),
            "the crossing was not split at: {knots:?}"
        );
    }

    /// Review of #34763 (#32208): a drop tighter than the zone tolerance still takes a
    /// start within the zone tolerance of a cone's apex for the apex. The apex of a
    /// body's cone is a vertex placed within the zone tolerance (1e-5), and a drop's own
    /// tolerance can be tighter (its default is half the zone tolerance). On a cone 15
    /// round and 20 high, a point curve on the surface 2e-6 to 9e-6 from the apex drops
    /// to the pole line `v = v max` over all of `u`, and a line from such a point down
    /// a generator to the base circle drops to that generator, `u` constant, at drop
    /// tolerances 1e-7, 1e-6 and 5e-6.
    #[test]
    fn a_drop_tighter_than_the_zone_tolerance_keeps_an_apex_start_on_the_pole() {
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let mut cone = Cone::new_bounded(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            15.0,
            0.0,
            0.0,
            360.0,
            20.0,
            false,
            false,
            false,
        );
        cone.make_nurb(&k).unwrap();
        let surface = Surface::from(cone);
        let d = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let apex = Vec3::new(0.0, 0.0, 20.0);
        // the generator at 1 radian
        let base = Vec3::new(15.0 * det::cos(1.0), 15.0 * det::sin(1.0), 0.0);
        let up = (apex - base).unitize().unwrap();
        for off in [2e-6, 5e-6, 9e-6] {
            // on the surface, `off` from the apex down the generator
            let near = apex - up * off;
            for tol in [1e-7, 1e-6, 5e-6] {
                let case = format!("{off:e} from the apex at {tol:e}");

                let point = point_curve(near);
                let out = surface
                    .drop_curve_base::<NoObject>(
                        &k,
                        &d,
                        &point,
                        &point.natural_interval(),
                        tol,
                        true,
                        None,
                    )
                    .unwrap();
                assert_eq!(out.uv_curves.len(), 1, "point {case}");
                let uv = &out.uv_curves[0];
                let ivl = uv.natural_interval();
                let (a, b) = (
                    uv.evaluate_point(ivl.min()).unwrap(),
                    uv.evaluate_point(ivl.max()).unwrap(),
                );
                assert_eq!((a.y, b.y), (d.v_max(), d.v_max()), "point {case}");
                let mut us = [a.x, b.x];
                us.sort_by(f64::total_cmp);
                assert_eq!(us, [d.u_min(), d.u_max()], "point {case}");

                let line = Curve::from(BSplineCurve::create_line_segment(3, near, base).unwrap());
                let out = surface
                    .drop_curve_base::<NoObject>(
                        &k,
                        &d,
                        &line,
                        &line.natural_interval(),
                        tol,
                        true,
                        None,
                    )
                    .unwrap();
                assert_eq!(out.uv_curves.len(), 1, "line {case}");
                let uv = &out.uv_curves[0];
                let ivl = uv.natural_interval();
                let (a, b) = (
                    uv.evaluate_point(ivl.min()).unwrap(),
                    uv.evaluate_point(ivl.max()).unwrap(),
                );
                assert!((a.x - b.x).abs() <= 1e-12, "line {case}: {a:?} to {b:?}");
                let end = surface.evaluate_point(&k, Point2::new(b.x, b.y)).unwrap();
                assert!(end.closer_than(tol, base), "line {case}: ends at {end:?}");
                let start = surface.evaluate_point(&k, Point2::new(a.x, a.y)).unwrap();
                assert!(
                    start.closer_than(tol, near),
                    "line {case}: starts at {start:?}"
                );
            }
        }
    }
}
