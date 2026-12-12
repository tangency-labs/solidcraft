//! `SmCurve`, part 1: the global point solver (`GlobalPointSolve`) with the local
//! solve of its curve/point global solver, the Hermite approximation of a curve by a
//! piecewise cubic B-spline (`ApproximateCurve`), tessellation by bisection, the
//! classification of a curve/curve range intersection, and the refinement of range
//! intersections.
//!
//! Upstream: `source/SMLib/src/SmCurve.cpp`, `source/SMLib/inc/SmCurve.h`.
//!
//! | Rust                                              | Upstream                                         |
//! |---------------------------------------------------|--------------------------------------------------|
//! | [`refine_cc_solutions`]                           | `sm_RefineCCSolutions` (static)                  |
//! | [`test_span_accuracy`], [`SpanAccuracy`]          | `sm_TestSpanAccuracy` (static)                   |
//! | [`Curve::approximate_curve`], [`Curve::approximate_curve_base`], [`CurveApproximation`], [`ApproximateCurveOptions`] | `ApproximateCurve` (virtual: the `SmCrvOnSurf` override), `SmCurve::ApproximateCurve` |
//! | [`Curve::classify_intersecting_range_solution`], [`TangentPoint`] | `SmCurve::ClassifyIntersectingRangeSolution` |
//! | `CpGlobalSolver::local_solve_branch` ([`GlobalSolve::local_solve`] of [`CpGlobalSolver`]) | `SmCPGlobalSolver::LocalSolve` |
//! | [`Curve::global_point_solve`], [`GlobalPointSolveOptions`] | `SmCurve::GlobalPointSolve`             |
//! | `Curve::global_point_solve_cached` (crate)        | `SmCurve::GlobalPointSolve` (caller's cache)     |
//! | [`Curve::tessellate_by_bisection`]                | `SmCurve::TessellateByBisection`                 |
//! | [`Curve::tessellate`], [`Curve::tessellate_base`] | `Tessellate` (virtual), `SmCurve::Tessellate`    |
//!
//! Deviations:
//! - **Out-params.** Outputs are returned: [`SpanAccuracy`], [`CurveApproximation`]
//!   (whose `achieved_tol` is `None` where upstream leaves `rdAchievedTol` unwritten,
//!   the degenerate curve), [`TangentPoint`] (written only for a range classified as
//!   degenerate), a [`Tessellation`] (all three arrays; upstream fills the ones it is
//!   given, each independently, and fails with `SM_ERR_INVALID_INPUT` when none is),
//!   and a [`SolutionArray`] for `GlobalPointSolve`.
//! - **Projected extrema at interval ends (#13658, WR-775).** For a projected minimum
//!   (maximum), `GlobalPointSolve` returns an end of its interval when the projected
//!   distance grows (shrinks) from that end into the interval. Upstream returns no
//!   solution there, or a farther (nearer) stationary point.
//! - **Range refinement (WR-383).** A refined range end is judged by its fraction's
//!   distance from one after orienting both parameters; a start is judged from zero.
//!   A root near the other endpoint cannot collapse the range.
//! - **Shortest tested span (WR-21657).** `ApproximateCurve` force-passes a span
//!   shorter than 1/1500 of the range its breaks cover, where `sm_TestSpanAccuracy`
//!   takes 1/1500 of the curve's natural interval. That limit no longer depends on
//!   the parameter's scale.
//! - **Objects.** Solutions name the caller's handles: `GlobalPointSolve` takes the
//!   handle of the curve (named by the line drop and the tree solutions, upstream
//!   `this`) and of its analytic replacement ([`GlobalPointSolveOptions`]; upstream
//!   the cache's `SmLine` / `SmCircle`). `sm_RefineCCSolutions` resolves solution
//!   objects to curves through a caller-supplied lookup (upstream casts the object
//!   pointers; a failing cast is `SM_ERR_NULL_POINTER`).
//! - **Caches.** `GlobalPointSolve` builds the curve's cache with
//!   [`make_curve_cache`] (co-ported from unit `curve.curve_p5`) instead of looking it
//!   up in the cache store (see there); a failed build is `SM_ERR_NULL_POINTER`, as
//!   upstream's `NER` on the missing cache. The cache tree's owner object is the
//!   curve's handle, and [`CpGlobalSolver`] carries the curve
//!   ([`CpGlobalSolver::curve`]) that upstream reads back from the tree's cache.
//! - **Persistent solution.** `SmCPGlobalSolver::LocalSolve` reuses one
//!   `SmSolution` across its guesses: [`Curve::local_point_solve`] returns a fresh
//!   solution, merged into the persistent one exactly as upstream writes it (type,
//!   value and first parameter when an answer is found; the whole solution for the
//!   ray operations).
//! - **Ignored statuses.** Where upstream ignores a status (the span end
//!   evaluations and the closed-curve continuity of `LocalSolve`, `SolveIt` in
//!   `GlobalPointSolve`, `GetKnots` in `TessellateByBisection`, the local intersect
//!   of `sm_RefineCCSolutions`, the local solves and evaluations of
//!   `ClassifyIntersectingRangeSolution`, `Copy` and `EditParameterization` in
//!   `ApproximateCurve`, `AngleBetween`) the error is ignored and upstream's value
//!   kept (the previous one, `0` for a failed angle, [`Vec3::UNDEF`] for a
//!   never-written `SmVector3d`), except [`SolidError::Unported`], which is always
//!   propagated. `sm_GetProjDist` returns a failing status as the distance
//!   upstream; that status is the solution value here too.
//! - **Undefined behaviour.** An `ApproximateCurve` that builds no curve (upstream
//!   dereferences the null curve) and a failing `Copy` of a B-spline in the
//!   just-copy branch (upstream returns a null curve with success) are errors.
//!   Option vectors an operation reads without a `NULL` check are `InvalidInput`
//!   when missing.
//! - **Approximation work.** The Hermite approximation keeps upstream's depth-first
//!   span order, but stops with `SM_ERR` after 8192 subdivisions
//!   (`CurveFailure::SubdivisionCap`) or when the native midpoint formula cannot
//!   produce a finite, distinct parameter (`CurveFailure::IntervalNotSplittable`). The subdivision
//!   count is total across break intervals: the 1/1500 stopping rule, relative to the
//!   range the breaks cover (see the shortest tested span below), permits at most 2047
//!   subdivisions for one interval. Across the break intervals the total stays below
//!   roughly 2 x 1500 plus the break count, rather than 2047 per break, leaving margin
//!   under the 8192 cap. The bound limits the pending stack and generated polygon
//!   growth, not the supplied breaks (including duplicates), which are still visited
//!   in order.
//! - **Output allocation.** The separate [`MAX_APPROX_SPANS`] appended-span bound
//!   is retained and returns `InvalidInput` before unbounded control-polygon growth
//!   (upstream fuzz `curve.curve_p1` fuzz01255 aborted on a 6 GiB allocation).
//! - `SM_ASSERT`, `WARN` and the `SM_DEBUG_CODE` drawing blocks are not ported;
//!   `TessellateByBisection`'s unused `GetDegree` (its only consumer,
//!   `sm_FindTestParams`, ignores it) is not called.
//! - **Callees of unit `curve.curve_p5`** (`SmCurve::LocalPropertyAnalysis`, the
//!   evaluators behind `LocalCurveSolve` / `LocalCurveIntersect`, `SmCurve::IsArc`)
//!   are wired; [`SolidError::Unported`] is propagated from what they reach.
//! - **Statuses passed on (WR-663).** The statuses SMLib drops are passed on, as the
//!   fork (tangency-labs/smlib 8311f8e): `sm_RefineCCSolutions` (its local intersections;
//!   its `Inversion`s not, tangency-labs/smlib 8ea6a20), the degenerate `ApproximateCurve`'s `EditParameterization`,
//!   `ClassifyIntersectingRangeSolution`, `SmCPGlobalSolver::LocalSolve` and
//!   `GlobalPointSolve`'s `SolveIt`. Not the closed-curve end continuity of
//!   `SmCPGlobalSolver::Solve`, which the fork also passes on: a curve that cannot give
//!   three derivatives (a conic, a tangent field) would refuse every drop; a
//!   continuity that cannot be evaluated is no evidence, so the ends stay
//!   discontinuous, as upstream. Nor `GlobalPointSolve`'s boundary-culling
//!   `AngleBetween` of a zero tangent or gap: with no outside direction the answer is
//!   kept, so the angle is taken only between vectors with length.
//! - **Projected extrema on a tangent field (#13675).** `GlobalPointSolve` refuses a
//!   projected minimum or maximum on a tangent field curve, and on a projected, offset,
//!   in-volume or on-surface curve built on one, with [`SolidError::Unsupported`]. The
//!   search found no stationary point there and reported an empty success.

use crate::curve::curve::knots_ignoring_status;
use crate::curve::curve::p2::{
    add_to_curve, evaluate_continuity, find_test_params, flush_crv, output, pop_stack,
    proj_signed_angle, push_point, stack_look, test_step, CpGlobalSolver, Curve, CurveKind,
    CurvePropertyType, TessStepResult, BSPLINE_CURVE_TYPE, CRV_ON_SURF_TYPE,
};
use crate::curve::curve::p3::{
    charge_query_work, eval_n, local_curve_intersect, PointSolveOptions,
};
use crate::curve::curve::p4::proj_dist;
use crate::curve::curve::p5::{local_property_analysis, make_curve_cache};
use crate::curve::curve_cache::CurveCache;
use crate::curve::hermite_curve::HermiteCurve;
use crate::curve::line::TessellationRequest;
use crate::error::curve::{CurveFailure, FastDropBlock};
use crate::error::{ignored, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::geom_utility::p1::segment_point_angle_deg_to_perp;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::{
    Branch, GlobalSolve, ObjectZoneTol, SolutionRequested, SolveRequest, SolverOperation,
};
use crate::geom::solution_array::{
    OperandObject, Solution, SolutionArray, SolutionObject, SolutionType, SortKey,
};
use crate::geom::tol::{are_same, is_zero, is_zero_to_tol};
use crate::geom::tree::{NodeData, Tree};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{
    max2, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_RAD, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE,
};
use crate::nurbs::b_spline_curve::{BSplineCurve, Tessellation};

const OP_REFINE: &str = "curve::curve::p1::refine_cc_solutions";
const OP_APPROX: &str = "curve::curve::p1::Curve::approximate_curve";

/// Most Hermite spans [`Curve::approximate_curve`] appends before it gives up (not
/// upstream). Upstream grows its control polygon without limit, so a curve whose
/// spans pass the accuracy test only when tiny (coordinates near `1e10` and beyond,
/// e.g. a break at `1e300`) runs until memory is exhausted. Upstream fixtures need
/// hundreds of spans at most; 2^20 spans are about 75 MB of control points.
pub const MAX_APPROX_SPANS: usize = 1 << 20;
const OP_LOCAL: &str = "curve::curve::p1::CpGlobalSolver::local_solve_branch";
const OP_GLOBAL: &str = "curve::curve::p1::Curve::global_point_solve";

/// `SM_CONTINUITY_ANGLE` (`SM_ANG_TOL_DEG`, degrees): `EvaluateContinuity`'s default.
const CONTINUITY_ANGLE: f64 = 0.5;

/// Maximum adaptive Hermite subdivisions in one approximation (see deviations).
const MAX_APPROXIMATION_SUBDIVISIONS: usize = 8192;

/// Why a curve cache this module solves on has a tree: the crate-private slot is filled
/// only by `make_curve_cache` (here, or earlier from the curve's memo of the same build),
/// whose build sets the tree (with its top node) whenever it succeeds.
const BUILT_CACHE_HAS_TREE: &str = "the curve's cache, filled only by make_curve_cache, \
     has a tree: the build sets it whenever it succeeds";

/// Entry `i` of a three-slot sample array (`d` past its end).
fn at3<T: Copy>(a: &[T; 3], i: usize, d: T) -> T {
    a.get(i).copied().unwrap_or(d)
}

/// Sets entry `i` of a three-slot sample array.
fn put3<T>(a: &mut [T; 3], i: usize, v: T) {
    if let Some(x) = a.get_mut(i) {
        *x = v;
    }
}

/// The first `N` derivatives of an evaluation (missing entries stay `UNDEF`).
fn first_n<const N: usize>(v: &[Vec3]) -> [Vec3; N] {
    let mut out = [Vec3::UNDEF; N];
    for (d, s) in out.iter_mut().zip(v) {
        *d = *s;
    }
    out
}

/// The `SmStatus` value of an error a `double` function returns as its value
/// (`sm_GetProjDist`'s `SER`).
fn status_value(e: &SolidError) -> f64 {
    if let Some(code) = e.upstream_status() {
        return f64::from(code);
    }
    match e {
        SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. } => 1007.0,
        _ => 1001.0,
    }
}

// ---- sm_RefineCCSolutions -----------------------------------------------------------

/// `sm_RefineCCSolutions`: polishes the ends of the curve/curve range solutions by a
/// local intersection from each end (when the end deviates by more than `1e-6`),
/// keeping a result that deviates less and moves both parameters by less than
/// `0.002` of the range from the endpoint being refined. The end-relative shift
/// check prevents a refined end from jumping to the range's start (WR-383).
/// `curve_of` resolves a solution object to its curve.
///
/// # Errors
///
/// `InvalidInput` for a range solution without two variables (status `SM_ERR`) and for
/// an object that is not a curve (status `SM_ERR_NULL_POINTER`); those of the local
/// intersection.
pub fn refine_cc_solutions<'c, O, F>(
    k: &Kernel,
    solutions: &mut SolutionArray<O>,
    curve_of: F,
) -> Result<()>
where
    O: SolutionObject,
    F: Fn(Option<O>) -> Option<&'c Curve>,
{
    let desired_precision = 1.0e-10; // for curve/curve intersection
    let shift_limit = 0.002; // Maximum relative parameter shift allowed.

    for ii in 0..solutions.len() {
        let Some(sol) = solutions.get_mut(ii) else {
            break;
        };

        // Check only range solutions.
        if sol.solution_type != SolutionType::RangeOfValues {
            continue;
        }

        if sol.num_variables != 2 {
            return Err(SolidError::curve(
                OP_REFINE,
                CurveFailure::RangeSolutionVariables {
                    variables: sol.num_variables,
                },
            ));
        }

        let crv1 = curve_of(sol.objects[0]).ok_or_else(|| {
            SolidError::curve(OP_REFINE, CurveFailure::SolutionWithoutCurve { object: 0 })
        })?;
        let crv2 = curve_of(sol.objects[1]).ok_or_else(|| {
            SolidError::curve(OP_REFINE, CurveFailure::SolutionWithoutCurve { object: 1 })
        })?;

        let natural_dom1 = crv1.natural_interval();
        let natural_dom2 = crv2.natural_interval();

        // Set up the intervals.
        let mut sol_ivl1 = Extent1d::new();
        sol_ivl1.add_value(sol.start.parameters[0]);
        sol_ivl1.add_value(sol.end.parameters[0]);
        let reverse1 = sol.start.parameters[0] > sol.end.parameters[0];

        let mut sol_ivl2 = Extent1d::new();
        sol_ivl2.add_value(sol.start.parameters[1]);
        sol_ivl2.add_value(sol.end.parameters[1]);
        let reverse2 = sol.start.parameters[1] > sol.end.parameters[1];

        for at_end in [false, true] {
            let end = if at_end { sol.end } else { sol.start };
            if end.solution_value <= 0.000001 {
                continue;
            }
            let guess1 = end.parameters[0];
            let guess2 = end.parameters[1];

            // (status ignored upstream; passed on as the fork, tangency-labs/smlib 8311f8e)
            let found = local_curve_intersect(
                k,
                crv1,
                &natural_dom1,
                crv2,
                &natural_dom2,
                desired_precision,
                guess1,
                guess2,
            )?;

            if let Some(x) = found {
                if x.deviation < end.solution_value {
                    // Do not allow big shifts.  [140915b]
                    let inv1 = sol_ivl1.inversion(x.my_param);
                    let inv2 = sol_ivl2.inversion(x.other_param);
                    // The fork (tangency-labs/smlib 8ea6a20): a refined parameter outside the
                    // range is an answer, which the shift limit judges. Only a zero-length
                    // range gives no fraction, and then the end stays where it is.
                    if inv1.parameter.is_none() || inv2.parameter.is_none() {
                        continue;
                    }
                    let mut frac1 = inv1.parameter.unwrap_or(UNDEF_DOUBLE);
                    let mut frac2 = inv2.parameter.unwrap_or(UNDEF_DOUBLE);
                    if reverse1 {
                        frac1 = 1.0 - frac1;
                    }
                    if reverse2 {
                        frac2 = 1.0 - frac2;
                    }

                    // Fractions are oriented from the range's start. Judge a refined
                    // end by its distance from one, so a root at the start cannot
                    // collapse the range (WR-383).
                    if at_end {
                        frac1 = 1.0 - frac1;
                        frac2 = 1.0 - frac2;
                    }
                    if frac1.abs() < shift_limit && frac2.abs() < shift_limit {
                        let dst = if at_end { &mut sol.end } else { &mut sol.start };
                        dst.solution_value = x.deviation;
                        dst.parameters[0] = x.my_param;
                        dst.parameters[1] = x.other_param;
                    }
                }
            }
        }
    }

    Ok(())
}

