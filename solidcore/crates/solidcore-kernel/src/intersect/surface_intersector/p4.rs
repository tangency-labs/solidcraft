//! `SmSurfaceIntersector`, part 4: tracing one intersection curve from a start point
//! ([`SurfaceIntersector::trace_curve`]), the search for closed interior curves
//! ([`SurfaceIntersector::find_interior_curves`]) and the two single-curve drivers,
//! through given points ([`SurfaceIntersector::do_point_intersection`]) and along a
//! fillet law ([`SurfaceIntersector::do_law_intersection`]).
//!
//! Upstream: `source/SMLib/src/SmSurfaceIntersector.cpp`.
//!
//! | Rust                                                  | Upstream                      |
//! |-------------------------------------------------------|-------------------------------|
//! | [`SurfaceIntersector::trace_curve`]                   | `TraceCurve`                  |
//! | [`SurfaceIntersector::trace_back`]                    | the reverse/trace/reverse block of `SmSurfaceIntersector::FindInteriorCurves` and `DoIntersection`, and of `SmAdvSurfaceIntersector::FindInteriorCurves` |
//! | [`SurfaceIntersector::find_interior_curves`], [`SurfaceIntersector::find_interior_curves_from_node_pairs`], [`InteriorNodePair`] | `FindInteriorCurves` |
//! | [`SurfaceIntersector::do_point_intersection`], [`PointIntersectionOptions`] | `DoPointIntersection` |
//! | [`SurfaceIntersector::do_law_intersection`], [`LawIntersectionOptions`] | `DoLawIntersection` |
//! | `SurfaceIntersector::span_on_found_curve`, `SurfaceIntersector::reaches_found_curve_end`, `stop_at_found_curve_end` (crate/private) | the SolidCraft fork's `bSpanOnFoundCurve`, `bReachesFoundCurveEnd` lambdas of `TraceCurve` and its loop-top stop (WR-76) |
//! | [`IntersectionCurve`]                                 | the curve, type and deviation out-params of both drivers |
//! | [`IntersectorVirtuals`], [`do_point_intersection_with`], [`trace_curve_with`], [`do_law_intersection_with`] | the virtual calls of `DoPointIntersection` / `TraceCurve` / `DoLawIntersection` (`this->ComputePointValues(..)`, ..) on a derived intersector |
//!
//! Deviations:
//! - **Points.** Points are arena ids ([`TsectId`]), as in parts 1 to 3: the start
//!   point of `TraceCurve`, the input points of the drivers (`crTsectPoints`) and the
//!   points upstream takes from `m_vTSPntMgr` (zero-filled, [`TsectPnt::zeroed`]) or
//!   builds on the stack (`sTempTSP`, `sTempEndTSP`: default points; the end point
//!   `sEndTSP` of the singular-point retry becomes an arena point). Linking a point
//!   that is already on a list (undefined upstream) is
//!   [`SolidError::InvalidInput`], as in part 1. `DoLawIntersection` passes the end
//!   points' own `UVPos` to `ComputeLawPointValues` as its guesses, by reference: they
//!   are re-read on every try ([`LawGuess::PointUvs`]), so a failed try that wrote them
//!   changes the next try's guesses as upstream.
//! - **Outputs.** Out-params become return values: the drivers return an
//!   [`IntersectionCurve`] whose members are `None` where upstream leaves the
//!   out-param `NULL` or unset (more or fewer than one curve flushed). On an error
//!   no curve is returned (upstream may already have handed the caller a curve).
//!   `FindInteriorCurves`' output arrays are a [`TsectCurves`] (part 2).
//! - **Virtual calls.** `DoPointIntersection`, `TraceCurve` (and part 3's `TestPoint`
//!   / `sm_UpdateTsectPoint`) are generic drivers ([`do_point_intersection_with`],
//!   [`trace_curve_with`]) over an [`IntersectorVirtuals`] implementor, which supplies
//!   the base part and the virtuals they call (`ComputePointValues`,
//!   `ComputeNextPoint`, `FlushCurve`); the [`SurfaceIntersector`] methods run them on
//!   the basic intersector, `blend::fillet_intersector::FilletDispatch` on the fillet
//!   intersector's overrides. `DoLawIntersection` is the driver
//!   [`do_law_intersection_with`], whose virtual calls (`EvaluateLawPoint`,
//!   `ComputePointValuesDelta`, `TestSpanAccuracy`, `FlushCurve`) go through the same
//!   trait. `FindInteriorCurves` calls the basic bodies.
//! - **Bounded loops.** `TraceCurve`'s step loops end on finite step sizes within a
//!   few thousand halvings or growths, and the trace on its 5000th point (`SM_ERR`
//!   upstream); a NaN step (from NaN tolerances) would loop forever upstream. Here
//!   each step loop stops after [`MAX_STEP_TRIES`] tries and the trace after
//!   [`MAX_TRACE_ITERATIONS`] steps (also counting the snapped points upstream does
//!   not count) with [`SolidError::InvalidInput`]; and the traces of one start-point loop of
//!   `DoIntersection` together after [`MAX_START_LOOP_TRACE_STEPS`] steps (HANG-52),
//!   the same way. `DoLawIntersection`'s span
//!   subdivision stops at [`MAX_LAW_POINTS`] points the same way.
//! - **Certified snapped spans (#16669, not upstream).** Before `TraceCurve` adds a
//!   point `TestPoint` snapped to a start, through or end point, the span to it must
//!   certify on a sphere ([`SurfaceIntersector::span_images_certified`]); traced points
//!   toward it are added first, at most [`MAX_APPROACH_POINTS`], past which the trace
//!   refuses with `IntersectFailed` (`approach_certified`, which polls for cancellation
//!   once per try). A point `TestPoint` leaves bit for bit where it was is not certified
//!   again: its span passed the certified span test.
//! - **Recursion.** `DoPointIntersection` retries once from a singular end point
//!   through itself, guarded by the function-static `bInsideMe` (set for the nested
//!   call by an `SmTemporaryChangeValue`); here the flag is a parameter of the
//!   private body, so the depth is at most 1.
//! - **Unused arguments.** `DoPointIntersection`'s context (only stored in
//!   `m_cpContext`, not modelled) and `DoLawIntersection`'s context, uniform-steps
//!   flag and angle tolerance (unused upstream) are dropped. `DoLawIntersection`
//!   takes the fillet law as `&mut FilletLaw` (upstream's `const` law caches a
//!   B-spline law's extension through a `const` cast), as part 2 does.
//! - **Interior node pairs.** `FindInteriorCurves` walks the tree node pairs of an
//!   `SM_SR_NODES` global surface solve, reading each node's box and Bezier patch UV
//!   domain: [`Surface::global_surface_solve_with`] returns them with the solutions,
//!   and the walk over the pairs is
//!   [`SurfaceIntersector::find_interior_curves_from_node_pairs`].
//!   That walk retains each curve's lazily built cache for the call, as upstream's
//!   cache manager does. Existing output curves are immutable; flushing only
//!   appends curves, whose caches are built when first visited.
//! - **Offset surfaces.** `DoLawIntersection` needs both surfaces to be
//!   `SmOffsetSurface`s ([`SurfaceKind::OffsetSurface`], else `SM_ERR_NULL_POINTER`).
//! - **Unported callees.** `SmSurface::IsSingularity` of a surface that is not a plane
//!   (`surface.surface_p5`) and the callees of `SmSurface::LocalSurfaceIntersect` and of
//!   the global surface solve's leaf solve that are not ported yet (`surface.surface_p3`,
//!   `surface.surface_p8`) return [`SolidError::Unported`], which always propagates
//!   (also where upstream ignores the status).
//! - **Fix (WR-76, #392).** `TraceCurve` runs its "already traced" test also on a
//!   first step that `TestPoint` ended (`SurfaceIntersector::span_on_found_curve`), and
//!   a near-tangent trace that passes a found curve's free end stops there, its last
//!   span shortened to that end (`SurfaceIntersector::reaches_found_curve_end`); the
//!   SolidCraft fork's tangency-labs/smlib@0ce09f2. Upstream runs the test after a
//!   regular step only and traces on over the found curve. Not in the fork: the
//!   already-traced test needs each of the span's five points (both ends and three
//!   Hermite samples) within the tolerance of a found curve (not necessarily the same
//!   one), where the fork's lets a span that only starts beyond a curve's end through;
//!   a trace stopped by it at its lone start point flushes no touching point there
//!   (`SurfaceIntersector::lone_start_on_found_curve`); the shortened span's step
//!   gets secant corrections until its end is within the tolerance of the curve end
//!   along the span (the fork's first-order step can stop short of it by far more);
//!   and where the trace has run onto a singular point (#26766: its last point is one,
//!   a junction of branches that the found curve ended on, where a stepped point takes
//!   the tangent of whichever branch rounding names), the span ends at the curve end's
//!   foot on the tangent of the trace's last point before the junction, with the trace's
//!   tangent (`end_on_previous_tangent`, `last_before_junction`), where the fork steps as
//!   elsewhere and keeps the last point past the curve end when the step is refused; a
//!   span that ends on a singular point has reached a curve end anywhere along it, and
//!   the trace stops with that point where the end is in the span's last 5%, where the
//!   fork takes such an end as still ahead and steps on.
//! - **Empty trace (WR-80).** The trace-back of `FindInteriorCurves`,
//!   `DoIntersection` (part 5) and `SmAdvSurfaceIntersector::FindInteriorCurves` is one
//!   method, [`SurfaceIntersector::trace_back`], which traces a curve back the other way
//!   only when `TraceCurve` produced points.
//!   Upstream also reverses the empty curve of a trace whose start already lies on a
//!   found curve, and `ReverseCurveDirection` fails the whole intersection with
//!   `SM_ERR_NULL_POINTER` (the fork's tangency-labs/smlib@0dbe681). Upstream's
//!   blocks negate the direction and reverse the points in different orders; the two
//!   steps touch disjoint state, so the shared method gives all three the same result.
//! - **Fix (#26569).** With extension clipping on and the forward pass past its last
//!   through point, `DoPointIntersection`'s extension
//!   back from the start is clipped the extension distance past the start. Upstream
//!   keeps the forward pass's last through parameter, which the reversed curve has
//!   behind the start, so that extension had only what the forward one left of the
//!   distance. The forward value is restored after the extension.
//! - **Not ported here.** The `SM_DEBUG_CODE` blocks (graphics, dumps), the
//!   `SM_ASSERT`s and the point-count warnings (`MSG`).

use crate::blend::fillet_law::FilletLaw;
use crate::curve::curve::p5::make_curve_cache;
use crate::curve::curve::p6::DropPointCaches;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::curve_cache::CurveCache;
use crate::curve::hermite_curve::HermiteCurve;
use crate::error::intersect::IntersectFailure;
use crate::error::{ignored, Failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{ObjectKind, SolutionObject};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{max2, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::{Surface, SurfaceKind};

use super::p1::SpanAccuracy;
use super::p1::{
    surface_local_surface_intersect, IntersectionPointType, SrfIndex, SurfaceIntersector, TsectId,
    TsectPnt,
};
use super::p2::{compute_law_point_values_with, LawGuess, LawPointOptions, TsectCurves};
use super::p3::{split_span_with, test_point_with, NextPoint};

const OP_TRACE: &str = "intersect::surface_intersector::p4::SurfaceIntersector::trace_curve";
const OP_APPROACH: &str = "intersect::surface_intersector::p4::approach_certified";
const OP_FIC: &str = "intersect::surface_intersector::p4::SurfaceIntersector::find_interior_curves";
const OP_DPI: &str =
    "intersect::surface_intersector::p4::SurfaceIntersector::do_point_intersection";
const OP_DLI: &str = "intersect::surface_intersector::p4::SurfaceIntersector::do_law_intersection";

/// The tries of one step-size loop of [`SurfaceIntersector::trace_curve`]: a finite
/// positive step leaves `[100 SM_EFF_ZERO, f64::MAX]` within about 2500 halvings or
/// growths by 1.5.
pub const MAX_STEP_TRIES: usize = 4096;

/// The steps of one [`SurfaceIntersector::trace_curve`] call (upstream fails on the
/// 5000th counted point).
pub const MAX_TRACE_ITERATIONS: usize = 100_000;

/// The `ComputeNextPoint` calls of all the traces of one start-point loop of
/// `DoIntersection` together (HANG-52).
/// Upstream bounds one trace by 5000 points only, and a trace that creeps toward a
/// surface boundary in ever smaller steps reaches that after about 15,000 calls, after
/// which the loop goes on with the next start point: a filleted 30x20x10 box's face 14
/// (`ExtendSurface` defeature) has 40+ start points of such traces, about 600,000 calls.
///
/// Measured calls: at most 185 per trace and 515 per loop over faces 0-13 of that probe; at most 498
/// per trace and 525 per loop over the 119 SSI corpus cases. A trace upstream
/// completes (under 5000 points) needs about 3 calls a point, so up to about 15,000
/// on its own; the bound is 50,000: 95 times the largest loop measured, three such
/// long traces, and 12 times below that face. When it runs out the intersection
/// fails with [`SolidError::InvalidInput`] (the same error as the other loop bounds),
/// also from the reverse trace, rather than returning the curves found so far.
pub const MAX_START_LOOP_TRACE_STEPS: u64 = 50_000;

/// The start points one [`MAX_START_LOOP_TRACE_STEPS`] is for (#32635): a start-point loop
/// with more of them has the bound once more for each further group of this many, 1000 steps
/// a start point. A coil of 120 turns cut from a cylinder has hundreds of start points whose
/// traces are short and sound (at most 310 calls each), and the fixed bound refused it after
/// the 169th. The loops the bound was measured on (40-odd start points) keep it as it was.
pub const START_POINTS_PER_TRACE_BUDGET: u64 = 50;

/// The points of a [`SurfaceIntersector::do_law_intersection`] subdivision.
pub const MAX_LAW_POINTS: usize = 100_000;

/// The single intersection curve of [`SurfaceIntersector::do_point_intersection`] /
/// [`SurfaceIntersector::do_law_intersection`]; each member is `None` where upstream
/// leaves the out-param `NULL` or unset (unless exactly one curve was flushed).
#[derive(Debug, Clone, Default)]
pub struct IntersectionCurve {
    /// `rp3DCurve`: the 3D curve.
    pub curve_3d: Option<Curve>,
    /// `rpSurface1UVCurve`, `rpSurface2UVCurve`: the UV curves on each surface.
    pub uv_curves: [Option<Curve>; 2],
    /// `reCurveType`.
    pub curve_type: Option<TsectCurveType>,
    /// `rdDeviation`: the largest curve/surface distance.
    pub deviation: Option<f64>,
}

impl IntersectionCurve {
    /// The single curve of `out` (`if (size == 1) out = array[0]` for each array).
    fn from_single(out: TsectCurves) -> Self {
        fn single<T>(mut v: Vec<T>) -> Option<T> {
            if v.len() == 1 {
                v.pop()
            } else {
                None
            }
        }
        let TsectCurves {
            curves_3d,
            uv_curves: [uv0, uv1],
            curve_types,
            deviations,
        } = out;
        Self {
            curve_3d: single(curves_3d),
            uv_curves: [single(uv0), single(uv1)],
            curve_type: single(curve_types),
            deviation: single(deviations),
        }
    }
}

/// The options of [`SurfaceIntersector::do_point_intersection`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PointIntersectionOptions {
    /// `bExtendBeforeStart`: also trace backwards from the first point.
    pub extend_before_start: bool,
    /// `bExtendAfterEnd`: the last point does not end the curve.
    pub extend_after_end: bool,
    /// `pOptStartDirection`: the direction to trace from the first point.
    pub start_direction: Option<Vec3>,
    /// `pOptEndDirection`: the curve direction at the last point.
    pub end_direction: Option<Vec3>,
    /// `pOptApproxTol3d`: replaces `this_approx_tol_3d`.
    pub approx_tol_3d: Option<f64>,
    /// `pdOptAngTolRad`: replaces `this_ang_tol_rad`.
    pub ang_tol_rad: Option<f64>,
}

/// The options of [`SurfaceIntersector::do_law_intersection`].
#[derive(Debug, Clone, Copy)]
pub struct LawIntersectionOptions<'a> {
    /// `bLawOrient`: the law runs from the interval end to its start.
    pub law_orient: bool,
    /// `crPointCurve`: the edge curve (arc length parameterised).
    pub point_curve: &'a Curve,
    /// `crPointCurveInterval`: the range of the fillet edge.
    pub point_curve_interval: Extent1d,
    /// `dSurfaceOrientations`: the offset directions of the two surfaces (`1` or `-1`).
    pub surface_orientations: [f64; 2],
    /// `bUseNormalPlaneAveraging`: interpolate the section plane normals between the
    /// end points' curve tangents.
    pub use_normal_plane_averaging: bool,
    /// `pOptApproxTol3d`: the tolerance (`1e-3` when `None`).
    pub approx_tol_3d: Option<f64>,
}

/// A tree node pair of the global surface solve in
/// [`SurfaceIntersector::find_interior_curves`]: the boxes of both nodes and the UV
/// domains of their Bezier patches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteriorNodePair {
    /// `pNode1->m_sBBox`, `pNode2->m_sBBox`.
    pub bboxes: [Extent3d; 2],
    /// `pBezPatch1->GetUVDomain()`, `pBezPatch2->GetUVDomain()`.
    pub uv_domains: [Extent2d; 2],
}

/// The two surfaces as objects of the global surface solve.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SolveSurface(u8);

impl SolutionObject for SolveSurface {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Surface
    }
}

/// The `SmSurfaceIntersector` virtuals that `DoPointIntersection` and
/// `DoLawIntersection` reach: their own `ComputePointValues`, `FlushCurve` and
/// `TestSpanAccuracy`, `TraceCurve`'s `ComputeNextPoint`, `TestPoint`'s
/// `ComputePointValues` (through `sm_UpdateTsectPoint`) and `ComputeLawPointValues`'
/// `EvaluateLawPoint` and `ComputePointValuesDelta`. The drivers
/// [`do_point_intersection_with`], [`trace_curve_with`],
/// [`do_law_intersection_with`] and (part 3) `test_point_with` /
/// `update_tsect_point_with` / `split_span_with` run on any implementor, calling
/// these methods where upstream makes a virtual call and the
/// [`SurfaceIntersector`] (the base class part) for everything else.
///
/// [`SurfaceIntersector`] implements it with the basic bodies (its inherent methods
/// call the drivers on itself); `blend::fillet_intersector::FilletDispatch`
/// implements it with the `SmFilletIntersector` overrides. The law methods default to
/// the basic bodies. The other virtual calls are not reached from a derived
/// intersector's overrides of these: `ComputeSingularityPoint` (and `TestSpanAccuracy`
/// from `ComputeNextPoint`) are only called by the basic `ComputeNextPoint` /
/// `ComputePointValues` bodies, so each implementor's overrides call their own.
pub trait IntersectorVirtuals<'s> {
    /// The `SmSurfaceIntersector` base part.
    fn intersector(&self) -> &SurfaceIntersector<'s>;

    /// The `SmSurfaceIntersector` base part, mutable.
    fn intersector_mut(&mut self) -> &mut SurfaceIntersector<'s>;

    /// `ComputePointValues(aUVValues, rTsectPnt, pOptPreviousPnt, pOptStepSize)`.
    ///
    /// # Errors
    ///
    /// The override's; `point` keeps what was computed before an error.
    fn compute_point_values(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
        step_size: Option<f64>,
    ) -> Result<()>;

    /// `ComputeNextPoint(rPrevTSP, dStepSize, rNextTSP, ..)`.
    ///
    /// # Errors
    ///
    /// The override's.
    fn compute_next_point(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        step_size: f64,
        next: TsectId,
    ) -> Result<NextPoint>;

    /// `FlushCurve(r3DCurves, rSurface1UVCurves, rSurface2UVCurves, rCurveTypes,
    /// rDeviations)`.
    ///
    /// # Errors
    ///
    /// The override's.
    fn flush_curve(&mut self, k: &Kernel, out: &mut TsectCurves) -> Result<()>;

    /// `EvaluateLawPoint(dParameter, crUV0, crUV1, crLawCurve, bLawOrient,
    /// crPointCurveInterval, dSurfaceOrientations, rPlaneOrigin, rPlaneNormal,
    /// rdCurveParam, sUVs)`: the curve parameter (`None` where the override leaves it
    /// unset, as the basic body does) and the UV points of the surface / surface /
    /// plane intersection. The default is the basic body
    /// ([`SurfaceIntersector::evaluate_law_point`]).
    ///
    /// # Errors
    ///
    /// The override's.
    #[allow(clippy::too_many_arguments)]
    fn evaluate_law_point(
        &mut self,
        k: &Kernel,
        parameter: f64,
        uv0: Point2,
        uv1: Point2,
        law: &mut FilletLaw,
        law_orient: bool,
        point_curve_interval: &Extent1d,
        surface_orientations: [f64; 2],
        plane_origin: Point3,
        plane_normal: Vec3,
    ) -> Result<(Option<f64>, [Point2; 2])> {
        let uvs = self.intersector().evaluate_law_point(
            k,
            parameter,
            uv0,
            uv1,
            law,
            law_orient,
            point_curve_interval,
            surface_orientations,
            plane_origin,
            plane_normal,
        )?;
        Ok((None, uvs))
    }

    /// `ComputePointValuesDelta(aUVValues, aUVValuesDelta, rTsectPnt, rDeltaPnt)`. The
    /// default is the basic body ([`SurfaceIntersector::compute_point_values_delta`],
    /// always `SM_ERR`).
    ///
    /// # Errors
    ///
    /// The override's.
    fn compute_point_values_delta(
        &mut self,
        _k: &Kernel,
        _uv_values: [Point2; 2],
        _uv_values_delta: [Point2; 2],
        _point: &mut TsectPnt,
        _delta: &mut TsectPnt,
    ) -> Result<()> {
        self.intersector().compute_point_values_delta()
    }

    /// `TestSpanAccuracy(rTsectPnt, rNextTSP, pOptMidPnt, ..)`. The default is the
    /// basic body ([`SurfaceIntersector::test_span_accuracy`], which ignores `mid`).
    ///
    /// # Errors
    ///
    /// The override's.
    fn test_span_accuracy(
        &mut self,
        k: &Kernel,
        point: TsectId,
        next: TsectId,
        _mid: Option<TsectId>,
    ) -> Result<SpanAccuracy> {
        self.intersector_mut().test_span_accuracy(k, point, next)
    }

    /// Not upstream (#21179): whether the traced point `next` is the through point
    /// `through` because the override's step landed on it, whatever the span's own test
    /// says. The default has no such steps.
    ///
    /// # Errors
    ///
    /// The override's.
    fn landed_on_through_point(&mut self, _next: TsectId, _through: TsectId) -> Result<bool> {
        Ok(false)
    }
}