// ---- sm_TestSpanAccuracy ------------------------------------------------------------

/// Result of [`test_span_accuracy`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpanAccuracy {
    /// `rbSpanPassesTest`: the Hermite span is within the tolerance (or very short).
    pub passes: bool,
    /// `rdMaxDistToCrv`: the largest sampled distance (up to the first failing
    /// sample when the span fails).
    pub max_dist: f64,
}

/// `sm_TestSpanAccuracy`: whether the Hermite span between `last` and `curr`
/// (position, first derivative at the parameters `last_t`, `curr_t`) lies within
/// `approx_tol` of `curve` at 3 samples (7 when the span is forced to pass: shorter
/// than `SM_EFF_ZERO` scaled or than 1/1500 of `fit_length`, the length of the
/// interval being approximated). With `match_parameterization` the distance is taken
/// at equal relative parameters, else to the closest Hermite point (a failed drop
/// counts as `2 approx_tol`).
///
/// Upstream takes the curve's natural interval for `fit_length`. A fit over an
/// interval much shorter than that (a curve on surface lifted over part of its UV
/// curve, or over a fast parameterisation of it) then forces its spans to pass
/// untested after the first halvings, so the same curve's fit depended on the
/// parameter's scale.
///
/// # Errors
///
/// Those of the curve evaluations; [`SolidError::Unported`] from the drop.
pub fn test_span_accuracy(
    k: &Kernel,
    curve: &Curve,
    fit_length: f64,
    last_t: f64,
    last_pv: [Point3; 2],
    curr_t: f64,
    curr_pv: [Point3; 2],
    approx_tol: f64,
    match_parameterization: bool,
) -> Result<SpanAccuracy> {
    // init output
    let mut out = SpanAccuracy {
        passes: false,
        max_dist: 0.0,
    };

    // locals
    let mut force_pass = false;
    let this_span = curr_t - last_t;
    let t_scale = 1.0 + curr_t.abs();
    let min_step = 1500.0;
    let mut num_test_points: u32 = 3;

    // when span is getting very small - just pass it
    if this_span < EFF_ZERO * t_scale {
        force_pass = true;
    }

    // Don't let the interval get too small (relative to the interval being fitted)
    if this_span < fit_length / min_step {
        force_pass = true;
    }

    // hermite cuve between interval end points
    let hermite = HermiteCurve::new(
        last_pv[0],
        last_pv[1] * this_span,
        curr_pv[0],
        curr_pv[1] * this_span,
        3,
    );
    let hermite_curve = Curve::from(hermite);

    if force_pass {
        // get a better error value if we're going to keep this step.
        num_test_points = 7;
    }

    for ii in 0..num_test_points {
        let normalized_param = (f64::from(ii) + 1.0) / (f64::from(num_test_points) + 1.0);
        let crv_param = last_t + normalized_param * this_span;

        // Evaluate the curve.  Then, if we're matching parameterization,
        // evaluate the Hermite curve at the same (relative) parameter,
        // else find the closest point on the Hermite curve.
        let crv_pnt = curve.evaluate_point(k, crv_param)?;

        let approx_dist = if match_parameterization {
            // Approx dist = DistanceBetween(Curve(param), Hermite(param))
            let herm_pnt = hermite.evaluate_point(normalized_param);
            herm_pnt.distance(crv_pnt)
        } else {
            // Approx dist = DistanceBetween(Curve(param), NearestPointOnHermite)
            let hermite_domain = Extent1d::from_min_max(0.0, 1.0);
            let r = hermite_curve.local_point_solve::<()>(
                k,
                &hermite_domain,
                SolverOperation::Minimize,
                crv_pnt,
                &PointSolveOptions::default(),
                normalized_param,
            );
            // save nearest distance (when drop point failed - load a big distance to
            // quit testing)
            match ignored(r)? {
                Some((true, sol)) => sol.start.solution_value,
                _ => 2.0 * approx_tol,
            }
        };

        // When ApproxDist is too big
        if approx_dist > approx_tol && !force_pass {
            // set output and quit testing
            out.passes = false;
            return Ok(out);
        }
        out.max_dist = max2(out.max_dist, approx_dist);
    }

    // arrive here when HermiteCurve is within ApproxTol of Curve at sample points or
    // when bForcePass == TRUE
    out.passes = true;
    Ok(out)
}

// ---- ApproximateCurve ---------------------------------------------------------------

/// The flags of [`Curve::approximate_curve`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApproximateCurveOptions {
    /// `bOptCreateAnalytics` (default `true`): make an exact arc when the
    /// approximation lies on a circle.
    pub create_analytics: bool,
    /// `bOptMatchParameterization` (default `false`): measure the error at equal
    /// parameters instead of to the closest point.
    pub match_parameterization: bool,
    /// `bJustCopyBSplines` (default `false`): copy B-spline curves instead of
    /// approximating them.
    pub just_copy_bsplines: bool,
}

impl Default for ApproximateCurveOptions {
    fn default() -> Self {
        Self {
            create_analytics: true,
            match_parameterization: false,
            just_copy_bsplines: false,
        }
    }
}

/// Result of [`Curve::approximate_curve`].
#[derive(Debug, Clone)]
pub struct CurveApproximation {
    /// `rpNewBSplineCurve`: the approximation (a B-spline or a copy of this curve).
    pub curve: Curve,
    /// `rdAchievedTol`: the largest sampled distance; `None` where upstream does not
    /// write it (a degenerate curve).
    pub achieved_tol: Option<f64>,
}

impl Curve {
    /// `ApproximateCurve`: a piecewise cubic B-spline through the curve at the
    /// parameters `breaks` (at least 2), each break interval bisected until its
    /// Hermite span passes [`test_span_accuracy`] with `approx_tol_3d`, flushed by
    /// [`flush_crv`] (an exact arc when possible with `create_analytics`). A
    /// degenerate curve becomes a degenerate B-spline over `[breaks[0], last]`;
    /// B-splines are copied with `just_copy_bsplines` (tolerance `0`) and also when
    /// the approximation would have more control points.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for fewer than 2 breaks, exhausted subdivision work or a midpoint
    /// that cannot progress; those of the evaluations, the degenerate curve,
    /// [`flush_crv`] and `Copy`; `InvalidInput` when nothing is built.
    pub fn approximate_curve(
        &self,
        k: &Kernel,
        breaks: &[f64],
        approx_tol_3d: f64,
        opts: &ApproximateCurveOptions,
    ) -> Result<CurveApproximation> {
        match self.kind() {
            // the SmCrvOnSurf override (its cache update is lost on this copy)
            CurveKind::CrvOnSurf(c) => {
                let mut c = c.clone_exact_shared();
                let (curve, gap) =
                    c.approximate_curve(k, breaks, approx_tol_3d, opts.match_parameterization)?;
                Ok(CurveApproximation {
                    curve: Curve::from(curve),
                    achieved_tol: Some(gap),
                })
            }
            // the SmCrvOnSurf override on the derived object (its Evaluate approximates)
            CurveKind::TangentField(c) => {
                let members = c.members();
                let mut c = c.base().clone();
                let (curve, gap) = c.approximate_curve_as(
                    k,
                    breaks,
                    approx_tol_3d,
                    opts.match_parameterization,
                    Some(members),
                )?;
                Ok(CurveApproximation {
                    curve: Curve::from(curve),
                    achieved_tol: Some(gap),
                })
            }
            // the SmCompositeCurve override (breaks and flags unused)
            CurveKind::Composite(c) => {
                let a = c.approximate_curve(k, approx_tol_3d)?;
                let curve = a.curve.ok_or_else(|| {
                    SolidError::invalid_input(OP_APPROX, "composite approximation is not valid")
                })?;
                Ok(CurveApproximation {
                    curve: Curve::from(curve),
                    achieved_tol: Some(a.max_gap),
                })
            }
            _ => self.approximate_curve_base(k, breaks, approx_tol_3d, opts),
        }
    }

    /// `SmCurve::ApproximateCurve` (the base-class body of
    /// [`Curve::approximate_curve`]).
    ///
    /// # Errors
    ///
    /// As [`Curve::approximate_curve`].
    pub fn approximate_curve_base(
        &self,
        k: &Kernel,
        breaks: &[f64],
        approx_tol_3d: f64,
        opts: &ApproximateCurveOptions,
    ) -> Result<CurveApproximation> {
        // low work - when asked, just copy BSplines
        if opts.just_copy_bsplines && self.is_kind_of(BSPLINE_CURVE_TYPE) {
            // (upstream ignores the status of Copy)
            let curve = self.copy(k)?;
            return Ok(CurveApproximation {
                curve,
                achieved_tol: Some(0.0),
            });
        }

        // need 2 breakpoints to define the curve interval
        let &[first, .., last] = breaks else {
            return Err(SolidError::curve(
                OP_APPROX,
                CurveFailure::TooFewBreakpoints {
                    given: breaks.len(),
                },
            ));
        };

        // low work - degenerate curves
        if self.is_degenerate(k, EFF_ZERO, None)? {
            let pnt = self.evaluate_point(k, first)?;
            let degenerate = BSplineCurve::create_degenerate_curve(self.dim(), pnt)?;
            let mut curve = Curve::from(degenerate);
            let ivl = Extent1d::from_min_max(first, last);
            // (status ignored upstream; passed on as the fork, tangency-labs/smlib 8311f8e)
            curve.edit_parameterization(k, &ivl)?;
            return Ok(CurveApproximation {
                curve,
                achieved_tol: None,
            });
        }

        // the length of the range the breaks cover (first to last, for breaks in
        // order): test_span_accuracy's shortest tested span is relative to it
        // (upstream: to the curve's natural interval)
        let (lo, hi) = breaks
            .iter()
            .fold((first, first), |(lo, hi), &b| (lo.min(b), hi.max(b)));
        let fit_length = hi - lo;

        // locals
        let mut stack: Vec<f64> = Vec::with_capacity(256 * 4 * 2);
        let mut ctrl_poly: Vec<Point3> = Vec::with_capacity(256);
        let mut knots: Vec<f64> = Vec::with_capacity(256);
        let mut max_deviation = 0.0;
        let mut subdivisions = 0;

        // for every interval defined by input BreakParams array
        for w in breaks.windows(2) {
            let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
                continue;
            };
            let mut last_t = a;
            let mut curr_t = b;

            // interval start position and tangent (Last)
            let mut last_pv: [Vec3; 2] = eval_n(k, self, last_t, 1, true, true)?; // NonZeroTangent values
            {
                // walk to a nonZero Tangent evaluation
                let mut step = 0.0001;
                while last_pv[1].length_squared() < EFF_ZERO_SQ * 100000.0 {
                    let tmp = last_pv[0];
                    last_pv = eval_n(k, self, last_t + step * (curr_t - last_t), 1, true, true)?;
                    last_pv[0] = tmp;
                    step *= 2.0;
                    if step > 0.5 {
                        break;
                    }
                }
            }

            // interval end position and tangent (Curr)
            let mut curr_pv: [Vec3; 2] = eval_n(k, self, curr_t, 1, false, true)?; // NonZeroTangent values
            {
                let mut step = 0.0001;
                while curr_pv[1].length_squared() < EFF_ZERO_SQ * 100000.0 {
                    let tmp = curr_pv[0];
                    curr_pv = eval_n(k, self, curr_t - step * (curr_t - last_t), 1, true, true)?;
                    curr_pv[0] = tmp;
                    step *= 2.0;
                    if step > 0.5 {
                        break;
                    }
                }
            }

            // Place Curr Point [param, posXYZ, tanXYZ] on sStack
            push_point(curr_t, curr_pv, &mut stack);

            // For each span subdivide until our approximating curve is accurate enough.
            while !stack.is_empty() {
                // get last point's param, pos, and tan from stack - leave stack unmodified
                (curr_t, curr_pv) = stack_look(&stack)?;

                // Test if HermiteSpan is within ApproxTol of thisCurve interval
                let acc = test_span_accuracy(
                    k,
                    self,
                    fit_length,
                    last_t,
                    last_pv,
                    curr_t,
                    curr_pv,
                    approx_tol_3d,
                    opts.match_parameterization,
                )?;

                // When Span passes test (or If step size gets real small just accept it)
                if acc.passes || (last_t - curr_t).abs() < EFF_ZERO {
                    // save max deviation
                    max_deviation = max2(max_deviation, acc.max_dist);

                    // (not upstream) bound the growing curve: see MAX_APPROX_SPANS
                    if knots.len() > MAX_APPROX_SPANS {
                        return Err(SolidError::invalid_input(
                            OP_APPROX,
                            "approximation needs more than MAX_APPROX_SPANS spans",
                        ));
                    }

                    // Append Hermite interval to end of growing piecewise cubic bezier
                    add_to_curve(last_pv, curr_pv, last_t, curr_t, &mut ctrl_poly, &mut knots)?;

                    // for next iteration - move Curr param, pos, and tan to Last
                    last_t = curr_t;
                    last_pv = curr_pv;

                    // for next iteration - pop stack
                    pop_stack(&mut stack)?;
                } else {
                    if subdivisions >= MAX_APPROXIMATION_SUBDIVISIONS {
                        return Err(SolidError::curve(
                            OP_APPROX,
                            CurveFailure::SubdivisionCap {
                                limit: MAX_APPROXIMATION_SUBDIVISIONS,
                            },
                        ));
                    }
                    subdivisions += 1;

                    // get param mid point and associated curve pos and tan
                    let mid_t = (last_t + curr_t) / 2.0;
                    if !mid_t.is_finite() || mid_t == last_t || mid_t == curr_t {
                        return Err(SolidError::curve(
                            OP_APPROX,
                            CurveFailure::IntervalNotSplittable {
                                lo: last_t,
                                hi: curr_t,
                            },
                        ));
                    }
                    let mid_pv: [Vec3; 2] = eval_n(k, self, mid_t, 1, true, true)?; // NonZeroTangent values
                    curr_t = mid_t;
                    curr_pv = mid_pv;

                    // push midPoint onto stach
                    push_point(curr_t, curr_pv, &mut stack);
                }
            }
        }

        // create pBSC curve from control polygon
        let bsc = flush_crv(
            approx_tol_3d,
            &mut ctrl_poly,
            &mut knots,
            opts.create_analytics,
        )?
        .ok_or(SolidError::invalid_input(
            OP_APPROX,
            "no approximating curve built",
        ))?;
        let new_count = bsc.number_control_points()?;
        let mut out = CurveApproximation {
            curve: Curve::from(bsc),
            achieved_tol: Some(max_deviation),
        };

        // return a warning when input curve is better than the approximation
        if self.is_kind_of(BSPLINE_CURVE_TYPE)
            && !self.is_kind_of(CRV_ON_SURF_TYPE)
            && new_count > self.number_control_points()?
        {
            out.curve = self.copy(k)?;
        }

        Ok(out)
    }
}

// ---- ClassifyIntersectingRangeSolution ------------------------------------------------

/// The tangent intersection point of
/// [`Curve::classify_intersecting_range_solution`] (the fields of `rSolPoint` it
/// writes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TangentPoint {
    /// `m_dSolutionValue`: the deviation at the better range end.
    pub solution_value: f64,
    /// `m_adParameters[0..2]`: the parameters of that end on this and the other curve.
    pub parameters: [f64; 2],
}