/// The basic `SmSurfaceIntersector` bodies.
impl<'s> IntersectorVirtuals<'s> for SurfaceIntersector<'s> {
    fn intersector(&self) -> &SurfaceIntersector<'s> {
        self
    }

    fn intersector_mut(&mut self) -> &mut SurfaceIntersector<'s> {
        self
    }

    fn compute_point_values(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
        step_size: Option<f64>,
    ) -> Result<()> {
        SurfaceIntersector::compute_point_values(self, k, uv_values, point, previous, step_size)
    }

    fn compute_next_point(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        step_size: f64,
        next: TsectId,
    ) -> Result<NextPoint> {
        SurfaceIntersector::compute_next_point(self, k, prev, step_size, next)
    }

    fn flush_curve(&mut self, k: &Kernel, out: &mut TsectCurves) -> Result<()> {
        SurfaceIntersector::flush_curve(self, k, out)
    }
}

/// The outputs of `ComputeNextPoint` that `TraceCurve` keeps between calls.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // step flags mirrored from NextPoint
struct Step {
    found_good_point: bool,
    deviation: f64,
    angle_found: f64,
    clipped: bool,
    hit_boundary: bool,
    terminal_contact: bool,
}

/// The start-point loop's bound ran out ([`MAX_START_LOOP_TRACE_STEPS`]): nothing was
/// non-finite, the curves of one pair of surfaces took more steps than the loop allows.
fn out_of_steps(op: &'static str) -> SolidError {
    SolidError::invalid_input(
        op,
        "the curves where two surfaces meet took more steps to follow than one intersection allows",
    )
}

fn too_many(op: &'static str) -> SolidError {
    SolidError::invalid_input(op, "the iteration does not terminate (non-finite values)")
}