impl Curve {
    /// `ClassifyIntersectingRangeSolution`: whether the range intersection `sol` with
    /// `other` is degenerate (a tangent point, not a coincident stretch), and then the
    /// point (`None`: `rSolPoint` left unmodified). A point solution is degenerate.
    /// Otherwise, if a local minimum of the gap (well below the better end's
    /// deviation) lies inside the range, the gap is sampled from the better end at
    /// geometrically growing steps: a non-zero, monotonic, faster than linearly
    /// growing gap (or a sample that does not drop onto the other curve) is a
    /// tangent point; a gap that stays zero over a short range also is.
    ///
    /// # Errors
    ///
    /// Those of the local solves.
    pub fn classify_intersecting_range_solution<O: SolutionObject>(
        &self,
        k: &Kernel,
        other: &Self,
        sol: &Solution<O>,
    ) -> Result<(bool, Option<TangentPoint>)> {
        // low work - Solution already a point solution
        if sol.solution_type == SolutionType::SingleValue {
            return Ok((true, None));
        }

        // locals to run from best solution end to other end
        let this_curve = self;
        let ivl = self.natural_interval();
        let o_ivl = other.natural_interval();
        let (start_dev, end_dev, start_par, delta_par) =
            if sol.start.solution_value < sol.end.solution_value {
                (
                    sol.start.solution_value,
                    sol.end.solution_value,
                    [sol.start.parameters[0], sol.start.parameters[1]],
                    [
                        sol.end.parameters[0] - sol.start.parameters[0],
                        sol.end.parameters[1] - sol.start.parameters[1],
                    ],
                )
            } else {
                (
                    sol.end.solution_value,
                    sol.start.solution_value,
                    [sol.end.parameters[0], sol.end.parameters[1]],
                    [
                        sol.start.parameters[0] - sol.end.parameters[0],
                        sol.start.parameters[1] - sol.end.parameters[1],
                    ],
                )
            };

        // Do this only if it looks like a relative minimum on the interior.  [140915b]
        let mut this_dom = Extent1d::from_value(sol.start.parameters[0]);
        this_dom.add_value(sol.end.parameters[0]);
        let mut othr_dom = Extent1d::from_value(sol.start.parameters[1]);
        othr_dom.add_value(sol.end.parameters[1]);
        // (status ignored upstream; the fork passes these statuses on,
        // tangency-labs/smlib 8311f8e)
        let solved = self.local_curve_solve::<O>(
            k,
            &this_dom,
            other,
            &othr_dom,
            SolverOperation::Minimize,
            1.0,
            Some(end_dev),
            None,
            [this_dom.evaluate(0.5), othr_dom.evaluate(0.5)],
            [None, None],
        )?;
        let (true, min_sol) = solved else {
            return Ok((false, None)); // Did not find a minimum.
        };

        if min_sol.start.solution_value > start_dev / 10.0 {
            return Ok((false, None)); // Not much of a minimum.
        }

        // get Solution segment start points and gapVector
        let pnt0 = this_curve.evaluate_point(k, start_par[0])?;
        let pnt1 = other.evaluate_point(k, start_par[1])?;
        let xsect_gap = pnt1 - pnt0;

        // scale zero to current intersection point location
        let scaled_zero = EFF_ZERO * (1.0 + pnt0.max_dimension());

        // locals - gap function properties
        let mut curve_point = [Vec3::UNDEF; 3];
        let mut o_curve_point = [Vec3::UNDEF; 3];
        let mut gap = [Vec3::UNDEF; 3];
        let mut gap_length = [0.0; 3];

        // init classification booleans
        let mut b_zero = true;
        let mut b_mono = true;
        let mut b_gdiv = true;

        // init first SamplePoint array entries with the xSect StartPoint
        curve_point[0] = pnt0;
        o_curve_point[0] = pnt1;
        gap[0] = Vec3::ZERO; // set gap to exactly zero - see trick later on.
        gap_length[0] = 0.0;

        // init walk parameter (a little smaller than a fraction of a power of two)
        let mut delta = 1.0 / 16.0001;

        // init solution classification
        let mut is_degenerate = false;

        // until solution segment is classified
        let mut done = false;
        let mut ii: usize = 1;
        while !done && delta < 1.0 {
            // get the gapFunction sample array index
            let tgt: usize = if ii > 1 { 2 } else { 1 };

            // get the samplePoint Parameter Values
            let t1 = start_par[0] + delta * delta_par[0];
            let t2 = start_par[1] + delta * delta_par[1];

            // get ThisCurve sample point
            let p = this_curve.evaluate_point(k, t1)?;
            put3(&mut curve_point, tgt, p);

            // Find OtherCurve nearest point to sCurvePoint
            let dropped = other.local_point_solve::<O>(
                k,
                &o_ivl,
                SolverOperation::Normalize,
                at3(&curve_point, tgt, Vec3::UNDEF),
                &PointSolveOptions::default(),
                t2,
            )?;

            if let (true, s) = dropped {
                // evaluate the nearest OtherCurve point
                let o_drop = s.start.parameters[0];
                let p = other.evaluate_point(k, o_drop)?;
                put3(&mut o_curve_point, tgt, p);

                // get the Curve/Curve gapVector (minus the start gap)
                let g = (at3(&o_curve_point, tgt, Vec3::UNDEF)
                    - at3(&curve_point, tgt, Vec3::UNDEF))
                    - xsect_gap;
                put3(&mut gap, tgt, g);
                put3(&mut gap_length, tgt, g.length());
            } else {
                // Found a point in the intersection range on this curve which does
                // not drop along a normal to the other curve: a point solution.
                is_degenerate = true;

                // get out of this classification loop
                done = true;
                ii += 1;
                delta *= 2.0;
                continue;
            }

            // once we have 3 sample points
            if ii >= 2 {
                let tgt1 = (tgt + 3 - 1) % 3;
                let tgt2 = (tgt + 3 - 2) % 3;
                let len = at3(&gap_length, tgt, 0.0);
                let len1 = at3(&gap_length, tgt1, 0.0);
                let len2 = at3(&gap_length, tgt2, 0.0);

                // 1st: is xSectCurve gapSize zero (coincident curves)
                if len > scaled_zero {
                    b_zero = false;
                }

                // 2nd: is xSectCurve gap function monotonic
                if at3(&gap, tgt, Vec3::UNDEF).dot(at3(&gap, tgt1, Vec3::UNDEF)) <= 0.0 {
                    b_mono = false;
                }

                // 3rd: is xSectCurve gap function geometrically diverging
                if len == 0.0 || len < len1 + 1.0001 * (len1 - len2) {
                    b_gdiv = false;
                }

                // (4th, the linear divergence test, sets nothing upstream)

                // now classify this XSectCurve GapFunction.
                if !b_zero && b_mono && b_gdiv {
                    is_degenerate = true;
                    done = true;
                } else if b_zero && b_mono && b_gdiv {
                    // try another point
                    done = false;

                    // move current guess to last guess
                    curve_point[1] = curve_point[2];
                    o_curve_point[1] = o_curve_point[2];
                    gap[1] = gap[2];
                    gap_length[1] = gap_length[2];
                } else {
                    // this side of the curve can have a coincident region
                    is_degenerate = false;
                    done = true;
                }
            }
            ii += 1;
            delta *= 2.0;
        }

        // check to see if interval was classified
        if !done && b_gdiv {
            // range diverged but never got larger than Scaled Zero:
            // let's try throwing away short intervals
            is_degenerate = delta_par[0].abs() < ivl.length() / 10.0
                && delta_par[1].abs() < o_ivl.length() / 10.0;
        }

        // when soluton is classified as degenerate
        if is_degenerate {
            return Ok((
                true,
                Some(TangentPoint {
                    solution_value: start_dev,
                    parameters: start_par,
                }),
            ));
        }
        Ok((false, None))
    }
}

// ---- SmCPGlobalSolver::LocalSolve -------------------------------------------------------

/// Merges a [`Curve::local_point_solve`] result into the persistent solution of
/// `LocalSolve` the way upstream writes its `rSolution`.
fn merge_point_solution<O: Copy>(
    dst: &mut Solution<O>,
    found: bool,
    src: &Solution<O>,
    op: SolverOperation,
) {
    if !found {
        return;
    }
    if op == SolverOperation::Rayfire || op == SolverOperation::Signed3dDirectedMinimize {
        *dst = *src;
        return;
    }
    dst.solution_type = src.solution_type;
    dst.start.solution_value = src.start.solution_value;
    dst.start.parameters[0] = src.start.parameters[0];
}

impl<'t, O: SolutionObject + 't> CpGlobalSolver<'t, O> {
    /// `AddSortedSolution` by value (with parameter) or by first parameter.
    fn add_solution(&mut self, solution: &Solution<O>, by_value: bool) -> Result<()> {
        let key = if by_value {
            SortKey::ByValueWithParameter
        } else {
            SortKey::ByFirstParameter
        };
        self.add_sorted_solution(solution, key, true)
    }

    /// Option vector `i` (`m_cpOptVectors[i]`, read without a `NULL` check).
    fn opt(&self, i: usize) -> Result<Vec3> {
        self.base
            .opt_vectors
            .get(i)
            .copied()
            .ok_or(SolidError::invalid_input(OP_LOCAL, "missing option vector"))
    }

    /// `SmCPGlobalSolver::LocalSolve` on the point node `branch[0]` and curve leaf
    /// `branch[1]` (always returns `rbNeedsMoreSubdivision` false): the span interval
    /// is limited to the solver's (span ends at a closed curve's seam take the seam
    /// continuity), spans out of reach of the best answer or tolerance are culled,
    /// a degenerate span is a point solution, then each guess (the closest point of
    /// the span chord, its middle and ends) is solved locally (by
    /// `LocalPropertyAnalysis` for the directed, projected and pivot operations, else
    /// [`Curve::local_point_solve`]); boundary solutions that continue into the
    /// neighbouring span are skipped, solutions equal to their guess are collected
    /// and three of them make the span a range solution.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with status `SM_ERR_NULL_POINTER` for a curve node without data
    /// ([`CurveFailure::CurveNodeWithoutData`]); `InvalidInput` for a missing
    /// branch node, curve or option vector or a node that is not a curve leaf; those
    /// of `Unitize`, the signed angle, `AddSortedSolution` and `LocalPropertyAnalysis`.
    pub fn local_solve_branch(&mut self, k: &Kernel, branch: &Branch) -> Result<bool> {
        if let Some(work) = k.context.proof_work() {
            if self.base.operation != SolverOperation::Minimize
                || self.base.solution_requested != SolutionRequested::Single
                || !self.base.opt_vectors.is_empty()
                || !self
                    .base
                    .proof_work
                    .as_ref()
                    .is_some_and(|owner| owner.same_operation(work))
            {
                work.disable();
                return Err(work.stopped(OP_LOCAL));
            }
        }
        // Actual span264, interval16, empty option header24 and fixed leaf slots.
        charge_query_work(k, Some(264 + 16 + 24 + 128), OP_LOCAL)?;
        // init outputs
        let needs_more_subdivision = false;
        // the fork passes on the statuses below (tangency-labs/smlib 8311f8e)

        // locals
        let point_node = self.base.branch_node(branch, 0)?;
        let curve_node = self.base.branch_node(branch, 1)?;
        if matches!(curve_node.data, NodeData::None) {
            return Err(SolidError::curve(
                OP_LOCAL,
                CurveFailure::CurveNodeWithoutData,
            ));
        }
        let curve_tree = self.base.tree(1)?;
        let bez_span = *curve_tree.curve_span(curve_node)?;
        let mut bez_ivl = *bez_span.interval();
        let test_pnt = point_node.bbox.min();
        let curve = self
            .curve
            .ok_or(SolidError::invalid_input(OP_LOCAL, "solver without curve"))?;
        let curve_obj = curve_tree.owner_object()?;
        let op = self.base.operation;
        let requested = self.base.solution_requested;
        let tol_3d = self.base.tolerance_3d;
        let opt_vectors = self.base.opt_vectors.clone();
        let interval = self.interval;

        // Do interval tests
        let mut conts = bez_span.aux.conts;

        // no work - disjoint leafNode and problem intervals
        if bez_ivl.are_disjoint(&interval, 0.0) {
            return Ok(needs_more_subdivision);
        }

        // when BezierInterval extends beyond TotalProblemInterval - mark this range
        // ends as discontinuous
        // (not upstream, #2656, WR-757) The next span is skipped below when what is left of it in the
        // interval is a zero length (`are_same`), so an interval ending that close to a span's end
        // ends there: with the exact test alone, an end a rounding past a knot leaves this span
        // thinking the answer lies in a next span that never looks, and a point whose foot is at
        // the end has no solution at all.
        let at_interval_start =
            bez_ivl.min() <= interval.min() || are_same(bez_ivl.min(), interval.min());
        let at_interval_end =
            bez_ivl.max() >= interval.max() || are_same(bez_ivl.max(), interval.max());
        if at_interval_start {
            conts[0] = ContinuityType::Discontinuous;
        }
        if at_interval_end {
            conts[1] = ContinuityType::Discontinuous;
        }

        // trim sBezIvl to m_crInterval
        if !bez_ivl.is_contained_by(&interval, EFF_ZERO) {
            bez_ivl = bez_ivl.intersect(&interval)?;
            // no work - zero length trimmed interval
            if are_same(bez_ivl.max(), bez_ivl.min()) {
                return Ok(needs_more_subdivision);
            }
        }

        // adjust continuity for boundary endSpans on closed curves
        let parent_ivl = curve.natural_interval();
        if (is_zero(bez_ivl.min() - parent_ivl.min()) || is_zero(bez_ivl.max() - parent_ivl.max()))
            && (is_zero(interval.min() - parent_ivl.min())
                && is_zero(interval.max() - parent_ivl.max()))
            && {
                let closed = curve.is_closed(k, &parent_ivl, 0.0);
                charge_query_work(k, Some(0), OP_LOCAL)?;
                closed?
            }
        {
            // get pCurve1's end continuity. A continuity that cannot be evaluated is no
            // evidence of one: the ends stay discontinuous, upstream's initial value
            // (the fork's `SER` here fails every closed curve that cannot give three
            // derivatives, a conic or a tangent field, so nothing could be dropped onto
            // one; [`SolidError::Unported`] and cancellation still propagate)
            let continuity = evaluate_continuity(
                k,
                curve,
                parent_ivl.min(),
                false,
                curve,
                parent_ivl.max(),
                true,
                CONTINUITY_ANGLE,
            );
            charge_query_work(k, Some(0), OP_LOCAL)?;
            let continuity =
                ignored(continuity)?.map_or(ContinuityType::Discontinuous, |c| c.continuity);
            // set span endContinuities as appropriate
            if is_zero(bez_ivl.min() - parent_ivl.min()) {
                conts[0] = continuity;
            }
            if is_zero(bez_ivl.max() - parent_ivl.max()) {
                conts[1] = continuity;
            }
        }

        // cull no hope minimization and SingleSolution normal situations
        if op == SolverOperation::Minimize
            || (op == SolverOperation::Normalize && requested == SolutionRequested::Single)
        {
            // quit when point/pseudoBox distance is greater than tolerance to current
            // best answer
            let mut dist = bez_span.pseudo_box().distance_to_point(test_pnt);
            // (not upstream) a single best minimum culls with at most the margin within which a
            // solution merges into the best ([`GlobalSolver::cull_tolerance`])
            dist -= self.base.cull_tolerance();
            if dist < 0.0 {
                dist = 0.0;
            }
            if dist * dist > self.base.best_answer_so_far_sq {
                return Ok(needs_more_subdivision);
            }
        }

        // cull no hope intersection cases
        if op == SolverOperation::Intersect {
            let dist = bez_span.pseudo_box().distance_to_point(test_pnt);
            if dist > tol_3d {
                return Ok(needs_more_subdivision);
            }
        }

        let max_turn = bez_span.aux.max_turning_angle_deg;
        let do_line_test = max_turn < 90.0
            && (op == SolverOperation::Normalize
                || ((op == SolverOperation::Minimize || op == SolverOperation::Maximize)
                    && ((conts[0] as i32) > (ContinuityType::C0 as i32)
                        && (conts[1] as i32) > (ContinuityType::C0 as i32))));

        // locals
        charge_query_work(k, Some(6 * 8 + 24 + 64), OP_LOCAL)?;
        let mut guesses: Vec<f64> = Vec::with_capacity(6);

        // get BezierCurve EndPoints and the vector between them (statuses ignored
        // upstream; passed on as the fork)
        let mut start_pt: [Vec3; 2] = first_n(&curve.evaluate(k, bez_ivl.min(), 1, true, true)?);
        let end_pt: [Vec3; 2] = first_n(&curve.evaluate(k, bez_ivl.max(), 1, true, true)?);

        let vec = end_pt[0] - start_pt[0];

        // negate sStartPt tangent so that both end Point tangent vectors point outside
        start_pt[1] = -start_pt[1];

        let by_value_degenerate = op == SolverOperation::Minimize
            || op == SolverOperation::Maximize
            || (op == SolverOperation::Normalize && requested == SolutionRequested::Single);

        // when bezierCurve segment is degenerate (zeroLength)
        if vec.length_squared() < EFF_ZERO_SQ {
            // when looking for min/max/intersect solutions
            if op == SolverOperation::Minimize
                || op == SolverOperation::Maximize
                || op == SolverOperation::Intersect
                || (op == SolverOperation::Normalize && requested == SolutionRequested::Single)
            {
                // get point/point distance
                let dist = end_pt[0].distance(test_pnt);

                // cull out of tolerance intersect cases
                if op == SolverOperation::Intersect && dist > tol_3d {
                    return Ok(needs_more_subdivision);
                }

                // save this as a solution
                charge_query_work(k, Some(512), OP_LOCAL)?;
                let mut solution: Solution<O> = Solution::new();
                solution.solution_type = SolutionType::SingleValue;
                solution.nodes[0] = branch[0];
                solution.nodes[1] = branch[1];
                solution.num_variables = 1;
                solution.start.solution_value = dist;
                solution.start.parameters[0] = bez_ivl.min();
                solution.num_objects = 1;
                solution.objects[0] = curve_obj;

                // add solution to sSolution array in proper order
                self.add_solution(&solution, by_value_degenerate)?;
            }

            return Ok(needs_more_subdivision);
        }

        // (not upstream, #13658, WR-775) An end of the solver's interval where the projected
        // distance is not stationary is no root of the property search below, and the loop gives
        // up on the span when its first guess finds no root, before its own end point branch.
        // A point whose nearest (farthest) projected point is that end then had no solution
        // at all. The end is a solution when the projected distance grows (shrinks) from it
        // into the interval; an end where it is stationary is left to the search.
        if op == SolverOperation::ProjectedMinimize || op == SolverOperation::ProjectedMaximize {
            let normal = self.opt(0)?;
            // (at the interval's end, continuity side, parameter, is the start)
            let ends = [
                (at_interval_start, 0, bez_ivl.min(), true),
                (at_interval_end, 1, bez_ivl.max(), false),
            ];
            for (at_bound, side, parameter, is_start) in ends {
                let open = conts
                    .get(side)
                    .is_some_and(|c| (*c as i32) < (ContinuityType::G1 as i32));
                if !(at_bound && open) {
                    continue;
                }
                // the tangent on the interval's side of the end: at a knot where the curve
                // turns, the other side's tangent says nothing about the interval. At a knot
                // the evaluation's flag picks the span that starts there (`true`) or the one
                // that ends there (`false`).
                let (end, tangent) = match curve.evaluate(k, parameter, 1, is_start, true) {
                    Ok(v) => match v.as_slice() {
                        [point, tangent, ..] => (*point, *tangent),
                        _ => continue,
                    },
                    Err(e)
                        if e.is_unported_or_cancelled()
                            || k.context
                                .proof_work()
                                .is_some_and(crate::geom::context::ProofWork::is_disabled) =>
                    {
                        return Err(e)
                    }
                    Err(_) => continue,
                };
                let outward = if is_start { -tangent } else { tangent };
                if !end_is_projected_extremum(end, outward, test_pnt, normal, op) {
                    continue;
                }
                let value =
                    match proj_dist(k, curve, parameter, test_pnt, normal, true, Vec3::ZERO, op) {
                        Ok(d) => d,
                        Err(e)
                            if e.is_unported_or_cancelled()
                                || k.context
                                    .proof_work()
                                    .is_some_and(crate::geom::context::ProofWork::is_disabled) =>
                        {
                            return Err(e)
                        }
                        Err(_) => continue,
                    };
                let mut at_end: Solution<O> = Solution::new();
                at_end.solution_type = SolutionType::SingleValue;
                at_end.nodes[0] = branch[0];
                at_end.nodes[1] = branch[1];
                at_end.num_variables = 1;
                at_end.start.solution_value = value;
                at_end.start.parameters[0] = parameter;
                at_end.num_objects = 1;
                at_end.objects[0] = curve_obj;
                self.add_solution(&at_end, true)?;
            }
        }

        // arrive here when bezier segment is not zeroLength
        // get closest point on endPoint lineSegment to testPoint
        let (ang_deg_from_perp, t) =
            segment_point_angle_deg_to_perp(start_pt[0], end_pt[0], test_pnt);

        // when doing the line test
        if do_line_test
            && ang_deg_from_perp * 0.99 - EFF_ZERO > max_turn
            && !test_pnt.closer_than(tol_3d, start_pt[0])
            && !test_pnt.closer_than(tol_3d, end_pt[0])
        {
            return Ok(needs_more_subdivision); // no Normal point possible on this segment
        }

        // for all cases but SM_SO_AT_DISTANCE
        if op == SolverOperation::AtDistance {
            // add end and mid Point locations as guesses
            guesses.push(bez_ivl.evaluate(0.5));
            guesses.push(bez_ivl.evaluate(0.0));
            guesses.push(bez_ivl.evaluate(1.0));
        } else {
            // add closest linePoint to guess array and unique end and mid point positions
            guesses.push(bez_ivl.evaluate(t));
            if !is_zero_to_tol(t - 0.5, EFF_ZERO_SQRT) {
                guesses.push(bez_ivl.evaluate(0.5));
            }
            if !is_zero_to_tol(t - 0.0, EFF_ZERO_SQRT) {
                guesses.push(bez_ivl.evaluate(0.0));
            }
            if !is_zero_to_tol(t - 1.0, EFF_ZERO_SQRT) {
                guesses.push(bez_ivl.evaluate(1.0));
            }
        }

        // use minimization to find point/curve intersection points
        let local_op = if op == SolverOperation::Intersect {
            SolverOperation::Minimize
        } else {
            op
        };

        // init solution search locals
        if let Some(work) = k.context.proof_work() {
            if guesses.len() > 4 {
                work.disable();
                return Err(work.stopped(OP_LOCAL));
            }
        }
        // Six fixed solution slots, one scratch solution and bounded guess work.
        charge_query_work(k, Some(7 * 512 + 24 + 32), OP_LOCAL)?;
        let mut solution: Solution<O> = Solution::new();
        let mut coin_solutions: Vec<Solution<O>> = Vec::with_capacity(6);
        let mut found_solution: bool;
        let mut last_found_solution = false;
        let mut solution_value = BIG_DOUBLE;
        let mut last_deviation = 0.0;
        let mut last_parameter = 0.0;

        // when intersecting - only try the 1st guess
        let num_guesses = if op == SolverOperation::Intersect {
            1
        } else {
            guesses.len()
        };

        let by_value_main = matches!(
            op,
            SolverOperation::Minimize
                | SolverOperation::Maximize
                | SolverOperation::Rayfire
                | SolverOperation::SignedDirectedMinimize
                | SolverOperation::Signed3dDirectedMinimize
                | SolverOperation::DirectedMinimize
                | SolverOperation::DirectedMaximize
                | SolverOperation::ProjectedMinimize
                | SolverOperation::ProjectedMaximize
                | SolverOperation::ProjectedTangentThroughPoint
        ) || (op == SolverOperation::Normalize
            && requested == SolutionRequested::Single);

        let opt_slice: Option<&[Vec3]> = if opt_vectors.is_empty() {
            None
        } else {
            Some(&opt_vectors)
        };

        // for every guess point
        for i in 0..num_guesses {
            // Fixed leaf iteration/solution-copy work; native evaluations and
            // sorted Single insertion are debited at their actual own calls.
            charge_query_work(k, Some(2 * 512), OP_LOCAL)?;
            let guess = guesses.get(i).copied().unwrap_or(0.0);

            // for projected, directed, and signed pivot cases
            if matches!(
                op,
                SolverOperation::SignedDirectedMinimize
                    | SolverOperation::DirectedMinimize
                    | SolverOperation::DirectedMaximize
                    | SolverOperation::ProjectedMinimize
                    | SolverOperation::ProjectedMaximize
                    | SolverOperation::SignedPivotMinimize
                    | SolverOperation::ProjectedTangentThroughPoint
            ) {
                // locals for LocalPropertyAnalysis call
                let mut curve_prop = CurvePropertyType::PerpendicularToVector;
                let mut vectors = [Vec3::UNDEF; 2];
                let mut direction = Vec3::ZERO;
                let mut property_value = 0.0;

                match op {
                    SolverOperation::DirectedMinimize
                    | SolverOperation::DirectedMaximize
                    | SolverOperation::SignedDirectedMinimize => {
                        curve_prop = CurvePropertyType::PlaneIntersection;
                        vectors[0] = self.opt(1)?.cross(self.opt(0)?);
                        vectors[0] = vectors[0].unitize()?;
                        direction = self.opt(1)?;
                        property_value = -vectors[0].dot(test_pnt);
                    }
                    SolverOperation::SignedPivotMinimize => {
                        curve_prop = CurvePropertyType::CylinderIntersection;
                        vectors[0] = self.opt(1)?; // Pivot
                        vectors[1] = self.opt(0)?; // Normal of projection plane
                        direction = self.opt(2)?; // 'Side' of Pivot pt
                        let v = vectors[1].cross(test_pnt - vectors[0]).cross(vectors[1]);
                        property_value = v.length(); // Radius of an infinite cylinder
                    }
                    SolverOperation::ProjectedMinimize | SolverOperation::ProjectedMaximize => {
                        curve_prop = if op == SolverOperation::ProjectedMaximize {
                            CurvePropertyType::ProjectedPointMaximize
                        } else {
                            CurvePropertyType::ProjectedPointMinimize
                        };
                        vectors[0] = test_pnt;
                        vectors[1] = self.opt(0)?;
                    }
                    SolverOperation::ProjectedTangentThroughPoint => {
                        curve_prop = CurvePropertyType::ProjectedTangentThroughPoint;
                        vectors[0] = test_pnt;
                        vectors[1] = self.opt(0)?;
                    }
                    _ => {}
                }

                // execute NewtonRaphson serarch to find curve param value
                // that sets requested CurveProperty to zero
                match local_property_analysis(
                    k,
                    curve,
                    &bez_ivl,
                    curve_prop,
                    guess,
                    Some(property_value),
                    &vectors,
                    &mut solution,
                ) {
                    Ok(f) => found_solution = f,
                    Err(e)
                        if e.is_unported_or_cancelled()
                            || k.context
                                .proof_work()
                                .is_some_and(crate::geom::context::ProofWork::is_disabled) =>
                    {
                        return Err(e)
                    }
                    Err(_) => continue, // If error try another guess
                }

                // when no solution are found
                // see if endPoints should be solutions for projected_min/max cases
                if !found_solution
                    && (op == SolverOperation::ProjectedMinimize
                        || op == SolverOperation::ProjectedMaximize)
                {
                    if i + 2 == num_guesses && (conts[0] as i32) < (ContinuityType::G1 as i32) {
                        // save the start point
                        solution.start.parameters[0] = bez_ivl.evaluate(0.0);
                    } else if i + 1 == num_guesses
                        && (conts[1] as i32) < (ContinuityType::G1 as i32)
                    {
                        // save the end point
                        solution.start.parameters[0] = bez_ivl.evaluate(1.0);
                    } else {
                        continue;
                    }
                }

                if op == SolverOperation::SignedPivotMinimize {
                    // set SolutionValue = CCW angle from sTestPnt to sSolPt
                    let sol_pt = curve.evaluate_point(k, solution.start.parameters[0])?;
                    solution.start.solution_value =
                        proj_signed_angle(test_pnt, sol_pt, vectors[0], vectors[1], direction)?;
                } else if op == SolverOperation::ProjectedTangentThroughPoint {
                    // Ok: The return function value is not the distance between the points.
                } else {
                    // set SolutionValue = appropriate signed testPoint/CurvePoint distance
                    solution.start.solution_value = match proj_dist(
                        k,
                        curve,
                        solution.start.parameters[0],
                        test_pnt,
                        self.opt(0)?,
                        true,
                        direction,
                        op,
                    ) {
                        Ok(d) => d,
                        Err(e)
                            if e.is_unported_or_cancelled()
                                || k.context
                                    .proof_work()
                                    .is_some_and(crate::geom::context::ProofWork::is_disabled) =>
                        {
                            return Err(e)
                        }
                        Err(e) => status_value(&e),
                    };
                }
            } else {
                // else try SmCurve::LocalPointSolve for current guess
                let opts = PointSolveOptions {
                    distance_tolerance: Some(tol_3d),
                    target_distance: Some(self.base.at_distance_sq),
                    vectors: opt_slice,
                };
                // (not upstream, #17735) an intersection's minimisation is held to the gap
                let intersecting = op == SolverOperation::Intersect;
                match curve.local_point_solve_held::<O>(
                    k,
                    &bez_ivl,
                    local_op,
                    test_pnt,
                    &opts,
                    guess,
                    intersecting,
                ) {
                    Ok((f, s)) => {
                        found_solution = f;
                        merge_point_solution(&mut solution, f, &s, local_op);
                    }
                    Err(e)
                        if e.is_unported_or_cancelled()
                            || k.context
                                .proof_work()
                                .is_some_and(crate::geom::context::ProofWork::is_disabled) =>
                    {
                        return Err(e)
                    }
                    Err(_) => continue, // If have an error move on to next guess
                }
            }

            // quit on 1st guesses that fail (except for SM_SO_NORMALIZE)
            if i == 0 && !found_solution {
                if op == SolverOperation::Normalize {
                    continue;
                }
                return Ok(needs_more_subdivision);
            }

            // skip same answers from different guesses
            if last_found_solution
                && found_solution
                && is_zero(last_deviation - solution.start.solution_value)
                && is_zero(last_parameter - solution.start.parameters[0])
            {
                continue;
            }

            // remember last unique solution
            if found_solution {
                last_found_solution = true;
                last_deviation = solution.start.solution_value;
                last_parameter = solution.start.parameters[0];
            }

            // set outputs
            if i == 0 {
                solution_value = solution.start.solution_value;
            }

            // quit for out-of-tolerance intersection solutions
            if op == SolverOperation::Intersect && solution.start.solution_value > tol_3d {
                return Ok(needs_more_subdivision);
            }

            // move on to next guess points for nonZero RayFires
            if op == SolverOperation::Rayfire {
                let scaled_zero = EFF_ZERO * (1.0 + test_pnt.max_dimension());
                if solution.start.solution_value < -scaled_zero {
                    continue;
                }
            }

            // now Cull Boundary Pt Solutions when real solution will be in next segment
            let mut bndry: Option<(Point3, Vec3)> = None;
            if is_zero(solution.start.parameters[0] - bez_ivl.min())
                && (conts[0] as i32) >= (ContinuityType::G1 as i32)
            {
                bndry = Some((start_pt[0], start_pt[1])); // been negated: points outside
            }
            if is_zero(solution.start.parameters[0] - bez_ivl.max())
                && (conts[1] as i32) >= (ContinuityType::G1 as i32)
            {
                bndry = Some((end_pt[0], end_pt[1])); // points outside interval
            }

            // when solution is a tolerant boundary solution to a non SM_SO_NORMALIZE problem
            if let Some((bndry_pt, bndry_vec)) = bndry {
                if local_op != SolverOperation::Normalize
                    && !is_zero_to_tol(solution.start.solution_value, EFF_ZERO * 100.0)
                {
                    // skip tolerant answers for problems that should solve exactly
                    if local_op == SolverOperation::AtDistance {
                        continue;
                    }

                    // Solution/BoundaryPt vector
                    let sol_vec = test_pnt - bndry_pt;
                    let mut ang_from_perp_rad = 0.0;
                    let mut outside_dir = false;

                    if matches!(
                        local_op,
                        SolverOperation::Minimize
                            | SolverOperation::Maximize
                            | SolverOperation::Intersect
                            | SolverOperation::Rayfire
                    ) {
                        // (status ignored upstream, 0 on failure; the fork passes it on,
                        // tangency-labs/smlib 8311f8e). A boundary without tangent (a
                        // degenerate end) has no outside direction: `outside_dir` below is
                        // false and the answer is kept whatever the angle, so the angle
                        // stays 0 rather than failing the drop.
                        if sol_vec.length_squared() > EFF_ZERO_SQ
                            && bndry_vec.length_squared() > EFF_ZERO_SQ
                        {
                            ang_from_perp_rad = bndry_vec.angle_between(sol_vec)?;
                        }
                        ang_from_perp_rad = (ang_from_perp_rad - PI / 2.0).abs();
                        let dot = bndry_vec.dot(sol_vec);
                        outside_dir = dot > 0.0; // TRUE = sSolVec points outside interval
                    } else if local_op == SolverOperation::Signed3dDirectedMinimize {
                        // (a zero gap has no direction; `outside_dir` stays false and the
                        // answer is kept, as upstream's ignored status leaves it)
                        let along = self.opt(0)?;
                        if sol_vec.length_squared() > EFF_ZERO_SQ
                            && along.length_squared() > EFF_ZERO_SQ
                        {
                            ang_from_perp_rad = along.angle_between(sol_vec)?;
                        }
                    } else if matches!(
                        local_op,
                        SolverOperation::ProjectedMinimize | SolverOperation::ProjectedMaximize
                    ) {
                        // (not upstream, #13677, WR-779) The projected searches accept a point as a
                        // root when their equation is below `EFF_ZERO_SQRT`, so every span
                        // that ends close to a root reported its own end as one more
                        // answer. At an end the curve passes through smoothly, the answer
                        // belongs to the span the projected distance improves into: the next
                        // span finds the root itself.
                        let normal = self.opt(0)?;
                        let offset = normal.cross(sol_vec).cross(normal);
                        let outward = normal.cross(bndry_vec).cross(normal);
                        let scale = offset.length() * outward.length();
                        if scale.is_finite() && scale > 0.0 {
                            // the cosine between the outward tangent and the direction to
                            // the point: positive when the distance falls past the end
                            let cosine = offset.dot(outward) / scale;
                            let improves_outside = if local_op == SolverOperation::ProjectedMaximize
                            {
                                cosine < -EFF_ZERO
                            } else {
                                cosine > EFF_ZERO
                            };
                            if improves_outside {
                                continue;
                            }
                        }
                    }

                    // skip solutions with tolerant angles that will get better in the
                    // next interval
                    if !is_zero_to_tol(ang_from_perp_rad, EFF_ZERO_RAD) && outside_dir {
                        continue;
                    }
                }
            }

            // (not upstream, #13677, WR-779) A search reports the point it stopped at, and a nearest
            // point search can stop at a farthest point (and the reverse). With a wide
            // tolerance, All then kept a minimum among the maxima. A point where the
            // distance bends the wrong way is no answer. The exception is an end of the
            // span where the curve stops or turns a corner, with the distance still
            // changing there: that is an extremum because the curve ends, whatever the
            // bend.
            if found_solution
                && matches!(
                    op,
                    SolverOperation::Minimize
                        | SolverOperation::Maximize
                        | SolverOperation::ProjectedMinimize
                        | SolverOperation::ProjectedMaximize
                )
            {
                let t = solution.start.parameters[0];
                let at_start = is_zero(t - bez_ivl.min());
                let at_end = is_zero(t - bez_ivl.max());
                let open = |side: usize| {
                    conts
                        .get(side)
                        .is_some_and(|c| (*c as i32) < (ContinuityType::G1 as i32))
                };
                let at_open_end = (at_start && open(0)) || (at_end && open(1));
                let projected = matches!(
                    op,
                    SolverOperation::ProjectedMinimize | SolverOperation::ProjectedMaximize
                );
                let normal = if projected { Some(self.opt(0)?) } else { None };
                let maximize = matches!(
                    op,
                    SolverOperation::Maximize | SolverOperation::ProjectedMaximize
                );
                // (at a knot: the derivatives of the span this leaf is part of)
                match distance_bend(k, curve, t, !at_end, test_pnt, normal) {
                    Ok(Some(bend)) => {
                        let wrong_way = bend.second.is_some_and(|second| {
                            if maximize {
                                second > EFF_ZERO_SQRT
                            } else {
                                second < -EFF_ZERO_SQRT
                            }
                        });
                        let stationary = bend.slope.abs() <= EFF_ZERO_RAD;
                        if wrong_way && (stationary || !at_open_end) {
                            continue;
                        }
                    }
                    Err(e)
                        if e.is_unported_or_cancelled()
                            || k.context
                                .proof_work()
                                .is_some_and(crate::geom::context::ProofWork::is_disabled) =>
                    {
                        return Err(e)
                    }
                    // nothing to measure, or a curve without second derivatives: no verdict
                    Ok(None) | Err(_) => {}
                }
            }

            // If we get an answer back which is the same as the guess point
            // then we might have an interval which matches not just a single point
            if is_zero(solution.start.parameters[0] - guess)
                && is_zero(solution.start.solution_value - solution_value)
            {
                coin_solutions.push(solution);
                continue;
            }

            if !found_solution {
                continue;
            }

            // save the solution
            solution.nodes[0] = branch[0];
            solution.nodes[1] = branch[1];
            solution.num_variables = 1;
            solution.num_objects = 1;
            solution.objects[0] = curve_obj;

            // add solution to sorted sSolution array
            self.add_solution(&solution, by_value_main)?;
        }

        charge_query_work(k, Some(2 * 512), OP_LOCAL)?;
        let by_value_coin = matches!(
            op,
            SolverOperation::Minimize
                | SolverOperation::Maximize
                | SolverOperation::SignedDirectedMinimize
                | SolverOperation::Signed3dDirectedMinimize
                | SolverOperation::DirectedMinimize
                | SolverOperation::DirectedMaximize
                | SolverOperation::ProjectedMinimize
                | SolverOperation::ProjectedMaximize
        ) || (op == SolverOperation::Normalize
            && requested == SolutionRequested::Single);

        // If there is less than 3 which are coincident then just put them on to the list.
        // If there are 3 then assume that it is a coincident segment.
        if coin_solutions.len() < 3 {
            for coin in &mut coin_solutions {
                coin.solution_type = SolutionType::SingleValue;
                coin.nodes[0] = branch[0];
                coin.nodes[1] = branch[1];
                coin.num_variables = 1;
                coin.num_objects = 1;
                coin.objects[0] = curve_obj;
            }
            for coin in &coin_solutions {
                self.add_solution(coin, by_value_coin)?;
            }
        } else {
            // Coincident segment found
            let mut num_done = 0;
            let mut done_first = false;
            let mut done_last = false;
            let mut ivl_solution: Solution<O> = Solution::new();
            ivl_solution.solution_type = SolutionType::RangeOfValues;

            for coin in &coin_solutions {
                if is_zero(coin.start.parameters[0] - bez_ivl.min()) {
                    num_done += 1;
                    done_first = true;
                    ivl_solution.start = coin.start;
                }
                if is_zero(coin.start.parameters[0] - bez_ivl.max()) {
                    num_done += 1;
                    done_last = true;
                    ivl_solution.end = coin.start;
                }
            }

            if num_done == 2 && done_first && done_last {
                ivl_solution.nodes[0] = branch[0];
                ivl_solution.nodes[1] = branch[1];
                ivl_solution.num_variables = 1;
                ivl_solution.solution_type = SolutionType::RangeOfValues;
                ivl_solution.num_objects = 1;
                ivl_solution.objects[0] = curve_obj;
                self.add_solution(&ivl_solution, by_value_coin)?;
            }
        }

        Ok(needs_more_subdivision)
    }
}