impl SurfaceIntersector<'_> {
    // ---- tracing -----------------------------------------------------------------------

    /// Not upstream: starts the [`MAX_START_LOOP_TRACE_STEPS`] bound (the
    /// `start_loop_trace_steps` field) of a start-point loop (`bounded`) or lifts it.
    pub(super) fn set_trace_budget(&mut self, bounded: bool) {
        self.trace_steps_left = if bounded {
            let starts = u64::try_from(self.start_points.len()).unwrap_or(u64::MAX);
            // One budget for each started [`START_POINTS_PER_TRACE_BUDGET`] start points.
            let budgets = starts
                .saturating_add(START_POINTS_PER_TRACE_BUDGET.saturating_sub(1))
                .checked_div(START_POINTS_PER_TRACE_BUDGET)
                .unwrap_or(1)
                .max(1);
            self.start_loop_trace_steps.saturating_mul(budgets)
        } else {
            u64::MAX
        };
        self.trace_budget_refused = false;
    }

    /// Not upstream: fails when a trace step was refused for the start-point loop's
    /// bound, which a caller that ignores the failed trace's status must not pass over.
    pub(super) fn check_trace_budget(&self) -> Result<()> {
        if self.trace_budget_refused {
            return Err(out_of_steps(OP_TRACE));
        }
        Ok(())
    }

    pub(super) fn trace_uv_tolerances(&self) -> [f64; 2] {
        self.uv_domains
            .each_ref()
            .map(|domain| EFF_ZERO * (1.0 + domain.max_dimension()))
    }

    /// `SER(SM_ERR)` unless the UV points of `next` are in both domains (enlarged by
    /// `uv_tol`).
    fn check_in_domains(&self, next: TsectId, uv_tol: [f64; 2]) -> Result<()> {
        let p = self.point(next)?;
        if !self.uv_domains[0].contains_point(p.uv_pos(SrfIndex::First), uv_tol[0]) {
            return Err(SolidError::intersect(
                OP_TRACE,
                IntersectFailure::PointOutsideDomain { surface: 0 },
            ));
        }
        if !self.uv_domains[1].contains_point(p.uv_pos(SrfIndex::Second), uv_tol[1]) {
            return Err(SolidError::intersect(
                OP_TRACE,
                IntersectFailure::PointOutsideDomain { surface: 1 },
            ));
        }
        Ok(())
    }

    /// Traces the intersection curve from `start` into the curve points
    /// (`TraceCurve`); `curves_3d` are the curves found so far, which the trace must
    /// not run along.
    ///
    /// With no curve points yet, a tangent or coincident start point becomes a
    /// single-point (closed) curve unless it is on one of `curves_3d`; else the start
    /// point (parameter and deviation zero) starts the curve, and when a tiny first
    /// step (`10 SM_EFF_ZERO_SQRT` along the UV tangents) leaves a domain the trace
    /// direction is reversed (or, for a bounded start point on one of `curves_3d`, the
    /// curve is dropped).
    ///
    /// Then steps from the last curve point
    /// ([`SurfaceIntersector::compute_next_point`]) with the step size shrunk by 1.5
    /// until a good point is found (giving up below `100 SM_EFF_ZERO`) and, for an
    /// unclipped first try with small deviation and angle, grown by 1.5 while the
    /// points stay good; each point is tested against the trace targets
    /// ([`SurfaceIntersector::test_point`]) and appended. The trace ends at a domain
    /// boundary, a target that ends it, a step that does not move, a second point on
    /// a curve of `curves_3d`, or a failing step.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a good next point outside a domain, on the 5000th point, or from
    /// the last regrowth step; `InvalidInput` when the start point is already on a
    /// list, an id is unknown, or a loop does not terminate; those of the curve
    /// reversal, the point tests and the curve predicates; [`SolidError::Unported`]
    /// from unported callees.
    pub fn trace_curve(&mut self, k: &Kernel, start: TsectId, curves_3d: &[Curve]) -> Result<()> {
        trace_curve_with(self, k, start, curves_3d)
    }

    /// Traces the curve the other way from `start`: reverses the curve points,
    /// negates the trace direction, traces ([`SurfaceIntersector::trace_curve`]) and
    /// reverses the points back (upstream then multiplies the direction by 1.0, so it
    /// stays negated). The trace-back of `SmSurfaceIntersector`'s
    /// `FindInteriorCurves` and `DoIntersection` and of `SmAdvSurfaceIntersector`'s
    /// `FindInteriorCurves`, after a first trace from an open curve's start point.
    ///
    /// A trace that produced no points is not traced back (WR-80): its start
    /// point already lies on a found curve, and there is nothing to trace back from.
    /// Upstream reverses the empty curve, which is `SM_ERR_NULL_POINTER`.
    ///
    /// # Errors
    ///
    /// Those of [`SurfaceIntersector::trace_curve`] and the reversals.
    pub fn trace_back(&mut self, k: &Kernel, start: TsectId, curves_3d: &[Curve]) -> Result<()> {
        if self.curve_points.is_empty() {
            return Ok(());
        }
        self.reverse_curve_direction()?;
        self.curve_trace_direction *= -1.0;
        self.trace_curve(k, start, curves_3d)?;
        // (upstream multiplies by 1.0 here)
        self.curve_trace_direction *= 1.0;
        self.reverse_curve_direction()
    }

    /// True when the span from point `from` to point `to` already lies on a found
    /// curve: `from`, `to` and three points of the span (a Hermite with chord-length
    /// tangents) are all within `this_approx_tol_3d` of `curves_3d`
    /// ([`SurfaceIntersector::is_point_near_found_curve`]) (the fork's
    /// `bSpanOnFoundCurve` of `TraceCurve`, fix WR-76, #392;
    /// tangency-labs/smlib@0ce09f2, which tests `to` and the three points with
    /// `IsPointOnCurve`). Used for the second point of a trace whose first step
    /// `TestPoint` ended (snapped onto another start point or curve end), which
    /// upstream adds without its "already traced" test.
    ///
    /// The span's start must be on a found curve too, and every point within the
    /// tolerance itself: `IsPointOnCurve` also accepts a point up to ten times the
    /// tolerance from a curve end where the surfaces do not part, which along a
    /// transversal crossing line is any point of the line near the end, so a span
    /// that starts beyond a found curve and snaps onto it was taken for that curve
    /// and its new part dropped.
    ///
    /// # Errors
    ///
    /// As [`SurfaceIntersector::is_point_near_found_curve`]; an unknown point id is
    /// [`SolidError::InvalidInput`].
    pub(crate) fn span_on_found_curve(
        &self,
        k: &Kernel,
        from: TsectId,
        to: TsectId,
        curves_3d: &[Curve],
    ) -> Result<bool> {
        let (from, to) = (self.point(from)?, self.point(to)?);
        if curves_3d.is_empty() || to.point_type == IntersectionPointType::Singularity {
            return Ok(false);
        }
        if !self.is_point_near_found_curve(k, to.crv_pos(), curves_3d)?
            || !self.is_point_near_found_curve(k, from.crv_pos(), curves_3d)?
        {
            return Ok(false);
        }
        let chord = to.crv_pos().distance(from.crv_pos());
        let (mut t0, mut t1) = (from.crv_deriv(), to.crv_deriv());
        let (l0, l1) = (t0.length(), t1.length());
        if l0 > EFF_ZERO {
            t0 *= chord / l0;
        }
        if l1 > EFF_ZERO {
            t1 *= chord / l1;
        }
        let span = HermiteCurve::new(from.crv_pos(), t0, to.crv_pos(), t1, 3);
        for i in 1..=3 {
            let mid = span.evaluate_point(0.25 * f64::from(i));
            if !self.is_point_near_found_curve(k, mid, curves_3d)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// True when `point` is within `this_approx_tol_3d` of one of `curves_3d`: of the
    /// start of a degenerate curve (`IsDegenerate()`, tolerance `SM_EFF_ZERO`), or of
    /// the drop point of another (`DropPoint`, `SM_SO_INTERSECT` with
    /// `this_approx_tol_3d`): the first two tests of
    /// [`SurfaceIntersector::is_point_on_curve`] at the tolerance itself, without its
    /// ten-times-the-tolerance acceptance (fix WR-76). The drop is asked for at the
    /// tolerance (not upstream, #18488): at ten times it, it answers with the first curve
    /// point it finds within that, not the nearest.
    ///
    /// # Errors
    ///
    /// Those of `IsDegenerate`, `EvaluatePoint` and `DropPoint`.
    pub(crate) fn is_point_near_found_curve(
        &self,
        k: &Kernel,
        point: Point3,
        curves_3d: &[Curve],
    ) -> Result<bool> {
        let tol = self.this_approx_tol_3d;
        let mut caches = DropPointCaches::default();
        for (jj, curve) in curves_3d.iter().enumerate() {
            let ivl = curve.natural_interval();
            if curve.is_degenerate(k, EFF_ZERO, None)? {
                if curve.evaluate_point(k, ivl.min())?.distance(point) < tol {
                    return Ok(true);
                }
                continue;
            }
            let drop = curve.drop_point_in(
                k,
                &ivl,
                point,
                None,
                tol,
                None,
                SolverOperation::Intersect,
                &mut caches,
                jj,
            )?;
            if drop.success && drop.distance < tol {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `(t, end)`: `end` a free end of a non-degenerate found curve, not at the trace's
    /// `start` point, that the span `from -> to` of a near-tangent trace (normals within
    /// 1 degree at both ends) passes within `max(10 tol, sqrt(tol (1 + size)))` of, and
    /// `t` in `[0, 0.95]` the fraction of the span where it does (the fork's
    /// `bReachesFoundCurveEnd` of `TraceCurve`, fix WR-76, #392;
    /// tangency-labs/smlib@0ce09f2, which returns `t` only).
    ///
    /// Not the fork's (#26766): where `to` is a singular point, `t` is in `[0, 1]`. The
    /// trace is then on a junction of branches, and each further step there gives another
    /// estimate of the junction, so no later span passes an end that this one reaches in
    /// its last 5%: the trace of a cavity edge went on for eight such steps, 1e-4 away
    /// from the junction that its edge ends at. An end ahead of a singular `to` (`t > 1`)
    /// within ten tolerances of it, the precision a singular point is solved to, has been
    /// reached too, with that `t`: the next step from there may leave along another branch,
    /// past the end without any span passing it.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the curve calls (other failed end evaluations
    /// skip that end); an unknown point id is [`SolidError::InvalidInput`].
    pub(crate) fn reaches_found_curve_end(
        &self,
        k: &Kernel,
        start: TsectId,
        from: TsectId,
        to: TsectId,
        curves_3d: &[Curve],
    ) -> Result<Option<(f64, Point3)>> {
        let (start, from, to) = (self.point(start)?, self.point(from)?, self.point(to)?);
        // tangential contact: near-parallel normals at both span ends
        let one_degree = 1.0 * (PI / 180.0);
        if to.tangent_plane_angle_rad > one_degree || from.tangent_plane_angle_rad > one_degree {
            return Ok(None);
        }
        let tol = self.this_approx_tol_3d;
        let reach = max2(10.0 * tol, sqrt(tol * (1.0 + to.crv_pos().max_dimension())));
        let seg = to.crv_pos() - from.crv_pos();
        let seg_len_sq = seg.length_squared();
        for curve in curves_3d {
            if curve.is_degenerate(k, EFF_ZERO, None)? {
                continue;
            }
            let ivl = curve.natural_interval();
            for param in [ivl.min(), ivl.max()] {
                let Some(end) = ignored(curve.evaluate_point(k, param))? else {
                    continue;
                };
                if end.distance(start.crv_pos()) < reach {
                    continue;
                }
                // only an end the span has gone past: an end ahead of the trace may
                // be a true junction (a corner) that the trace is about to reach
                let t = if seg_len_sq > 0.0 {
                    (end - from.crv_pos()).dot(seg) / seg_len_sq
                } else {
                    1.0
                };
                let passed = if to.point_type == IntersectionPointType::Singularity {
                    1.0
                } else {
                    0.95
                };
                if !(0.0..=passed).contains(&t) {
                    // a singular `to` with an end just ahead of it, nearer than the ten
                    // tolerances a singular point is solved to: the trace is on the junction
                    // the found curve ended on, short of that end only by the estimate's
                    // error, and its next step there may leave along another branch, past
                    // the end without any span passing it (#26766's cabin block at a 3 mm
                    // wall: 4.3e-6 short, at 1.11 of the span, then off on another branch)
                    if to.point_type == IntersectionPointType::Singularity
                        && t > 1.0
                        && end.distance(to.crv_pos()) <= 10.0 * tol
                    {
                        return Ok(Some((t, end)));
                    }
                    continue;
                }
                let near = from.crv_pos() + t * seg;
                if near.distance(end) < reach {
                    return Ok(Some((t, end)));
                }
            }
        }
        Ok(None)
    }

    // ---- interior curves ---------------------------------------------------------------

    /// Finds the closed intersection curves inside both domains
    /// (`FindInteriorCurves`): the tree node pairs of a global surface/surface solve
    /// (`SM_SO_INTERSECT`, `SM_SR_NODES`) are traced as
    /// [`SurfaceIntersector::find_interior_curves_from_node_pairs`] does; the curves
    /// are appended to `out`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a self intersection; those of the solve;
    /// [`SolidError::Unported`]: the global surface solve.
    pub fn find_interior_curves(&mut self, k: &Kernel, out: &mut TsectCurves) -> Result<()> {
        // The basic intersector does not allow self intersection testing.
        if self.doing_self_intersection {
            return Err(SolidError::intersect(
                OP_FIC,
                IntersectFailure::SelfIntersectionUnsupported,
            ));
        }

        // Find node pairs in the tree (SER: checked; surface::surface::p7, its leaf
        // solve SmSSGlobalSolver::LocalSolve in surface::surface::p11)
        let (_, nodes) = self
            .surface(SrfIndex::First)
            .global_surface_solve_with::<SolveSurface>(
                k,
                &self.uv_domains[0],
                self.surface(SrfIndex::Second),
                &self.uv_domains[1],
                SolverOperation::Intersect,
                self.this_approx_tol_3d,
                None,
                &[],
                SolutionRequested::Nodes,
                [Some(SolveSurface(0)), Some(SolveSurface(1))],
            )?;

        // each solution's two tree nodes: their boxes and Bezier patch UV domains
        let pairs: Vec<InteriorNodePair> = nodes
            .iter()
            .map(|n| InteriorNodePair {
                bboxes: n.bboxes,
                uv_domains: n.uv_domains,
            })
            .collect();
        self.find_interior_curves_from_node_pairs(k, &pairs, out)
    }

    /// The loop of `FindInteriorCurves` over the node pairs of the global solve: a
    /// pair whose boxes meet (the first expanded by `this_approx_tol_3d`) near the
    /// tree of a curve of `out` is skipped; else the local surface/surface
    /// intersection from the patches' mid UV points gives a start point which, unless
    /// it is on a curve of `out` or cannot be evaluated, is traced forwards and (for an
    /// open curve from an unbounded point) backwards, and the curve is flushed into
    /// `out`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a self intersection or disjoint boxes; `SM_ERR_NULL_POINTER` for a
    /// curve without a curve cache tree; those of the evaluations, traces, reversals
    /// and flushes; [`SolidError::Unported`]: `SmSurface::LocalSurfaceIntersect`.
    pub fn find_interior_curves_from_node_pairs(
        &mut self,
        k: &Kernel,
        pairs: &[InteriorNodePair],
        out: &mut TsectCurves,
    ) -> Result<()> {
        if self.doing_self_intersection {
            return Err(SolidError::intersect(
                OP_FIC,
                IntersectFailure::SelfIntersectionUnsupported,
            ));
        }
        let mut curve_caches: Vec<Option<CurveCache<()>>> = Vec::new();
        for pair in pairs {
            // a fast test: is the intersection of these two nodes near a 3D curve
            let mut int_bbox = pair.bboxes[0];
            int_bbox.expand_absolute(self.this_approx_tol_3d);
            // (disjoint boxes: SM_ERR_INVALID_INPUT)
            let int_bbox = int_bbox.intersect(&pair.bboxes[1])?;

            let mut is_near_curve = false;
            // flush_curve only appends to out.curves_3d. Keep existing caches,
            // adding lazy slots for curves appended by an earlier pair.
            curve_caches.resize_with(out.curves_3d.len(), || None);
            for (curve, slot) in out.curves_3d.iter().zip(&mut curve_caches) {
                // NER: no cache (or no tree) is SM_ERR_NULL_POINTER
                let cache = match slot {
                    Some(cache) => cache,
                    None => slot.insert(match make_curve_cache::<()>(k, curve, None) {
                        Ok(c) => c,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(e) => {
                            return Err(Failure::new(OP_FIC, IntersectFailure::CurveCacheNotBuilt)
                                .caused_by(e)
                                .into_error())
                        }
                    }),
                };
                let tree = cache.tree().ok_or_else(|| {
                    Failure::new(
                        OP_FIC,
                        IntersectFailure::Defect {
                            why: "a curve cache is returned only once its tessellation built \
                                  its tree, so a cache without one was handed out unbuilt",
                        },
                    )
                    .with_status(crate::error::SM_ERR_NULL_POINTER)
                    .into_error()
                })?;
                if tree.intersects_box(&int_bbox)? {
                    is_near_curve = true;
                    break;
                }
            }
            if is_near_curve {
                continue;
            }

            // an intersection curve start point
            let (found_answer, sol) = surface_local_surface_intersect(
                k,
                self.surface(SrfIndex::First),
                &self.uv_domains[0],
                self.surface(SrfIndex::Second),
                &self.uv_domains[1],
                self.this_approx_tol_3d,
                pair.uv_domains[0].evaluate(0.5, 0.5),
                pair.uv_domains[1].evaluate(0.5, 0.5),
                None,
                None,
                true,
            )?;
            if !found_answer {
                continue;
            }
            let [s0, s1, s2, s3] = sol;
            let uv = Point2::new(s0, s1);
            let surf_pnt = self.surface(SrfIndex::First).evaluate_point(k, uv)?;

            // a point on a curve already found
            if self.is_point_on_curve(k, surf_pnt, &out.curves_3d, None)? {
                continue;
            }

            // load the start point and trace it
            let uvs = [uv, Point2::new(s2, s3)];
            let mut fresh = TsectPnt::zeroed();
            fresh.point_type = IntersectionPointType::Unknown;
            let start = self.alloc_point(fresh);
            self.curve_trace_direction = 1.0;

            // a start point: no previous point
            let mut sp = self.point(start)?.clone();
            let r = self.compute_point_values(k, uvs, &mut sp, None, None);
            *self.point_mut(start)? = sp;
            if ignored(r)?.is_none() {
                continue;
            }

            self.start_point = Some(start);
            let input_trace_direction = self.curve_trace_direction;
            self.trace_curve(k, start, &out.curves_3d)?;

            // an open curve from an unbounded point, not reversed by the trace: trace
            // the other way too (not for an empty trace, WR-80)
            if !self.curve_is_closed
                && !self.point(start)?.is_bounded()
                && input_trace_direction == self.curve_trace_direction
            {
                self.trace_back(k, start, &out.curves_3d)?;
            }

            // add the curve of the curve points (which are cleared)
            self.flush_curve(k, out)?;
            self.start_point = None;
        }
        Ok(())
    }

    // ---- single curve drivers ----------------------------------------------------------

    /// Intersects the surfaces in a single curve through `points`
    /// (`DoPointIntersection`). The first point starts the trace (traced backwards
    /// too with `extend_before_start`); with a start direction, the last point ends it
    /// unless `extend_after_end`; the points between are through points. Each point is
    /// evaluated at its UV points (the first with the start direction as previous
    /// tangent, the last with the end direction); the first must be on both surfaces
    /// within `this_approx_tol_3d`. When the trace stops short of the last point at a
    /// singular point, the curve from there to the last point is joined on.
    ///
    /// # Errors
    ///
    /// `SM_ERR` without points, for a point that cannot be evaluated or a first point
    /// off the intersection; `SM_ERR_NULL_POINTER` when no start point was added;
    /// `InvalidInput` when a through point is already on a list or an id is unknown;
    /// those of the reversals, the flush, the singular-point retry and its joins;
    /// [`SolidError::Unported`] from unported callees.
    pub fn do_point_intersection(
        &mut self,
        k: &Kernel,
        points: &[TsectId],
        opts: &PointIntersectionOptions,
    ) -> Result<IntersectionCurve> {
        do_point_intersection_with(self, k, points, opts)
    }

    /// Traces a fillet law curve between the two points of `points`
    /// (`DoLawIntersection`): the intersection of the two offset surfaces (offset by
    /// the law's radius) with the section planes along the point curve. The end points
    /// are evaluated at the interval ends ([`SurfaceIntersector::compute_law_point_values`]);
    /// spans are split ([`SurfaceIntersector::split_span`]) until they pass
    /// [`SurfaceIntersector::test_span_accuracy`], then spans more than 2.7 times as
    /// long as a neighbour are split; the points are flushed into one curve.
    /// `this_approx_tol_3d` becomes the given tolerance (`1e-3` by default).
    ///
    /// # Errors
    ///
    /// `SM_ERR` unless there are two points; `SM_ERR_NULL_POINTER` unless both
    /// surfaces are offset surfaces; those of the law point evaluations, the splits,
    /// the span tests and the flush; `InvalidInput` for an unknown id or a subdivision
    /// that does not terminate; [`SolidError::Unported`] from unported callees.
    pub fn do_law_intersection(
        &mut self,
        k: &Kernel,
        points: &[TsectId],
        opts: &LawIntersectionOptions<'_>,
        law: &mut FilletLaw,
    ) -> Result<IntersectionCurve> {
        do_law_intersection_with(self, k, points, opts, law)
    }
}

/// [`SurfaceIntersector::do_law_intersection`] on the intersector of `v`, its virtual
/// calls (`EvaluateLawPoint` and `ComputePointValuesDelta` through
/// `ComputeLawPointValues`, `TestSpanAccuracy`, `FlushCurve`) dispatched to `v`.
///
/// # Errors
///
/// As [`SurfaceIntersector::do_law_intersection`], with the errors of `v`'s
/// overrides.
#[allow(clippy::too_many_lines)]
pub fn do_law_intersection_with<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    points: &[TsectId],
    opts: &LawIntersectionOptions<'_>,
    law_curve: &mut FilletLaw,
) -> Result<IntersectionCurve> {
    let [first, last] = points else {
        return Err(SolidError::intersect(
            OP_DLI,
            IntersectFailure::PointCountNotTaken {
                given: points.len(),
            },
        ));
    };
    let (first, last) = (*first, *last);

    // the point curve tolerance
    v.intersector_mut().this_approx_tol_3d = opts.approx_tol_3d.unwrap_or(1.0e-3);

    let delta_step = 1.0e-8;

    // the offset surfaces
    if !is_offset_surface(v.intersector().surface(SrfIndex::First)) {
        return Err(SolidError::intersect(
            OP_DLI,
            IntersectFailure::SurfaceNotOffset { surface: 0 },
        ));
    }
    if !is_offset_surface(v.intersector().surface(SrfIndex::Second)) {
        return Err(SolidError::intersect(
            OP_DLI,
            IntersectFailure::SurfaceNotOffset { surface: 1 },
        ));
    }

    let normals = [
        v.intersector().point(first)?.crv_deriv(),
        v.intersector().point(last)?.crv_deriv(),
    ];
    let ivl = opts.point_curve_interval;
    {
        let p = v.intersector_mut().point_mut(first)?;
        p.user_doubles[1] = ivl.min();
        p.user_doubles[0] = p.user_doubles[1];
    }
    {
        let p = v.intersector_mut().point_mut(last)?;
        p.user_doubles[1] = ivl.max();
        p.user_doubles[0] = p.user_doubles[1];
    }

    let law = LawPointOptions {
        law_orient: opts.law_orient,
        point_curve: opts.point_curve,
        point_curve_interval: ivl,
        normals,
        average_normals: opts.use_normal_plane_averaging,
        surface_orientations: opts.surface_orientations,
    };

    for (id, delta) in [(first, delta_step), (last, -delta_step)] {
        let mut p = v.intersector().point(id)?.clone();
        let r = compute_law_point_values_with(
            v,
            k,
            p.user_doubles[1],
            // (references to the point's own UV points upstream)
            LawGuess::PointUvs,
            delta,
            &law,
            law_curve,
            false,
            &mut p,
        );
        *v.intersector_mut().point_mut(id)? = p;
        r?;
    }

    v.intersector_mut().point_mut(first)?.curve_parameter = 0.0;
    let first_pos = v.intersector().point(first)?.crv_pos();
    let d = first_pos.distance(v.intersector().point(last)?.crv_pos());
    v.intersector_mut().point_mut(last)?.curve_parameter = d;

    let mut stack = vec![last, first];
    let mut curve_pnts = vec![first];

    while stack.len() > 1 {
        if stack.len() + curve_pnts.len() > MAX_LAW_POINTS {
            return Err(too_many(OP_DLI));
        }
        let curr = stack
            .pop()
            .ok_or_else(|| SolidError::invalid_input(OP_DLI, "empty stack"))?;
        let next = *stack
            .last()
            .ok_or_else(|| SolidError::invalid_input(OP_DLI, "empty stack"))?;

        let (curr_param, curr_pos) = {
            let p = v.intersector().point(curr)?;
            (p.curve_parameter, p.crv_pos())
        };
        let next_pos = v.intersector().point(next)?.crv_pos();
        v.intersector_mut().point_mut(next)?.curve_parameter =
            curr_param + curr_pos.distance(next_pos);

        // the new mid point
        let new_tsp = split_span_with(v, k, curr, next, delta_step, &law, law_curve)?;

        let acc = v.test_span_accuracy(k, curr, next, Some(new_tsp))?;
        if acc.found_good_point {
            // accept the point
            curve_pnts.push(next);
        } else {
            // subdivide more
            stack.push(new_tsp);
            stack.push(curr);
        }
    }

    // split spans much longer than their neighbours
    let split_factor = 2.7;
    let mut done = false;
    while !done {
        done = true;
        let mut ip = 1;
        while ip < curve_pnts.len() {
            if curve_pnts.len() > MAX_LAW_POINTS {
                return Err(too_many(OP_DLI));
            }
            let at = |i: usize| {
                curve_pnts
                    .get(i)
                    .copied()
                    .ok_or_else(|| SolidError::invalid_input(OP_DLI, "point index"))
            };
            let curr = at(ip - 1)?;
            let next = at(ip)?;
            let curr_param = v.intersector().point(curr)?.curve_parameter;
            let next_param = v.intersector().point(next)?.curve_parameter;
            let curr_param_range = next_param - curr_param;
            let mut split = false;
            if ip > 1 {
                let prev = at(ip - 2)?;
                let prev_param_range = curr_param - v.intersector().point(prev)?.curve_parameter;
                if curr_param_range > prev_param_range * split_factor {
                    split = true;
                }
            }
            if ip + 1 < curve_pnts.len() {
                let next_next = at(ip + 1)?;
                let next_param_range =
                    v.intersector().point(next_next)?.curve_parameter - next_param;
                if curr_param_range > next_param_range * split_factor {
                    split = true;
                }
            }
            if split {
                let new_tsect = split_span_with(v, k, curr, next, delta_step, &law, law_curve)?;
                curve_pnts.insert(ip, new_tsect);
                done = false;
            }
            ip += 1;
        }
    }

    for &id in &curve_pnts {
        // (status ignored, but linking a linked point is undefined upstream)
        if let Err(
            e @ (SolidError::InvalidInput { .. }
            | SolidError::PortInvariant { .. }
            | SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) = v.intersector_mut().add_point_to_curve(id)
        {
            return Err(e);
        }
    }

    v.intersector_mut().through_points.clear();
    v.intersector_mut().start_points.clear();

    let mut out = TsectCurves::default();
    v.flush_curve(k, &mut out)?;
    Ok(IntersectionCurve::from_single(out))
}

/// One `ComputeNextPoint` call of `TraceCurve`: updates `step` (the deviation and
/// angle only when set); `Ok(false)` when the call failed (`Unported` propagates).
fn trace_step<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    prev: TsectId,
    step_size: f64,
    next: TsectId,
    step: &mut Step,
) -> Result<bool> {
    // (not upstream: the start-point loop's bound, HANG-52)
    let base = v.intersector_mut();
    if base.trace_steps_left == 0 {
        base.trace_budget_refused = true;
        return Err(out_of_steps(OP_TRACE));
    }
    base.trace_steps_left -= 1;
    match v.compute_next_point(k, prev, step_size, next) {
        Ok(n) => {
            step.found_good_point = n.found_good_point;
            if let Some(d) = n.deviation_found {
                step.deviation = d;
            }
            if let Some(a) = n.angle_found_rad {
                step.angle_found = a;
            }
            step.clipped = n.clipped;
            step.hit_boundary = n.boundary_hit;
            step.terminal_contact = n.terminal_contact;
            Ok(true)
        }
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// Not upstream (#16669): the most traced points [`approach_certified`] puts before a
/// snapped point.
pub const MAX_APPROACH_POINTS: usize = 16;

/// The points a trace stops at (upstream's 5000): past them the tolerance is too small for
/// the curve, or a surface is poorly defined.
pub const MAX_TRACE_POINTS: usize = 5000;

/// Not upstream (#26784): the points in each window a trace is judged over for a stall
/// ([`STALL_PATH_TO_REACH`]). A trace that stalls this way would reach [`MAX_TRACE_POINTS`]
/// too, only much later.
pub const STALL_WINDOW_POINTS: usize = 200;

/// Not upstream (#26784): a window of [`STALL_WINDOW_POINTS`] points whose path (the sum of
/// its steps) is at least this many times its reach (the farthest any of its points lies from
/// where the window began), and whose reach is also under [`STALL_REACH_OF_TRACE`] of the
/// trace's own, stops the trace as stalled ([`IntersectFailure::TraceStalled`]): its points go
/// back and forth and no longer advance along the curve. The ratio has no tolerance or step
/// size in it, so a trace whose steps are a small part of its tolerance is never stopped for
/// being short. A trace that advances walks a little more than it reaches: at most 2.764 times
/// over the 1349 windows of every goldens unit. The trace that stalls on a variable round of a
/// rim narrowing to a point walks 119.1 times its reach in the window where it stalls. 10 is
/// 3.6 times the first and a twelfth of the second.
pub const STALL_PATH_TO_REACH: f64 = 10.0;

/// Not upstream (#26784): the part of the trace's own reach (the farthest any of its points
/// lies from its first) under which a window's reach must also lie to stop the trace as
/// stalled ([`STALL_PATH_TO_REACH`]). A coil walks many times its reach too: a fine thread's
/// helix walks `2 pi r` a turn and reaches at most `2 r` across it, so a window of several
/// turns can walk ten times its reach while every step advances. But a coil's window reaches
/// at least the coil's diameter, a thousandth of its trace's reach only on a coil a thousand
/// diameters long. The stalled trace's window reaches 6.6e-9 of its trace's reach (6.1
/// micrometres after 928 mm); over the windows of every goldens unit the least is 1.96e-2.
/// A trace that stalls before it has gone anywhere, within a thousand times its window's reach
/// of its first point, is not stopped here: it stops at [`MAX_TRACE_POINTS`] as before.
pub const STALL_REACH_OF_TRACE: f64 = 1e-3;

/// Not upstream (#26784): whether a full window of [`STALL_WINDOW_POINTS`] points stops its
/// trace as stalled: its `path` is at least [`STALL_PATH_TO_REACH`] times its `reach`, and that
/// reach is under [`STALL_REACH_OF_TRACE`] of the trace's own `trace_reach`.
pub(crate) fn stall_window_stops(path: f64, reach: f64, trace_reach: f64) -> bool {
    path >= STALL_PATH_TO_REACH * reach && reach < STALL_REACH_OF_TRACE * trace_reach
}

/// Not upstream (#16669): makes the span from the curve's last point `tsp` to `next` one
/// whose UV images are certified ([`SurfaceIntersector::span_images_certified`]), by
/// tracing points toward `next` and adding them to the curve. `TestPoint` snaps an
/// accepted point to a start, through or end point the span passed, and the span then
/// ends at that point's position and tangents, which no span test has seen: next to a
/// sphere's pole a seam crossing's exact UV tangent is many times the span's UV length,
/// and the UV image of a long span to it left the domain and missed the 3D span by 0.66.
/// Each added point is a trace step from the last one half way to `next` (shortened by the
/// trace's factor 1.5 until its span passes [`SurfaceIntersector::test_span_accuracy`] and
/// ends before `next`), into one point allocated per added point and reused by its tries,
/// as `TraceCurve` reuses its next point. `next` lies inside or on the domains' boundary; a
/// step ending before `next` that hits the boundary is refused (`IntersectFailed`), never
/// accepted, and a clipped step is retried shorter. The added points are not tested against the trace's targets (`TestPoint`):
/// `TestPoint` snapped to `next` as the first target on the span from `tsp`, and each
/// added point lies on the curve before `next` (ARGUED: the added points follow the same
/// curve between `tsp` and `next`, where that test found no earlier target). A span that
/// certifies as it is adds nothing; there is no shortcut for a short span, as a snapped
/// seam point can be a parameter step of 1e-10 and a whole period in u away.
///
/// # Errors
///
/// `IntersectFailed` when the span does not certify after [`MAX_APPROACH_POINTS`] points,
/// a step hits a domain boundary, or no step toward `next` passes before the trace's step
/// floor (`100 SM_EFF_ZERO`) or [`MAX_STEP_TRIES`]; [`SolidError::Cancelled`] (polled once
/// per try); those of the trace steps.
fn approach_certified<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    tsp: TsectId,
    next: TsectId,
    uv_tol: [f64; 2],
) -> Result<()> {
    let certified = |v: &V, from: TsectId| -> Result<bool> {
        let base = v.intersector();
        let (a, b) = (base.point(from)?, base.point(next)?);
        Ok(base.span_images_certified(k, a, b, b.curve_parameter - a.curve_parameter))
    };
    let mut from = tsp;
    for _ in 0..MAX_APPROACH_POINTS {
        k.check_cancelled(OP_APPROACH)?;
        if certified(v, from)? {
            return Ok(());
        }
        let (start, end) = {
            let base = v.intersector();
            (
                base.point(from)?.curve_parameter,
                base.point(next)?.curve_parameter,
            )
        };
        let mut step_size = (end - start) / 2.0;
        let mut st = Step {
            found_good_point: false,
            deviation: 0.0,
            angle_found: 0.0,
            clipped: false,
            hit_boundary: false,
            terminal_contact: false,
        };
        let mut fresh = TsectPnt::zeroed();
        fresh.point_type = IntersectionPointType::Unknown;
        let mid = v.intersector_mut().alloc_point(fresh);
        let mut tries = 0usize;
        loop {
            k.check_cancelled(OP_APPROACH)?;
            tries += 1;
            if tries > MAX_STEP_TRIES || step_size < EFF_ZERO * 100.0 {
                return Err(SolidError::intersect(
                    OP_APPROACH,
                    IntersectFailure::ApproachStepNotFound { tries: tries - 1 },
                ));
            }
            let ok = trace_step(v, k, from, step_size, mid, &mut st)?;
            if ok && (st.hit_boundary || st.terminal_contact) {
                return Err(SolidError::intersect(
                    OP_APPROACH,
                    IntersectFailure::ApproachHitBoundary,
                ));
            }
            let before = {
                let p = v.intersector().point(mid)?.curve_parameter;
                start < p && p < end
            };
            // A knot station shortens the step but remains inside the trace domains.
            let at_knot = v
                .intersector()
                .knot_departure
                .as_ref()
                .is_some_and(|(id, _)| *id == mid);
            if ok && st.found_good_point && (!st.clipped || at_knot) && before {
                break;
            }
            step_size /= 1.5;
        }
        v.intersector().check_in_domains(mid, uv_tol)?;
        v.intersector_mut().point_mut(mid)?.deviation = st.deviation;
        v.intersector_mut().add_point_to_curve(mid)?;
        from = v
            .intersector_mut()
            .append_knot_departure(mid)?
            .unwrap_or(mid);
    }
    if certified(v, from)? {
        return Ok(());
    }
    Err(SolidError::intersect(
        OP_APPROACH,
        IntersectFailure::ApproachNotCertified {
            points: MAX_APPROACH_POINTS,
        },
    ))
}

/// Not upstream (#16669): the bits of everything a span ending at `p` is built from: its
/// curve parameter, 3D point and derivative, and both surfaces' UV points and derivatives.
fn span_end_bits(p: &TsectPnt) -> [u64; 15] {
    let (c, d) = (p.crv_pos(), p.crv_deriv());
    let (u0, d0) = (p.uv_pos(SrfIndex::First), p.uv_deriv(SrfIndex::First));
    let (u1, d1) = (p.uv_pos(SrfIndex::Second), p.uv_deriv(SrfIndex::Second));
    [
        p.curve_parameter,
        c.x,
        c.y,
        c.z,
        d.x,
        d.y,
        d.z,
        u0.x,
        u0.y,
        d0.x,
        d0.y,
        u1.x,
        u1.y,
        d1.x,
        d1.y,
    ]
    .map(f64::to_bits)
}

/// `TestPoint(next, bDone)`: `done` keeps its value when upstream leaves it.
fn trace_test<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    next: TsectId,
    done: &mut bool,
) -> Result<()> {
    if let Some(d) = test_point_with(v, k, next)? {
        *done = d;
    }
    Ok(())
}

/// [`SurfaceIntersector::trace_curve`] on the intersector of `v`, with
/// `ComputeNextPoint` and `TestPoint`'s `ComputePointValues` dispatched to `v`.
///
/// # Errors
///
/// As [`SurfaceIntersector::trace_curve`].
#[allow(clippy::too_many_lines)]
pub fn trace_curve_with<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    start: TsectId,
    curves_3d: &[Curve],
) -> Result<()> {
    let uv_tol = v.intersector().trace_uv_tolerances();

    // when there are no points on the curve: pick a walking direction from the
    // start point
    if v.intersector().curve_points.is_empty() {
        // a new curve (fix WR-76)
        v.intersector_mut().lone_start_on_found_curve = None;
        let sp = v.intersector().point(start)?.clone();

        // 1. a tangent or coincidence start point: a single point curve
        if matches!(
            sp.point_type,
            IntersectionPointType::TangentPoint | IntersectionPointType::Coincidence
        ) {
            if !v
                .intersector()
                .is_point_on_curve(k, sp.crv_pos(), curves_3d, None)?
            {
                let p = v.intersector_mut().point_mut(start)?;
                p.curve_parameter = 0.0; // curves start at 0.0
                p.deviation = 0.0;
                v.intersector_mut().add_point_to_curve(start)?;
                v.intersector_mut().curve_is_closed = true; // Closed curve finishes the job
            }
            return Ok(());
        }

        // 2. place the start point on the curve
        {
            let p = v.intersector_mut().point_mut(start)?;
            p.curve_parameter = 0.0;
            p.deviation = 0.0;
        }
        v.intersector_mut().add_point_to_curve(start)?;

        // 3. when a tiny first step is out of bounds: reverse the direction
        let delta_0 =
            sp.uv_pos(SrfIndex::First) + (10.0 * EFF_ZERO_SQRT) * sp.uv_deriv(SrfIndex::First);
        let delta_1 =
            sp.uv_pos(SrfIndex::Second) + (10.0 * EFF_ZERO_SQRT) * sp.uv_deriv(SrfIndex::Second);
        let leaves = [
            !v.intersector().uv_domains[0].contains_point(delta_0, uv_tol[0]),
            !v.intersector().uv_domains[1].contains_point(delta_1, uv_tol[1]),
        ];
        // Not upstream (#27201): a start on a side of one domain is out of bounds when the
        // tiny step leaves that domain. The other domain's side can lie within the tiny
        // step (two seams 8e-6 apart, under its 1e-5): leaving it there is the curve's
        // short span up to that side, which the trace clips, not the wrong direction; taken
        // for one, the direction was reversed out of the start's own domain, and the span
        // between the two sides was never traced. A start on no side, or on a side of each,
        // reads both, as upstream.
        let on_side = [
            sp.is_on_domain_side(SrfIndex::First),
            sp.is_on_domain_side(SrfIndex::Second),
        ];
        let out = match on_side {
            [true, false] => leaves[0],
            [false, true] => leaves[1],
            _ => leaves[0] || leaves[1],
        };
        if out {
            if sp.is_bounded()
                && v.intersector()
                    .is_point_on_curve(k, sp.crv_pos(), curves_3d, None)?
            {
                // no curve to add here
                v.intersector_mut().curve_points.clear();
                v.intersector_mut().lone_start_on_found_curve = None;
                return Ok(());
            }
            v.intersector_mut().curve_trace_direction *= -1.0; // Reverse curve tracing direction
            v.intersector_mut().reverse_curve_direction()?;
        }
    }

    // Curve is not closed prior to tracing
    v.intersector_mut().curve_is_closed = false;

    let mut point_count: usize = 0;
    // not upstream (#18488): the trace just turned a corner (`turn_corner_at_stall`), and
    // the corner's next step gets the "already traced" tests of a trace's first step
    let mut after_corner = false;
    let mut step_size = 0.0;
    let mut done = false;
    // (dAngleFound is uninitialised upstream; it is only read after a good point,
    // whose span test set it)
    let mut st = Step {
        found_good_point: false,
        deviation: 0.0,
        angle_found: 0.0,
        clipped: false,
        hit_boundary: false,
        terminal_contact: false,
    };

    // (not upstream, #26784) the stall window: where it began, its last point, its path and
    // reach so far, and its points; and the trace's first point and its reach from it
    let mut trace_start: Option<Point3> = None;
    let mut trace_reach = 0.0f64;
    let mut stall_anchor: Option<Point3> = None;
    let mut stall_last: Option<Point3> = None;
    let (mut stall_path, mut stall_reach) = (0.0f64, 0.0f64);
    let mut stall_points = 0usize;

    // 4. iterate the trace, adding points to the curve
    let mut iterations = 0usize;
    while !done {
        k.check_cancelled(OP_TRACE)?;
        iterations += 1;
        if iterations > MAX_TRACE_ITERATIONS {
            return Err(too_many(OP_TRACE));
        }

        // 4a. the curve's last point
        let tsp = *v
            .intersector()
            .curve_points
            .last()
            .ok_or_else(|| SolidError::invalid_input(OP_TRACE, "no curve point"))?;

        // fix (WR-76, #392): a tangent curve traced from its other end that
        // has run onto the free end of an already traced curve is the same tangent
        // curve, whose earlier trace stopped part way; stop here so the two traces
        // meet instead of the second retracing the first
        if stop_at_found_curve_end(v, k, start, tsp, curves_3d, uv_tol)? {
            break;
        }

        // 4b. last step size if given, else 100 * this_approx_tol_3d
        step_size = v.intersector().compute_step_size(step_size);

        // 4c. a new point
        let mut fresh = TsectPnt::zeroed();
        fresh.point_type = IntersectionPointType::Unknown;
        let next = v.intersector_mut().alloc_point(fresh);

        // 4d. the next point for the current step size
        if !trace_step(v, k, tsp, step_size, next, &mut st)? {
            // an error return indicates that it can never succeed
            note_broken_off(v.intersector_mut(), tsp)?;
            break;
        }

        // stop cleanly when the previous point already reached a terminal singular contact
        if st.terminal_contact {
            break;
        }

        // when the next guess steps out of bounds (with a modest step) - stop
        if st.hit_boundary && step_size < v.intersector().this_approx_tol_3d * 100.0 {
            break;
        }

        // a good next point must be in both domains
        if st.found_good_point {
            v.intersector().check_in_domains(next, uv_tol)?;
        }

        let mut decreased_step_size = false;
        // Not upstream (#16669): the span-end bits the span test accepted, when the
        // step-growth loop's TestPoint may have moved the point since
        let mut tested_bits = None;

        // try smaller and smaller steps until the point is good
        let mut tries = 0usize;
        while !st.found_good_point {
            tries += 1;
            if tries > MAX_STEP_TRIES {
                return Err(too_many(OP_TRACE));
            }
            step_size /= 1.5;
            if step_size < EFF_ZERO * 100.0 {
                break;
            }
            decreased_step_size = true;
            if !trace_step(v, k, tsp, step_size, next, &mut st)? {
                st.found_good_point = false;
                break;
            }
            if st.found_good_point {
                v.intersector().check_in_domains(next, uv_tol)?;
            }
        }

        // no good point even with smaller steps - quit (not upstream, #18488: unless the
        // trace stalled beside a C0 knot line, where it turns the corner)
        if !st.found_good_point {
            if turn_corner_at_stall(v, k, tsp)? {
                step_size = 0.0;
                after_corner = true;
                continue;
            }
            note_broken_off(v.intersector_mut(), tsp)?;
            break;
        }

        // snap the good point to a through, start or end point it passed
        let mut last_curve_param = v.intersector().point(next)?.curve_parameter;
        trace_test(v, k, next, &mut done)?;
        if done || v.intersector().point(next)?.curve_parameter != last_curve_param {
            // fix (WR-76, #392): don't retrace an already found curve
            if (point_count == 0 || after_corner)
                && v.intersector()
                    .span_on_found_curve(k, tsp, next, curves_3d)?
            {
                drop_unturned_corner(v.intersector_mut());
                note_lone_start_on_found_curve(v.intersector_mut());
                break;
            }
            approach_certified(v, k, tsp, next, uv_tol)?;
            v.intersector_mut().add_point_to_curve(next)?;
            if done {
                break;
            }
            // (a corner on a line the trace crosses is no new start: see below)
            if turn_corner_at_crossing(v, k, next)? {
                step_size = 0.0;
            }
            after_corner = false;
            continue;
        }

        // try bigger steps when this one was easy
        if !st.clipped
            && !decreased_step_size
            && st.deviation < v.intersector().this_approx_tol_3d / 8.0
            && st.angle_found < v.intersector().this_ang_tol_rad / 4.0
        {
            last_curve_param = v.intersector().point(next)?.curve_parameter;

            let mut tries = 0usize;
            while st.found_good_point && !st.clipped {
                tries += 1;
                if tries > MAX_STEP_TRIES {
                    return Err(too_many(OP_TRACE));
                }
                step_size *= 1.5;
                if !trace_step(v, k, tsp, step_size, next, &mut st)? {
                    st.found_good_point = false;
                    break;
                }

                // quit increasing after a point that is no good
                if !st.found_good_point {
                    continue;
                }

                v.intersector().check_in_domains(next, uv_tol)?;

                // a refined step of zero: probably on a boundary
                let param = v.intersector().point(next)?.curve_parameter;
                if param <= last_curve_param + EFF_ZERO {
                    st.found_good_point = false;
                    break;
                }
                last_curve_param = param;

                // passed a through or end point, or a singularity
                tested_bits = Some(span_end_bits(v.intersector().point(next)?));
                trace_test(v, k, next, &mut done)?;
                if done || v.intersector().point(next)?.curve_parameter != last_curve_param {
                    if done {
                        // fix (WR-76, #392): don't retrace an already found curve
                        if (point_count == 0 || after_corner)
                            && v.intersector()
                                .span_on_found_curve(k, tsp, next, curves_3d)?
                        {
                            drop_unturned_corner(v.intersector_mut());
                            note_lone_start_on_found_curve(v.intersector_mut());
                            return Ok(());
                        }
                        // an end condition: done tracing
                        approach_certified(v, k, tsp, next, uv_tol)?;
                        v.intersector_mut().add_point_to_curve(next)?;
                        return Ok(());
                    }
                    break;
                }
            }

            // the last increase gave a bad point: step back to the last good one
            if !st.found_good_point {
                // (recomputed and span-tested afresh)
                tested_bits = None;
                step_size /= 1.5;
                let n = v.compute_next_point(k, tsp, step_size, next)?;
                st.found_good_point = n.found_good_point;
                if let Some(d) = n.deviation_found {
                    st.deviation = d;
                }
                if let Some(a) = n.angle_found_rad {
                    st.angle_found = a;
                }
                st.clipped = n.clipped;
                st.hit_boundary = n.boundary_hit;
                if st.found_good_point {
                    v.intersector().check_in_domains(next, uv_tol)?;
                }
            }
        }

        v.intersector_mut().clipped_by_through_point = false;

        // 4g. a step size this small: stop near the problem
        if step_size < EFF_ZERO * 100.0 {
            note_broken_off(v.intersector_mut(), tsp)?;
            // (bDone = TRUE: done tracing)
            break;
        }

        let (tsp_pos, tsp_deriv) = {
            let p = v.intersector().point(tsp)?;
            (p.crv_pos(), p.crv_deriv())
        };
        let (next_pos, next_deriv, next_type) = {
            let p = v.intersector().point(next)?;
            (p.crv_pos(), p.crv_deriv(), p.point_type)
        };
        let dist_moved = next_pos.distance(tsp_pos);
        let tol = EFF_ZERO * 100.0 * (1.0 + tsp_pos.max_dimension());
        if dist_moved < tol {
            // (not upstream, #18488: unless the trace stalled beside a C0 knot line)
            if turn_corner_at_stall(v, k, tsp)? {
                step_size = 0.0;
                after_corner = true;
                continue;
            }
            note_broken_off(v.intersector_mut(), tsp)?;
            // (bDone = TRUE: done tracing)
            break;
        }

        // the second point of the trace (or the first after a corner, #18488) on a curve
        // already found
        if (point_count == 0 || after_corner)
            && (next_type != IntersectionPointType::Singularity
                && v.intersector()
                    .is_point_on_curve(k, next_pos, curves_3d, None)?)
        {
            // unclipped points have to be on curves already traced
            if !st.clipped {
                // (bDone = TRUE: done tracing)
                break;
            }

            // test the span's mid point
            let herm = HermiteCurve::new(
                tsp_pos,
                tsp_deriv * step_size,
                next_pos,
                next_deriv * step_size,
                3,
            );
            let mid = herm.evaluate_point(0.5);
            if v.intersector().is_point_on_curve(k, mid, curves_3d, None)? {
                // (bDone = TRUE: done tracing)
                break;
            }
        }

        after_corner = false;
        // snap to a through or end point passed, then add the point
        if !done {
            let before_test = match tested_bits {
                Some(bits) => bits,
                None => span_end_bits(v.intersector().point(next)?),
            };
            trace_test(v, k, next, &mut done)?;
            let si = v.intersector_mut();
            let at_knot = si
                .knot_departure
                .as_ref()
                .is_some_and(|(id, _)| *id == next);
            let point = si.point_mut(next)?;
            point.deviation = if at_knot {
                st.deviation.max(point.deviation)
            } else {
                st.deviation
            };
            // a point TestPoint left bit for bit where it was ends a span the span test
            // certified
            if done || span_end_bits(v.intersector().point(next)?) != before_test {
                approach_certified(v, k, tsp, next, uv_tol)?;
            }
            v.intersector_mut().add_point_to_curve(next)?;
            if !done && close_onto_touching_end(v, k, next)? {
                done = true;
            }
            if !done {
                if v.intersector_mut().append_knot_departure(next)?.is_some() {
                    step_size = 0.0;
                    after_corner = true;
                } else if turn_corner_at_crossing(v, k, next)? {
                    // Not `after_corner` (#36578): the trace crossed the line and runs on, as it
                    // did before it turned corners there (#32914). With the "already traced"
                    // tests of a first step it stopped at the line where a short curve traced
                    // before covers the next step, and neither curve reached both ends.
                    step_size = 0.0;
                }
            }

            // (not upstream, #26784) a trace whose window walks many times as far as it gets,
            // in a speck of what the trace has covered, goes back and forth and no longer
            // advances: stop it as the point count below would, only sooner
            let pos = v.intersector().point(next)?.crv_pos();
            let start = *trace_start.get_or_insert(pos);
            trace_reach = trace_reach.max(pos.distance(start));
            let anchor = *stall_anchor.get_or_insert(pos);
            if let Some(last) = stall_last {
                stall_path += pos.distance(last);
            }
            stall_reach = stall_reach.max(pos.distance(anchor));
            stall_last = Some(pos);
            stall_points += 1;
            if stall_points >= STALL_WINDOW_POINTS {
                if stall_window_stops(stall_path, stall_reach, trace_reach) {
                    return Err(SolidError::intersect(
                        OP_TRACE,
                        IntersectFailure::TraceStalled {
                            points: stall_points,
                        },
                    ));
                }
                stall_anchor = Some(pos);
                (stall_path, stall_reach, stall_points) = (0.0, 0.0, 0);
            }
        }

        // 4i. count the points
        point_count += 1;
        if point_count == MAX_TRACE_POINTS {
            // the tolerance is too small or a surface is poorly defined
            return Err(SolidError::intersect(
                OP_TRACE,
                IntersectFailure::TraceTooLong {
                    limit: MAX_TRACE_POINTS,
                },
            ));
        }
    }
    drop_unturned_corner(v.intersector_mut());
    Ok(())
}

/// Notes that the trace could not go on from its last point `at`
/// ([`SurfaceIntersector::trace_broke_off`]), unless that lies on a side of a domain, where it ends.
/// Its parameters are held against the domains themselves: a derived intersector's point need not
/// be classified against them ([`TsectPnt::is_bounded`]).
fn note_broken_off(si: &mut SurfaceIntersector<'_>, at: TsectId) -> Result<()> {
    let point = si.point(at)?;
    let on_side = [SrfIndex::First, SrfIndex::Second]
        .into_iter()
        .zip(si.uv_domains.iter().zip(si.trace_uv_tolerances()))
        .any(|(s, (domain, tol))| domain.is_point_on_boundary(point.uv_pos(s), tol).0);
    if !on_side {
        si.trace_broke_off = true;
    }
    Ok(())
}

/// Not upstream (SolidCraft #42941): the outcome of a trace that made `traced`, its extension ended
/// where it could not go on ([`end_short_of_break`]). `from` is the curve parameter the extension
/// began at, `None` where the trace still had a point to reach: it is then left as it is, a trace
/// that stalled failed.
fn end_extension(
    si: &mut SurfaceIntersector<'_>,
    traced: Result<()>,
    from: Option<f64>,
) -> Result<()> {
    let Some(from) = from else {
        return traced;
    };
    let stalled = match &traced {
        Ok(()) if si.trace_broke_off => 0,
        Ok(()) => return Ok(()),
        Err(e) => match e.intersect_failure() {
            Some(IntersectFailure::TraceStalled { points }) => *points,
            _ => return traced,
        },
    };
    si.trace_broke_off = true;
    end_short_of_break(si, from, stalled)
}

/// Not upstream (SolidCraft #42941): an extension that could not go on ends at its last point
/// farther than the trace's tolerance from where it came to.
///
/// An extension runs on past the last point the trace was asked through. Where the curve itself
/// ends there (a chamfer's ball comes onto the cone's axis), the trace closes in on that end by
/// ever smaller steps, down to 1e-10, and breaks off or stalls: which of the two is down to the
/// last bits. Either way every point asked for is traced, and the crowd of points at the end
/// stands for one point within the tolerance. Left in the curve each is a station of the blend's
/// section, and the spans between them, where the curve's derivatives grow without bound, are
/// halved for as long as the certificate takes: 2,240 spans proved for one chamfer, 92 for its
/// mirror image.
///
/// `stalled` is how many points the trace went back and forth over before it stopped; they are
/// dropped first. `from` is the curve parameter the extension began at: no point up to it is
/// dropped.
fn end_short_of_break(
    si: &mut SurfaceIntersector<'_>,
    from: f64,
    mut stalled: usize,
) -> Result<()> {
    let Some(&last) = si.curve_points.last() else {
        return Ok(());
    };
    let end = si.point(last)?.crv_pos();
    while let Some(&id) = si.curve_points.last() {
        let point = si.point(id)?;
        let apart = point.crv_pos().distance(end) > si.this_approx_tol_3d;
        if point.curve_parameter <= from || (apart && stalled == 0) {
            break;
        }
        si.curve_points.pop();
        stalled = stalled.saturating_sub(1);
    }
    drop_unturned_corner(si);
    Ok(())
}

/// Not upstream (#18488): a trace that stopped right after turning a corner
/// (`turn_corner_at_stall`), with no point beyond it, does not turn it: the corner's
/// second point (both, for two lines turned at one point) is dropped and the curve ends at
/// the first, on the line, as a trace that stalls there on main. That is the trace whose
/// next step runs onto a curve already traced (another trace from the corner's other side
/// stalled at the same line and ended there), or that stops there for any other reason.
fn drop_unturned_corner(si: &mut SurfaceIntersector<'_>) {
    while si
        .curve_points
        .last()
        .is_some_and(|&last| si.point(last).is_ok_and(|p| p.corner))
    {
        si.curve_points.pop();
    }
}

/// Not upstream (#18488): when the trace stalled at its last point `tsp` beside a `C0`
/// knot line ([`SurfaceIntersector::corner_at_stall`]), `tsp` is
/// put on the line and the point the trace goes on from, `tsp` seen from the line's other
/// side, follows it at the same curve parameter: the curve turns a corner there
/// (`flush_curve` starts the next span at the second point). `false` when there is no
/// such line, and nothing is changed. The trace's next step gets the "already traced"
/// tests of its first step; a trace that ends there drops the second point
/// ([`drop_unturned_corner`]).
fn turn_corner_at_stall<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    tsp: TsectId,
) -> Result<bool> {
    let Some(corner) = v.intersector_mut().corner_at_stall(k, tsp)? else {
        return Ok(false);
    };
    let id = v.intersector_mut().alloc_point(corner);
    v.intersector_mut().add_point_to_curve(id)?;
    Ok(true)
}

/// When the latest trace span ended on a `C0` knot line of either surface across which a
/// first derivative jumps ([`SurfaceIntersector::corner_at_crossing`]), pushes the departing
/// side's corner point at the same curve parameter so the next span starts with that side's
/// tangents.
fn turn_corner_at_crossing<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    at: TsectId,
) -> Result<bool> {
    let Some(corner) = v.intersector_mut().corner_at_crossing(k, at)? else {
        return Ok(false);
    };
    let id = v.intersector_mut().alloc_point(corner);
    v.intersector_mut().add_point_to_curve(id)?;
    Ok(true)
}

/// Fix WR-76: a trace stopped because its first span from `tsp`, the curve's last point,
/// lies on a found curve ([`SurfaceIntersector::span_on_found_curve`], which requires
/// `tsp` within the tolerance of one). When `tsp` is the curve's only point, it is marked
/// so that [`SurfaceIntersector::flush_curve`] does not flush it as a touching point; a
/// trace back from it that adds points makes it a curve's end again.
fn note_lone_start_on_found_curve(si: &mut SurfaceIntersector<'_>) {
    si.lone_start_on_found_curve = match si.curve_points.as_slice() {
        [only] => Some(*only),
        _ => None,
    };
}

/// The secant corrections [`stop_at_found_curve_end`] makes to the step that ends a
/// shortened span at a found curve's end (each a `ComputeNextPoint`; the first-order step
/// is within a few percent of the end on the spans it sees, so two or three suffice).
const END_STEP_CORRECTIONS: usize = 4;

/// The loop-top test of the fix WR-76 (#392) in `TraceCurve` (the SolidCraft
/// fork's tangency-labs/smlib@0ce09f2): when the curve's last span `prev -> last` of a
/// near-tangent trace has gone past a free end of a found curve
/// ([`SurfaceIntersector::reaches_found_curve_end`]), the last span is shortened to end
/// there and the trace stops (`true`). The last point is dropped when the previous point
/// is already there. Where it is a singular point, the trace has run onto a junction of
/// branches, and its points from the junction on are replaced by a point on the tangent
/// of its last point before the junction ([`last_before_junction`],
/// [`end_on_previous_tangent`]); with the found curve's end in the last 5% of the span,
/// the singular point is at that end, and stays; with it just ahead of the singular point
/// (`end_t > 1`), the points from the junction on are replaced by the end's foot on the line,
/// or by the end itself where the branch curves off that line
/// ([`end_on_previous_tangent_at`]). Elsewhere it is replaced by a point a
/// shorter step from the previous one.
fn stop_at_found_curve_end<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    start: TsectId,
    last: TsectId,
    curves_3d: &[Curve],
    uv_tol: [f64; 2],
) -> Result<bool> {
    let points = &v.intersector().curve_points;
    let Some(&prev) = points.len().checked_sub(2).and_then(|i| points.get(i)) else {
        return Ok(false);
    };
    if prev == last {
        return Ok(false);
    }
    let first = points.first().copied();
    let Some((end_t, curve_end)) = v
        .intersector()
        .reaches_found_curve_end(k, start, prev, last, curves_3d)?
    else {
        return Ok(false);
    };

    // shorten the last span so it ends at that curve end rather than overlap it
    let (prev_uv0, prev_uv_deriv_len, prev_pos) = {
        let p = v.intersector().point(prev)?;
        (
            p.uv_pos(SrfIndex::First),
            p.uv_deriv(SrfIndex::First).length(),
            p.crv_pos(),
        )
    };
    let onto_junction =
        v.intersector().point(last)?.point_type == IntersectionPointType::Singularity;
    if end_t <= 0.05 && first != Some(prev) {
        // the previous point is already at that curve end
        v.intersector_mut().curve_points.pop();
    } else if end_t > 1.0 && onto_junction {
        // the end just ahead of the singular point (`reaches_found_curve_end`): the trace's
        // points from the junction on are replaced by the end's foot on its line, or by the
        // end itself where the branch curves off that line; where that point cannot be made
        // they stay, and the trace stops on its singular point
        let before = last_before_junction(v.intersector(), curve_end)?;
        end_on_previous_tangent_at(v, k, before, curve_end, uv_tol, true)?;
    } else if end_t < 0.95 && onto_junction {
        // a junction of branches: the trace's branch ends there on its own line, the line
        // of its last point before the junction
        let before = last_before_junction(v.intersector(), curve_end)?;
        end_on_previous_tangent(v, k, before, curve_end, uv_tol)?;
    } else if end_t < 0.95 && prev_uv_deriv_len > EFF_ZERO {
        let last_uv0 = v.intersector().point(last)?.uv_pos(SrfIndex::First);
        let mut short_step = end_t * last_uv0.distance(prev_uv0) / prev_uv_deriv_len;
        let tol = v.intersector().this_approx_tol_3d;
        let mut fresh = TsectPnt::zeroed();
        fresh.point_type = IntersectionPointType::Unknown;
        let end = v.intersector_mut().alloc_point(fresh.clone());
        // The step is the span's fraction of the previous point's uv tangent, a
        // first-order guess: on a curved span it stops short of or past the curve end
        // along the trace by much more than the tolerance, leaving a gap or an overlap
        // between the two traces. Secant corrections rescale the step by the fraction
        // of the stepped span at which the curve end lies until it is within the
        // tolerance of the step's end along the span.
        let mut accepted: Option<TsectPnt> = None;
        for _ in 0..=END_STEP_CORRECTIONS {
            *v.intersector_mut().point_mut(end)? = fresh.clone();
            let n = match v.compute_next_point(k, prev, short_step, end) {
                Ok(n) => n,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => break,
            };
            let (end_uv0, end_uv1, end_pos) = {
                let p = v.intersector().point(end)?;
                (
                    p.uv_pos(SrfIndex::First),
                    p.uv_pos(SrfIndex::Second),
                    p.crv_pos(),
                )
            };
            if !(n.found_good_point
                && v.intersector().uv_domains[0].contains_point(end_uv0, uv_tol[0])
                && v.intersector().uv_domains[1].contains_point(end_uv1, uv_tol[1]))
            {
                break;
            }
            let mut good = v.intersector().point(end)?.clone();
            good.deviation = n.deviation_found.unwrap_or(0.0);
            accepted = Some(good);
            let span = end_pos - prev_pos;
            let span_len_sq = span.length_squared();
            if span_len_sq <= 0.0 {
                break;
            }
            let t = (curve_end - prev_pos).dot(span) / span_len_sq;
            if (t - 1.0).abs() * sqrt(span_len_sq) <= tol || !(t > 0.0 && t < 2.0) {
                break;
            }
            short_step *= t;
        }
        // the last step that gave a good point in both domains (the first-order one
        // when no correction did)
        if let Some(good) = accepted {
            v.intersector_mut().curve_points.pop();
            *v.intersector_mut().point_mut(end)? = good;
            v.intersector_mut().add_point_to_curve(end)?;
        }
    }
    Ok(true)
}

/// Not upstream, not the fork's (#26766): the end of the last span of
/// [`stop_at_found_curve_end`] from `prev`, the trace's last point before the junction
/// ([`last_before_junction`]), where the trace has run onto a singular point: a junction
/// of branches, which the found curve ended on.
///
/// The surfaces are tangent at a junction, and a point there takes the values of
/// whichever branch rounding names. Stepped onto it as onto any other curve end, the
/// trace of a crossing branch got a point of the tangent branch, its tangent 60 degrees
/// from the trace's, which the span test refuses, and the overshooting last point stayed.
/// That point is an estimate of the singular point, solved to ten times the tolerance,
/// and lay 1.4e-6 beside the trace's line at the end of a span of 1.5e-5: an S-bend with
/// a radius of curvature of 2.5e-5, which the validity check refuses as a cusp.
///
/// The curve points after `prev` are replaced by the point at the foot of `curve_end` on
/// that point's tangent, where the first-order step aims, as a point of the branch the
/// trace is on: its curve tangent is that point's, and a tangent curve point there is the
/// singular point that the trace's own points are. That needs the foot more than the
/// tolerance ahead of `prev` and within the tolerance of both surfaces at
/// parameters inside the domains (the first-order step's, solved onto the foot), a point
/// whose values can be computed there, and a span to it that passes the trace's span test
/// ([`SurfaceIntersector::test_span_accuracy`]). Otherwise the curve points stay as they
/// were (`false`).
///
/// # Errors
///
/// [`SolidError::Unported`] and a cancellation; an unknown point id is
/// [`SolidError::InvalidInput`].
fn end_on_previous_tangent<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    prev: TsectId,
    curve_end: Point3,
    uv_tol: [f64; 2],
) -> Result<bool> {
    end_on_previous_tangent_at(v, k, prev, curve_end, uv_tol, false)
}