// ---- GlobalPointSolve -----------------------------------------------------------------

/// The optional inputs of [`Curve::global_point_solve`].
#[derive(Debug, Clone, Copy)]
pub struct GlobalPointSolveOptions<'a, O> {
    /// `cpdOptTargetDistance`: the target distance of
    /// [`SolverOperation::AtDistance`] (required there), or the distance limit of the
    /// minimising and maximising operations.
    pub target_distance: Option<f64>,
    /// `cpOptVectors`: the vectors of the ray, directed and projected operations.
    pub opt_vectors: Option<&'a [Vec3]>,
    /// The handle of this curve, named by its solutions. With this and
    /// [`GlobalPointSolveOptions::analytic_handle`] both `None` the solutions name no
    /// object, but are merged as upstream's (which name the curve).
    pub handle: Option<O>,
    /// The handle of the curve cache's analytic replacement (an `SmLine` the cache
    /// makes of a straight B-spline), named by its fast drop's solutions.
    pub analytic_handle: Option<O>,
    /// `SmTol::GetZoneTol3d(const SmObject*)` of the handles, which a
    /// [`SolverOperation::Rayfire`] solve reads (`GetObjectTolerance`); `None` when
    /// the caller cannot resolve them (that solve then returns
    /// [`SolidError::Unported`]).
    pub zone_tol_3d: Option<ObjectZoneTol<'a, O>>,
}

impl<O> Default for GlobalPointSolveOptions<'_, O> {
    fn default() -> Self {
        Self {
            target_distance: None,
            opt_vectors: None,
            handle: None,
            analytic_handle: None,
            zone_tol_3d: None,
        }
    }
}

/// `DropPointFast(interval, op, point, NULL, tol, target, requested, ..)` of `curve`
/// naming `handle` (base: `SM_ERR`; a line drops the point onto itself, an ellipse
/// handles circles).
fn drop_point_fast<O: Copy>(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    op: SolverOperation,
    point: Point3,
    tol: f64,
    target_distance: Option<f64>,
    requested: SolutionRequested,
    handle: Option<O>,
) -> Result<Vec<Solution<O>>> {
    match curve.kind() {
        CurveKind::Line(l) => {
            charge_query_work(k, Some(512 + 24), OP_GLOBAL)?;
            l.drop_point_fast(interval, op, point, tol, target_distance, handle)
        }
        CurveKind::BSpline(_) => {
            // Metered optional proofs must not scan knot storage before debiting
            // `ProofWork`; keep the existing `FastDropUnavailable` path for them.
            if k.context.proof_work().is_none() {
                if let Some(l) = curve.single_linear_span(interval) {
                    charge_query_work(k, Some(512 + 24), OP_GLOBAL)?;
                    return l.drop_point_fast(interval, op, point, tol, target_distance, handle);
                }
            }
            Err(SolidError::curve(
                "curve::curve::p1::drop_point_fast",
                CurveFailure::FastDropUnavailable {
                    reason: FastDropBlock::CurveKind,
                },
            ))
        }
        CurveKind::Ellipse(e) => e.drop_point_fast(
            k,
            interval,
            op,
            point,
            None,
            tol,
            target_distance,
            requested,
            handle,
        ),
        _ => Err(SolidError::curve(
            "curve::curve::p1::drop_point_fast",
            CurveFailure::FastDropUnavailable {
                reason: FastDropBlock::CurveKind,
            },
        )),
    }
}

fn reserve_fast_result_array(k: &Kernel, count: usize, fresh: bool) -> Result<()> {
    if let Some(work) = k.context.proof_work() {
        if count > 1 {
            work.disable();
            return Err(work.stopped(OP_GLOBAL));
        }
    }
    // Primary capacity4S plus one copiedS; fresh header is not paid twice.
    charge_query_work(k, Some(5 * 512 + if fresh { 64 } else { 0 }), OP_GLOBAL)
}

impl Curve {
    /// `GlobalPointSolve`: the points of the curve over `interval` solving `op` for
    /// `test_point` (closest / farthest, normal feet, intersections within
    /// `dist_tol`, points at a distance, rays, directed and projected extrema). For
    /// [`SolverOperation::Minimize`] and [`SolverOperation::Intersect`] the line drop
    /// is tried first, then the drop onto the cache's analytic replacement (polished
    /// by [`Curve::local_point_solve`]); otherwise the point is solved against every
    /// span of the curve's cache tree by the curve/point global solver.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` when the cache cannot be built or
    /// [`SolverOperation::AtDistance`] has no target distance; those of the polishing
    /// local solve; [`SolidError::Unported`] from unported callees. Failures of the tree solve itself are ignored, as upstream.
    pub fn global_point_solve<O: SolutionObject>(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        op: SolverOperation,
        test_point: Point3,
        dist_tol: f64,
        requested: SolutionRequested,
        opts: &GlobalPointSolveOptions<'_, O>,
    ) -> Result<SolutionArray<O>> {
        // no handles: upstream's solutions still name this curve (whose natural
        // interval IdenticalSolutions reads); the caller gets them without objects
        if opts.handle.is_none() && opts.analytic_handle.is_none() {
            let ivl = self.natural_interval();
            let inner = GlobalPointSolveOptions {
                target_distance: opts.target_distance,
                opt_vectors: opts.opt_vectors,
                handle: Some(OperandObject::Curve(0, ivl)),
                analytic_handle: Some(OperandObject::Curve(2, ivl)),
                zone_tol_3d: None,
            };
            return Ok(self
                .global_point_solve_cached(
                    k, interval, op, test_point, dist_tol, requested, &inner, &mut None,
                )?
                .without_objects());
        }
        self.global_point_solve_cached(
            k, interval, op, test_point, dist_tol, requested, opts, &mut None,
        )
    }

    /// [`Curve::global_point_solve`] for a caller that names no handles, keeping the
    /// curve's cache in `cache` across calls as [`Curve::global_point_solve_cached`]
    /// does. The cache names the stand-in handle of the unnamed solve (the curve with its
    /// natural interval), so the slot must belong to this curve, unchanged since the
    /// cache was built.
    ///
    /// # Errors
    ///
    /// As [`Curve::global_point_solve`].
    pub(crate) fn global_point_solve_unnamed_cached<O: SolutionObject>(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        op: SolverOperation,
        test_point: Point3,
        dist_tol: f64,
        requested: SolutionRequested,
        target_distance: Option<f64>,
        cache: &mut Option<CurveCache<OperandObject>>,
    ) -> Result<SolutionArray<O>> {
        let ivl = self.natural_interval();
        let inner = GlobalPointSolveOptions {
            target_distance,
            opt_vectors: None,
            handle: Some(OperandObject::Curve(0, ivl)),
            analytic_handle: Some(OperandObject::Curve(2, ivl)),
            zone_tol_3d: None,
        };
        Ok(self
            .global_point_solve_cached(
                k, interval, op, test_point, dist_tol, requested, &inner, cache,
            )?
            .without_objects())
    }

    /// Whether the curve is a tangent field, or a projected, offset, in-volume or
    /// on-surface curve whose defining curve is one (through any number of them).
    fn rests_on_tangent_field(&self) -> bool {
        // far above any nesting a caller builds; a deeper chain is not searched further
        const MAX_WRAPPERS: usize = 64;
        let mut curve = self;
        for _ in 0..MAX_WRAPPERS {
            curve = match curve.kind() {
                CurveKind::TangentField(_) => return true,
                CurveKind::Projected(c) => c.curve(),
                CurveKind::CrvInVolume(c) => c.curve(),
                CurveKind::CrvOnSurf(c) => c.uv_curve(),
                CurveKind::Offset(c) => match c.base_curve() {
                    Some(base) => base,
                    None => return false,
                },
                _ => return false,
            };
        }
        false
    }