/// [`end_on_previous_tangent`], where `at_end` ending at `curve_end` itself rather than at
/// its foot on `prev`'s tangent when the foot lies more than the tolerance from it: for an
/// end within ten tolerances of the junction's last estimate. On a branch that curves away
/// from its tangent (a torus/cylinder tacnode) the foot lay 5.3e-5 off the contact; on a
/// straight one (#26766's disc at a 3 mm wall) the end lay 9e-7 beside the line, and ending
/// on the end itself bent the trace by 3 degrees over its last 1.7e-5, a cusp.
fn end_on_previous_tangent_at<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    prev: TsectId,
    curve_end: Point3,
    uv_tol: [f64; 2],
    at_end: bool,
) -> Result<bool> {
    let tol = v.intersector().this_approx_tol_3d;
    let prev_tsp = v.intersector().point(prev)?.clone();
    let tangent = prev_tsp.crv_deriv();
    let len = tangent.length();
    if len <= EFF_ZERO {
        return Ok(false);
    }
    let along = (curve_end - prev_tsp.crv_pos()).dot(tangent) / len;
    if along <= tol {
        return Ok(false);
    }
    let step = along / len;
    let on_line = prev_tsp.crv_pos() + tangent * step;
    // (an end within the tolerance of the line is on the trace's branch to the tolerance:
    // ending on the line leaves no bend; farther off, the branch curves away from its
    // tangent, and the end itself is the junction)
    let foot = if at_end && on_line.distance(curve_end) > tol {
        curve_end
    } else {
        on_line
    };

    // the foot's parameters on a surface, from the first-order step's
    let foot_uv = |s: SrfIndex, domain: &Extent2d, uv_tol: f64| -> Result<Option<Point2>> {
        let surface = v.intersector().surface(s);
        let guess = prev_tsp.uv_pos(s) + prev_tsp.uv_deriv(s) * step;
        let solved = super::p1::surface_local_point_solve(k, surface, domain, foot, guess);
        let Some((found, [a, b])) = ignored(solved)? else {
            return Ok(None);
        };
        let uv = Point2::new(a, b);
        let Some(on) = ignored(surface.evaluate_point(k, uv))? else {
            return Ok(None);
        };
        let there = found && on.distance(foot) <= tol && domain.contains_point(uv, uv_tol);
        Ok(there.then_some(uv))
    };
    let [domain0, domain1] = v.intersector().uv_domains;
    let [uv_tol0, uv_tol1] = uv_tol;
    let Some(uv0) = foot_uv(SrfIndex::First, &domain0, uv_tol0)? else {
        return Ok(false);
    };
    let Some(uv1) = foot_uv(SrfIndex::Second, &domain1, uv_tol1)? else {
        return Ok(false);
    };

    let mut end_tsp = TsectPnt::zeroed();
    end_tsp.point_type = IntersectionPointType::Unknown;
    let values = v.compute_point_values(k, [uv0, uv1], &mut end_tsp, Some(&prev_tsp), None);
    if ignored(values)?.is_none()
        || matches!(
            end_tsp.point_type,
            IntersectionPointType::TangentPoint | IntersectionPointType::Coincidence
        )
        || end_tsp.crv_pos().distance(foot) > tol
    {
        return Ok(false);
    }
    // the branch the trace is on, not the one the point's values name
    *end_tsp.crv_deriv_mut() = tangent / len;
    if ignored(super::p2::drop_crv_deriv(&mut end_tsp))?.is_none() {
        return Ok(false);
    }
    if end_tsp.point_type == IntersectionPointType::TangentCurve {
        end_tsp.point_type = IntersectionPointType::Singularity;
    }
    end_tsp.curve_parameter =
        prev_tsp.curve_parameter + end_tsp.crv_pos().distance(prev_tsp.crv_pos());
    let end = v.intersector_mut().alloc_point(end_tsp);
    let Some(acc) = ignored(v.intersector_mut().test_span_accuracy(k, prev, end))? else {
        return Ok(false);
    };
    if !acc.found_good_point {
        return Ok(false);
    }
    v.intersector_mut().point_mut(end)?.deviation = acc.deviation_found.unwrap_or(0.0);
    // the points after `prev`: the last point and the estimates of the junction before it
    let points = &mut v.intersector_mut().curve_points;
    let kept = points
        .iter()
        .rposition(|&id| id == prev)
        .map_or(0, |i| i + 1);
    points.truncate(kept);
    v.intersector_mut().add_point_to_curve(end)?;
    Ok(true)
}

/// Not upstream, not the fork's (#26766): the curve point that [`stop_at_found_curve_end`]
/// ends the trace's branch from, where the trace has run onto a junction of branches that
/// a found curve ended on at `curve_end`: the last curve point before the last one that
/// is not itself an estimate of the junction.
///
/// A trace can take more than one step at a junction before a span of it passes the found
/// curve's end. Each step there gives another singular point, an estimate of the junction
/// solved to ten times the tolerance. The found curve's end is not more than the tolerance
/// ahead of such a point along its tangent, so no span from it ends there
/// ([`end_on_previous_tangent`]), and the points stayed: the trace of a cavity edge ended
/// with a span of 1.5e-5 onto an estimate 1e-6 beside its line, an S-bend with a radius
/// of curvature of 3.7e-5, which the validity check refuses as a cusp. Such points are
/// passed over, back to an ordinary point or to a singular one that the found curve's end
/// is more than the tolerance ahead of. With no such point, it is the trace's first.
///
/// # Errors
///
/// An unknown point id, or fewer than two curve points, is [`SolidError::InvalidInput`].
fn last_before_junction(si: &SurfaceIntersector<'_>, curve_end: Point3) -> Result<TsectId> {
    let tol = si.this_approx_tol_3d;
    let mut earlier = si.curve_points.iter().rev().skip(1).copied();
    let mut before = earlier
        .next()
        .ok_or_else(|| SolidError::invalid_input(OP_TRACE, "no curve point before the last"))?;
    for next in earlier {
        let p = si.point(before)?;
        let tangent = p.crv_deriv();
        let len = tangent.length();
        let at_junction = p.point_type == IntersectionPointType::Singularity
            && len > EFF_ZERO
            && (curve_end - p.crv_pos()).dot(tangent) / len <= tol;
        if !at_junction {
            break;
        }
        before = next;
    }
    Ok(before)
}

/// [`SurfaceIntersector::do_point_intersection`] on the intersector of `v`, its
/// virtual calls (`ComputePointValues`, `FlushCurve`, and through `TraceCurve`
/// `ComputeNextPoint`) dispatched to `v`: the base driver as a derived intersector
/// runs it (`SmFilletIntersector` through `sFI.DoPointIntersection`).
///
/// # Errors
///
/// As [`SurfaceIntersector::do_point_intersection`].
pub fn do_point_intersection_with<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    points: &[TsectId],
    opts: &PointIntersectionOptions,
) -> Result<IntersectionCurve> {
    do_point_intersection_body(v, k, points, opts, false)
}

#[allow(clippy::too_many_lines)]
/// Not upstream (#2500): an extension that came back onto the curve already traced
/// (`extension_closed`) keeps the curve points up to half its length past `from` (the
/// curve parameter it started at), the other half of the gap being the other end's; the
/// point at the half is the last kept one past it. Clears `extension_closed`.
///
/// # Errors
///
/// An unknown curve point.
fn keep_half_of_closed_extension<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    from: f64,
) -> Result<()> {
    v.intersector_mut().extension_closed = false;
    let Some(&last) = v.intersector().curve_points.last() else {
        return Ok(());
    };
    let half = from + 0.5 * (v.intersector().point(last)?.curve_parameter - from);
    pop_curve_points_past(v, half)
}

/// Pops the curve points past `half` from the back: the first point past it is the last
/// kept one, and at least two points are kept.
///
/// # Errors
///
/// An unknown curve point.
fn pop_curve_points_past<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    half: f64,
) -> Result<()> {
    while v.intersector().curve_points.len() > 2 {
        let n = v.intersector().curve_points.len();
        let (Some(&before), Some(&tail)) = (
            v.intersector().curve_points.get(n - 2),
            v.intersector().curve_points.get(n - 1),
        ) else {
            break;
        };
        if v.intersector().point(before)?.curve_parameter < half
            || v.intersector().point(tail)?.curve_parameter <= half
        {
            break;
        }
        v.intersector_mut().curve_points.pop();
    }
    Ok(())
}

/// Not upstream (#2500, completed): the extension back from the start came back onto the
/// end of the extension past the end, which had stopped short of the start (at the edge of
/// the trace's domain, which may reach round a closed turn further than half of it). The
/// curve is closed and its gap is now known: each end keeps what it would have kept had
/// the extension past the end come back to the start itself.
///
/// The curve points run from the end of the extension past the end (parameter 0) through
/// the start (`start_param`) to the end of the extension back, where it closed: that last
/// parameter is the closed curve's length. In those parameters:
/// - the extension past the end keeps half of its run round the closed curve past the
///   traced curve's end, `through` (the last through point; its parameter is still the
///   trace's own, `at`, as it is not one of the curve points the reversal
///   re-parametrised): the points before `start_param - forward_half` are dropped from the
///   front, the point at it being the first kept one. As `forward_half = at + (length -
///   at) / 2` is at least `at`, that is never past the traced curve's end, at
///   `start_param - at` here;
/// - the extension back keeps half of its run past `start_param` round to that end, as far
///   as it traced.
///
/// An extension past the end that stopped within its half keeps all of it, and the one back
/// keeps half of its own run, as [`keep_half_of_closed_extension`]; so does a trace that
/// never reached its last through point (no extension past the end to share). Clears
/// `extension_closed`.
///
/// # Errors
///
/// An unknown curve point.
fn keep_halves_of_closed_extensions<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    start_param: f64,
    through: Option<TsectId>,
) -> Result<()> {
    let Some(&last) = v.intersector().curve_points.last() else {
        v.intersector_mut().extension_closed = false;
        return Ok(());
    };
    let length = v.intersector().point(last)?.curve_parameter;
    // the traced curve's end, the last through point's parameter in the trace's own (a
    // negative one: not reached)
    let at = match through {
        Some(through) => v.intersector().point(through)?.curve_parameter,
        None => -1.0,
    };
    if !(at >= 0.0 && at <= start_param) {
        return keep_half_of_closed_extension(v, start_param);
    }
    // where the extension past the end would have kept to, in the trace's parameters (it
    // ran from the start, at 0, to `start_param`)
    let forward_half = at + 0.5 * (length - at);
    if start_param <= forward_half {
        return keep_half_of_closed_extension(v, start_param);
    }
    v.intersector_mut().extension_closed = false;
    // the extension back keeps half of its run round to that end
    let backward_half = start_param + 0.5 * (length - forward_half);
    pop_curve_points_past(v, backward_half)?;
    // the extension past the end is dropped from the front down to its half
    let cut = start_param - forward_half;
    let mut keep_from = 0;
    while v.intersector().curve_points.len() - keep_from > 2 {
        let Some(&next) = v.intersector().curve_points.get(keep_from + 1) else {
            break;
        };
        if v.intersector().point(next)?.curve_parameter > cut {
            break;
        }
        keep_from += 1;
    }
    let kept: Vec<TsectId> = v
        .intersector()
        .curve_points
        .iter()
        .skip(keep_from)
        .copied()
        .collect();
    v.intersector_mut().curve_points = kept;
    Ok(())
}

fn do_point_intersection_body<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    points: &[TsectId],
    opts: &PointIntersectionOptions,
    inside_me: bool,
) -> Result<IntersectionCurve> {
    // init output
    v.intersector_mut().curve_trace_direction = 1.0;

    // no work - no through points specified
    if points.is_empty() {
        return Err(SolidError::intersect(
            OP_DPI,
            IntersectFailure::PointCountNotTaken { given: 0 },
        ));
    }

    // Use supplied tolerances when given
    if let Some(t) = opts.approx_tol_3d {
        v.intersector_mut().this_approx_tol_3d = t;
    }
    if let Some(a) = opts.ang_tol_rad {
        v.intersector_mut().this_ang_tol_rad = a;
    }

    let mut out = TsectCurves::default();

    // init the through and start point lists
    v.intersector_mut().through_points.clear();
    v.intersector_mut().start_points.clear();
    v.intersector_mut().extension_closes_at = None;

    // an optional start direction as the 3D tangent of a previous point
    let temp_tsp = opts.start_direction.map(|d| {
        let mut t = TsectPnt::new();
        t.point_type = IntersectionPointType::Unknown;
        t.curve_pv[1] = d;
        t
    });
    // an optional end direction likewise
    let temp_end_tsp = opts.end_direction.map(|d| {
        let mut t = TsectPnt::new();
        t.curve_pv[1] = d;
        t
    });
    let mut prev_tsp: Option<&TsectPnt> = temp_tsp.as_ref();

    let n = points.len();
    for (ii, &pid) in points.iter().enumerate() {
        // initialize its values to unknown
        let mut tsp = {
            let p = v.intersector_mut().point_mut(pid)?;
            p.point_type = IntersectionPointType::Unknown;
            p.curve_parameter = -1.0;
            p.clone()
        };
        let uvs = [tsp.uv_pos(SrfIndex::First), tsp.uv_pos(SrfIndex::Second)];

        // the start direction for the first point, the end direction for the last
        if ii > 0 {
            prev_tsp = None;
        }
        if ii == n - 1 {
            prev_tsp = temp_end_tsp.as_ref();
        }

        let r = v.compute_point_values(k, uvs, &mut tsp, prev_tsp, None);
        *v.intersector_mut().point_mut(pid)? = tsp.clone();
        match r {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => {
                return Err(
                    Failure::new(OP_DPI, IntersectFailure::ThroughPointNotEvaluated)
                        .caused_by(e)
                        .into_error(),
                )
            }
        }

        // the first points must be on both surfaces
        if ii == 0
            && !tsp.srf_pos(SrfIndex::First).closer_than(
                v.intersector().this_approx_tol_3d,
                tsp.srf_pos(SrfIndex::Second),
            )
        {
            return Err(SolidError::intersect(
                OP_DPI,
                IntersectFailure::PointNotOnBothSurfaces,
            ));
        }

        if ii == 0 {
            // a copy of the first point is the start point
            let mut start = TsectPnt::zeroed();
            start.assign(&tsp);
            let start_id = v.intersector_mut().alloc_point(start);
            // (status ignored upstream; passed on as the fork does, bcc6f01)
            v.intersector_mut().add_start_point(k, start_id)?;
            v.intersector_mut().point_mut(pid)?.curve_parameter = 0.0;
            if !(opts.start_direction.is_some() && n > 1) {
                v.intersector_mut().start_point = Some(start_id);
            }
        } else if ii == n - 1 && opts.start_direction.is_some() && !opts.extend_after_end {
            // the last point ends the curve
            v.intersector_mut().end_point = Some(pid);
        } else {
            // the points between are through points (status ignored upstream, where
            // linking a linked point is undefined; passed on as the fork does, bcc6f01)
            v.intersector_mut().add_through_point(pid)?;
        }
    }

    // trace from the last start point (added above; only a caller's override of
    // `compute_point_values` that re-enters the driver clears it)
    let tsp_id = v
        .intersector_mut()
        .start_points
        .pop()
        .ok_or_else(|| SolidError::intersect(OP_DPI, IntersectFailure::StartPointLost))?;
    v.intersector_mut().curve_trace_direction = 1.0;

    // tracing beyond the end: clip the extension
    if v.intersector().extension_distance > 0.0
        && opts.extend_after_end
        && v.intersector().end_point.is_none()
    {
        v.intersector_mut().doing_extension_clipping = true;
    }
    // Not upstream (#2500): an extension past the end stops back at the start
    v.intersector_mut().extension_closed = false;
    v.intersector_mut().traced_end_parameter = None;
    v.intersector_mut().trace_broke_off = false;
    if v.intersector().extension_stops_on_closure
        && opts.extend_after_end
        && v.intersector().end_point.is_none()
    {
        let start = v.intersector().point(tsp_id)?.crv_pos();
        v.intersector_mut().extension_closes_at = Some(start);
        v.intersector_mut().extension_left_closure = false;
    }

    // Reverse direction of tracing if indicated by the start direction
    if let Some(d) = opts.start_direction {
        let p = v.intersector_mut().point_mut(tsp_id)?;
        if d.dot(p.crv_deriv()) < -EFF_ZERO {
            p.curve_pv[1] = -p.curve_pv[1];
            p.uv_curve_pv[0][1] = -p.uv_curve_pv[0][1];
            p.uv_curve_pv[1][1] = -p.uv_curve_pv[1][1];
            v.intersector_mut().curve_trace_direction = -1.0;
        }
    }

    // the last curve point of the trace
    let mut final_tsp = None;

    let input_trace_direction = v.intersector().curve_trace_direction;
    let forward = trace_curve_with(v, k, tsp_id, &out.curves_3d);
    let past_the_end = v
        .intersector()
        .traced_end_parameter
        .filter(|_| v.intersector().on_extension());
    let traced = match end_extension(v.intersector_mut(), forward, past_the_end) {
        Ok(()) => true,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => {
            v.intersector_mut().trace_broke_off = true;
            false
        }
    };
    // Not upstream: whether the extension past the end came back to the start (and kept half
    // of the gap), for the extension back from the start below
    let forward_closed = traced && v.intersector().extension_closed;
    if forward_closed {
        // the extension past the end came back to the start: half of its run from the
        // traced curve's end (SolidCraft #19684: not `last_through_parameter`, which only
        // an arc's clipped extension records; elsewhere it read 0, the start, and a closed
        // run round a spline kept half of the whole curve, dropping the end of the edge's
        // own span). A trace that never reached its last through point ends at its start.
        let from = v.intersector().traced_end_parameter.unwrap_or(0.0);
        keep_half_of_closed_extension(v, from)?;
    }
    v.intersector_mut().extension_closes_at = None;
    if traced {
        close_to_boundary_end_point(v, k)?;
        // trace backwards from the first point too
        if opts.extend_before_start
            && !v.intersector().curve_is_closed
            && !v.intersector().curve_points.is_empty()
            && input_trace_direction == v.intersector().curve_trace_direction
        {
            v.intersector_mut().reverse_curve_direction()?;
            v.intersector_mut().curve_trace_direction *= -1.0;
            // Not upstream (#2500): the extension back from the start stops at the
            // traced curve's end (the reversed curve's first point)
            v.intersector_mut().extension_closes_at = None;
            v.intersector_mut().extension_closed = false;
            let start_param = match v.intersector().curve_points.last().copied() {
                Some(id) => v.intersector().point(id)?.curve_parameter,
                None => 0.0,
            };
            // Not upstream (#26569): a clipped extension back from the start runs the
            // extension distance past the start, as the one past the end runs it past the
            // last through point. Upstream keeps the forward pass's last through parameter,
            // which the reversed curve (its old end at 0) puts behind the start, so the
            // extension had only what the forward extension left of the distance: one step
            // when that one ran the whole distance. A forward pass that never reached its
            // last through point (the parameter still 0, which `TraceCurve` reads as "not
            // clipping yet") leaves the extension unclipped, as upstream. The forward pass's
            // value comes back after the extension, so a later pass on this intersector clips
            // as before.
            let forward_last_through = v.intersector().last_through_parameter;
            if v.intersector().doing_extension_clipping && forward_last_through != 0.0 {
                v.intersector_mut().last_through_parameter = start_param;
            }
            if v.intersector().extension_stops_on_closure {
                let ends = (
                    v.intersector().curve_points.first().copied(),
                    v.intersector().curve_points.last().copied(),
                );
                if let (Some(first), Some(last)) = ends {
                    let end = v.intersector().point(first)?.crv_pos();
                    let start = v.intersector().point(last)?.crv_pos();
                    // a curve traced away from its start closes back on its end
                    if end.distance(start) > 10.0 * v.intersector().this_approx_tol_3d {
                        v.intersector_mut().extension_closes_at = Some(end);
                        v.intersector_mut().extension_left_closure = false;
                    }
                }
            }
            let forward_broke_off = core::mem::take(&mut v.intersector_mut().trace_broke_off);
            v.intersector_mut().extending_back = true;
            let backward = trace_curve_with(v, k, tsp_id, &out.curves_3d);
            v.intersector_mut().extending_back = false;
            let backward = end_extension(v.intersector_mut(), backward, Some(start_param));
            v.intersector_mut().trace_broke_off |= forward_broke_off;
            v.intersector_mut().extension_closes_at = None;
            v.intersector_mut().last_through_parameter = forward_last_through;
            backward?;
            if v.intersector().extension_closed {
                if forward_closed {
                    keep_half_of_closed_extension(v, start_param)?;
                } else {
                    let through = points.last().copied();
                    keep_halves_of_closed_extensions(v, start_param, through)?;
                }
            }
            v.intersector_mut().reverse_curve_direction()?;
            v.intersector_mut().curve_trace_direction *= -1.0;
        }

        final_tsp = v.intersector().curve_points.last().copied();

        // the curve points become curves
        v.flush_curve(k, &mut out)?;
    }

    // a trace that stopped at a singular point before the last point
    let last = *points
        .last()
        .ok_or_else(|| SolidError::invalid_input(OP_DPI, "no points"))?;
    let mut is_singular = false;
    if out.curves_3d.len() == 1 && v.intersector().point(last)?.curve_parameter < 0.0 && !inside_me
    {
        if let Some(f) = final_tsp {
            let (uv0, uv1) = {
                let p = v.intersector().point(f)?;
                (p.uv_pos(SrfIndex::First), p.uv_pos(SrfIndex::Second))
            };
            is_singular = surface_is_singularity(k, v.intersector().surface(SrfIndex::First), uv0)?;
            is_singular |=
                surface_is_singularity(k, v.intersector().surface(SrfIndex::Second), uv1)?;
        }
    }

    let mut res = IntersectionCurve::from_single(out);
    if is_singular {
        join_from_singular_point(v, k, last, opts, &mut res)?;
    }
    Ok(res)
}

/// Whether the cubic Hermite span `(a, b)` has consecutive 3D Bezier control points within
/// `pole_tol` (`SmBSplineCurve::Test #15`, `Bad Repeated CPts`).
fn span_has_coincident_cpts(a: &TsectPnt, b: &TsectPnt, pole_tol: f64) -> bool {
    let scale = b.curve_parameter - a.curve_parameter;
    if !scale.is_finite() || scale <= 0.0 {
        return true;
    }
    let p1 = a.crv_pos();
    let p4 = b.crv_pos();
    let p2 = p1 + a.crv_deriv() * (scale / 3.0);
    let p3 = p4 - b.crv_deriv() * (scale / 3.0);
    p1.closer_than(pole_tol, p2) || p2.closer_than(pole_tol, p3) || p3.closer_than(pole_tol, p4)
}

/// Minimum 3D radius of curvature sampled across the cubic Hermite span `(p0, m0) -> (p1, m1)`.
fn hermite_3d_min_radius(p0: Vec3, m0: Vec3, p1: Vec3, m1: Vec3) -> f64 {
    let chord = p1 - p0;
    let mut min_r = f64::INFINITY;
    for i in 0_u8..=8 {
        let u = f64::from(i) / 8.0;
        let u2 = u * u;
        let h1 = chord * (6.0 * u * (1.0 - u))
            + m0 * (3.0 * u2 - 4.0 * u + 1.0)
            + m1 * (3.0 * u2 - 2.0 * u);
        let h2 = chord * (6.0 - 12.0 * u) + m0 * (6.0 * u - 4.0) + m1 * (6.0 * u - 2.0);
        let speed = h1.length();
        if !speed.is_finite() || speed <= EFF_ZERO {
            return 0.0;
        }
        let cross = h1.cross(h2).length();
        if !cross.is_finite() {
            return 0.0;
        }
        if cross > EFF_ZERO * speed * speed {
            let r = (speed * speed * speed) / cross;
            if r < min_r {
                min_r = r;
            }
        }
    }
    min_r
}

/// Minimum 3D radius of curvature of the closing span `(anchor, closing)` vs the
/// `SmBSplineCurve::Test #14` threshold `(diag_3d / max(1, total_t)) / 10_000` with a 25%
/// safety margin (`8_000`) to account for between-sample curvature peaks and UV metric scaling.
fn span_has_tight_3d_curvature(
    si: &SurfaceIntersector<'_>,
    anchor_idx: usize,
    anchor: &TsectPnt,
    closing: &TsectPnt,
) -> Result<bool> {
    const CUSP_GUARD_DIVISOR: f64 = 8_000.0;
    let step = closing.curve_parameter - anchor.curve_parameter;
    if !step.is_finite() || step <= 0.0 {
        return Ok(true);
    }
    let Some(&first_id) = si.curve_points.first() else {
        return Ok(true);
    };
    let first_param = si.point(first_id)?.curve_parameter;
    let total_t = (closing.curve_parameter - first_param).max(1.0);

    let mut min3 = closing.crv_pos();
    let mut max3 = min3;
    for &id in si.curve_points.iter().take(anchor_idx + 1) {
        let q = si.point(id)?.crv_pos();
        min3 = Vec3::new(min3.x.min(q.x), min3.y.min(q.y), min3.z.min(q.z));
        max3 = Vec3::new(max3.x.max(q.x), max3.y.max(q.y), max3.z.max(q.z));
    }
    let min_allowed = ((max3 - min3).length() / total_t) / CUSP_GUARD_DIVISOR;
    let min_r3 = hermite_3d_min_radius(
        anchor.crv_pos(),
        anchor.crv_deriv() * step,
        closing.crv_pos(),
        closing.crv_deriv() * step,
    );
    Ok(min_r3.is_nan() || min_r3 < min_allowed)
}