    /// [`Curve::global_point_solve`] keeping the curve's cache in `cache` across calls,
    /// as upstream keeps it on the curve (`GetOrCreateObjectCache`): the cache is built
    /// where the solve first needs it (with the same errors) and reused by later calls
    /// given the same slot. The slot must belong to this curve, unchanged since the
    /// cache was built, and to the same `opts.handle` (the cache names it in its
    /// solutions); the build is deterministic, so a reused cache holds the same spans,
    /// tree and analytic replacement as a fresh one.
    ///
    /// # Errors
    ///
    /// As [`Curve::global_point_solve`].
    pub(crate) fn global_point_solve_cached<O: SolutionObject>(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        op: SolverOperation,
        test_point: Point3,
        dist_tol: f64,
        requested: SolutionRequested,
        opts: &GlobalPointSolveOptions<'_, O>,
        cache: &mut Option<CurveCache<O>>,
    ) -> Result<SolutionArray<O>> {
        if let Some(work) = k.context.proof_work() {
            if op != SolverOperation::Minimize
                || requested != SolutionRequested::Single
                || opts.opt_vectors.is_some_and(|v| !v.is_empty())
                || opts.target_distance.is_some()
            {
                work.disable();
                return Err(work.stopped(OP_GLOBAL));
            }
        }
        let target = opts.target_distance;

        // (not upstream, #13675) A tangent field switches to its stored end vectors in
        // strips at its two ends that its knots do not name, and it has no derivative
        // past the first. The projected search below looks for stationary points between
        // knots, so on such a curve it finds none and reported an empty success where a
        // nearest (farthest) point exists. Nothing here builds the solution set of that
        // definition, so the query is refused instead.
        if (op == SolverOperation::ProjectedMinimize || op == SolverOperation::ProjectedMaximize)
            && self.rests_on_tangent_field()
        {
            return Err(SolidError::Unsupported {
                operation: OP_GLOBAL,
                reason: "a projected minimum or maximum on a tangent field curve",
            });
        }

        // Try quick solves when MINIMIZING and INTERSECTING (without using curve cache)
        if op == SolverOperation::Minimize || op == SolverOperation::Intersect {
            let fast = drop_point_fast(
                k,
                self,
                interval,
                op,
                test_point,
                dist_tol,
                target,
                requested,
                opts.handle,
            );
            charge_query_work(k, Some(0), OP_GLOBAL)?;
            if let Some(sols) = ignored(fast)? {
                reserve_fast_result_array(k, sols.len(), true)?;
                let mut out = SolutionArray::new();
                for s in &sols {
                    out.add(s);
                }
                return Ok(out);
            }
        }

        // get target curve's cache
        charge_query_work(k, Some(64), OP_GLOBAL)?;
        let mut solutions: SolutionArray<O> = SolutionArray::new();
        let cache = match cache {
            Some(c) => c,
            slot @ None => {
                let built = make_curve_cache::<O>(k, self, opts.handle);
                charge_query_work(k, Some(0), OP_GLOBAL)?;
                slot.insert(match built {
                    Ok(c) => c,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(e) => {
                        return Err(Failure::new(OP_GLOBAL, CurveFailure::CacheNotBuilt)
                            .caused_by(e)
                            .into_error())
                    }
                })
            }
        };

        // Analytical Curve Optimization
        if op == SolverOperation::Minimize || op == SolverOperation::Intersect {
            let analytic = cache.analytic_curve(k);
            charge_query_work(k, Some(0), OP_GLOBAL)?;
            if let Some(analytic) = analytic? {
                // (the cache's analytic curve is this curve when it is analytic)
                let analytic_handle = if self.is_analytic() {
                    opts.handle
                } else {
                    opts.analytic_handle
                };
                let fast = drop_point_fast(
                    k,
                    analytic,
                    interval,
                    op,
                    test_point,
                    dist_tol,
                    target,
                    requested,
                    analytic_handle,
                );
                charge_query_work(k, Some(0), OP_GLOBAL)?;
                if let Some(sols) = ignored(fast)? {
                    reserve_fast_result_array(k, sols.len(), false)?;
                    for s in &sols {
                        solutions.add(s);
                    }

                    // when there are solutions that need tightening
                    if let Some(first) = solutions.get(0).copied() {
                        let anal_value = first.start.parameters[0];
                        let anal_solution_value = first.start.solution_value;

                        // when solution could be tighter
                        if anal_solution_value > EFF_ZERO {
                            let (found, sol) = self.local_point_solve::<O>(
                                k,
                                interval,
                                op,
                                test_point,
                                &PointSolveOptions::default(),
                                anal_value,
                            )?;

                            // when LocalPointSolve converged to a better answer
                            if found && sol.start.solution_value < anal_solution_value {
                                if let Some(slot) = solutions.get_mut(0) {
                                    *slot = sol;
                                }
                            }
                        }
                    }

                    // all done
                    return Ok(solutions);
                }
            }
        }

        // Execute a Point/CurveLeafNode solution for every LeafNode in the target
        // curve's cache.
        let point_tree: Tree<O> =
            Tree::from_point_with_work(test_point, 0.0, false, k.context.proof_work())?;
        let curve_tree = cache.tree().ok_or_else(|| {
            Failure::new(
                OP_GLOBAL,
                CurveFailure::Defect {
                    why: BUILT_CACHE_HAS_TREE,
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
        })?;

        // Construct and init global solver
        // Four fixed record envelopes cover original constructor state/moves.
        // Point-tree1448, owner setter32 and global setup280 pay their own hooks.
        charge_query_work(k, Some(4 * 512), OP_GLOBAL)?;
        let mut gs = CpGlobalSolver::new(k, &point_tree, curve_tree, *interval).with_curve(self);
        gs.base.set_proof_work(k.context.proof_work())?;
        gs.base.fixes = k.fixes;
        gs.zone_tol_3d = opts.zone_tol_3d;

        // set atDistance value - when appropriate
        if op == SolverOperation::AtDistance {
            let d = target
                .ok_or_else(|| SolidError::curve(OP_GLOBAL, CurveFailure::TargetDistanceMissing))?;
            gs.base.set_at_distance(d);
        }

        // Set dBestAnswerSoFarSq for various cases
        let best_answer_so_far_sq = match op {
            SolverOperation::Rayfire
            | SolverOperation::Minimize
            | SolverOperation::DirectedMinimize
            | SolverOperation::ProjectedMinimize
            | SolverOperation::SignedDirectedMinimize
            | SolverOperation::Signed3dDirectedMinimize => match target {
                Some(d) => {
                    if d >= 0.0 {
                        d * d
                    } else {
                        -d * d
                    }
                }
                None => BIG_DOUBLE,
            },
            SolverOperation::Maximize
            | SolverOperation::DirectedMaximize
            | SolverOperation::ProjectedMaximize => match target {
                Some(d) => d * d,
                None => 0.0,
            },
            _ => BIG_DOUBLE,
        };

        // execute the spatial decomposition tree leafNode/Point solutions (status
        // ignored upstream; passed on as the fork, tangency-labs/smlib 8311f8e)
        let request = SolveRequest {
            operation: op,
            solution_requested: requested,
            tolerance_3d: dist_tol,
            best_answer_so_far_sq,
            opt_vectors: opts.opt_vectors.unwrap_or(&[]),
        };
        gs.solve_it(&request, &mut solutions)?;

        Ok(solutions)
    }
}

/// Whether an end of the interval is where the projected distance from `test_point` to the
/// curve is smallest (`ProjectedMinimize`) or largest (`ProjectedMaximize`) near that end:
/// `end` is the curve point there, `outward` its tangent pointing out of the interval and
/// `normal` the projection direction. The distance must change at the end, by more than
/// the angular zero: an end where it is stationary, or where the point projects onto the
/// end, or with no tangent in the projection plane, is `false` (#13658).
fn end_is_projected_extremum(
    end: Point3,
    outward: Vec3,
    test_point: Point3,
    normal: Vec3,
    op: SolverOperation,
) -> bool {
    let offset = normal.cross(end - test_point).cross(normal);
    let outward = normal.cross(outward).cross(normal);
    let scale = offset.length() * outward.length();
    if !scale.is_finite() || offset.length() < EFF_ZERO || outward.length() < EFF_ZERO {
        return false;
    }
    // the cosine between the offset and the outward tangent: negative when the distance
    // grows into the interval, positive when it shrinks
    let cosine = offset.dot(outward) / scale;
    if op == SolverOperation::ProjectedMaximize {
        cosine > EFF_ZERO_RAD
    } else {
        cosine < -EFF_ZERO_RAD
    }
}

/// How the distance from a point to a curve changes at a parameter ([`distance_bend`]).
struct DistanceBend {
    /// The cosine between the tangent and the offset from the point: zero where the
    /// distance is stationary.
    slope: f64,
    /// The second derivative of half the squared distance, over its largest possible
    /// size: positive where the distance bends up (a minimum when stationary), negative
    /// where it bends down, between -1 and 1. `None` where the tangent is too short
    /// beside the other term to say.
    second: Option<f64>,
}

/// The slope and bend at `t` of the distance from `test_point` to `curve`, seen along
/// `normal` when given. Half the squared distance `g` has `g' = D.T` and
/// `g'' = T.T + D.A` for the offset `D` from the point, the tangent `T` and the second
/// derivative `A`. `starts_here` picks, at a knot, the span that starts there. `None`
/// where there is nothing to measure: the point is on the curve within
/// `EFF_ZERO_SQRT` (the direction of the offset is then rounding), or the curve has no
/// tangent there (in the projection).
fn distance_bend(
    k: &Kernel,
    curve: &Curve,
    t: f64,
    starts_here: bool,
    test_point: Point3,
    normal: Option<Vec3>,
) -> Result<Option<DistanceBend>> {
    let derivatives = curve.evaluate(k, t, 2, starts_here, false)?;
    let [point, tangent, second, ..] = derivatives.as_slice() else {
        return Ok(None);
    };
    let seen = |v: Vec3| match normal {
        Some(n) => n.cross(v).cross(n),
        None => v,
    };
    let (offset, tangent, second) = (seen(*point - test_point), seen(*tangent), seen(*second));
    let lengths = offset.length() * tangent.length();
    if !lengths.is_finite() || offset.length() <= EFF_ZERO_SQRT || tangent.length() <= 0.0 {
        return Ok(None);
    }
    let speed = tangent.length_squared();
    let pull = offset.length() * second.length();
    // a tangent this short beside the curvature term is a cusp: the sign of `g''` there
    // is the sign of rounding
    let bend = (pull.is_finite() && speed > EFF_ZERO_SQRT * pull)
        .then(|| (speed + offset.dot(second)) / (speed + pull));
    Ok(Some(DistanceBend {
        slope: offset.dot(tangent) / lengths,
        second: bend,
    }))
}

// ---- TessellateByBisection / Tessellate ---------------------------------------------

impl Curve {
    /// `TessellateByBisection`: sample points of the curve over `interval` whose
    /// segments pass the chord height ratio, tangent angle (degrees) and maximum 3D
    /// distance tests ([`test_step`]; a zero tolerance is ignored). A degenerate curve
    /// gives its start point (zero tangent); a line, when no maximum distance is
    /// asked for, its two ends (with the start tangent). Otherwise steps grow by
    /// doubling and shrink by halving from the whole interval, each accepted or
    /// growing step being re-tested at three points per knot span it covers.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and of the degeneracy and line tests.
    pub fn tessellate_by_bisection(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        chord_height_tol: f64,
        angle_tol_deg: f64,
        max_3d_distance: f64,
    ) -> Result<Tessellation> {
        let mut out = Tessellation::default();

        // locals
        let max_3d_distance_squared = max_3d_distance * max_3d_distance;

        // SmCurve locals - knots (status ignored)
        let (knots, _) = knots_ignoring_status(self.knots_with_status(k, None))?;

        // get this SmCurve's start position and derivative
        let mut cur_pv: [Vec3; 2] = eval_n(k, self, interval.min(), 1, true, true)?; // nonZeroTangent values

        // when SmCurve's start derivative is zero
        if cur_pv[1].length_squared() < EFF_ZERO_SQ {
            // get SmCurve's pos and der values near beginning
            let tmp: [Vec3; 2] = eval_n(k, self, interval.evaluate(0.001), 1, true, true)?;

            // if der near end is zero - make one up to continue processing
            if tmp[1].length_squared() < EFF_ZERO_SQ {
                cur_pv[1] = Vec3::new(1.0, 1.0, 1.0); // Recover by adding arbitrary vector here
            } else {
                cur_pv[1] = tmp[1];
            }
        }

        // check for degenerate or linear curves
        if self.is_degenerate(k, EFF_ZERO, None)? {
            // degenerate curve is a point - load one tessellation point and exit
            out.parameters.push(interval.min());
            out.points.push(cur_pv[0]);
            out.tangents.push(Vec3::ZERO);
            return Ok(out);
        }

        // If linear, and we're not concerned with segment length, return the whole line.
        let tol = if chord_height_tol > EFF_ZERO {
            chord_height_tol / 100.0
        } else {
            EFF_ZERO * 100.0
        };
        if max_3d_distance < EFF_ZERO && self.is_line(k, 5, tol)?.is_some() {
            // load two tessellation points and exit
            out.parameters.push(interval.min());
            out.parameters.push(interval.max());
            out.points.push(cur_pv[0]);
            cur_pv[0] = self.evaluate_point(k, interval.max())?;
            out.points.push(cur_pv[0]);
            out.tangents.push(cur_pv[1]);
            out.tangents.push(cur_pv[1]);
            return Ok(out);
        }

        // Get step size estimates
        let min_step_size = interval.length() / 100000.0;

        // load start param and value into output arrays
        output(
            cur_pv,
            interval.min(),
            Some(&mut out.parameters),
            Some(&mut out.points),
            Some(&mut out.tangents),
        );

        // begin at the curve start with step size set to interval size
        let mut cur_t = interval.min();
        let mut param_step_size = interval.length();
        let scaled_zero = EFF_ZERO * (1.0 + interval.max_dimension());

        // locals
        let mut done = false;
        let mut last_step_size = 0.0;
        let mut num_segments: u64 = 0;

        // search for next tessellation point
        while !done {
            num_segments += 1;

            let mut next_pv: [Vec3; 2];
            let mut step_direction: i64 = 0;
            let mut tests_made: u64 = 0;
            loop {
                // count the number of iterations to find the next tessellation point
                tests_made += 1;

                // limit the next step size to the interval's max value
                if cur_t + param_step_size > interval.max() {
                    param_step_size = interval.max() - cur_t;
                }

                // make sure that our last step is not too close to the end of the curve
                if cur_t + param_step_size < interval.max() - scaled_zero
                    && cur_t + 2.0 * param_step_size > interval.max() + scaled_zero
                {
                    param_step_size = interval.max() - cur_t;
                }

                next_pv = eval_n(k, self, cur_t + param_step_size, 1, true, true)?; // nonZeroTangent values
                if next_pv[1].length_squared() < EFF_ZERO_SQ {
                    let tmp: [Vec3; 2] =
                        eval_n(k, self, cur_t + param_step_size * 0.99, 1, true, true)?;
                    if tmp[1].length_squared() < EFF_ZERO_SQ {
                        next_pv[1] = cur_pv[1];
                    } else {
                        next_pv[1] = tmp[1];
                    }
                }

                if param_step_size > min_step_size - EFF_ZERO {
                    let mut result = test_step(
                        param_step_size,
                        cur_pv,
                        next_pv,
                        chord_height_tol,
                        angle_tol_deg,
                        max_3d_distance_squared,
                    );

                    // If we don't have a lot of segments force some additional testing.
                    if result == TessStepResult::Accept || result == TessStepResult::Increase {
                        // generate 3 sample points per knot interval
                        let params = find_test_params(cur_t, cur_t + param_step_size, &knots);
                        for &tmp_t in &params {
                            let next_pv2: [Vec3; 2] = eval_n(k, self, tmp_t, 1, true, true)?; // nonZeroTangent values
                            if next_pv2[1].length_squared() < EFF_ZERO_SQ {
                                continue;
                            }
                            let result2 = test_step(
                                tmp_t - cur_t,
                                cur_pv,
                                next_pv2,
                                chord_height_tol,
                                angle_tol_deg,
                                max_3d_distance_squared,
                            );
                            if result2 == TessStepResult::Cut {
                                result = result2;
                                break;
                            }
                        }
                    }

                    if tests_made > 100 {
                        break; // Just accept what we have so far
                    }

                    if result == TessStepResult::Increase
                        && num_segments == 1
                        && are_same(param_step_size, interval.length())
                    {
                        let test_tol = EFF_ZERO * (1.0 + cur_pv[0].max_dimension());
                        if next_pv[0].distance(cur_pv[0]) < test_tol {
                            result = TessStepResult::Cut;
                        }
                    }
                    if result == TessStepResult::Accept {
                        break;
                    }
                    if result == TessStepResult::Cut {
                        if step_direction == 1 {
                            param_step_size = last_step_size;
                            next_pv = eval_n(k, self, cur_t + param_step_size, 1, true, true)?;
                            break;
                        }
                        param_step_size /= 2.0;

                        step_direction = -1;
                        if param_step_size < min_step_size {
                            param_step_size = min_step_size;
                            next_pv = eval_n(k, self, cur_t + param_step_size, 1, true, true)?;
                            break;
                        }
                        continue;
                    } else if result == TessStepResult::Increase {
                        step_direction = 1;
                        last_step_size = param_step_size;

                        // If the current step goes effectively all the way to the end,
                        // accept it: evaluate there and break the while loop.
                        if cur_t + param_step_size > interval.max() - scaled_zero {
                            param_step_size = interval.max() - cur_t;
                            next_pv = eval_n(k, self, interval.max(), 1, true, true)?;
                            break;
                        }

                        param_step_size *= 2.0; // Double the step.

                        // If the doubled step goes past end, set it to the end
                        if cur_t + param_step_size > interval.max() + EFF_ZERO {
                            param_step_size = interval.max() - cur_t;
                        }

                        continue;
                    }
                } else if param_step_size < min_step_size
                    && param_step_size < interval.max() - cur_t
                {
                    param_step_size = min_step_size;
                    next_pv = eval_n(k, self, cur_t + param_step_size, 1, true, true)?;
                    break;
                }

                // If we made it to here no adjustment was required
                break;
            }

            // If made it to here then the point was accepted.
            cur_t += param_step_size;
            output(
                next_pv,
                cur_t,
                Some(&mut out.parameters),
                Some(&mut out.points),
                Some(&mut out.tangents),
            );
            cur_pv = next_pv;
            if are_same(cur_t, interval.max()) {
                done = true;
            }
            let est_step = param_step_size;
            let max_step = interval.max() - cur_t; // Max step possible
            param_step_size = max_step.min(est_step);
        }

        Ok(out)
    }

    /// `Tessellate` (virtual): the line's even parameter steps (its tolerances
    /// ignored), the B-spline override (the same body as the base), or the base body
    /// [`Curve::tessellate_base`].
    ///
    /// # Errors
    ///
    /// Those of [`Curve::tessellate_base`] and of the B-spline override.
    pub fn tessellate(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        chord_height_tol: f64,
        angle_tol_deg: f64,
        min_segments: u64,
    ) -> Result<Tessellation> {
        match self.kind() {
            CurveKind::Line(l) => l.tessellate(
                interval,
                min_segments,
                TessellationRequest {
                    parameters: true,
                    points: true,
                    tangents: true,
                },
            ),
            CurveKind::BSpline(c) => c.tessellate(
                k,
                interval,
                chord_height_tol,
                angle_tol_deg,
                min_segments as usize,
            ),
            CurveKind::Hyperbola(c) => c.base().tessellate(
                k,
                interval,
                chord_height_tol,
                angle_tol_deg,
                min_segments as usize,
            ),
            CurveKind::Ellipse(c) => c.base().tessellate(
                k,
                interval,
                chord_height_tol,
                angle_tol_deg,
                min_segments as usize,
            ),
            CurveKind::Parabola(c) => c.base().tessellate(
                k,
                interval,
                chord_height_tol,
                angle_tol_deg,
                min_segments as usize,
            ),
            CurveKind::Hermite(_)
            | CurveKind::Conic(_)
            | CurveKind::Projected(_)
            | CurveKind::Iso(_)
            | CurveKind::Offset(_)
            | CurveKind::CrvInVolume(_)
            | CurveKind::CrvOnSurf(_)
            | CurveKind::TangentField(_)
            | CurveKind::Composite(_) => {
                self.tessellate_base(k, interval, chord_height_tol, angle_tol_deg, min_segments)
            }
        }
    }

    /// `SmCurve::Tessellate` (the base-class body): [`Curve::tessellate_by_bisection`]
    /// with the maximum segment length `ApproximateLength(5) / min_segments` (none
    /// for at most one segment).
    ///
    /// # Errors
    ///
    /// Those of [`Curve::tessellate_by_bisection`] and the length.
    pub fn tessellate_base(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        chord_height_tol: f64,
        angle_tol_deg: f64,
        min_segments: u64,
    ) -> Result<Tessellation> {
        // init MaxLength control parameter
        let max_length = if min_segments > 1 {
            self.approximate_length(k, interval, 5, false)?.0 / (min_segments as f64 * 1.0)
        } else {
            0.0
        };

        // pass the call along
        self.tessellate_by_bisection(k, interval, chord_height_tol, angle_tol_deg, max_length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tangency-labs/solidcore#527 (WR-383): a forward range whose end sits 0.001 off
    /// the crossing; the local intersection moves the end by 0.001 of the range, which
    /// the end-relative shift check (|1 - frac|) accepts by default.
    #[test]
    fn issue_527_refine_cc_range_end() {
        use crate::geom::attribute::ObjectKey;
        use crate::geom::solution_array::{ObjectKind, Solution, SolutionType};
        use crate::topology::ObjectHandle;
        let line = |a: [f64; 3], b: [f64; 3]| {
            let p = |c: [f64; 3]| Vec3::new(c[0], c[1], c[2]);
            Curve::from(BSplineCurve::create_line_segment(3, p(a), p(b)).unwrap())
        };
        // crv1 along x; crv2 crosses it at x = 0.999, at t2 = 1 / 1.001
        let crv1 = line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        let crv2 = line([0.999, 1.0, 0.0], [0.999, -0.001, 0.0]);
        let h = |key| ObjectHandle {
            kind: ObjectKind::Curve,
            key: ObjectKey(key),
        };
        let run = |k: &Kernel| {
            let mut sol = Solution::<ObjectHandle>::new();
            sol.solution_type = SolutionType::RangeOfValues;
            sol.num_variables = 2;
            sol.num_objects = 2;
            sol.objects[0] = Some(h(1));
            sol.objects[1] = Some(h(2));
            sol.start.parameters[0] = 0.0;
            sol.start.parameters[1] = 0.0;
            sol.start.solution_value = 0.0;
            sol.end.parameters[0] = 1.0;
            sol.end.parameters[1] = 1.0;
            sol.end.solution_value = 0.001;
            let mut sols = SolutionArray::with_capacity(1);
            sols.try_set_size(1).unwrap();
            sols.set_at(0, &sol).unwrap();
            refine_cc_solutions(k, &mut sols, |o| match o.map(|o| o.key) {
                Some(ObjectKey(1)) => Some(&crv1),
                Some(ObjectKey(2)) => Some(&crv2),
                _ => None,
            })
            .unwrap();
            sols.get(0).unwrap().end
        };
        let k = Kernel::default();
        let end = run(&k);
        assert!((end.parameters[0] - 0.999).abs() < 1e-9, "{end:?}");
        assert!(end.solution_value < 1e-9, "{end:?}");
    }

    fn cubic() -> Curve {
        Curve::from(HermiteCurve::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.0, 3.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(3.0, -3.0, 0.0),
            3,
        ))
    }

    #[test]
    fn tessellation_covers_the_interval() {
        let k = &Kernel::default();
        let c = cubic();
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let t = c.tessellate_by_bisection(k, &ivl, 0.01, 5.0, 0.0).unwrap();
        assert!(t.parameters.len() > 2);
        assert_eq!(t.parameters.first().copied(), Some(0.0));
        assert!((t.parameters.last().copied().unwrap() - 1.0).abs() < 1e-12);
        assert!(t.parameters.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(t.points.len(), t.parameters.len());
    }

    #[test]
    fn approximation_is_within_tolerance() {
        let k = &Kernel::default();
        let c = cubic();
        let r = c
            .approximate_curve(
                &Kernel::default(),
                &[0.0, 1.0],
                1e-3,
                &ApproximateCurveOptions::default(),
            )
            .unwrap();
        assert!(r.achieved_tol.unwrap() <= 1e-3);
        let p = r.curve.evaluate_point(k, 0.5).unwrap();
        assert!(p.distance(c.evaluate_point(k, 0.5).unwrap()) < 1e-2);
    }

    #[test]
    fn approximation_bounds_outside_domain_refinement_without_rejecting_tolerance() {
        let k = Kernel::default();
        let c = Curve::from(BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X).unwrap());
        let opts = ApproximateCurveOptions {
            create_analytics: false,
            match_parameterization: true,
            just_copy_bsplines: false,
        };
        // A negative tolerance still follows native subdivision and force-pass
        // semantics over the fitted interval; it is not replaced or rejected.
        let natural = c
            .approximate_curve_base(&k, &[0.0, 1.0], -1e300, &opts)
            .unwrap();
        assert_eq!(natural.curve.natural_interval(), c.natural_interval());
        assert_eq!(
            natural.curve.evaluate_point(&k, 0.5).unwrap(),
            Vec3::X * 0.5
        );

        // The shortest tested span is relative to the fitted interval, so an
        // enormous interval stops at the same depth as `[0, 1]` (#21657): the fit
        // keeps the line, as over the natural interval.
        let enormous = c
            .approximate_curve_base(&k, &[0.0, 1e100], -1e300, &opts)
            .unwrap();
        assert_eq!(
            format!("{:?}", enormous.curve),
            format!("{:?}", natural.curve)
        );
    }

    #[test]
    fn approximation_fails_when_native_midpoint_overflows() {
        let c = Curve::from(BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X).unwrap());
        let opts = ApproximateCurveOptions {
            create_analytics: false,
            match_parameterization: true,
            just_copy_bsplines: false,
        };
        assert!(matches!(
            c.approximate_curve_base(&Kernel::default(), &[f64::MAX * 0.75, f64::MAX], 0.0, &opts,),
            Err(e) if crate::error::upstream_status(&e) == Some(1001)
        ));
    }

    #[test]
    fn global_point_solve_finds_closest_point() {
        let k = Kernel::default();
        let c = cubic();
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let sols = c
            .global_point_solve::<Obj>(
                &k,
                &ivl,
                SolverOperation::Maximize,
                Vec3::new(2.0, -5.0, 0.0),
                1e-6,
                SolutionRequested::Single,
                &GlobalPointSolveOptions::default(),
            )
            .unwrap();
        assert_eq!(sols.len(), 1);
    }

    /// The projected answers `(parameter, value)` of `op` for `point` seen along Z.
    fn projected_answers(
        curve: &Curve,
        interval: (f64, f64),
        op: SolverOperation,
        point: Vec3,
        tolerance: f64,
        requested: SolutionRequested,
    ) -> Vec<(f64, f64)> {
        let options = GlobalPointSolveOptions {
            opt_vectors: Some(&[Vec3::Z]),
            ..Default::default()
        };
        let interval = Extent1d::from_min_max(interval.0, interval.1);
        let answers = curve
            .global_point_solve::<Obj>(
                &Kernel::default(),
                &interval,
                op,
                point,
                tolerance,
                requested,
                &options,
            )
            .unwrap();
        answers
            .as_slice()
            .iter()
            .map(|s| (s.start.parameters[0], s.start.solution_value))
            .collect()
    }

    /// #13658: the nearest (farthest) point seen along a direction is an end of the
    /// interval when the distance still falls (rises) there. The line runs from x = -1
    /// to x = 1 over [0, 1]; the expected values are plain Pythagoras.
    #[test]
    fn projected_extremum_at_an_end_of_the_interval_is_a_solution() {
        use SolutionRequested::{All, Single};
        use SolverOperation::{ProjectedMaximize, ProjectedMinimize};
        let line = Curve::from(
            BSplineCurve::create_line_segment(3, Vec3::new(-1.0, 0.0, 0.0), Vec3::X).unwrap(),
        );
        let whole = (0.0, 1.0);
        let close = |got: &[(f64, f64)], want: &[(f64, f64)]| {
            got.len() == want.len()
                && got
                    .iter()
                    .zip(want)
                    .all(|(g, w)| (g.0 - w.0).abs() < 1e-9 && (g.1 - w.1).abs() < 1e-9)
        };
        // beyond either end, whatever the height along the direction: the near end
        for (point, want) in [
            (Vec3::new(2.0, 0.5, 0.0), (1.0, 1.25_f64.sqrt())),
            (Vec3::new(-3.0, 1.0, 5.0), (0.0, 5.0_f64.sqrt())),
        ] {
            for requested in [Single, All] {
                let got =
                    projected_answers(&line, whole, ProjectedMinimize, point, 1e-6, requested);
                assert!(close(&got, &[want]), "{point:?} {requested:?}: {got:?}");
            }
        }
        // the ends of a part of the line count the same way
        let got = projected_answers(
            &line,
            (0.25, 0.75),
            ProjectedMinimize,
            Vec3::new(2.0, 0.5, 0.0),
            1e-6,
            Single,
        );
        assert!(close(&got, &[(0.75, 2.5_f64.sqrt())]), "{got:?}");
        // a foot inside the line is the one minimum however wide the tolerance: the
        // ends are the farthest points, not near ones
        let above = Vec3::new(0.25, 0.5, 0.0);
        for (tolerance, requested) in [(1e-6, Single), (1e-6, All), (50.0, All)] {
            let got =
                projected_answers(&line, whole, ProjectedMinimize, above, tolerance, requested);
            assert!(
                close(&got, &[(0.625, 0.5)]),
                "{tolerance} {requested:?}: {got:?}"
            );
        }
        // the farthest point is the far end; with a wide tolerance both ends, and never
        // the foot
        let far = (0.0, 1.8125_f64.sqrt());
        let near = (1.0, 0.8125_f64.sqrt());
        let got = projected_answers(&line, whole, ProjectedMaximize, above, 1e-6, Single);
        assert!(close(&got, &[far]), "{got:?}");
        let mut got = projected_answers(&line, whole, ProjectedMaximize, above, 50.0, All);
        got.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(close(&got, &[far, near]), "{got:?}");
    }

    /// An interval that starts at a corner of the curve: the tangent that says whether the
    /// start is the nearest point is the one inside the interval. The polyline runs
    /// (-1, 0) to (0, 0) to (0, 1) with its corner at 0.5; the interval [0.5, 1] is the
    /// second leg, along +y.
    #[test]
    fn projected_extremum_at_an_interval_starting_at_a_corner_uses_the_inside_tangent() {
        use crate::nurbs::crv_basic::Curve as Net;
        use crate::nurbs::math::{CPoint, NOW};
        use SolutionRequested::{All, Single};
        let controls = vec![
            CPoint::new(-1.0, 0.0, 0.0, NOW),
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(0.0, 1.0, 0.0, NOW),
        ];
        let net = Net::new(controls, 1, vec![0.0, 0.0, 0.5, 1.0, 1.0]).unwrap();
        let corner = Curve::from(BSplineCurve::from_nurb(net, 3, false));
        let leg = (0.5, 1.0);
        let op = SolverOperation::ProjectedMinimize;
        // below the leg: the corner is the nearest point, although the first leg's
        // tangent there points towards the query point
        let below = Vec3::new(0.3, -1.0, 0.0);
        for requested in [Single, All] {
            let got = projected_answers(&corner, leg, op, below, 1e-6, requested);
            assert_eq!(got.len(), 1, "{requested:?}: {got:?}");
            assert!((got[0].0 - 0.5).abs() < 1e-12, "{got:?}");
            assert!((got[0].1 - 1.09_f64.sqrt()).abs() < 1e-12, "{got:?}");
        }
        // beside the leg: the foot (0, 0.5) is the one minimum; the corner is farther
        // and the distance falls from it into the interval
        let beside = Vec3::new(-0.5, 0.5, 0.0);
        for (tolerance, requested) in [(1e-6, Single), (50.0, All)] {
            let got = projected_answers(&corner, leg, op, beside, tolerance, requested);
            assert_eq!(got.len(), 1, "{tolerance} {requested:?}: {got:?}");
            assert!((got[0].0 - 0.75).abs() < 1e-9, "{got:?}");
            assert!((got[0].1 - 0.5).abs() < 1e-9, "{got:?}");
        }
        // the same for an interval that ends at the corner: the first leg, along +x.
        // Right of the corner the corner is nearest; above the leg its foot is.
        let first = (0.0, 0.5);
        let right = Vec3::new(1.0, 0.3, 0.0);
        let got = projected_answers(&corner, first, op, right, 1e-6, Single);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!((got[0].0 - 0.5).abs() < 1e-6, "{got:?}");
        assert!((got[0].1 - 1.09_f64.sqrt()).abs() < 1e-9, "{got:?}");
        let above = Vec3::new(-0.5, 0.5, 0.0);
        for (tolerance, requested) in [(1e-6, Single), (50.0, All)] {
            let got = projected_answers(&corner, first, op, above, tolerance, requested);
            assert_eq!(got.len(), 1, "{tolerance} {requested:?}: {got:?}");
            assert!((got[0].0 - 0.25).abs() < 1e-9, "{got:?}");
            assert!((got[0].1 - 0.5).abs() < 1e-9, "{got:?}");
        }
    }

    /// #13677's curve: a straight projected spline with a knot at 0.5, seen from the
    /// origin. The squared distance is 1 + ((t - 0.5) / 1536)^2 on [0.5, 2] and falls
    /// on [0, 0.5], so the two ends are the only maxima.
    #[test]
    fn projected_maximum_of_a_straight_spline_is_at_its_ends() {
        use crate::curve::projected_curve::{OwnsCurve, ProjectedCurve};
        use crate::nurbs::b_spline_curve::ProjectionType;
        use crate::nurbs::crv_basic::Curve as Net;
        use crate::nurbs::math::{CPoint, NOW};
        let a = 1.0 / 1024.0;
        let controls = vec![
            CPoint::new(-a, 1.0, 0.0, NOW),
            CPoint::new(0.0, 1.0, 0.0, NOW),
            CPoint::new(a, 1.0, 0.0, NOW),
        ];
        let net = Net::new(controls, 1, vec![0.0, 0.0, 0.5, 2.0, 2.0]).unwrap();
        let base = Curve::from(BSplineCurve::from_nurb(net, 3, false));
        let curve = Curve::from(
            ProjectedCurve::new(
                base,
                Some(Vec3::ZERO),
                Some(Vec3::Z),
                None,
                ProjectionType::Parallel,
                OwnsCurve::Yes,
            )
            .unwrap(),
        );
        let value = (1.0 + a * a).sqrt();
        // 1.0 is the tolerance of #13677: wide enough to hold every point of the curve
        for (tolerance, requested) in [
            (1e-9, SolutionRequested::Single),
            (1e-9, SolutionRequested::All),
            (1.0, SolutionRequested::All),
        ] {
            let mut got = projected_answers(
                &curve,
                (0.0, 2.0),
                SolverOperation::ProjectedMaximize,
                Vec3::ZERO,
                tolerance,
                requested,
            );
            got.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert!(!got.is_empty(), "{tolerance} {requested:?}");
            assert!(
                got.iter()
                    .all(|(t, v)| (*t == 0.0 || *t == 2.0) && (v - value).abs() < 1e-12),
                "{tolerance} {requested:?}: {got:?}"
            );
            if requested == SolutionRequested::All {
                assert_eq!(got.len(), 2, "{tolerance}: {got:?}");
            }
        }
    }

    /// #13675: a tangent field with the same vector stored at both ends evaluates to
    /// that vector in a strip at each end and to zero between them, and its knots name
    /// neither strip. Seen from 2Z along Y the field is 1 away in the strips and 2 away
    /// between them, so every interval has a nearest and a farthest point; the projected
    /// queries returned an empty success for all of them.
    #[test]
    fn projected_extremum_on_a_tangent_field_is_refused() {
        use crate::curve::projected_curve::{OwnsCurve, ProjectedCurve};
        use crate::curve::tangent_field::{TangentDirType, TangentFieldCurve};
        use crate::geom::extent2d::Extent2d;
        use crate::math::Vec2;
        use crate::nurbs::b_spline_curve::ProjectionType;
        use crate::surface::plane::Plane;
        use crate::surface::surface::p2::Surface;
        let k = Kernel::default();
        let field = || {
            let uv =
                Curve::from(BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X).unwrap());
            let domain = Extent2d::from_points(Vec2::new(-2.0, -2.0), Vec2::new(2.0, 2.0));
            let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y, Vec2::new(1.0, 1.0), &domain);
            let field = TangentFieldCurve::new(
                &k,
                uv,
                Surface::from(plane),
                TangentDirType::Interpolate,
                Vec3::Z,
                Vec3::Z,
                None,
            );
            Curve::from(field.unwrap())
        };
        let wrapped = Curve::from(
            ProjectedCurve::new(
                field(),
                Some(Vec3::ZERO),
                Some(Vec3::Y),
                None,
                ProjectionType::Parallel,
                OwnsCurve::Yes,
            )
            .unwrap(),
        );
        let field = field();
        let query = Vec3::new(0.0, 0.0, 2.0);
        let solve = |curve: &Curve, interval: (f64, f64), op, requested| {
            let options = GlobalPointSolveOptions {
                opt_vectors: Some(&[Vec3::Y]),
                ..Default::default()
            };
            let interval = Extent1d::from_min_max(interval.0, interval.1);
            curve.global_point_solve::<Obj>(&k, &interval, op, query, 1e-12, requested, &options)
        };
        for curve in [&field, &wrapped] {
            for interval in [(0.0, 1.0), (0.0, 1e-8), (0.2, 0.8)] {
                for op in [
                    SolverOperation::ProjectedMaximize,
                    SolverOperation::ProjectedMinimize,
                ] {
                    for requested in [SolutionRequested::All, SolutionRequested::Single] {
                        assert!(
                            matches!(
                                solve(curve, interval, op, requested),
                                Err(SolidError::Unsupported { .. })
                            ),
                            "{interval:?} {op:?} {requested:?}"
                        );
                    }
                }
            }
        }
        // the other operations on the field are not refused
        let nearest = solve(
            &field,
            (0.0, 1.0),
            SolverOperation::Minimize,
            SolutionRequested::Single,
        )
        .unwrap();
        assert_eq!(nearest.len(), 1);
    }