/// Not upstream (#44221): ends the trace, now at `last`, on its last given point when the surfaces
/// are a hair off touching there ([`SurfaceIntersector::end_nearly_touches`]) and run together,
/// within the trace's tolerance, all the way from `last` to it.
///
/// Where two surfaces touch, two branches of their intersection cross. A hair off (walls that a
/// sketch's rounding leaves 1e-5 radians from tangent) the branches come apart, and one turns
/// into the other a few micrometres before the end: a trace that follows it exactly turns off
/// there and goes back and forth. Within the tolerance the straight run to the end is as much
/// the surfaces' intersection.
fn close_onto_touching_end<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    last: TsectId,
) -> Result<bool> {
    if !v.intersector().end_nearly_touches {
        return Ok(false);
    }
    let si = v.intersector();
    let Some(end_id) = si.end_point.or(match si.through_points.as_slice() {
        [only] => Some(*only),
        _ => None,
    }) else {
        return Ok(false);
    };
    // a given point the trace has not reached yet (its parameter is below 0 until then) comes first
    for &id in &si.through_points {
        if id != end_id && si.point(id)?.curve_parameter < 0.0 {
            return Ok(false);
        }
    }
    let (from, end) = (si.point(last)?.clone(), si.point(end_id)?.clone());
    let (tol, ang_tol) = (si.this_approx_tol_3d, si.this_ang_tol_rad);
    let run = end.crv_pos() - from.crv_pos();
    let length = run.length();
    if length <= tol || run.angle_between(from.crv_deriv())? > ang_tol {
        return Ok(false);
    }
    // the surfaces' points along the run, against each other and against the run itself
    for i in 1..8 {
        let t = f64::from(i) / 8.0;
        let at = |s| from.uv_pos(s) + (end.uv_pos(s) - from.uv_pos(s)) * t;
        let mut between = TsectPnt::new();
        match v.compute_point_values(
            k,
            [at(SrfIndex::First), at(SrfIndex::Second)],
            &mut between,
            None,
            None,
        ) {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        }
        let on_run = from.crv_pos() + run * t;
        if [SrfIndex::First, SrfIndex::Second]
            .into_iter()
            .any(|s| !between.srf_pos(s).closer_than(tol, on_run))
        {
            return Ok(false);
        }
    }
    let param = from.curve_parameter + length;
    let mut closing = end;
    *closing.crv_deriv_mut() = run / length;
    super::p2::drop_crv_deriv(&mut closing)?;
    closing.curve_parameter = param;
    // the curves the span is made of are cubics through the two points' derivatives, not the
    // straight run above
    let closing = v.intersector_mut().alloc_point(closing);
    match v.test_span_accuracy(k, last, closing, None) {
        Ok(found) if found.found_good_point => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(_) | Err(_) => return Ok(false),
    }
    let si = v.intersector_mut();
    si.through_points.retain(|&id| id != end_id);
    si.point_mut(end_id)?.curve_parameter = param;
    si.last_through_parameter = param;
    si.add_point_to_curve(closing)?;
    Ok(true)
}

/// Not upstream (#36057): when a bounded trace stops just short of an explicit boundary
/// `end_point` without snapping (for example because `end_direction` aligned the end
/// point's tangent along the arriving trace so `is_point_on_tsect_curve`'s inward-tangent
/// check rejected it, and shrinking steps approaching a near-tangent boundary left the
/// final span's UV box smaller than the remaining gap), close the trace onto `end_point`
/// with one final span when that span lies forward along the trace's end, exceeds
/// `ZONE_TOL_3D` and stays within the angle-scaled intersection tolerance, avoids
/// coincident control points and tight-curvature kinks (`SmBSplineCurve::Test #13/#14/#15`),
/// and passes `test_span_accuracy`.
///
/// Only with [`Kernel::with_trace_ends_closed`]: a round that builds without gets edges up to
/// 5e-4 mm away, which a later Shell can fail on. Without, the trace is left as it is and noted,
/// so a refused blend is tried once more with it closed.
///
/// Any trailing sub-pole shrinking steps immediately before `last` (which would otherwise
/// become internal `Bad Repeated CPts` spans) are folded into the closing span by stepping
/// the anchor back when the resulting span passes the guards and `test_span_accuracy`.
fn close_to_boundary_end_point<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
) -> Result<()> {
    let Some(ep) = v.intersector().end_point else {
        return Ok(());
    };
    let n_pts = v.intersector().curve_points.len();
    if v.intersector().curve_is_closed || n_pts < 2 {
        return Ok(());
    }
    let ep_tsp = v.intersector().point(ep)?.clone();
    if ep_tsp.curve_parameter >= 0.0 {
        return Ok(());
    }
    if !(ep_tsp.is_on_domain_side(SrfIndex::First) || ep_tsp.is_on_domain_side(SrfIndex::Second)) {
        return Ok(());
    }
    let Some(&last_id) = v.intersector().curve_points.last() else {
        return Ok(());
    };
    let last_tsp = v.intersector().point(last_id)?.clone();
    let delta = ep_tsp.crv_pos() - last_tsp.crv_pos();
    let gap = delta.length();
    if !gap.is_finite() || gap <= crate::geom::tol::ZONE_TOL_3D {
        return Ok(());
    }
    let last_deriv_len = last_tsp.crv_deriv().length();
    if !last_deriv_len.is_finite()
        || last_deriv_len <= EFF_ZERO
        || delta.dot(last_tsp.crv_deriv()) <= 0.5 * gap * last_deriv_len
    {
        return Ok(());
    }
    // Same angle-scaled tolerance band as `is_point_on_tsect_curve`.
    let mut tol = v.intersector().this_approx_tol_3d;
    let ang = last_tsp
        .tangent_plane_angle_rad
        .max(ep_tsp.tangent_plane_angle_rad);
    if ang > 0.0 {
        let tan = crate::math::det::tan(ang / 2.0).max(0.001);
        tol /= tan;
    }
    if gap > tol {
        return Ok(());
    }

    let ep_uvs = [
        ep_tsp.uv_pos(SrfIndex::First),
        ep_tsp.uv_pos(SrfIndex::Second),
    ];
    let mut closing = TsectPnt::new();
    closing.user_doubles = ep_tsp.user_doubles;
    closing.user_pointer.clone_from(&ep_tsp.user_pointer);
    match v.compute_point_values(k, ep_uvs, &mut closing, Some(&last_tsp), None) {
        Ok(()) => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(()),
    }
    if !closing.deviation.is_finite() || closing.deviation > v.intersector().this_approx_tol_3d {
        return Ok(());
    }
    let uv_domains = v.intersector().uv_domains;
    if !(uv_domains[0].contains_point(closing.uv_pos(SrfIndex::First), 0.0)
        && uv_domains[1].contains_point(closing.uv_pos(SrfIndex::Second), 0.0))
    {
        return Ok(());
    }

    let pole_tol = crate::geom::tol::ZONE_TOL_3D / 10.0;
    let closing_id = v.intersector_mut().alloc_point(closing);
    let min_anchor = (n_pts - 1).saturating_sub(6).max(1);
    for anchor_idx in (min_anchor..n_pts).rev() {
        let Some(&anchor_id) = v.intersector().curve_points.get(anchor_idx) else {
            break;
        };
        let anchor_tsp = v.intersector().point(anchor_id)?.clone();
        // Do not leave an immediately preceding sub-pole shrinking span inside the curve,
        // because appending `closing_id` turns it into an interior `Bad Repeated CPts` span.
        if anchor_idx > 0 {
            if let Some(&prev_id) = v.intersector().curve_points.get(anchor_idx - 1) {
                let prev_tsp = v.intersector().point(prev_id)?;
                if !anchor_tsp.corner && span_has_coincident_cpts(prev_tsp, &anchor_tsp, pole_tol) {
                    continue;
                }
            }
        }
        let closing_pos = v.intersector().point(closing_id)?.crv_pos();
        let a_delta = closing_pos - anchor_tsp.crv_pos();
        let step = a_delta.length();
        if !step.is_finite() || step <= EFF_ZERO || step > tol {
            continue;
        }
        let a_deriv_len = anchor_tsp.crv_deriv().length();
        if !a_deriv_len.is_finite()
            || a_deriv_len <= EFF_ZERO
            || a_delta.dot(anchor_tsp.crv_deriv()) <= 0.5 * step * a_deriv_len
        {
            continue;
        }
        let next_param = anchor_tsp.curve_parameter + step;
        v.intersector_mut().point_mut(closing_id)?.curve_parameter = next_param;
        let closing_now = v.intersector().point(closing_id)?.clone();
        if span_has_coincident_cpts(&anchor_tsp, &closing_now, pole_tol) {
            continue;
        }
        if span_has_tight_3d_curvature(v.intersector(), anchor_idx, &anchor_tsp, &closing_now)? {
            continue;
        }
        let span_ok = match v.test_span_accuracy(k, anchor_id, closing_id, None) {
            Ok(acc) => {
                if let Some(dev) = acc.deviation_found {
                    let pt = v.intersector_mut().point_mut(closing_id)?;
                    pt.deviation = pt.deviation.max(dev);
                }
                acc.found_good_point
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => false,
        };
        if !span_ok {
            continue;
        }
        // only where the caller asks for it: closed, a trace that builds without moves its edges
        if !k.caches.trace_ends.closed {
            k.caches.trace_ends.note_left_short();
            return Ok(());
        }
        v.intersector_mut().curve_points.truncate(anchor_idx + 1);
        v.intersector_mut().add_point_to_curve(closing_id)?;
        v.intersector_mut().point_mut(ep)?.curve_parameter = next_param;
        return Ok(());
    }
    Ok(())
}

/// The singular-point retry of `DoPointIntersection`: the curve from the end of
/// `res` to the point `last` is joined onto `res` when its start is within
/// `this_approx_tol_3d` of that end.
fn join_from_singular_point<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    last: TsectId,
    opts: &PointIntersectionOptions,
    res: &mut IntersectionCurve,
) -> Result<()> {
    let no_curve = || SolidError::invalid_input(OP_DPI, "no flushed curve");
    let ivl1 = res
        .curve_3d
        .as_ref()
        .ok_or_else(no_curve)?
        .natural_interval();

    // the end point of the current curve
    let mut end_tsp = TsectPnt::new();
    let uv_curve0 = res.uv_curves[0].as_ref().ok_or_else(no_curve)?;
    let pnt = uv_curve0.evaluate_point(k, ivl1.max())?;
    *end_tsp.uv_pos_mut(SrfIndex::First) = Point2::new(pnt.x, pnt.y);
    let uv_curve1 = res.uv_curves[1].as_ref().ok_or_else(no_curve)?;
    let pnt = uv_curve1.evaluate_point(k, ivl1.max())?;
    *end_tsp.uv_pos_mut(SrfIndex::Second) = Point2::new(pnt.x, pnt.y);
    let end_id = v.intersector_mut().alloc_point(end_tsp);

    // init the lists for the nested call
    v.intersector_mut().curve_points.clear();
    v.intersector_mut().lone_start_on_found_curve = None;
    v.intersector_mut().start_points.clear();
    v.intersector_mut().through_points.clear();

    // the intersection from the other end to here
    let second = do_point_intersection_body(v, k, &[end_id, last], opts, true)?;

    if let Some(mut c2) = second.curve_3d {
        let c1 = res.curve_3d.as_mut().ok_or_else(no_curve)?;
        let crv1_pnt = c1.evaluate_point(k, ivl1.max())?;
        let ivl2 = c2.natural_interval();
        let crv2_pnt = c2.evaluate_point(k, ivl2.min())?;

        // curve end points close enough: join the curves
        if crv1_pnt.closer_than(v.intersector().this_approx_tol_3d, crv2_pnt) {
            join_curves(k, c1, &mut c2)?;
            let [u0, u1] = second.uv_curves;
            let mut u0 = u0.ok_or_else(no_curve)?;
            let mut u1 = u1.ok_or_else(no_curve)?;
            join_curves(k, res.uv_curves[0].as_mut().ok_or_else(no_curve)?, &mut u0)?;
            join_curves(k, res.uv_curves[1].as_mut().ok_or_else(no_curve)?, &mut u1)?;
        }
    }
    Ok(())
}

// ---- callees ----------------------------------------------------------------------------------

/// `rpCurve->JoinWith(1, pOther, 0)` of two flushed (B-spline) curves.
fn join_curves(k: &Kernel, this: &mut Curve, other: &mut Curve) -> Result<()> {
    let CurveKind::BSpline(other) = other.kind_mut() else {
        return Err(SolidError::invalid_input(
            OP_DPI,
            "flushed curve is not a B-spline",
        ));
    };
    let CurveKind::BSpline(this) = this.kind_mut() else {
        return Err(SolidError::invalid_input(
            OP_DPI,
            "flushed curve is not a B-spline",
        ));
    };
    this.join_with(k, true, other, false, None)
}

/// `SM_CAST_PTR(SmOffsetSurface, surface) != NULL`.
fn is_offset_surface(surface: &Surface) -> bool {
    matches!(surface.kind(), SurfaceKind::OffsetSurface(_))
}