    /// #13677: with a tolerance wide enough to hold every point of that curve, All
    /// returns only the points where the distance is smallest (for nearest) or largest
    /// (for farthest), plain and projected, on the spline and on its projected wrapper.
    /// The one minimum is the knot at 0.5 (distance 1); the two maxima are the ends.
    #[test]
    fn all_with_a_wide_tolerance_keeps_only_minima_or_only_maxima() {
        use crate::curve::projected_curve::{OwnsCurve, ProjectedCurve};
        use crate::nurbs::b_spline_curve::ProjectionType;
        use crate::nurbs::crv_basic::Curve as Net;
        use crate::nurbs::math::{CPoint, NOW};
        use SolverOperation::{Maximize, Minimize, ProjectedMaximize, ProjectedMinimize};
        let a = 1.0 / 1024.0;
        let controls = vec![
            CPoint::new(-a, 1.0, 0.0, NOW),
            CPoint::new(0.0, 1.0, 0.0, NOW),
            CPoint::new(a, 1.0, 0.0, NOW),
        ];
        let net = Net::new(controls, 1, vec![0.0, 0.0, 0.5, 2.0, 2.0]).unwrap();
        let base = Curve::from(BSplineCurve::from_nurb(net, 3, false));
        let wrapped = Curve::from(
            ProjectedCurve::new(
                base.clone(),
                Some(Vec3::ZERO),
                Some(Vec3::Z),
                None,
                ProjectionType::Parallel,
                OwnsCurve::Yes,
            )
            .unwrap(),
        );
        let far = (1.0 + a * a).sqrt();
        for (name, curve) in [("spline", &base), ("wrapper", &wrapped)] {
            for op in [Minimize, ProjectedMinimize] {
                let got = projected_answers(
                    curve,
                    (0.0, 2.0),
                    op,
                    Vec3::ZERO,
                    1.0,
                    SolutionRequested::All,
                );
                assert_eq!(got, vec![(0.5, 1.0)], "{name} {op:?}");
            }
            for op in [Maximize, ProjectedMaximize] {
                let mut got = projected_answers(
                    curve,
                    (0.0, 2.0),
                    op,
                    Vec3::ZERO,
                    1.0,
                    SolutionRequested::All,
                );
                got.sort_by(|a, b| a.0.total_cmp(&b.0));
                assert_eq!(got.len(), 2, "{name} {op:?}: {got:?}");
                assert!(got[0].0 == 0.0 && got[1].0 == 2.0, "{name} {op:?}: {got:?}");
                assert!(
                    got.iter().all(|(_, v)| (v - far).abs() < 1e-12),
                    "{name} {op:?}: {got:?}"
                );
            }
        }
    }

    /// A corner that is the farthest point of a polyline stays an answer although the
    /// distance bends up along both legs: (-1, 0) to (0, 1) to (1, 0), seen from (0, -1).
    /// The corner at 0.5 is 2 away, the ends sqrt(2). Seen from (0, 3) the corner is the
    /// nearest point, 2 away, and the ends are the farthest.
    #[test]
    fn a_corner_stays_the_farthest_or_nearest_point_of_a_polyline() {
        use crate::nurbs::crv_basic::Curve as Net;
        use crate::nurbs::math::{CPoint, NOW};
        use SolutionRequested::{All, Single};
        use SolverOperation::{Maximize, Minimize, ProjectedMaximize, ProjectedMinimize};
        let controls = vec![
            CPoint::new(-1.0, 0.0, 0.0, NOW),
            CPoint::new(0.0, 1.0, 0.0, NOW),
            CPoint::new(1.0, 0.0, 0.0, NOW),
        ];
        let net = Net::new(controls, 1, vec![0.0, 0.0, 0.5, 1.0, 1.0]).unwrap();
        let roof = Curve::from(BSplineCurve::from_nurb(net, 3, false));
        let whole = (0.0, 1.0);
        for (tolerance, requested) in [(1e-6, Single), (1e-6, All), (0.1, All)] {
            for op in [Maximize, ProjectedMaximize] {
                let below = Vec3::new(0.0, -1.0, 0.0);
                let got = projected_answers(&roof, whole, op, below, tolerance, requested);
                assert_eq!(got.len(), 1, "{op:?} {tolerance} {requested:?}: {got:?}");
                assert!(
                    (got[0].0 - 0.5).abs() < 1e-9 && (got[0].1 - 2.0).abs() < 1e-9,
                    "{op:?} {tolerance} {requested:?}: {got:?}"
                );
            }
            for op in [Minimize, ProjectedMinimize] {
                let above = Vec3::new(0.0, 3.0, 0.0);
                let got = projected_answers(&roof, whole, op, above, tolerance, requested);
                assert_eq!(got.len(), 1, "{op:?} {tolerance} {requested:?}: {got:?}");
                assert!(
                    (got[0].0 - 0.5).abs() < 1e-9 && (got[0].1 - 2.0).abs() < 1e-9,
                    "{op:?} {tolerance} {requested:?}: {got:?}"
                );
            }
        }
    }

    #[test]
    fn point_solution_range_is_degenerate() {
        let k = &Kernel::default();
        let c = cubic();
        let mut s: Solution<Obj> = Solution::new();
        s.solution_type = SolutionType::SingleValue;
        assert_eq!(
            c.classify_intersecting_range_solution(k, &c, &s).unwrap(),
            (true, None)
        );
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Obj;
    impl SolutionObject for Obj {
        fn kind(&self) -> crate::geom::solution_array::ObjectKind {
            crate::geom::solution_array::ObjectKind::Other
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct CurveId(usize);
    impl SolutionObject for CurveId {
        fn kind(&self) -> crate::geom::solution_array::ObjectKind {
            crate::geom::solution_array::ObjectKind::Other
        }
    }

    fn range_solution(start: [f64; 2], end: [f64; 2]) -> Solution<CurveId> {
        let mut sol = Solution::new();
        sol.solution_type = SolutionType::RangeOfValues;
        sol.num_variables = 2;
        sol.num_objects = 2;
        sol.objects[0] = Some(CurveId(0));
        sol.objects[1] = Some(CurveId(1));
        sol.start.parameters[..2].copy_from_slice(&start);
        sol.end.parameters[..2].copy_from_slice(&end);
        sol
    }

    #[test]
    fn range_refinement_polishes_both_ends_in_each_parameter_direction() {
        let k = Kernel::default();
        // The line and quadratic bow meet exactly at x=0 and x=1.
        for reverse1 in [false, true] {
            for reverse2 in [false, true] {
                let line = Curve::from(HermiteCurve::new(
                    if reverse1 { Vec3::X } else { Vec3::ZERO },
                    if reverse1 { -Vec3::X } else { Vec3::X },
                    if reverse1 { Vec3::ZERO } else { Vec3::X },
                    if reverse1 { -Vec3::X } else { Vec3::X },
                    3,
                ));
                let bow = Curve::from(HermiteCurve::new(
                    if reverse2 { Vec3::X } else { Vec3::ZERO },
                    Vec3::new(if reverse2 { -1.0 } else { 1.0 }, 0.1, 0.0),
                    if reverse2 { Vec3::ZERO } else { Vec3::X },
                    Vec3::new(if reverse2 { -1.0 } else { 1.0 }, -0.1, 0.0),
                    3,
                ));
                let parameter = |x: f64, reverse| if reverse { 1.0 - x } else { x };
                let mut sol = range_solution(
                    [parameter(0.0001, reverse1), parameter(0.0001, reverse2)],
                    [parameter(0.9999, reverse1), parameter(0.9999, reverse2)],
                );
                for end in [&mut sol.start, &mut sol.end] {
                    end.solution_value = line
                        .evaluate_point(&k, end.parameters[0])
                        .unwrap()
                        .distance(bow.evaluate_point(&k, end.parameters[1]).unwrap());
                    assert!(end.solution_value > 1e-6);
                }
                let mut solutions = SolutionArray::new();
                solutions.add(&sol);
                let curves = [&line, &bow];
                refine_cc_solutions(&k, &mut solutions, |id| {
                    id.and_then(|CurveId(i)| curves.get(i).copied())
                })
                .unwrap();
                let refined = solutions.get(0).unwrap();
                for (end, x) in [(refined.start, 0.0), (refined.end, 1.0)] {
                    assert!(
                        end.solution_value < 1e-10,
                        "{reverse1:?}, {reverse2:?}: {end:?}"
                    );
                    assert!((end.parameters[0] - parameter(x, reverse1)).abs() < 1e-8);
                    assert!((end.parameters[1] - parameter(x, reverse2)).abs() < 1e-8);
                }
            }
        }
    }

    #[test]
    fn range_refinement_rejects_an_end_jump_to_the_start() {
        let k = Kernel::default();
        let line = Curve::from(HermiteCurve::new(Vec3::ZERO, Vec3::X, Vec3::X, Vec3::X, 3));
        let direction = Vec3::new(1.0, 0.1, 0.0);
        let crossing = Curve::from(HermiteCurve::new(
            Vec3::ZERO,
            direction,
            direction,
            direction,
            3,
        ));
        // The only intersection is at zero. The end solve converges there too,
        // but accepting it would collapse almost the entire candidate range.
        let mut sol = range_solution([0.0001; 2], [0.9; 2]);
        sol.start.solution_value = 0.00001;
        sol.end.solution_value = 0.09;
        let mut solutions = SolutionArray::new();
        solutions.add(&sol);
        let curves = [&line, &crossing];
        refine_cc_solutions(&k, &mut solutions, |id| {
            id.and_then(|CurveId(i)| curves.get(i).copied())
        })
        .unwrap();
        let refined = solutions.get(0).unwrap();
        assert!(refined.start.solution_value < 1e-10);
        assert_eq!(refined.end, sol.end);
    }

    #[test]
    fn span_accuracy_of_exact_hermite_passes() {
        let k = &Kernel::default();
        let c = cubic();
        let a = c.evaluate(k, 0.0, 1, true, false).unwrap();
        let b = c.evaluate(k, 1.0, 1, false, false).unwrap();
        let r = test_span_accuracy(k, &c, 1.0, 0.0, [a[0], a[1]], 1.0, [b[0], b[1]], 1e-9, true)
            .unwrap();
        assert!(r.passes);
        assert!(r.max_dist < 1e-12);
    }

    #[test]
    fn optional_fast_line_result_array_is_priced_before_returning() {
        use crate::curve::line::Line;
        use crate::geom::context::ProofWork;
        let original = Kernel::default();
        let curve = Curve::from(Line::from_points(Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), 3));
        let interval = curve.natural_interval();
        let point = Vec3::new(2.5, 2.0, 0.0);
        let expected = curve
            .drop_point(
                &original,
                &interval,
                point,
                None,
                1e-8,
                None,
                SolverOperation::Minimize,
            )
            .unwrap();
        assert!(expected.success);
        assert!((expected.parameter - 0.25).abs() < 1e-9);
        assert!((expected.distance - 2.0).abs() < 1e-9);
        let allowance = crate::prism::sheet::READ_WORK;
        let work = ProofWork::new(allowance);
        let query = original.optional_proof_view(&work).unwrap();
        // The simple line takes the existing immediate fast return, never a tree.
        // This headroom admits its one-result Vec but not the outer result array.
        assert!(work.charge(Some(u64::try_from(allowance - 6400).unwrap())));
        assert!(!work.is_disabled());
        assert!(matches!(
            curve.drop_point(
                &query,
                &interval,
                point,
                None,
                1e-8,
                None,
                SolverOperation::Minimize,
            ),
            Err(SolidError::OutOfFuel { .. })
        ));
        assert!(work.is_disabled());
        let ample = ProofWork::new(allowance);
        let query = original.optional_proof_view(&ample).unwrap();
        let actual = curve
            .drop_point(
                &query,
                &interval,
                point,
                None,
                1e-8,
                None,
                SolverOperation::Minimize,
            )
            .unwrap();
        assert_eq!(actual.success, expected.success);
        assert_eq!(actual.parameter.to_bits(), expected.parameter.to_bits());
        assert_eq!(actual.distance.to_bits(), expected.distance.to_bits());
        assert!(!ample.is_disabled());
        let after = curve
            .drop_point(
                &original,
                &interval,
                point,
                None,
                1e-8,
                None,
                SolverOperation::Minimize,
            )
            .unwrap();
        assert_eq!(after.parameter.to_bits(), expected.parameter.to_bits());
        assert_eq!(after.distance.to_bits(), expected.distance.to_bits());
    }
}