/// `surface.IsSingularity(uv, eWhichDir)` (default tolerance): the plane override
/// (never singular); other kinds run `SmSurface::IsSingularity`.
fn surface_is_singularity(k: &Kernel, surface: &Surface, uv: Point2) -> Result<bool> {
    match surface.kind() {
        SurfaceKind::Plane(p) => Ok(p.is_singularity().0),
        SurfaceKind::Cone(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_)
        | SurfaceKind::BSpline(_)
        | SurfaceKind::ProceduralBlend(_)
        | SurfaceKind::BallPatch(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::OffsetSurface(_)
        | SurfaceKind::SrfInVolume(_) => {
            Ok(surface.is_singularity(k, uv, EFF_ZERO, false)?.singular)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::plane::Plane;

    fn plane(o: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Surface {
        Surface::from(Plane::new(
            Vec3::from_array(o),
            Vec3::from_array(x),
            Vec3::from_array(y),
            Point2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn unit() -> Extent2d {
        Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0)
    }

    /// A closed curve 7 long, traced along part of it and extended past its end by the
    /// trace's domain, then back from its start until it closed onto that end: its curve
    /// points every 0.125 from the extension past the end's end (0) through the start to 7.
    /// The last through point is not a curve point: its parameter (the trace's own) is
    /// `through_at`.
    fn closed_extensions<'a>(
        a: &'a Surface,
        b: &'a Surface,
        through_at: f64,
    ) -> (SurfaceIntersector<'a>, TsectId) {
        let k = &Kernel::default();
        let mut si = SurfaceIntersector::new(k, a, &unit(), b, &unit(), false).unwrap();
        let ids: Vec<TsectId> = (0..=56)
            .map(|i| {
                let mut p = TsectPnt::zeroed();
                p.curve_parameter = f64::from(i) * 0.125;
                si.alloc_point(p)
            })
            .collect();
        si.curve_points = ids;
        let mut t = TsectPnt::zeroed();
        t.curve_parameter = through_at;
        let through = si.alloc_point(t);
        si.extension_closed = true;
        (si, through)
    }

    fn two_planes() -> (Surface, Surface) {
        (
            plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        )
    }

    fn kept(si: &SurfaceIntersector<'_>) -> (f64, f64) {
        let ps = si.curve_points();
        let at = |id: &TsectId| si.point(*id).unwrap().curve_parameter;
        (at(ps.first().unwrap()), at(ps.last().unwrap()))
    }

    /// The extension past the end ran 4.625 of the gap's 6.75 past the traced curve's end
    /// (at 0.25) without closing: each end keeps what it keeps when that extension closes.
    /// It keeps half of its run round the closed curve past the traced curve's end,
    /// 0.25 + 6.75 / 2 = 3.625, its first point at 4.875 - 3.625 = 1.25; the extension back
    /// keeps half of its run round to that end (half of 7 - 3.625), its last point the
    /// first past 4.875 + 1.6875 = 6.5625, 6.625.
    #[test]
    fn closed_extensions_share_the_gap_as_when_the_first_closes() {
        let (a, b) = two_planes();
        let (mut si, through) = closed_extensions(&a, &b, 0.25);
        keep_halves_of_closed_extensions(&mut si, 4.875, Some(through)).unwrap();
        assert_eq!(kept(&si), (1.25, 6.625));
        assert!(!si.extension_closed);
    }

    /// A traced curve longer than half the closed curve (its last through point at 3.75 in
    /// the trace's parameters) leaves the extension past the end within its half
    /// (3.75 + 3.25 / 2 = 5.375 past 4.875): it is never cut, and the one back keeps half
    /// of its own run, its last point at 4.875 + 1.0625, the first past it 6.0.
    #[test]
    fn closed_extensions_never_cut_into_the_traced_curve() {
        let (a, b) = two_planes();
        let (mut si, through) = closed_extensions(&a, &b, 3.75);
        keep_halves_of_closed_extensions(&mut si, 4.875, Some(through)).unwrap();
        assert_eq!(kept(&si), (0.0, 6.0));
    }

    /// An extension past the end within its half (the start at 3 here, the traced curve's end
    /// at 0.25, the closed curve 7 long: its half reaches 3.625) keeps all of it, and the one back keeps half of its own run, as
    /// when the first closes: its last point at 3 + 2 = 5. So does a trace whose last through
    /// point was not reached (a negative parameter): there is no extension past the end, and
    /// the one back keeps half of 7 - 4.875, its last point the first past 5.9375, 6.
    #[test]
    fn closed_extensions_within_half_keep_the_first_and_halve_the_second() {
        let (a, b) = two_planes();
        let (mut si, through) = closed_extensions(&a, &b, 0.25);
        keep_halves_of_closed_extensions(&mut si, 3.0, Some(through)).unwrap();
        assert_eq!(kept(&si), (0.0, 5.0));
        let (mut si, through) = closed_extensions(&a, &b, -1.0);
        keep_halves_of_closed_extensions(&mut si, 4.875, Some(through)).unwrap();
        assert_eq!(kept(&si), (0.0, 6.0));
    }

    /// SolidCraft #42941: an extension from 1 that closed in on 3 by ever smaller steps ends at
    /// its last point farther than the tolerance from 3. One that did not go farther than that
    /// past the point it began at keeps that point, and nothing beyond.
    #[test]
    fn an_extension_that_broke_off_ends_short_of_its_crowded_points() {
        let (a, b) = two_planes();
        let k = &Kernel::default();
        let tol = 1e-3;
        let ended_at = |from: f64, stalled: usize, at: &[f64]| {
            let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
            si.this_approx_tol_3d = tol;
            for (i, &x) in at.iter().enumerate() {
                let mut p = TsectPnt::zeroed();
                p.curve_parameter = i as f64;
                p.curve_pv[0] = Point3::new(x, 0.0, 0.0);
                let id = si.alloc_point(p);
                si.add_point_to_curve(id).unwrap();
            }
            end_short_of_break(&mut si, from, stalled).unwrap();
            si.curve_points.len()
        };
        let crowded = [
            0.0,
            1.0,
            2.0,
            2.99,
            3.0 - 0.9 * tol,
            3.0 - 1e-6,
            3.0 - 1e-9,
            3.0,
        ];
        assert_eq!(ended_at(1.0, 0, &crowded), 4);
        // it began within the tolerance of where it broke off
        let barely = [0.0, 1.0, 1.0 + 0.5 * tol, 1.0 + 0.9 * tol];
        assert_eq!(ended_at(1.0, 0, &barely), 2);
        // nothing past the point it began at
        assert_eq!(ended_at(7.0, 0, &crowded), 8);
        // the last four points, back and forth over more than the tolerance
        let stalled = [0.0, 1.0, 2.0, 2.99, 3.0, 3.01, 3.0, 3.01, 3.0];
        assert_eq!(ended_at(1.0, 4, &stalled), 4);
        assert_eq!(ended_at(7.0, 4, &stalled), 8);
    }

    #[test]
    fn tangent_start_point_is_a_single_point_curve() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let mut p = TsectPnt::new();
        p.point_type = IntersectionPointType::TangentPoint;
        p.curve_pv[0] = Vec3::new(0.5, 0.5, 0.0);
        p.curve_parameter = 3.0;
        let id = si.alloc_point(p);
        si.trace_curve(&Kernel::default(), id, &[]).unwrap();
        assert_eq!(si.curve_points(), &[id]);
        assert!(si.curve_is_closed);
        assert_eq!(si.point(id).unwrap().curve_parameter, 0.0);
    }

    /// WR-80: a trace that produced no points (its start point already on a found
    /// curve) is not traced back. Upstream reverses the empty curve, which is
    /// `SM_ERR_NULL_POINTER`; the trace-back of p4, p5 and the advanced intersector is
    /// this one call.
    #[test]
    fn empty_trace_is_not_traced_back() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let start = si.alloc_point(TsectPnt::zeroed());
        si.curve_trace_direction = 1.0;
        assert!(si.curve_points().is_empty());
        si.trace_back(k, start, &[]).unwrap();
        assert!(si.curve_points().is_empty());
        assert_eq!(si.curve_trace_direction, 1.0);
    }

    /// A trace with points is traced back. The planes `z = 0` and `y = 0.5` meet in
    /// the line `(x, 0.5, 0)`, `x` in `[0, 1]`; traced from `x = 0.5`, the first trace
    /// reaches one end, and the trace back the other, with the points in order along
    /// the line and their parameters rising from 0. The direction stays negated
    /// (upstream multiplies by 1.0).
    #[test]
    fn trace_with_points_is_traced_back() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        si.curve_trace_direction = 1.0;
        let mut p = TsectPnt::zeroed();
        p.point_type = IntersectionPointType::Unknown;
        let mid = Point2::new(0.5, 0.5);
        si.compute_point_values(k, [mid, mid], &mut p, None, None)
            .unwrap();
        assert_eq!(p.point_type, IntersectionPointType::Crossing);
        let start = si.alloc_point(p);
        let xs = |si: &SurfaceIntersector| -> Vec<f64> {
            si.curve_points()
                .iter()
                .map(|&id| si.point(id).unwrap().crv_pos().x)
                .collect()
        };

        si.trace_curve(k, start, &[]).unwrap();
        let first = xs(&si);
        let (lo, hi) = (
            first.iter().copied().fold(f64::INFINITY, f64::min),
            first.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
        // one way only: from x = 0.5 to one end
        assert!(first.len() > 1, "{first:?}");
        assert!(
            (lo - 0.5).abs() < 1e-9 || (hi - 0.5).abs() < 1e-9,
            "{first:?}"
        );

        si.trace_back(k, start, &[]).unwrap();
        let both = xs(&si);
        assert!(both.len() > first.len(), "{both:?}");
        // both ends, in order along the line; the curve ends with the first trace's
        // points, from the start point on (reversed, extended, reversed back)
        let (lo, hi) = (
            both.iter().copied().fold(f64::INFINITY, f64::min),
            both.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
        assert!(lo < 1e-6 && hi > 1.0 - 1e-6, "{both:?}");
        let rising = both.windows(2).all(|w| w[1] > w[0]);
        let falling = both.windows(2).all(|w| w[1] < w[0]);
        assert!(rising || falling, "{both:?}");
        assert_eq!(&both[both.len() - first.len()..], &first[..], "{both:?}");
        for p in si.curve_points() {
            let q = si.point(*p).unwrap().crv_pos();
            assert!(
                (q.y - 0.5).abs() < 1e-9 && q.z.abs() < 1e-9,
                "{q:?} is off the line"
            );
        }
        let params: Vec<f64> = si
            .curve_points()
            .iter()
            .map(|&id| si.point(id).unwrap().curve_parameter)
            .collect();
        assert_eq!(params[0], 0.0);
        assert!(params.windows(2).all(|w| w[1] > w[0]), "{params:?}");
        assert_eq!(si.curve_trace_direction, -1.0);
    }

    #[test]
    fn unknown_start_point_traces_nothing_more() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let mut p = TsectPnt::zeroed();
        p.point_type = IntersectionPointType::Unknown;
        *p.uv_pos_mut(SrfIndex::First) = Point2::new(0.5, 0.5);
        *p.uv_pos_mut(SrfIndex::Second) = Point2::new(0.5, 0.5);
        *p.uv_deriv_mut(SrfIndex::First) = Point2::new(1.0, 0.0);
        *p.uv_deriv_mut(SrfIndex::Second) = Point2::new(1.0, 0.0);
        let id = si.alloc_point(p);
        // RefinePoint fails for unknown points: no next point is ever good
        si.trace_curve(&Kernel::default(), id, &[]).unwrap();
        assert_eq!(si.curve_points(), &[id]);
        assert!(!si.curve_is_closed);
    }

    /// HANG-52: a bounded start-point loop refuses the trace step after its last one
    /// and records it, which `check_trace_budget` reports as the loop's too-many error
    /// (the loop ignores a failed trace's status); lifting the bound lifts the refusal.
    #[test]
    fn trace_steps_are_bounded_by_the_start_point_loop_budget() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let prev = si.alloc_point(TsectPnt::zeroed());
        let next = si.alloc_point(TsectPnt::zeroed());
        let mut st = Step {
            found_good_point: false,
            deviation: 0.0,
            angle_found: 0.0,
            clipped: false,
            hit_boundary: false,
            terminal_contact: false,
        };
        assert_eq!(si.trace_steps_left, u64::MAX);
        si.check_trace_budget().unwrap();

        si.set_trace_budget(true);
        assert_eq!(si.trace_steps_left, MAX_START_LOOP_TRACE_STEPS);
        si.trace_steps_left = 2;
        for _ in 0..2 {
            assert!(trace_step(&mut si, k, prev, 0.1, next, &mut st).is_ok());
        }
        si.check_trace_budget().unwrap();
        assert!(matches!(
            trace_step(&mut si, k, prev, 0.1, next, &mut st),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            si.check_trace_budget(),
            Err(SolidError::InvalidInput { .. })
        ));

        si.set_trace_budget(false);
        si.check_trace_budget().unwrap();
        assert!(trace_step(&mut si, k, prev, 0.1, next, &mut st).is_ok());

        // The bound grows with the start points: once more for each further 50 (#32635).
        for (starts, times) in [(50, 1), (51, 2), (480, 10)] {
            si.start_points = vec![prev; starts];
            si.set_trace_budget(true);
            assert_eq!(
                si.trace_steps_left,
                MAX_START_LOOP_TRACE_STEPS * times,
                "{starts}"
            );
        }
    }

    #[test]
    fn linked_start_point_is_rejected() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let id = si.alloc_point(TsectPnt::zeroed());
        si.add_start_point(k, id).unwrap();
        assert!(matches!(
            si.trace_curve(&Kernel::default(), id, &[]),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn point_intersection_needs_points_on_both_surfaces() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let k = Kernel::default();
        let opts = PointIntersectionOptions::default();
        assert!(si.do_point_intersection(&k, &[], &opts).is_err());
        let mut p = TsectPnt::new();
        *p.uv_pos_mut(SrfIndex::First) = Point2::new(0.5, 0.1);
        *p.uv_pos_mut(SrfIndex::Second) = Point2::new(0.5, 0.5);
        let id = si.alloc_point(p);
        let r = si.do_point_intersection(&k, &[id], &opts);
        assert!(
            r.as_ref()
                .err()
                .and_then(SolidError::upstream_status)
                .is_some(),
            "{r:?}"
        );
        assert_eq!(si.point(id).unwrap().curve_parameter, -1.0);
    }

    /// A caller's `IntersectorVirtuals` whose `compute_point_values` re-enters the point
    /// intersection on its second call: the inner call clears the start points.
    struct Reentrant<'s> {
        si: SurfaceIntersector<'s>,
        calls: usize,
    }

    impl<'s> IntersectorVirtuals<'s> for Reentrant<'s> {
        fn intersector(&self) -> &SurfaceIntersector<'s> {
            &self.si
        }

        fn intersector_mut(&mut self) -> &mut SurfaceIntersector<'s> {
            &mut self.si
        }

        fn compute_point_values(
            &mut self,
            k: &Kernel,
            uv_values: [Point2; 2],
            point: &mut TsectPnt,
            previous: Option<&TsectPnt>,
            step_size: Option<f64>,
        ) -> Result<()> {
            self.calls += 1;
            if self.calls == 2 {
                let opts = PointIntersectionOptions::default();
                let inner = self.si.do_point_intersection(k, &[TsectId(99_999)], &opts);
                assert!(inner.is_err());
            }
            self.si
                .compute_point_values(k, uv_values, point, previous, step_size)
        }

        fn compute_next_point(
            &mut self,
            k: &Kernel,
            prev: TsectId,
            step_size: f64,
            next: TsectId,
        ) -> Result<NextPoint> {
            self.si.compute_next_point(k, prev, step_size, next)
        }

        fn flush_curve(&mut self, k: &Kernel, out: &mut TsectCurves) -> Result<()> {
            self.si.flush_curve(k, out)
        }
    }

    #[test]
    fn a_reentrant_override_that_loses_the_start_point_is_the_callers() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let mut v = Reentrant { si, calls: 0 };
        // two points on the planes' common line y = 0.5, z = 0
        let mut ids = Vec::new();
        for u in [0.3, 0.7] {
            let mut p = TsectPnt::new();
            *p.uv_pos_mut(SrfIndex::First) = Point2::new(u, 0.5);
            *p.uv_pos_mut(SrfIndex::Second) = Point2::new(u, 0.5);
            ids.push(v.si.alloc_point(p));
        }
        let opts = PointIntersectionOptions::default();
        let e = do_point_intersection_with(&mut v, k, &ids, &opts).unwrap_err();
        assert_eq!(v.calls, 2);
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::StartPointLost),
            "{e}"
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert!(!e.is_defect());
        assert_eq!(e.upstream_status(), Some(1006));
    }

    /// A caller's `IntersectorVirtuals` at a junction of branches: no step gives a good
    /// point, and a point's values name another branch (a tangent curve point along y).
    struct Junction<'s> {
        si: SurfaceIntersector<'s>,
    }

    impl<'s> IntersectorVirtuals<'s> for Junction<'s> {
        fn intersector(&self) -> &SurfaceIntersector<'s> {
            &self.si
        }

        fn intersector_mut(&mut self) -> &mut SurfaceIntersector<'s> {
            &mut self.si
        }

        fn compute_point_values(
            &mut self,
            k: &Kernel,
            uv_values: [Point2; 2],
            point: &mut TsectPnt,
            previous: Option<&TsectPnt>,
            step_size: Option<f64>,
        ) -> Result<()> {
            self.si
                .compute_point_values(k, uv_values, point, previous, step_size)?;
            point.point_type = IntersectionPointType::TangentCurve;
            *point.crv_deriv_mut() = Vec3::new(0.0, 1.0, 0.0);
            Ok(())
        }

        fn compute_next_point(
            &mut self,
            _k: &Kernel,
            _prev: TsectId,
            _step_size: f64,
            _next: TsectId,
        ) -> Result<NextPoint> {
            Ok(NextPoint {
                found_good_point: false,
                deviation_found: None,
                angle_found_rad: None,
                clipped: false,
                boundary_hit: false,
                terminal_contact: false,
            })
        }

        fn flush_curve(&mut self, k: &Kernel, out: &mut TsectCurves) -> Result<()> {
            self.si.flush_curve(k, out)
        }
    }

    /// #26766: two planes half a degree apart meet in the line `(x, 0.5, 0)`. A trace along
    /// it from `x = 0.1` has stepped from `x = 0.5` to `x = 0.7`, past the end
    /// `(0.6, 0.5, 0)` of a found curve, where no shorter step gives a good point and a
    /// point's values name another branch. While the trace's last point is an ordinary one
    /// the stop rule steps, as the fork does, and the last point stays. Where it is a
    /// singular point the trace has run onto a junction: it ends at the foot of the found
    /// end on its own line, `x = 0.6`, with its own tangent, as a singular point; the
    /// overshooting point used to stay there too, and the trace ended at `x = 0.7`. With
    /// that end not ahead of the previous point along the line, the curve points stay as
    /// they are.
    #[test]
    fn a_trace_onto_a_junction_past_a_found_curve_end_ends_on_its_own_line() {
        let k = &Kernel::default();
        let (sin, cos) = crate::math::det::sin_cos(0.5_f64.to_radians());
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane(
            [0.0, 0.5 - 0.5 * cos, -0.5 * sin],
            [1.0, 0.0, 0.0],
            [0.0, cos, sin],
        );
        let si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let mut v = Junction { si };
        // the trace's points, along +x
        let mut ids = Vec::new();
        for (x, t) in [(0.1, 0.0), (0.5, 0.4), (0.7, 0.6)] {
            let uv = Point2::new(x, 0.5);
            let mut p = TsectPnt::zeroed();
            p.point_type = IntersectionPointType::Unknown;
            v.si.compute_point_values(k, [uv, uv], &mut p, None, None)
                .unwrap();
            assert_eq!(p.point_type, IntersectionPointType::Crossing);
            assert!(p.tangent_plane_angle_rad < 1.0_f64.to_radians());
            if p.crv_deriv().x < 0.0 {
                *p.crv_deriv_mut() = -p.crv_deriv();
                for s in [SrfIndex::First, SrfIndex::Second] {
                    *p.uv_deriv_mut(s) = -p.uv_deriv(s);
                }
            }
            p.curve_parameter = t;
            ids.push(v.si.alloc_point(p));
        }
        let (start, prev, last) = (ids[0], ids[1], ids[2]);
        v.si.curve_points = ids.clone();
        let line = |p: [f64; 3], q: [f64; 3]| {
            let segment = crate::nurbs::b_spline_curve::BSplineCurve::create_line_segment(
                3,
                Vec3::from_array(p),
                Vec3::from_array(q),
            );
            Curve::from(segment.unwrap())
        };
        let uv_tol = [1e-9; 2];

        // a curve end at the previous point: nothing ahead of it to end on
        let at_prev = Point3::new(0.5, 0.5, 0.0);
        assert!(!end_on_previous_tangent(&mut v, k, prev, at_prev, uv_tol).unwrap());
        assert_eq!(v.si.curve_points, ids);

        let found = [line([0.6, 0.9, 0.0], [0.6, 0.5, 0.0])];
        // an ordinary last point: the stop rule steps, and no step gives a point here
        assert!(stop_at_found_curve_end(&mut v, k, start, last, &found, uv_tol).unwrap());
        assert_eq!(v.si.curve_points, ids);

        // a singular last point: the trace has run onto a junction
        v.si.point_mut(last).unwrap().point_type = IntersectionPointType::Singularity;
        assert!(stop_at_found_curve_end(&mut v, k, start, last, &found, uv_tol).unwrap());
        let points = v.si.curve_points.clone();
        assert_eq!(points.len(), 3);
        assert_eq!(&points[..2], &[start, prev]);
        assert_ne!(points[2], last);
        let end = v.si.point(points[2]).unwrap();
        assert!(
            end.crv_pos().distance(Point3::new(0.6, 0.5, 0.0)) < 1e-12,
            "{:?}",
            end.crv_pos()
        );
        assert!(
            end.crv_deriv().distance(Vec3::new(1.0, 0.0, 0.0)) < 1e-12,
            "{:?}",
            end.crv_deriv()
        );
        assert_eq!(end.point_type, IntersectionPointType::Singularity);
        assert!((end.curve_parameter - 0.5).abs() < 1e-12);
        for s in [SrfIndex::First, SrfIndex::Second] {
            assert!(end.uv_pos(s).distance(Point2::new(0.6, 0.5)) < 1e-12);
            assert!(end.uv_deriv(s).distance(Point2::new(1.0, 0.0)) < 1e-9);
        }
    }

    /// The two planes of the junction tests, half a degree apart, which meet in the line
    /// `(x, 0.5, 0)`.
    fn planes_half_a_degree_apart() -> (Surface, Surface) {
        let (sin, cos) = crate::math::det::sin_cos(0.5_f64.to_radians());
        (
            plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            plane(
                [0.0, 0.5 - 0.5 * cos, -0.5 * sin],
                [1.0, 0.0, 0.0],
                [0.0, cos, sin],
            ),
        )
    }

    /// The curve points of a trace along `+x` on the line `(x, 0.5, 0)` of
    /// [`planes_half_a_degree_apart`], one per `(x, curve parameter, singular)`.
    fn trace_along_x(v: &mut Junction<'_>, k: &Kernel, at: &[(f64, f64, bool)]) -> Vec<TsectId> {
        let mut ids = Vec::new();
        for &(x, t, singular) in at {
            let uv = Point2::new(x, 0.5);
            let mut p = TsectPnt::zeroed();
            p.point_type = IntersectionPointType::Unknown;
            v.si.compute_point_values(k, [uv, uv], &mut p, None, None)
                .unwrap();
            assert_eq!(p.point_type, IntersectionPointType::Crossing);
            assert!(p.tangent_plane_angle_rad < 1.0_f64.to_radians());
            if p.crv_deriv().x < 0.0 {
                *p.crv_deriv_mut() = -p.crv_deriv();
                for s in [SrfIndex::First, SrfIndex::Second] {
                    *p.uv_deriv_mut(s) = -p.uv_deriv(s);
                }
            }
            if singular {
                p.point_type = IntersectionPointType::Singularity;
            }
            p.curve_parameter = t;
            ids.push(v.si.alloc_point(p));
        }
        v.si.curve_points = ids.clone();
        ids
    }

    /// A found curve that ends at `(0.6, 0.5, 0)`, on the line of [`trace_along_x`].
    fn found_curve_ending_on_the_line() -> [Curve; 1] {
        let segment = crate::nurbs::b_spline_curve::BSplineCurve::create_line_segment(
            3,
            Vec3::new(0.6, 0.9, 0.0),
            Vec3::new(0.6, 0.5, 0.0),
        );
        [Curve::from(segment.unwrap())]
    }

    /// The trace of `v` ends at the foot `(0.6, 0.5, 0)` of the found curve's end with
    /// the tangent `+x`, as a singular point, after the points `kept`.
    fn assert_ends_on_the_line(v: &Junction<'_>, kept: &[TsectId]) {
        let points = v.si.curve_points.clone();
        assert_eq!(points.len(), kept.len() + 1);
        assert_eq!(&points[..kept.len()], kept);
        let end = v.si.point(points[kept.len()]).unwrap();
        assert!(
            end.crv_pos().distance(Point3::new(0.6, 0.5, 0.0)) < 1e-12,
            "{:?}",
            end.crv_pos()
        );
        assert!(
            end.crv_deriv().distance(Vec3::new(1.0, 0.0, 0.0)) < 1e-12,
            "{:?}",
            end.crv_deriv()
        );
        assert_eq!(end.point_type, IntersectionPointType::Singularity);
    }

    /// #26766: the trace along the line of two planes half a degree apart has stepped
    /// from `x = 0.5` onto a junction twice: to a singular point half the tolerance short
    /// of the end `(0.6, 0.5, 0)` of a found curve, then to one four tolerances past it.
    /// The found end is not more than the tolerance ahead of the first of the two, so no
    /// span from that point ends there, and both singular points used to stay: the trace
    /// ended past the junction after a span of half the tolerance between two estimates
    /// of it. It ends at the foot of the found end on the line of its last point before
    /// the junction, `x = 0.5`, and the two estimates are gone.
    #[test]
    fn a_trace_two_steps_onto_a_junction_ends_on_the_line_of_its_last_point_before_it() {
        let k = &Kernel::default();
        let (a, b) = planes_half_a_degree_apart();
        let si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let tol = si.this_approx_tol_3d;
        assert!(tol > 0.0 && tol < 0.01, "{tol}");
        let mut v = Junction { si };
        let ids = trace_along_x(
            &mut v,
            k,
            &[
                (0.1, 0.0, false),
                (0.5, 0.4, false),
                (0.6 - 0.5 * tol, 0.5 - 0.5 * tol, true),
                (0.6 + 4.0 * tol, 0.5 + 4.0 * tol, true),
            ],
        );
        let found = found_curve_ending_on_the_line();
        assert!(stop_at_found_curve_end(&mut v, k, ids[0], ids[3], &found, [1e-9; 2]).unwrap());
        assert_ends_on_the_line(&v, &ids[..2]);
    }

    /// #26766, the cabin block at a 3 mm wall: a span from `x = 0.5` ends on a singular point
    /// two tolerances short of the end `(0.6, 0.5, 0)` of a found curve, so the end is ahead
    /// of the span (`t > 1`) and no span passes it: in the cabin block the next step left the
    /// junction along another branch and the trace turned back on itself, a cusp. A singular
    /// point is solved to ten tolerances, so an end that near ahead of one is the junction
    /// the trace has reached: its points from the junction on are replaced by the end's foot
    /// on the line of its last point before the junction (here the end itself: it lies on
    /// that line). Where the last point is an ordinary one the end is still
    /// ahead, and the trace goes on; ten tolerances and more ahead of a singular point, too.
    #[test]
    fn a_singular_point_just_short_of_a_found_curve_end_has_reached_it() {
        let k = &Kernel::default();
        let (a, b) = planes_half_a_degree_apart();
        let si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let tol = si.this_approx_tol_3d;
        // (eleven tolerances short stays past `x = 0.5`)
        assert!(tol > 0.0 && tol < 0.005, "{tol}");
        let mut v = Junction { si };
        let found = found_curve_ending_on_the_line();
        let uv_tol = [1e-9; 2];
        for (short, singular, reached) in [
            (2.0 * tol, false, false),
            (2.0 * tol, true, true),
            (11.0 * tol, true, false),
        ] {
            let at = [
                (0.1, 0.0, false),
                (0.5, 0.4, false),
                (0.6 - short, 0.5 - short, singular),
            ];
            let ids = trace_along_x(&mut v, k, &at);
            let (start, prev, last) = (ids[0], ids[1], ids[2]);
            let found_end = v.si.reaches_found_curve_end(k, start, prev, last, &found);
            let found_end = found_end.unwrap();
            assert_eq!(found_end.is_some(), reached, "{short} {singular}");
            if let Some((t, end)) = found_end {
                assert!((t - 0.1 / (0.1 - short)).abs() < 1e-9, "{t}");
                assert!(end.distance(Point3::new(0.6, 0.5, 0.0)) < 1e-12, "{end:?}");
            }
            let stopped = stop_at_found_curve_end(&mut v, k, start, last, &found, uv_tol).unwrap();
            assert_eq!(stopped, reached, "{short} {singular}");
            if reached {
                assert_ends_on_the_line(&v, &ids[..2]);
            } else {
                assert_eq!(v.si.curve_points, ids);
            }
        }
    }

    /// #26766: on the same line, a span from `x = 0.5` that ends half the tolerance past
    /// the end `(0.6, 0.5, 0)` of a found curve passes that end at `0.1 / (0.1 + tol / 2)`
    /// of its length, more than the 95% up to which an end counts as passed: an end
    /// further along may be a corner that the trace is about to reach. Where the span ends
    /// on an ordinary point that holds, and the trace goes on. Where it ends on a singular
    /// point, the trace is on the junction that the found curve ended on, and no later
    /// span passes that end: it used to step on from one estimate of the junction to the
    /// next. It has reached the end, and stops with that point.
    #[test]
    fn a_span_that_ends_on_a_junction_has_reached_a_found_curve_end_anywhere_along_it() {
        let k = &Kernel::default();
        let (a, b) = planes_half_a_degree_apart();
        let si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let tol = si.this_approx_tol_3d;
        assert!(tol > 0.0 && tol < 0.01, "{tol}");
        let mut v = Junction { si };
        let past = 0.5 * tol;
        let at = [
            (0.1, 0.0, false),
            (0.5, 0.4, false),
            (0.6 + past, 0.5 + past, false),
        ];
        let ids = trace_along_x(&mut v, k, &at);
        let (start, prev, last) = (ids[0], ids[1], ids[2]);
        let found = found_curve_ending_on_the_line();
        let uv_tol = [1e-9; 2];

        // an ordinary last point: the end is still ahead of the trace
        let reached = v.si.reaches_found_curve_end(k, start, prev, last, &found);
        assert_eq!(reached.unwrap(), None);
        assert!(!stop_at_found_curve_end(&mut v, k, start, last, &found, uv_tol).unwrap());
        assert_eq!(v.si.curve_points, ids);

        // a singular last point: the trace is on the junction
        v.si.point_mut(last).unwrap().point_type = IntersectionPointType::Singularity;
        let reached = v.si.reaches_found_curve_end(k, start, prev, last, &found);
        let (t, end) = reached.unwrap().unwrap();
        assert!((t - 0.1 / (0.1 + past)).abs() < 1e-9, "{t}");
        assert!(t > 0.95, "{t}");
        assert!(end.distance(Point3::new(0.6, 0.5, 0.0)) < 1e-12, "{end:?}");
        assert!(stop_at_found_curve_end(&mut v, k, start, last, &found, uv_tol).unwrap());
        assert_eq!(v.si.curve_points, ids);
    }

    #[test]
    fn law_intersection_needs_two_offset_surfaces() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let curve = Curve::from(
            crate::curve::line::Line::create_line_segment(
                3,
                Vec3::ZERO,
                Vec3::new(1.0, 0.0, 0.0),
                None,
            )
            .unwrap(),
        );
        let opts = LawIntersectionOptions {
            law_orient: false,
            point_curve: &curve,
            point_curve_interval: Extent1d::from_min_max(0.0, 1.0),
            surface_orientations: [1.0, 1.0],
            use_normal_plane_averaging: false,
            approx_tol_3d: Some(0.25),
        };
        let p = si.alloc_point(TsectPnt::new());
        let q = si.alloc_point(TsectPnt::new());
        let mut law = FilletLaw::new(crate::blend::fillet_law::FilletLawKind::Base);
        let one = si
            .do_law_intersection(k, &[p], &opts, &mut law)
            .unwrap_err();
        assert_eq!(one.upstream_status(), Some(crate::error::SM_ERR), "{one}");
        assert_eq!(
            one.intersect_failure(),
            Some(&IntersectFailure::PointCountNotTaken { given: 1 })
        );
        assert_eq!(one.kind(), crate::error::ErrorKind::InvalidInput);
        let two = si
            .do_law_intersection(k, &[p, q], &opts, &mut law)
            .unwrap_err();
        assert_eq!(
            two.upstream_status(),
            Some(crate::error::SM_ERR_NULL_POINTER),
            "{two}"
        );
        assert_eq!(two.operation(), OP_DLI);
        assert_eq!(si.this_approx_tol_3d, 0.25);
    }

    #[test]
    fn interior_curves_reject_self_intersection_and_skip_near_pairs() {
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let k = Kernel::default();
        let mut si = SurfaceIntersector::new(&k, &a, &unit(), &a, &unit(), false).unwrap();
        let mut out = TsectCurves::default();
        assert!(si.find_interior_curves(&k, &mut out).is_err());

        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(&k, &a, &unit(), &b, &unit(), false).unwrap();
        // (completes since the generic IsoCurve holds a plane's iso boundaries, #76;
        // the curves are compared by difftest)
        let mut found = TsectCurves::default();
        si.find_interior_curves(&k, &mut found).unwrap();
        // a pair next to a curve already found is skipped
        out.curves_3d.push(Curve::from(
            crate::curve::line::Line::create_line_segment(
                3,
                Vec3::new(0.0, 0.5, 0.0),
                Vec3::new(1.0, 0.5, 0.0),
                None,
            )
            .unwrap(),
        ));
        let bx = Extent3d::from_bounds(0.4, 0.4, -0.1, 0.6, 0.6, 0.1);
        let pair = InteriorNodePair {
            bboxes: [bx, bx],
            uv_domains: [unit(), unit()],
        };
        si.find_interior_curves_from_node_pairs(&k, &[pair], &mut out)
            .unwrap();
        assert_eq!(out.curves_3d.len(), 1);
        // a far pair reaches the local intersection (surface.surface_p11, ported): it
        // succeeds, or stops at an unported boundary solve (surface.surface_p8)
        let far = Extent3d::from_bounds(5.0, 5.0, 5.0, 6.0, 6.0, 6.0);
        let pair = InteriorNodePair {
            bboxes: [far, far],
            uv_domains: [unit(), unit()],
        };
        if let Err(e) = si.find_interior_curves_from_node_pairs(&k, &[pair], &mut out) {
            assert!(e.is_unported(), "{e}");
        }
    }

    #[test]
    fn interior_pair_caches_preserve_lazy_errors_and_call_isolation() {
        let k = Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = SurfaceIntersector::new(&k, &a, &unit(), &b, &unit(), false).unwrap();
        let line = Curve::from(
            crate::curve::line::Line::create_line_segment(
                3,
                Vec3::new(0.0, 0.5, 0.0),
                Vec3::new(1.0, 0.5, 0.0),
                None,
            )
            .unwrap(),
        );
        let invalid = Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::default());
        let near = Extent3d::from_bounds(0.4, 0.4, -0.1, 0.6, 0.6, 0.1);
        let far = Extent3d::from_bounds(5.0, 5.0, 5.0, 6.0, 6.0, 6.0);
        let pair = InteriorNodePair {
            bboxes: [near, near],
            uv_domains: [unit(), unit()],
        };
        let mut out = TsectCurves::default();
        out.curves_3d.extend([line, invalid]);

        // The near first curve hides the malformed second curve, even when the
        // first tree is reused by subsequent pairs.
        si.find_interior_curves_from_node_pairs(&k, &[pair; 8], &mut out)
            .unwrap();
        assert_eq!(out.curves_3d.len(), 2);
        assert_eq!(
            out.curves_3d[0].evaluate_point(&k, 0.5).unwrap(),
            Vec3::new(0.5, 0.5, 0.0)
        );
        let far_pair = InteriorNodePair {
            bboxes: [far, far],
            ..pair
        };
        let e = si
            .find_interior_curves_from_node_pairs(&k, &[pair, far_pair], &mut out)
            .unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::CurveCacheNotBuilt)
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));
        assert!(e.cause().is_some(), "{e}");

        // Pair validation still precedes even the first curve-cache build.
        let disjoint = InteriorNodePair {
            bboxes: [near, far],
            ..pair
        };
        out.curves_3d.remove(0);
        let mut expanded = near;
        expanded.expand_absolute(si.this_approx_tol_3d);
        assert_eq!(
            si.find_interior_curves_from_node_pairs(&k, &[disjoint], &mut out),
            expanded.intersect(&far).map(|_| ())
        );
        si.find_interior_curves_from_node_pairs(&k, &[], &mut out)
            .unwrap();
        // No cache from the earlier call may survive replacing its output curve.
        let e = si
            .find_interior_curves_from_node_pairs(&k, &[pair], &mut out)
            .unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::CurveCacheNotBuilt)
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));
    }

    /// #26784: a coil walks ten times its reach in one stall window and is not stopped. The
    /// window is 200 points, equally spaced in angle, along 5 turns of a helix of radius r = 5
    /// and pitch 0.3 r = 1.5. Its path is under the helix's length, 5 hypot(2 pi r, 1.5) =
    /// 157.259, by the chords' shortfall: about (10 pi / 199)^2 / 24 = 1.04e-3 of it, so above
    /// 0.998 of it. Its reach is at least the diameter 2 r = 10 and at most hypot(2 r, 5 * 1.5)
    /// = 12.5, so the path is at least 12.56 times the reach. The window's reach is no speck of
    /// the trace's: not of the 5 turns' own, nor of a coil 100 diameters long (reach at least
    /// 1000). Only a coil a thousand times the window's reach long would be stopped. The
    /// stalled trace's window walks 119.13 times its reach of 6.148e-6 after 927.6 of reach.
    #[test]
    fn a_coil_window_walks_ten_times_its_reach_and_is_not_stopped() {
        use crate::math::{det, PI};
        let (r, pitch, n) = (5.0f64, 1.5f64, STALL_WINDOW_POINTS);
        let at = |i: usize| {
            let t = 10.0 * PI * i as f64 / (n - 1) as f64;
            Point3::new(r * det::cos(t), r * det::sin(t), pitch * t / (2.0 * PI))
        };
        let path: f64 = (1..n).map(|i| at(i).distance(at(i - 1))).sum();
        let reach = (0..n).map(|i| at(i).distance(at(0))).fold(0.0f64, f64::max);
        let length = 5.0 * det::hypot(2.0 * PI * r, pitch);
        assert!((157.258..157.259).contains(&length), "{length}");
        assert!(path < length && path > 0.998 * length, "{path}");
        assert!((2.0 * r..=12.5).contains(&reach), "{reach}");
        assert!(path >= STALL_PATH_TO_REACH * reach, "{path} {reach}");
        assert!(!stall_window_stops(path, reach, reach));
        assert!(!stall_window_stops(path, reach, 100.0 * 2.0 * r));
        assert!(stall_window_stops(path, reach, 1001.0 * reach));
        assert!(stall_window_stops(119.13 * 6.148e-6, 6.148e-6, 927.6));
    }

    /// #16669 (`CodeRabbit` on #16670): a point the step-growth loop's `TestPoint` snaps to a
    /// through point, leaving the trace unfinished, ends a span no span test saw, which is
    /// certified before it is added. The unit sphere meets the plane z = 0.5 in a circle; the
    /// trace starts at u = `U0` heading toward u = 0 with steps that grow. The through point
    /// is a point of the circle whose sphere uv alone is moved 0.01 along u, so its sphere and
    /// plane uv disagree: a growth step's `TestPoint` snaps to it, but the span to it does not
    /// certify. The trace refuses the snap (`approach_certified`) with exactly that reason.
    /// Without the check the span from u = 0.15 to u = 0.1416 was added uncertified.
    #[test]
    fn a_span_snapped_during_step_growth_on_a_sphere_is_certified() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::sphere::Sphere;
        const U0: f64 = 0.15;
        let k = &Kernel::default();
        let sphere =
            Surface::from(Sphere::create_canonical(k, &Axis2Placement::default(), 1.0).unwrap());
        let plane = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(-1.0, -1.0, 0.5),
                Vec3::new(1.0, -1.0, 0.5),
                Vec3::new(-1.0, 1.0, 0.5),
                Vec3::new(1.0, 1.0, 0.5),
            )
            .unwrap(),
        );
        let ds = sphere.natural_uv_domain_with_nurb(k).unwrap();
        let dp = plane.natural_uv_domain_with_nurb(k).unwrap();
        let mut si = SurfaceIntersector::new(k, &sphere, &ds, &plane, &dp, false).unwrap();
        // a point of the circle near the sphere's uv `(u, v)`
        let on_circle = |si: &SurfaceIntersector<'_>, u: f64, v: f64| -> TsectPnt {
            let s = sphere.evaluate_point(k, Point2::new(u, v)).unwrap();
            let guess = Point2::new((s.x + 1.0) / 2.0, (s.y + 1.0) / 2.0);
            let [a, b] = si
                .refine_point(
                    k,
                    Point2::new(u, v),
                    guess,
                    IntersectionPointType::Crossing,
                    None,
                    None,
                    false,
                )
                .unwrap()
                .unwrap();
            let mut p = TsectPnt::zeroed();
            p.point_type = IntersectionPointType::Unknown;
            si.compute_point_values(k, [a, b], &mut p, None, None)
                .unwrap();
            p
        };
        // the circle's v on the sphere: where it meets the seam meridian
        let v = {
            let p = on_circle(&si, 0.0, 0.6);
            p.uv_pos(SrfIndex::First).y
        };
        let start_pnt = on_circle(&si, U0, v);
        // steps of 0.05 that grow (100 times the tolerance, turning under a quarter of the
        // 20 degree limit on the circle of radius 0.866)
        si.this_approx_tol_3d = 5e-4;
        // a through point: the circle's point at sphere u = `at`, with only its sphere uv then
        // moved 0.01 along u. Its 3D point and plane uv stay where they were, so the sphere and
        // plane uv no longer name the same point and the snapped span's two images disagree;
        // its moved sphere uv lies inside a growth step's uv box, so TestPoint takes it
        let at = U0 - 0.1 / (2.0 * PI * 0.75_f64.sqrt());
        let mut far = on_circle(&si, at, v);
        let fu = far.uv_pos(SrfIndex::First);
        *far.uv_pos_mut(SrfIndex::First) = Point2::new(fu.x + 0.01, fu.y);
        let through = si.alloc_point(far);
        si.add_through_point(through).unwrap();
        // trace toward u = 0
        let du = start_pnt.uv_deriv(SrfIndex::First).x;
        si.curve_trace_direction = if du > 0.0 { -1.0 } else { 1.0 };
        let start = si.alloc_point(start_pnt);
        let r = si.trace_curve(k, start, &[]);
        if r.is_ok() {
            // name the span that should have been refused
            let ps = si.curve_points().to_vec();
            for w in ps.windows(2) {
                let (a, b) = (si.point(w[0]).unwrap(), si.point(w[1]).unwrap());
                let step = b.curve_parameter - a.curve_parameter;
                assert!(
                    si.span_images_certified(k, a, b, step),
                    "an uncertified span from u = {} to u = {} was added",
                    a.uv_pos(SrfIndex::First).x,
                    b.uv_pos(SrfIndex::First).x,
                );
            }
        }
        assert_eq!(
            r,
            Err(SolidError::intersect(
                OP_APPROACH,
                IntersectFailure::ApproachNotCertified {
                    points: MAX_APPROACH_POINTS,
                },
            )),
        );
    }

    /// Regression for #30084: tracing a small torus (R = 0.2, r = 0.056) against a
    /// bitangent Villarceau plane (normal (0.28, 0, 0.96)) crosses the interior saddle
    /// point (-0.18432, 0, 0.05376) without reusing a stale `Singularity` flag in the
    /// step-growth loop or reversing its tangent.
    #[test]
    fn trace_crosses_bitangent_torus_saddle_without_backtracking() {
        use crate::intersect::adv_surface_intersector::AdvSurfaceIntersector;
        use crate::surface::plane::Plane;
        use crate::surface::surface::p2::TsectCurveType;
        use crate::surface::surface::p4::NoObject;
        use crate::surface::torus::{Torus, TorusOptions};

        let k = &Kernel::default();
        let torus = Surface::from(
            Torus::new(
                k,
                Point3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0),
                0.2,
                0.056,
                TorusOptions::default(),
            )
            .unwrap(),
        );
        let plane = Surface::from(Plane::new(
            Point3::ZERO,
            Vec3::new(0.96, 0.0, -0.28),
            Vec3::Y,
            crate::geom::vector2d::Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
        ));
        let tdom = torus.natural_uv_domain_with_nurb(k).unwrap();
        let pdom = plane.natural_uv_domain_with_nurb(k).unwrap();
        let sols = torus
            .global_surface_intersect(k, &tdom, &plane, &pdom, [true, true], Some(1e-5), None)
            .unwrap();
        let crossing_count = sols
            .curve_types
            .iter()
            .filter(|&&t| t == TsectCurveType::Crossing)
            .count();
        let touching_count = sols
            .curve_types
            .iter()
            .filter(|&&t| t == TsectCurveType::Touching)
            .count();
        assert_eq!(
            (crossing_count, touching_count),
            (6, 2),
            "expected 6 crossing arcs and 2 touching nodes, got types {:?}",
            sols.curve_types
        );
        // None of the crossing arcs may collapse to a spurious closed loop at the saddle.
        for (idx, (c, &ty)) in sols.curves_3d.iter().zip(&sols.curve_types).enumerate() {
            if ty == TsectCurveType::Crossing {
                let ivl = c.natural_interval();
                let p0 = c.evaluate_point(k, ivl.min()).unwrap();
                let p1 = c.evaluate_point(k, ivl.max()).unwrap();
                assert!(
                    p0.distance(p1) > 0.1,
                    "crossing curve {idx} must span between distinct vertices, not loop at the saddle: {p0:?} -> {p1:?}"
                );
            }
        }

        // Direct trace across the interior saddle: tangents stay continuously oriented
        // (no 180-degree reversal) and the trace finishes cleanly in under 40 points.
        let mut asi: AdvSurfaceIntersector<'_, '_, NoObject> =
            AdvSurfaceIntersector::new(k, &torus, &tdom, &plane, &pdom, false).unwrap();
        let uv0 = Point2::new(0.75, 0.0);
        let p0 = torus.evaluate_point(k, uv0).unwrap();
        let uv1 = Point2::new(p0.dot(Vec3::new(0.96, 0.0, -0.28)), p0.dot(Vec3::Y));
        let mut sp = TsectPnt::zeroed();
        asi.base
            .compute_point_values(k, [uv0, uv1], &mut sp, None, None)
            .unwrap();
        let sid = asi.base.alloc_point(sp);
        asi.base.trace_curve(k, sid, &[]).unwrap();
        let pts = asi.base.curve_points();
        assert!(
            pts.len() >= 10 && pts.len() < 40,
            "direct trace should cross the saddle cleanly without bouncing: {} points",
            pts.len()
        );
        for pair in pts.windows(2) {
            let a = asi.base.point(pair[0]).unwrap();
            let b = asi.base.point(pair[1]).unwrap();
            assert!(
                a.crv_deriv().dot(b.crv_deriv()) > 0.0,
                "tangent reversed between t={} and t={}: {:?} -> {:?}",
                a.curve_parameter,
                b.curve_parameter,
                a.crv_deriv(),
                b.crv_deriv()
            );
        }
    }

    /// Issue #36057: when a bounded trace stops just short of an explicit boundary
    /// `end_point`, `close_to_boundary_end_point` appends a certified closing span onto it,
    /// while refusing points behind the trace's end or past the tolerance band.
    #[test]
    fn close_to_boundary_end_point_appends_certified_span_only_ahead_on_boundary() {
        let mut kernel = Kernel::default();
        kernel.caches.trace_ends.closed = true;
        let k = &kernel;
        let (a, b) = two_planes();
        let make_pt = |si: &SurfaceIntersector<'_>, x: f64, param: f64| -> TsectPnt {
            let mut p = TsectPnt::new();
            let uv = Point2::new(x, 0.5);
            si.compute_point_values(k, [uv, uv], &mut p, None, None)
                .unwrap();
            *p.crv_deriv_mut() = Vec3::new(1.0, 0.0, 0.0);
            *p.uv_deriv_mut(SrfIndex::First) = Point2::new(1.0, 0.0);
            *p.uv_deriv_mut(SrfIndex::Second) = Point2::new(1.0, 0.0);
            p.curve_parameter = param;
            p
        };

        // Ahead on boundary past ZONE_TOL_3D and within tolerance: appends the closing span onto x = 1.0.
        let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        si.this_approx_tol_3d = 1.0e-4;
        let tol = si.this_approx_tol_3d;
        let p0 = si.alloc_point(make_pt(&si, 0.5, 0.0));
        let p1 = si.alloc_point(make_pt(&si, 1.0 - 0.5 * tol, 0.5 - 0.5 * tol));
        let ep = si.alloc_point(make_pt(&si, 1.0, -1.0));
        si.add_point_to_curve(p0).unwrap();
        si.add_point_to_curve(p1).unwrap();
        si.end_point = Some(ep);
        close_to_boundary_end_point(&mut si, k).unwrap();
        assert_eq!(si.curve_points().len(), 3);
        let last = si.point(*si.curve_points().last().unwrap()).unwrap();
        assert!((last.crv_pos().x - 1.0).abs() < 1e-12);
        assert!(si.point(ep).unwrap().curve_parameter >= 0.0);

        // The same, where the caller does not ask for it: left as traced, and noted.
        let (closed, left_short) = Kernel::default().with_trace_ends_closed(false, |k| {
            let mut si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
            si.this_approx_tol_3d = tol;
            let p0 = si.alloc_point(make_pt(&si, 0.5, 0.0));
            let p1 = si.alloc_point(make_pt(&si, 1.0 - 0.5 * tol, 0.5 - 0.5 * tol));
            let ep = si.alloc_point(make_pt(&si, 1.0, -1.0));
            si.add_point_to_curve(p0).unwrap();
            si.add_point_to_curve(p1).unwrap();
            si.end_point = Some(ep);
            close_to_boundary_end_point(&mut si, k).unwrap();
            si.curve_points().len() == 3
        });
        assert!(!closed && left_short);

        // Behind the trace's end: must not append.
        let mut si_behind = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        si_behind.this_approx_tol_3d = tol;
        let bp0 = si_behind.alloc_point(make_pt(&si_behind, 0.5, 0.0));
        let bp1 = si_behind.alloc_point(make_pt(&si_behind, 0.0 + 0.5 * tol, 0.5));
        let bep = si_behind.alloc_point(make_pt(&si_behind, 0.0, -1.0));
        si_behind.add_point_to_curve(bp0).unwrap();
        si_behind.add_point_to_curve(bp1).unwrap();
        si_behind.end_point = Some(bep);
        close_to_boundary_end_point(&mut si_behind, k).unwrap();
        assert_eq!(si_behind.curve_points().len(), 2);
        assert!(si_behind.point(bep).unwrap().curve_parameter < 0.0);

        // Beyond tolerance band: must not append.
        let mut si_far = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        si_far.this_approx_tol_3d = tol;
        let fp0 = si_far.alloc_point(make_pt(&si_far, 0.5, 0.0));
        let fp1 = si_far.alloc_point(make_pt(&si_far, 0.9, 0.4));
        let fep = si_far.alloc_point(make_pt(&si_far, 1.0, -1.0));
        si_far.add_point_to_curve(fp0).unwrap();
        si_far.add_point_to_curve(fp1).unwrap();
        si_far.end_point = Some(fep);
        close_to_boundary_end_point(&mut si_far, k).unwrap();
        assert_eq!(si_far.curve_points().len(), 2);
        assert!(si_far.point(fep).unwrap().curve_parameter < 0.0);

        // On first domain's boundary (u = 1.0) but outside the second domain (u <= 0.9995):
        // must not append even when the gap (5e-4) is inside tolerance (1e-3).
        let dom2_short = Extent2d::from_bounds(0.0, 0.0, 0.9995, 1.0);
        let mut si_oob = SurfaceIntersector::new(k, &a, &unit(), &b, &dom2_short, false).unwrap();
        si_oob.this_approx_tol_3d = 0.001;
        let op0 = si_oob.alloc_point(make_pt(&si_oob, 0.5, 0.0));
        let op1 = si_oob.alloc_point(make_pt(&si_oob, 0.9995, 0.4995));
        let oep = si_oob.alloc_point(make_pt(&si_oob, 1.0, -1.0));
        si_oob.add_point_to_curve(op0).unwrap();
        si_oob.add_point_to_curve(op1).unwrap();
        si_oob.end_point = Some(oep);
        close_to_boundary_end_point(&mut si_oob, k).unwrap();
        assert_eq!(si_oob.curve_points().len(), 2);
        assert!(si_oob.point(oep).unwrap().curve_parameter < 0.0);

        // Micro-gap already within ZONE_TOL_3D (1e-5): must not append a tiny end span.
        let mut si_tiny = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        si_tiny.this_approx_tol_3d = tol;
        let tp0 = si_tiny.alloc_point(make_pt(&si_tiny, 0.5, 0.0));
        let tp1 = si_tiny.alloc_point(make_pt(&si_tiny, 1.0 - 5.0e-6, 0.5 - 5.0e-6));
        let tep = si_tiny.alloc_point(make_pt(&si_tiny, 1.0, -1.0));
        si_tiny.add_point_to_curve(tp0).unwrap();
        si_tiny.add_point_to_curve(tp1).unwrap();
        si_tiny.end_point = Some(tep);
        close_to_boundary_end_point(&mut si_tiny, k).unwrap();
        assert_eq!(si_tiny.curve_points().len(), 2);
        assert!(si_tiny.point(tep).unwrap().curve_parameter < 0.0);

        // Trailing sub-pole shrinking span immediately before `last`: must fold `last`
        // into the closing span so no interior `Bad Repeated CPts` span is left behind.
        let mut si_fold = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        si_fold.this_approx_tol_3d = tol;
        let lp0 = si_fold.alloc_point(make_pt(&si_fold, 0.5, 0.0));
        let lp1 = si_fold.alloc_point(make_pt(
            &si_fold,
            1.0 - 0.5 * tol - 1.0e-6,
            0.5 - 0.5 * tol - 1.0e-6,
        ));
        let lp2 = si_fold.alloc_point(make_pt(&si_fold, 1.0 - 0.5 * tol, 0.5 - 0.5 * tol));
        let lep = si_fold.alloc_point(make_pt(&si_fold, 1.0, -1.0));
        si_fold.add_point_to_curve(lp0).unwrap();
        si_fold.add_point_to_curve(lp1).unwrap();
        si_fold.add_point_to_curve(lp2).unwrap();
        si_fold.end_point = Some(lep);
        close_to_boundary_end_point(&mut si_fold, k).unwrap();
        assert_eq!(si_fold.curve_points().len(), 3);
        let fold_last = si_fold
            .point(*si_fold.curve_points().last().unwrap())
            .unwrap();
        assert!((fold_last.crv_pos().x - 1.0).abs() < 1e-12);
        assert!(si_fold.point(lep).unwrap().curve_parameter >= 0.0);
    }
}
