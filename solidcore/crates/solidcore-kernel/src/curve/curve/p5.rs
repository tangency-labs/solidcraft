//! `SmCurve`, part 5: the chain clean-up and duplicate removal of curve lists, the
//! shape queries (`IsLine`, `IsLinear`, `IsArc`, `IsPeriodic`, `IsDomainBoundary`),
//! the arc length (`Length`), the 1D curve property solve (`LocalPropertyAnalysis`),
//! the curve cache (`CacheMakeOrValidate`), the extra intersection guesses near
//! tangencies, and the `Evaluate` members of the curve/curve Newton equations
//! (`SmCCIntersectENFO`, `SmFindCCNormalENFO`, `SmCCTangentIntENFO`).
//!
//! Upstream: `source/SMLib/src/SmCurve.cpp`, `source/SMLib/inc/SmCurve.h`.
//!
//! | Rust                                         | Upstream                                       |
//! |----------------------------------------------|------------------------------------------------|
//! | [`Curve`] (construction, [`Clone`])          | `SmCurve::SmCurve` (dimension, copy constructors) |
//! | [`crvs_cleanup`], [`CleanedCurves`]          | `SmCurve::CrvsCleanup` (static)                |
//! | [`remove_duplicate_curves`]                  | `SmCurve::RemoveDuplicateCurves` (static)      |
//! | [`Curve::evaluate_step_point`]               | `SmCurve::EvaluateSTEPPoint` (virtual)         |
//! | [`is_point_solution_across_closed_seam_boundary`] | `sm_IsPointSolutionAcrossClosedSeamBoundary` (static) |
//! | [`find_additional_cc_tangent_guess`]         | `sm_FindAdditionalCcTangentGuess` (static)     |
//! | [`make_curve_cache`], [`validate_curve_cache`] | `SmCurve::CacheMakeOrValidate`               |
//! | [`make_curve_cache_with_zone_tol`]          | `SmCurve::CacheMakeOrValidate` (edge curve) |
//! | [`find_additional_cp_guess`]                 | `sm_FindAdditionalCpGuess` (static)            |
//! | [`is_arc_base`], [`Curve::is_arc`]           | `SmCurve::IsArc` (virtual: base, circle, line, parabola, hyperbola) |
//! | [`is_line_base`], [`Curve::is_line`]         | `SmCurve::IsLine` (virtual: base, B-spline, line) |
//! | [`Curve::is_linear`], [`Linearity`]          | `SmCurve::IsLinear`                            |
//! | [`Curve::may_be_linear`]                   | `SmCurve::IsLinear`'s samples alone            |
//! | `Curve::is_linear_after_ends` (crate helper) | general `IsLinear` branch after virtual `GetEnds` |
//! | [`Curve::is_domain_boundary`]                | `SmCurve::IsDomainBoundary` (virtual: base, ellipse, line) |
//! | [`is_periodic`], [`Curve::is_periodic`]      | `SmCurve::IsPeriodic`                          |
//! | [`Curve::length`], [`Curve::length_base`]    | `SmCurve::Length` (virtual: base, line)        |
//! | `Curve::length_with_zone_tol` (crate helper) | `SmCurve::Length` (edge-owned curve)          |
//! | [`local_property_analysis`]                  | `SmCurve::LocalPropertyAnalysis`               |
//! | [`CcTangentIntEnfo`] (`EvalNFunctions`)      | `SmCCTangentIntENFO::Evaluate` (in `p3`)       |
//! | [`CcIntersectEnfo::evaluate_equations`]      | `SmCCIntersectENFO::Evaluate`                  |
//! | [`FindCcNormalEnfo::evaluate_equations`]     | `SmFindCCNormalENFO::Evaluate`                 |
//!
//! Deviations:
//! - **Co-ports.** `IsLine`, `IsLinear`, the new-cache branch of
//!   `CacheMakeOrValidate` ([`make_curve_cache`]) and `sm_FindAdditionalCcTangentGuess`
//!   were ported ahead of the unit by `curve.curve_cache`, `curve.curve_p3`,
//!   `curve.curve_p1` and `curve.curve_p7`. `IsLine` was written for the only kind
//!   that reaches the base class first, [`BSplineCurve`] ([`is_line_base`]), and
//!   again over [`Curve`] for the kinds without an override.
//! - **Constructors.** `SmCurve(lDim)` and the copy constructor have no body of
//!   their own: the dimension lives in the curve kinds, and [`Curve`]'s `Clone`
//!   copies the geometry and resets the owner (the `Notify` calls are the object
//!   layer's).
//! - **Caches.** Upstream keeps the cache on the curve and reuses it until the curve
//!   changes (`SmCacheMgr`, deleted on `SM_NO_PRE_EDIT`). [`make_curve_cache`] keeps a
//!   memo of its result in the curve value instead (`CurveMemo`): the build is a
//!   deterministic function of the curve's geometry and the kernel's tolerance state
//!   (`CurveMemoKey`), so a hit gives the cache a fresh build gives (the same spans and
//!   tree, in the caller's handle space). An edit of the geometry through `&mut Curve`
//!   starts an empty memo, clones share it, and [`Kernel::memoize_curve_caches`] turns
//!   it off. No result depends on the memo. A caller that solves on one unchanged
//!   curve repeatedly can also keep the result (`Curve::global_point_solve_cached`,
//!   used by `GlobalCoincidenceChecker`). [`validate_curve_cache`] is the rest of
//!   `CacheMakeOrValidate`: the `SM_OC_CURVE` type check and the reuse of an existing
//!   cache; the context check has no counterpart (a [`Curve`] always
//!   has the kernel's context).
//! - **Owner tolerance.** Upstream builds the cache on the curve object itself, so a
//!   curve that defines an edge's shape tessellates with half the edge's tolerance
//!   (`SmTol::GetApproxTol3d(&m_crCurve)`). The caches hold no `Brep`, so a caller
//!   holding the B-rep passes the edge's tolerance (`make_curve_cache_with_zone_tol`
//!   or `Curve::length_with_zone_tol`); it is part of the memo key where cached.
//! - **Curve lists.** `CrvsCleanup` and `RemoveDuplicateCurves` take owned lists;
//!   removed curves are dropped (`bDelCrv` is always true; `NULL` entries are
//!   `None`). `CrvsCleanup` casts the curves around a removed one to
//!   `SmBSplineCurve` for `TrimGap`: any kind but [`CurveKind::BSpline`] there is
//!   `InvalidInput`.
//! - **Virtual calls in generic code.** The base numerics are generic over
//!   [`CurveEvaluate`]; the virtual `IsClosed` and the `SmCrvOnSurf` cast they need
//!   are [`CurveEvaluate::is_closed_virtual`] and [`CurveEvaluate::as_crv_on_surf`].
//!   [`is_arc_base`] takes the curve's `IsDegenerate` as a closure.
//! - **Seam test.** `sm_IsPointSolutionAcrossClosedSeamBoundary` compares the
//!   solution's object pointers with the curves; the caller says whether the first
//!   object is `this` (`this_is_object0`).
//! - **Evaluators.** The `Evaluate` members of `SmCCIntersectENFO` and
//!   `SmFindCCNormalENFO` are inherent `evaluate_equations` methods (their
//!   `EvalNFunctions` impls in `p3` call them). The Jacobian is written after the
//!   function values are known (upstream interleaves the writes; only a too small
//!   matrix, an upstream assert, could tell). Option vectors that upstream reads
//!   without a `NULL` check are `InvalidInput` when missing.
//! - **Length.** Spans of degree above 1 use the ported `SmIntegrator` (unit
//!   `mass.integrator`; failed span integrals propagate instead of contributing zero,
//!   WR-94). `Length` needs the
//!   kernel (the cache tessellation reads its tolerances). Not upstream: the accuracy
//!   is held over the whole curve, not per span. Upstream integrates each span to
//!   `dDesiredAccuracy / span count` relative to that span's integral so far, so each of
//!   a span's steps may err by nearly that and the steps together by up to their number
//!   times it; here each step is held to half the accuracy relative to its share of the
//!   estimated length plus its own increment (`OdeOptions::rate`), shares that add up to
//!   at most twice the length ([`Curve::length`];
//!   finding `curve.curve_p5--curve-length-global-error-moves-cases-2026-11-08`).
//!   Not upstream either: a circle's arc is its radius times the angle its B-spline turns
//!   through, not an integral ([`Curve::length`]).
//! - **Out-params.** Flags with outputs are `Option`s (`IsLine`: point and vector;
//!   `IsArc`: frame, radius, start and end angle; the guesses); `IsLinear`'s
//!   optional outputs are the fields of [`Linearity`] (`want_deviation` stands for a
//!   non-`NULL` `pOptActualDeviation`).
//! - **Ignored statuses.** Where upstream ignores a status (`GetEnds`, sample
//!   evaluations, `SetCanonical`, `CCWAngleBetween`, `TrimGap`,
//!   `EvaluateSurface1stDerivDerivs`) the error is ignored and the previous value
//!   (initially [`Vec3::UNDEF`]) kept, except [`SolidError::Unported`], which is
//!   propagated.
//! - **Statuses passed on (WR-663).** The statuses SMLib drops are passed on, as the
//!   fork (tangency-labs/smlib 8311f8e):`Length`'s end points, `LocalPropertyAnalysis`,
//!   the normal evaluator's surface derivatives and unitizations; `IsLine`, `IsLinear`,
//!   `IsArc`, `IsPeriodic` and the seam test are `FALSE`, `IsDomainBoundary`
//!   `SM_SP_NEITHER`, and `CrvsCleanup` / `RemoveDuplicateCurves` keep a curve, when a
//!   value cannot be evaluated (or framed).

use crate::curve::curve::p2::{
    convert_to_parameter_delta, evaluate_geometric, evaluate_step, unitize_tangent, Curve,
    CurveEvaluate, CurveKind, CurvePropertyType, BSPLINE_CURVE_TYPE,
};
use crate::curve::curve::p3::eval_n;
use crate::curve::curve::p4::{
    CcIntersectEnfo, CcTangentIntEnfo, CurvePropertyEfo, FindCcNormalEnfo,
};
use crate::curve::curve_cache::{CurveCache, CurveCacheOptions};
use crate::curve::ellipse::Ellipse;
use crate::error::curve::{CurveFailure, FunctionGap, PropertyOption};
use crate::error::{ignore_status, ignored, Failure, Result, SolidError};
use crate::geom::a_object::{CacheId, ObjectCacheType};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::{
    circle_center_from_3_points, circle_coplanar_circle_intersect, line_coplanar_circle_intersect,
    line_point_distance, plane_drop_point, plane_evaluate_point, plane_point_distance,
    CircleCircle,
};
use crate::geom::global_solver::SolverOperation;
use crate::geom::local_solve1d::{EvalFunction, FunctionValue, LocalSolve1d, SolverAlgorithm};
use crate::geom::matrix::Matrix;
use crate::geom::solution_array::{Solution, SolutionType};
use crate::geom::tol::are_same;
use crate::geom::vector3d::{acos, sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{max2, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::p2::{stays_on_line, ArcData};
use crate::nurbs::b_spline_curve::speed::SpanSpeed;
use crate::nurbs::b_spline_curve::{BSplineCurve, GapFix};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::surface::surface::p2::MAX_GEOMETRY_NESTING;
use crate::surface::surface::SurfaceKind;
use std::sync::{Arc, Mutex, OnceLock};

const OP_CLEANUP: &str = "curve::curve::p5::crvs_cleanup";
const OP_CACHE: &str = "curve::curve::p5::validate_curve_cache";
const OP_LPA: &str = "curve::curve::p5::local_property_analysis";
const OP_CCI: &str = "curve::curve::p5::CcIntersectEnfo::evaluate_equations";
const OP_NORMAL: &str = "curve::curve::p5::FindCcNormalEnfo::evaluate_equations";

/// `SmCurve::IsLine` for `curve`: the start point and the start-to-end vector when
/// `num_samples` (at least 3) evenly spaced samples step along the chord by equal
/// vectors (within `tol`) with tangents parallel to it (1 degree); `None` for a
/// curve shorter than `tol` or one that is not such a line. A non-rational degree 1
/// curve with two control points is a line.
///
/// # Errors
///
/// `SM_ERR` without a NURB; [`SolidError::Unported`] from the evaluations.
pub fn is_line_base(
    curve: &BSplineCurve,
    num_samples: u64,
    tol: f64,
) -> Result<Option<(Point3, Vec3)>> {
    let num_samples = num_samples.max(3);

    // locals
    let domain: Extent1d = curve.natural_interval();
    // (GetEnds has no status; it only fails without a NURB here)
    let ends = curve.ends()?;
    let (start_pt, end_pt) = (ends.start, ends.end);

    let base_vec = end_pt - start_pt;
    if base_vec.length_squared() < tol * tol {
        return Ok(None);
    }

    // A quick check:
    if curve.degree()? == 1 && curve.number_control_points()? == 2 && !curve.is_rational()? {
        return Ok(Some((start_pt, base_vec)));
    }

    let num_spans = (num_samples - 1) as f64;

    // standard step vector: total base vector divided by number of spans
    let standard_vec = base_vec / num_spans;

    let mut pt1 = start_pt;
    let mut pt_vec = [Vec3::UNDEF; 2];
    for ii in 1..num_samples {
        let pt0 = pt1;

        let t = if ii == num_samples - 1 {
            domain.max()
        } else {
            domain.evaluate(ii as f64 / num_spans)
        };

        // exact tangent values (status ignored)
        match curve.evaluate(t, 1, false, false) {
            Ok(v) => {
                if let Some(&p) = v.first() {
                    pt_vec[0] = p;
                }
                if let Some(&d) = v.get(1) {
                    pt_vec[1] = d;
                }
            }
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }),
            ) => return Err(e),
            Err(_) => {}
        }
        pt1 = pt_vec[0];
        let test_vec = pt1 - pt0;
        let error = test_vec - standard_vec;
        if error.length_squared() > tol * tol {
            return Ok(None);
        }

        // Check angle.
        if !pt_vec[1].is_parallel_to(base_vec, 1.0) {
            return Ok(None);
        }
    }

    // Looks like a line.
    Ok(Some((start_pt, base_vec)))
}

/// `SmCurve::IsLine` (the base-class body) for any [`Curve`]: as [`is_line_base`],
/// through the curve's virtual queries.
///
/// # Errors
///
/// Those of the degree, control point count and rationality queries;
/// [`SolidError::Unported`] from the evaluations.
fn curve_is_line_base(
    k: &Kernel,
    curve: &Curve,
    num_samples: u64,
    tol: f64,
) -> Result<Option<(Point3, Vec3)>> {
    let num_samples = num_samples.max(3);

    // locals
    let domain = curve.natural_interval();
    // (GetEnds has no status upstream)
    let (start_pt, end_pt) = match ignored(curve.ends(k))? {
        Some(e) => (e.start, e.end),
        None => (Vec3::UNDEF, Vec3::UNDEF),
    };

    let base_vec = end_pt - start_pt;
    if base_vec.length_squared() < tol * tol {
        return Ok(None);
    }

    // A quick check:
    if curve.degree()? == 1 && curve.number_control_points()? == 2 && !curve.is_rational()? {
        return Ok(Some((start_pt, base_vec)));
    }

    let num_spans = (num_samples - 1) as f64;

    // standard step vector: total base vector divided by number of spans
    let standard_vec = base_vec / num_spans;

    let mut pt1 = start_pt;
    let mut pt_vec = [Vec3::UNDEF; 2];
    for ii in 1..num_samples {
        let pt0 = pt1;

        let t = if ii == num_samples - 1 {
            domain.max()
        } else {
            domain.evaluate(ii as f64 / num_spans)
        };

        // exact tangent values (status ignored upstream; as the fork a curve that
        // cannot be evaluated is not shown a line, tangency-labs/smlib 8311f8e)
        let Some(v) = ignored(curve.evaluate(k, t, 1, false, false))? else {
            return Ok(None);
        };
        for (d, s) in pt_vec.iter_mut().zip(v) {
            *d = s;
        }
        pt1 = pt_vec[0];
        let test_vec = pt1 - pt0;
        let error = test_vec - standard_vec;
        if error.length_squared() > tol * tol {
            return Ok(None);
        }

        // Check angle.
        if !pt_vec[1].is_parallel_to(base_vec, 1.0) {
            return Ok(None);
        }
    }

    // Looks like a line.
    Ok(Some((start_pt, base_vec)))
}

/// `SmCurve::CacheMakeOrValidate` building a new cache: the curve's [`CurveCache`]
/// over its natural interval, a full tree with chord height tolerance
/// `ApproximateLength(5) / min(250, 30 * spans)`, angle tolerance 15 degrees,
/// propagated parent data and minimum parametric ratio `0.0001`, tessellated.
/// `handle` is the curve's handle in the caller's object space (the tree's owner
/// object).
///
/// # Errors
///
/// Those of the length and knot count queries and of [`CurveCache::tessellate`]
/// (upstream then has no cache).
///
/// The approximation tolerance is half the tolerance of the curve's edge when a caller
/// recorded it on the curve ([`Curve::owner_zone_tol_3d`]), else half the system
/// tolerance.
pub fn make_curve_cache<O: Copy + PartialEq>(
    k: &Kernel,
    curve: &Curve,
    handle: Option<O>,
) -> Result<CurveCache<O>> {
    // SmTol::GetApproxTol3d(&m_crCurve): the edge's tolerance through the owner
    make_curve_cache_with_zone_tol(k, curve, handle, curve.owner_zone_tol_3d())
}

/// [`make_curve_cache`] for a curve that defines an edge's shape: `zone_tol_3d` is that
/// edge's tolerance (`SmTol::GetZoneTol3d(cpCurve)`, resolved by the caller, which holds
/// the B-rep), whose half is the tessellation's approximation tolerance
/// ([`CurveCache::set_owner_zone_tol_3d`]). `None` builds as [`make_curve_cache`]:
/// the system tolerance.
///
/// # Errors
///
/// Those of [`make_curve_cache`].
pub fn make_curve_cache_with_zone_tol<O: Copy + PartialEq>(
    k: &Kernel,
    curve: &Curve,
    handle: Option<O>,
    zone_tol_3d: Option<f64>,
) -> Result<CurveCache<O>> {
    // The optional proof uses its own cold cache; never touch a source memo,
    // lookup/retag a cached tree, or publish a partial build after quota decline.
    if k.context.proof_work().is_some() {
        return build_curve_cache(k, curve, handle, zone_tol_3d);
    }
    // not upstream: the memo of this build in the curve value (see CurveMemo)
    let memo = match curve.kind() {
        // kept on the curve itself, which the copies its drops run on share
        CurveKind::CrvOnSurf(c) => c.curve_memo(),
        _ => curve.memo(),
    };
    let key = CurveMemoKey::of(k, curve, zone_tol_3d);
    if let Some(key) = &key {
        if let Some(hit) = memo.lookup(key, handle) {
            return Ok(hit);
        }
    }
    let cache = build_curve_cache(k, curve, handle, zone_tol_3d)?;
    if let Some(key) = key {
        if let Some(neutral) = cache.retag::<()>(None) {
            memo.store(&key, neutral);
        }
    }
    Ok(cache)
}

/// The top box of the tree of the cache [`make_curve_cache_with_zone_tol`] returns for
/// `curve` at `zone_tol_3d`, when the curve's memo holds that build (not upstream,
/// #14453): read in place, with no cache copied. `None` when the memo is off, the curve
/// is not memoised, its memo holds another build or none, or the tree has no top node.
/// A memo hit's copy keeps every box of the tree as it is, and a fresh build of the same
/// key is the same tree (the memo's premise), so this is the box that cache's tree has.
pub(crate) fn memoized_cache_top_box(
    k: &Kernel,
    curve: &Curve,
    zone_tol_3d: Option<f64>,
) -> Option<Extent3d> {
    if k.context.proof_work().is_some() || matches!(curve.kind(), CurveKind::CrvOnSurf(_)) {
        return None;
    }
    let key = CurveMemoKey::of(k, curve, zone_tol_3d)?;
    curve.memo().top_box(&key)
}

/// The kernel and curve state [`make_curve_cache`]'s build reads besides the curve's
/// geometry (not upstream): the tolerances, the context's scalar state and the upstream fixes. A memo
/// entry is valid for a later build only when its key is equal (the context scalars
/// bit for bit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CurveMemoKey {
    tolerances: crate::kernel::Tolerances,
    context_bits: [u64; 3],
    context_flags: [bool; 1],
    fixes: crate::kernel::UpstreamFixes,
    /// The bits of the owner zone tolerance the build was given
    /// ([`make_curve_cache_with_zone_tol`]).
    owner_zone_tol_bits: Option<u64>,
    /// What a build on a curve on a surface reads besides ([`Self::on_surface`]).
    on_surface: Option<crate::geom::content::ContentId>,
}

impl CurveMemoKey {
    /// The key of a build of `curve` under `k` with the owner zone tolerance
    /// `zone_tol_3d`, or `None` when the build must not be memoised: the memo is off,
    /// or the curve is not a pure value ([`memo_pure`]). The owner itself is not an
    /// input: the build works on its own copy of the curve, which has none, and reads
    /// the owner only through `zone_tol_3d`.
    fn of(k: &Kernel, curve: &Curve, zone_tol_3d: Option<f64>) -> Option<Self> {
        let key = Self::of_kernel(k)?.with_owner_zone_tol(zone_tol_3d);
        let CurveKind::CrvOnSurf(c) = curve.kind() else {
            return memo_pure(curve).then_some(key);
        };
        // A poll count or a fuel tank must not depend on what was built before.
        if k.cancel
            .as_ref()
            .is_some_and(crate::kernel::CancelToken::counts_polls)
            || !matches!(
                c.surface().kind(),
                SurfaceKind::BSpline(_) | SurfaceKind::ProceduralBlend(_)
            )
            || !memo_pure(c.uv_curve())
        {
            return None;
        }
        // The first read of the knots counts their multiplicities otherwise than the later
        // ones, and the build's chord tolerance follows that count: a copy is read, so the
        // build still makes the first read on the curve itself. (An error is the build's.)
        let (knots, mults) = if c.need_breaks() {
            c.clone_exact_shared().knots(k, None).ok()?
        } else {
            c.knots(k, None).ok()?
        };
        Some(key.on_surface(k, &knots, &mults))
    }

    /// This key for a curve on a surface: with the accuracy the evaluations on the surface are
    /// asked for ([`crate::surface::procedural_blend::NetScope`]: a blend answers with its net
    /// or its definition) and the curve's knots, which are kept state of the curve.
    pub(crate) fn on_surface(self, k: &Kernel, knots: &[f64], mults: &[usize]) -> Self {
        let mut d = crate::geom::content::Digest::new();
        d.f64(crate::surface::procedural_blend::NetScope::tolerance(k));
        d.usize(knots.len());
        d.f64s(knots);
        for &m in mults {
            d.usize(m);
        }
        Self {
            on_surface: Some(d.finish()),
            ..self
        }
    }

    /// This key with the owner zone tolerance `zone_tol_3d` a build was given.
    pub(crate) fn with_owner_zone_tol(self, zone_tol_3d: Option<f64>) -> Self {
        Self {
            owner_zone_tol_bits: zone_tol_3d.map(f64::to_bits),
            ..self
        }
    }

    /// The kernel part of a memo key, for any memo of a build that reads `k` only
    /// through its tolerances and context scalars; `None` when the memo is off.
    pub(crate) fn of_kernel(k: &Kernel) -> Option<Self> {
        if !k.memoize_curve_caches {
            return None;
        }
        let c = &k.context;
        Some(Self {
            tolerances: k.tolerances,
            context_bits: [
                c.this_zone_tol_3d().to_bits(),
                c.stored_model_size_estimate().to_bits(),
                c.stored_large_small_size_ratio().to_bits(),
            ],
            context_flags: [c.doing_boolean()],
            fixes: k.fixes,
            owner_zone_tol_bits: None,
            on_surface: None,
        })
    }

    /// [`Self::of_kernel`] without the Boolean flag, for a memo of work that never reads it:
    /// the edge/face gap samples ([`crate::topology::edgeuse::p3::fit_tolerance`],
    /// [`crate::topology::edgeuse::p1::calc_max_edge_face_gap`]) evaluate the edge's curve and
    /// drop its points on the face's surface, and no evaluation or drop reads
    /// `Context::doing_boolean` (only Boolean, split, trim, stitch and primitive-building
    /// steps do). So a Boolean's kernel finds the gaps its operand's check measured.
    pub(crate) fn of_kernel_outside_boolean(k: &Kernel) -> Option<Self> {
        Self::of_kernel(k).map(|key| Self {
            context_flags: [false],
            ..key
        })
    }

    /// Not upstream: writes every field of this key into `d` bit for bit as structured
    /// binary words (destructured exhaustively so adding a field cannot silently drop it
    /// from memo digests). Replaces formatting a multi-kilobyte `Debug` string on every
    /// memo lookup.
    pub(crate) fn write_debug(&self, _k: &Kernel, d: &mut crate::geom::content::Digest) {
        let Self {
            tolerances:
                crate::kernel::Tolerances {
                    zone_tol_3d,
                    xsect_tol_3d,
                    approx_tol_3d,
                    ang_tol_deg,
                    tol_gap_gain,
                    model_size_estimate,
                    large_small_size_ratio,
                },
            context_bits,
            context_flags,
            fixes,
            owner_zone_tol_bits,
            on_surface,
        } = *self;
        d.tag(0x434D_4B31);
        d.f64(zone_tol_3d);
        d.f64(xsect_tol_3d);
        d.f64(approx_tol_3d);
        d.f64(ang_tol_deg);
        d.f64(tol_gap_gain);
        d.f64(model_size_estimate);
        d.f64(large_small_size_ratio);
        for bits in context_bits {
            d.u64(bits);
        }
        for flag in context_flags {
            d.bool(flag);
        }
        d.usize(crate::kernel::UpstreamFixes::NAMES.len());
        let flag_count = fixes.for_each_flag_word(|word| d.u64(word));
        d.usize(flag_count);
        d.bool(owner_zone_tol_bits.is_some());
        if let Some(bits) = owner_zone_tol_bits {
            d.u64(bits);
        }
        d.bool(on_surface.is_some());
        if let Some(id) = on_surface {
            d.u128(id);
        }
    }
}

/// Whether `curve`'s cache build reads nothing but the curve's own value, so that a memo
/// of it is valid for every clone: B-spline, line, ellipse, hyperbola, parabola, Hermite
/// and conic curves, and offset, projected and composite curves made only of such
/// curves. Curves on surfaces, iso curves and curves in volumes hold a surface or volume
/// with cache state of its own (the shared surface cache slot, lazy break and offset
/// caches), so they are not pure; a curve on a B-spline or blend surface is memoised with
/// that state in its key ([`CurveMemoKey::of`]). The walk uses an explicit stack and gives up
/// (no memo) past [`MAX_GEOMETRY_NESTING`] levels.
fn memo_pure(curve: &Curve) -> bool {
    let mut stack: Vec<(&Curve, usize)> = vec![(curve, 0)];
    while let Some((c, depth)) = stack.pop() {
        if depth > MAX_GEOMETRY_NESTING {
            return false;
        }
        match c.kind() {
            CurveKind::BSpline(_)
            | CurveKind::Line(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Hyperbola(_)
            | CurveKind::Parabola(_)
            | CurveKind::Hermite(_)
            | CurveKind::Conic(_) => {}
            CurveKind::Offset(o) => stack.extend(o.base_curve().map(|b| (b, depth + 1))),
            CurveKind::Projected(p) => stack.push((p.curve(), depth + 1)),
            CurveKind::Composite(cc) => {
                stack.extend(cc.segments().iter().map(|seg| (&seg.curve, depth + 1)));
            }
            CurveKind::Iso(_)
            | CurveKind::CrvOnSurf(_)
            | CurveKind::TangentField(_)
            | CurveKind::CrvInVolume(_) => {
                return false;
            }
        }
    }
    true
}

/// One memoised build: its key and the cache, without a handle.
#[derive(Debug)]
struct CurveMemoEntry {
    key: CurveMemoKey,
    cache: CurveCache<()>,
}

/// What the tessellation of a UV trim curve in a trimmed surface cache's tree build
/// reads besides the curve (not upstream, T-5008): the kernel key with the owner zone
/// tolerance, and the off-axis tolerance the cache's domain gives
/// ([`crate::surface::trim_srf_cache`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TrimTessellationKey {
    pub(crate) kernel: CurveMemoKey,
    pub(crate) off_axis_tolerance_bits: u64,
}

/// The memo's slots: the [`make_curve_cache`] build and, for a UV trim curve, the
/// tessellation a trimmed surface cache's tree build made of it (a different build of
/// the same curve, so it has a slot of its own).
#[derive(Debug, Default)]
struct CurveMemoSlots {
    build: Option<CurveMemoEntry>,
    trim: Option<(TrimTessellationKey, Arc<CurveCache<()>>)>,
}

/// The memo of a curve's [`CurveCache`] (not upstream; upstream keeps the cache in
/// `SmCacheMgr`, keyed by the curve object). It lives in the [`Curve`] value: a clone
/// shares it (same geometry, same cache), an edit through `&mut Curve` replaces it with
/// an empty one, and it is freed with the last curve that shares it. So there is at
/// most one cache per live curve value. A hit gives what a fresh build gives, so no
/// result depends on the memo, its fill order or which clone filled it. It adds no
/// auto-trait bound ([`Curve`] is `Send` and not `Sync`, as without it) and needs no
/// `unsafe`.
#[derive(Default)]
pub(crate) struct CurveMemo(OnceLock<Arc<Mutex<CurveMemoSlots>>>);

impl core::fmt::Debug for CurveMemo {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // the memo is not part of the curve's observable state
        f.write_str("CurveMemo")
    }
}

impl CurveMemo {
    /// An empty memo of its own.
    pub(crate) const fn new() -> Self {
        Self(OnceLock::new())
    }

    /// A memo shared with this one (for a clone of the curve).
    pub(crate) fn share(&self) -> Self {
        let slot = Arc::clone(self.0.get_or_init(Arc::default));
        let shared = OnceLock::new();
        let _ = shared.set(slot);
        Self(shared)
    }

    /// Whether `other` shares this memo: a clone of the same curve value, with no edit
    /// of either since (an edit replaces the memo, [`Curve::kind_mut`]).
    pub(crate) fn is_shared_with(&self, other: &Self) -> bool {
        match (self.0.get(), other.0.get()) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// The memoised cache for `key`, as a copy naming `handle`.
    fn lookup<O: Copy + PartialEq>(
        &self,
        key: &CurveMemoKey,
        handle: Option<O>,
    ) -> Option<CurveCache<O>> {
        let slot = self.0.get()?;
        let entry = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entry
            .build
            .as_ref()
            .filter(|e| e.key == *key)
            .and_then(|e| e.cache.retag(handle))
    }

    /// The top box of the memoised cache's tree for `key` (not upstream, #14453), copied
    /// out without copying the cache.
    fn top_box(&self, key: &CurveMemoKey) -> Option<Extent3d> {
        let slot = self.0.get()?;
        let entry = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tree = entry
            .build
            .as_ref()
            .filter(|e| e.key == *key)?
            .cache
            .tree()?;
        tree.node(tree.top_node()?).ok().map(|n| n.bbox)
    }

    fn store(&self, key: &CurveMemoKey, cache: CurveCache<()>) {
        let slot = self.0.get_or_init(Arc::default);
        let mut entry = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entry.build = Some(CurveMemoEntry { key: *key, cache });
    }

    /// The memoised trim curve tessellation for `key`, shared (not copied).
    pub(crate) fn trim_tessellation(
        &self,
        key: &TrimTessellationKey,
    ) -> Option<Arc<CurveCache<()>>> {
        let slot = self.0.get()?;
        let entry = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entry
            .trim
            .as_ref()
            .filter(|(kept, _)| kept == key)
            .map(|(_, cache)| Arc::clone(cache))
    }

    /// The memoised trim curve tessellation, whatever its key (tests).
    #[cfg(test)]
    pub(crate) fn trim_tessellation_for_tests(&self) -> Option<Arc<CurveCache<()>>> {
        let slot = self.0.get()?;
        let entry = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entry.trim.as_ref().map(|(_, cache)| Arc::clone(cache))
    }

    /// Memoises the trim curve tessellation `cache` for `key`.
    pub(crate) fn store_trim_tessellation(
        &self,
        key: &TrimTessellationKey,
        cache: &Arc<CurveCache<()>>,
    ) {
        let slot = self.0.get_or_init(Arc::default);
        let mut entry = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entry.trim = Some((*key, Arc::clone(cache)));
    }
}

#[cfg(test)]
std::thread_local! {
    /// The caches this thread built of curves on surfaces.
    pub(crate) static ON_SURFACE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`make_curve_cache`]'s build, without the memo.
fn build_curve_cache<O: Copy + PartialEq>(
    k: &Kernel,
    curve: &Curve,
    handle: Option<O>,
    zone_tol_3d: Option<f64>,
) -> Result<CurveCache<O>> {
    #[cfg(test)]
    if matches!(curve.kind(), CurveKind::CrvOnSurf(_)) {
        ON_SURFACE_BUILDS.with(|n| n.set(n.get() + 1));
    }
    // cast Object to SmCurve and get its interval
    let ivl = curve.natural_interval();

    // pick dChordHeightTol and dAngularTol tessellation control parameter values

    // get an Idea of the curve's size.
    let length = curve.approximate_length(k, &ivl, 5, false)?.0;
    // (int arithmetic: GetNumberNaturalKnots() - 1, then 30 * NumberOfSpans)
    let number_of_spans = curve.number_natural_knots(k)? as i64 - 1;
    let chord_factor = 250.min(30 * number_of_spans) as f64; // 0.004 of length may be too tight

    // set chordHeight tolerance based on curve size
    let chord_height_tol = length / chord_factor;

    // set angular tolerance
    let angular_tol_deg = 15.0; // 15 degrees might be ok

    // construct new CurveCache Object
    let copied = if let Some(work) = k.context.proof_work() {
        if !work.charge(Some(512)) {
            return Err(work.stopped("curve::make_curve_cache"));
        }
        let Some(copy) = curve.clone_detached_for_optional_proof(work)? else {
            work.disable();
            return Err(work.stopped("curve::make_curve_cache"));
        };
        copy
    } else {
        curve.clone_detached()?
    };
    let mut cache = CurveCache::new(
        copied,
        ivl,
        CurveCacheOptions {
            make_full_tree: true,
            chord_height_tolerance: chord_height_tol,
            angle_tol_deg: angular_tol_deg,
            off_axis_tolerance: 0.0,
            min_segments: 0,
            compute_aux_tree_data: true,
            max_3d_distance: 0.0,
            min_parametric_ratio: 0.0001,
        },
    );
    cache.set_curve_handle(handle);
    // not upstream: the cached copy has no owner, so the builder gives its edge's
    // tolerance (SmTol::GetApproxTol3d(&m_crCurve) in Tessellate)
    cache.set_owner_zone_tol_3d(zone_tol_3d);

    // build the CruveCache's curve subdivision tree
    cache.tessellate(k)?;
    Ok(cache)
}

impl Curve {
    /// `IsLine(lNumSamples, dTol, ..)`: the line point and vector when the curve is a
    /// straight, constant-speed line ([`BSplineCurve::is_line`] for B-splines,
    /// hyperbolas and parabolas, always for a line, else the base body sampling `num_samples`
    /// points as [`is_line_base`]).
    ///
    /// # Errors
    ///
    /// Those of the overrides and of the curve queries; [`SolidError::Unported`] from
    /// the evaluations.
    pub fn is_line(
        &self,
        k: &Kernel,
        num_samples: u64,
        tol: f64,
    ) -> Result<Option<(Point3, Vec3)>> {
        match self.kind() {
            CurveKind::BSpline(c) => c.is_line(num_samples, tol),
            CurveKind::Hyperbola(c) => c.base().is_line(num_samples, tol),
            CurveKind::Ellipse(c) => c.base().is_line(num_samples, tol),
            CurveKind::Parabola(c) => c.base().is_line(num_samples, tol),
            CurveKind::Line(l) => Ok(Some(l.is_line())),
            CurveKind::Hermite(_)
            | CurveKind::Conic(_)
            | CurveKind::Projected(_)
            | CurveKind::Iso(_)
            | CurveKind::Offset(_)
            | CurveKind::CrvInVolume(_)
            | CurveKind::CrvOnSurf(_)
            | CurveKind::TangentField(_)
            | CurveKind::Composite(_) => curve_is_line_base(k, self, num_samples, tol),
        }
    }
}

/// Result of [`Curve::is_linear`] (`SmCurve::IsLinear`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Linearity {
    /// The return value: the curve lies on a line (within the tolerance).
    pub linear: bool,
    /// `*pOptLinePoint`: a point on the line, written only when [`Self::linear`]
    /// ([`Vec3::UNDEF`] otherwise).
    pub line_point: Point3,
    /// `*pOptLineTangent`: the unit line direction, written only when
    /// [`Self::linear`] ([`Vec3::UNDEF`] otherwise).
    pub line_tangent: Vec3,
    /// `*pOptActualDeviation`: the largest sample distance from the line (`0` unless
    /// the deviation was asked for and the samples were reached).
    pub deviation: f64,
}

impl Curve {
    /// `SmCurve::IsLinear(dTol, ..)`: whether the curve lies on a line within `tol`.
    /// A B-spline with a NURB and two control points is linear when its start tangent
    /// is longer than `tol` (and `SM_EFF_ZERO`). Otherwise a base line from the start
    /// point (to the end point, or to the 0.38 / 0.62 samples of a closed curve) is
    /// checked at 9 more samples: each must lie within `tol` of the line and, unless
    /// the deviation is asked for, have a tangent parallel to it (1 degree; zero
    /// tangents are skipped). With `want_deviation` the samples only accumulate the
    /// largest distance and the curve is linear when it is below `tol`.
    ///
    /// # Errors
    ///
    /// Those of the control point count; [`SolidError::Unported`] from the
    /// evaluations (their other failures are ignored, as upstream).
    pub fn is_linear(&self, k: &Kernel, tol: f64, want_deviation: bool) -> Result<Linearity> {
        self.linear(k, tol, want_deviation, true)
    }

    /// Whether the curve may be a line within `tol`: [`Curve::is_linear`]'s samples alone, which a
    /// narrow bend between them passes. For a caller that must reckon with an edge unless it is
    /// certain to be curved; one that takes the curve for a line asks [`Curve::is_linear`].
    ///
    /// # Errors
    ///
    /// Those of [`Curve::is_linear`].
    pub fn may_be_linear(&self, k: &Kernel, tol: f64) -> Result<bool> {
        Ok(self.linear(k, tol, false, false)?.linear)
    }

    /// [`Curve::is_linear`], or with `whole` not set its samples alone.
    fn linear(&self, k: &Kernel, tol: f64, want_deviation: bool, whole: bool) -> Result<Linearity> {
        let mut out = Linearity {
            linear: false,
            line_point: Vec3::UNDEF,
            line_tangent: Vec3::UNDEF,
            deviation: 0.0,
        };

        // Special case check: a B-Spline with only two points.
        if self.is_kind_of(BSPLINE_CURVE_TYPE) {
            let has_nurb = match self.kind() {
                CurveKind::BSpline(c) => c.gw_nurb().is_some(),
                CurveKind::Line(c) => c.base().gw_nurb().is_some(),
                CurveKind::Hyperbola(c) => c.base().gw_nurb().is_some(),
                CurveKind::Ellipse(c) => c.base().gw_nurb().is_some(),
                CurveKind::Parabola(c) => c.base().gw_nurb().is_some(),
                _ => false,
            };
            // don't force building Nurb
            if has_nurb && self.number_control_points()? == 2 {
                let mut pv = [Vec3::UNDEF; 2];
                // exact Tangent values (status ignored upstream; as the fork a curve
                // that cannot be evaluated is not shown linear, tangency-labs/smlib
                // 8311f8e)
                let start = self.natural_interval().min();
                let Some(v) = ignored(self.evaluate(k, start, 1, false, false))? else {
                    return Ok(out);
                };
                for (d, s) in pv.iter_mut().zip(v) {
                    *d = s;
                }

                let len = pv[1].length();
                if len > tol && len > EFF_ZERO {
                    out.linear = true;
                    out.line_point = pv[0];
                    out.line_tangent = pv[1] / len;
                }
                // else: zero-length line.
                return Ok(out);
            }
        }

        let domain = self.natural_interval();

        // Get a basis: a line that (might) contain the whole curve.
        // First try vector from start to end, and if that doesn't work
        // (closed curve), try a couple of interior points.
        let (start_pt, end_pt) = match ignored(self.ends(k))? {
            Some(e) => (e.start, e.end),
            None => (Vec3::UNDEF, Vec3::UNDEF),
        };
        let ends = [start_pt, end_pt];
        self.linear_after_ends(k, tol, want_deviation, domain, ends, whole)
    }

    /// General `IsLinear` branch after `GetEnds`, retaining the interval captured
    /// before that call. An owned lazy line can build its owner's NURB in `GetEnds`.
    pub(crate) fn is_linear_after_ends(
        &self,
        k: &Kernel,
        tol: f64,
        want_deviation: bool,
        domain: Extent1d,
        start_pt: Vec3,
        end_pt: Vec3,
    ) -> Result<Linearity> {
        self.linear_after_ends(k, tol, want_deviation, domain, [start_pt, end_pt], true)
    }

    /// [`Curve::is_linear_after_ends`], or with `whole` not set its samples alone.
    fn linear_after_ends(
        &self,
        k: &Kernel,
        tol: f64,
        want_deviation: bool,
        domain: Extent1d,
        [start_pt, end_pt]: [Vec3; 2],
        whole: bool,
    ) -> Result<Linearity> {
        let mut out = Linearity {
            linear: false,
            line_point: Vec3::UNDEF,
            line_tangent: Vec3::UNDEF,
            deviation: 0.0,
        };
        let mut base_vec = end_pt - start_pt;
        // (as the fork, a point that cannot be evaluated does not show it linear,
        // tangency-labs/smlib 8311f8e)
        if base_vec.length_squared() < tol * tol {
            let Some(pt) = ignored(self.evaluate_point(k, domain.evaluate(0.38)))? else {
                return Ok(out);
            };
            base_vec = pt - start_pt;
            if base_vec.length_squared() < tol * tol {
                let Some(pt) = ignored(self.evaluate_point(k, domain.evaluate(0.62)))? else {
                    return Ok(out);
                };
                base_vec = pt - start_pt;
                if base_vec.length_squared() < tol * tol {
                    // Four coincident points: must be degenerate.
                    return Ok(out);
                }
            }
        }

        // We have a basis.  Unitize it.
        let Ok(base_vec) = base_vec.unitize() else {
            // Again, must be degenerate w.r.t. SM_EFF_ZERO.
            return Ok(out);
        };

        // Sample at several points looking for off-basis points.
        // Note, as in IsLine(), we also have to check angles. (Helix counterexample.)
        let mut pt_vec = [Vec3::UNDEF; 2];
        let num_samples: u64 = 10;
        let num_spans = (num_samples - 1) as f64; // for convenience

        for ii in 1..num_samples {
            let frac = ii as f64 / num_spans;
            let t = domain.evaluate(frac);
            // nonZeroTangent values (status ignored upstream)
            let Some(v) = ignored(self.evaluate(k, t, 1, false, true))? else {
                return Ok(out);
            };
            for (d, s) in pt_vec.iter_mut().zip(v) {
                *d = s;
            }
            let (dist, _) = line_point_distance(start_pt, base_vec, pt_vec[0]);

            if want_deviation {
                if dist > out.deviation {
                    out.deviation = dist;
                }
            } else {
                if dist > tol {
                    return Ok(out);
                }

                // Don't return False because of a single zero-length derivative. [B424]
                // (IsParallelTo() returns False for a zero vector.)
                if pt_vec[1].length_squared() <= EFF_ZERO_SQ {
                    // The criterion used in SmParallelTo()
                    continue;
                }

                // Check angle.
                if !pt_vec[1].is_parallel_to(base_vec, 1.0) {
                    return Ok(out);
                }
            }
        } // end for each sample point.

        // Either it's all within tol, or we're calculating pOptActualDeviation.
        let mut ret = !want_deviation || out.deviation < tol;
        // the points looked at say it may be linear; a B-spline's whole length says whether it
        // is (not upstream: tangency-labs/solidcraft#36318)
        if let (true, CurveKind::BSpline(c)) = (ret && whole, self.kind()) {
            ret = stays_on_line(c, start_pt, base_vec, tol)?;
        }
        if ret {
            out.linear = true;
            out.line_point = start_pt;
            out.line_tangent = base_vec;
        }
        Ok(out)
    }
}

// ---- sm_FindAdditionalCcTangentGuess (co-ported by unit curve.curve_p7) -------------

/// `sm_FindAdditionalCcTangentGuess`: a second guess `(t1, t2)` near the curve/curve
/// intersection at `(t1, t2)` when the curves cross within 20 degrees: the curves
/// are replaced by their osculating circles (a line where one has no curvature),
/// whose other intersection, stepped back onto the curve tangents
/// ([`convert_to_parameter_delta`]), is the guess, clamped to the intervals. `None`
/// when the crossing is steep, both curves are straight, a circle normal vanishes,
/// the circles do not cross twice, or the guess lies outside both intervals.
///
/// # Errors
///
/// Those of the evaluations, of the unitizations and of the line/circle and
/// circle/circle intersections.
pub fn find_additional_cc_tangent_guess<C1, C2>(
    k: &Kernel,
    curve1: &C1,
    interval1: &Extent1d,
    curve2: &C2,
    interval2: &Extent1d,
    tsect_t1: f64,
    tsect_t2: f64,
) -> Result<Option<(f64, f64)>>
where
    C1: CurveEvaluate + ?Sized,
    C2: CurveEvaluate + ?Sized,
{
    let pv1 = eval2(k, curve1, tsect_t1)?; // NonZeroTangent values
    let pv2 = eval2(k, curve2, tsect_t2)?; // NonZeroTangent values

    // First do a quick test to determine the angle of
    // intersection between the curves and see if we need to look
    // for a tangency.  If within 20 degrees look for tangency.
    if !pv1[1].is_parallel_to(pv2[1], 20.0) {
        return Ok(None);
    }

    // Get the geometric properties of the curves at the intersection
    let geom1 = geom3(k, curve1, tsect_t1)?;
    let mut curvature_vector1 = geom1[2];
    let curve_curvature1 = curvature_vector1.length();
    if curve_curvature1 > EFF_ZERO {
        curvature_vector1 = curvature_vector1.unitize()?;
    }

    let geom2 = geom3(k, curve2, tsect_t2)?;
    let mut curvature_vector2 = geom2[2];
    let curve_curvature2 = curvature_vector2.length();
    if curve_curvature2 > EFF_ZERO {
        curvature_vector2 = curvature_vector2.unitize()?;
    }

    // If the normal curvature is zero then use a line instead of
    // a circle for the surface.
    let mut line_circle_intersection = false;
    let mut circle2_radius = 0.0;
    let mut line_point = Vec3::UNDEF;
    let mut line_vec = Vec3::UNDEF;
    let mut circle2_center = Vec3::UNDEF;
    let mut circle2_normal = Vec3::UNDEF;
    let scaled_tol = 1.0e-4 * (1.0 + curve_curvature1.abs() + curve_curvature2.abs());
    let circle1_radius;
    let circle1_center;
    let mut circle1_normal;
    if curve_curvature1.abs() < scaled_tol {
        // If the curve2 also has zero curvature then we are done
        if curve_curvature2.abs() < scaled_tol {
            // Done with no new guesses needed
            return Ok(None);
        }
        circle1_radius = (1.0 / curve_curvature2).abs();
        circle1_center = pv2[0] + curvature_vector2 * circle1_radius;
        circle1_normal = geom2[1].cross(geom2[2]);
        if circle1_normal.length_squared() < EFF_ZERO_SQ {
            return Ok(None);
        }
        circle1_normal = circle1_normal.unitize()?;
        line_point = pv1[0];
        line_vec = pv1[1].unitize()?;
        line_circle_intersection = true;
    } else {
        // have curve with curvature
        if curve_curvature2.abs() < scaled_tol {
            line_point = pv2[0];
            line_vec = pv2[1].unitize()?;
            line_circle_intersection = true;
        } else {
            circle2_radius = (1.0 / curve_curvature2).abs();
            circle2_center = pv2[0] + curvature_vector2 * circle2_radius;
            circle2_normal = geom2[1].cross(geom2[2]);
            if circle2_normal.length_squared() < EFF_ZERO_SQ {
                return Ok(None);
            }
            circle2_normal = circle2_normal.unitize()?;
        }
        circle1_radius = (1.0 / curve_curvature1).abs();
        circle1_center = pv1[0] + curvature_vector1 * circle1_radius;
        circle1_normal = geom1[1].cross(geom1[2]);
        if circle1_normal.length_squared() < EFF_ZERO_SQ {
            return Ok(None);
        }
        circle1_normal = circle1_normal.unitize()?;
    }
    // (circle 2's normal is computed but not used, as upstream)
    let _ = circle2_normal;

    let found_vector = if line_circle_intersection {
        let tsect = line_coplanar_circle_intersect(
            line_point,
            line_vec,
            circle1_center,
            circle1_normal,
            circle1_radius,
            EFF_ZERO,
        )?;
        // If only have one or zero intersections we are done without
        // picking up extra guess
        let [a0, a1] = match tsect.as_slice() {
            [a0, a1] => [*a0, *a1],
            _ => return Ok(None),
        };
        // Find the other intersection -- i.e. the one we don't have
        // The one we have would be at param 0, so use the farther from zero.
        let mut line_t = a0;
        if a1.abs() > a0.abs() {
            line_t = a1;
        }
        line_t * line_vec
    } else {
        // Do circle circle intersection
        let tsect = circle_coplanar_circle_intersect(
            circle1_normal,
            circle1_center,
            circle1_radius,
            circle2_center,
            circle2_radius,
            EFF_ZERO,
        )?;
        // If only have one or zero intersections we are done without
        // picking up extra guess
        let CircleCircle::Crossing(p0, p1) = tsect else {
            return Ok(None);
        };
        let mut found = p0 - pv1[0];
        if found.length() < p1.distance(pv1[0]) {
            found = p1 - pv1[0];
        }
        found
    };

    let guess1 = tsect_t1 + convert_to_parameter_delta(pv1[1], found_vector);
    let guess2 = tsect_t2 + convert_to_parameter_delta(pv2[1], found_vector);

    if !interval1.contains_value(guess1, 0.0) && !interval2.contains_value(guess2, 0.0) {
        // If the guess is outside of the domain we'll be able to pick it up using
        // another method.
        return Ok(None);
    }
    Ok(Some((
        interval1.clamp_value(guess1),
        interval2.clamp_value(guess2),
    )))
}

/// Position and first derivative (non-zero tangent, from the left).
fn eval2<C: CurveEvaluate + ?Sized>(k: &Kernel, curve: &C, t: f64) -> Result<[Vec3; 2]> {
    let v = curve.evaluate(k, t, 1, true, true)?;
    let mut out = [Vec3::UNDEF; 2];
    for (d, s) in out.iter_mut().zip(v) {
        *d = s;
    }
    Ok(out)
}

/// `EvaluateGeometric(t, 2, TRUE, ...)`: position, tangent, curvature vector and
/// (unwritten) torsion slot.
fn geom3<C: CurveEvaluate + ?Sized>(k: &Kernel, curve: &C, t: f64) -> Result<[Vec3; 4]> {
    let v = evaluate_geometric(k, curve, t, 2, true)?;
    let mut out = [Vec3::UNDEF; 4];
    for (d, s) in out.iter_mut().zip(v) {
        *d = s;
    }
    Ok(out)
}

// ---- CrvsCleanup, RemoveDuplicateCurves ------------------------------------------------

/// `SmCurve::CrvsCleanup(sCrvs, dTol, bDelCrv)`: removes the tiny curves (start,
/// mid (`0.4567`) and end points closer than `tol`) from the ordered chain `curves`
/// and closes the gap between the curves around each removed one
/// ([`BSplineCurve::trim_gap`], both ends moved, status ignored). Returns the number
/// of curves removed (dropped, as upstream with `bDelCrv`) and the input index of
/// every remaining curve.
///
/// # Errors
///
/// [`SolidError::Unported`] from the evaluations and the gap closing;
/// `InvalidInput` when a gap is to be closed between curves that are not
/// [`CurveKind::BSpline`] (upstream casts them to `SmBSplineCurve`).
pub fn crvs_cleanup(k: &Kernel, curves: &mut Vec<Curve>, tol: f64) -> Result<CleanedCurves> {
    // locals
    let mut origin: Vec<usize> = (0..curves.len()).collect();
    let mut ii = 0;
    let mut num_removed: u64 = 0;
    let tol_sq = tol * tol; // for squared test

    // for every curve - only increment ii when Curve is NOT removed
    while ii < curves.len() {
        let mut removed = false;
        let crv1 = curves
            .get(ii)
            .ok_or(SolidError::invalid_input(OP_CLEANUP, "curve index"))?;
        let domain1 = crv1.natural_interval();

        // Curve Start and End Points (statuses ignored upstream; as the fork a curve
        // that cannot be evaluated is not shown tiny, it is kept, tangency-labs/smlib
        // 8311f8e)
        let Some(start_point1) = ignored(crv1.evaluate_point(k, domain1.evaluate(0.0)))? else {
            ii += 1;
            continue;
        };
        let Some(end_point1) = ignored(crv1.evaluate_point(k, domain1.evaluate(1.0)))? else {
            ii += 1;
            continue;
        };

        // If this is a tiny curve, check midpoint
        if (end_point1 - start_point1).length_squared() < tol_sq {
            // Test for closed curve by examining near midpoint
            let Some(mid_point) = ignored(crv1.evaluate_point(k, domain1.evaluate(0.4567)))? else {
                ii += 1;
                continue;
            };

            // skip closed curves by checking mid point spacings
            if (end_point1 - mid_point).length_squared() > tol_sq {
                ii += 1;
                continue;
            }

            // remove small curve from array - compress array afterwards
            curves.remove(ii);
            if ii < origin.len() {
                origin.remove(ii);
            }
            removed = true;
            num_removed += 1;

            // join together adjacent curves across gaps
            if ii > 0 && ii < curves.len() {
                let (head, tail) = curves.split_at_mut(ii);
                let (Some(c0), Some(c1)) = (head.last_mut(), tail.first_mut()) else {
                    return Err(SolidError::invalid_input(OP_CLEANUP, "curve index"));
                };
                let (CurveKind::BSpline(bsp0), CurveKind::BSpline(bsp1)) =
                    (c0.kind_mut(), c1.kind_mut())
                else {
                    return Err(SolidError::invalid_input(
                        OP_CLEANUP,
                        "gap closing needs B-spline curves",
                    ));
                };
                // 0 = change both curve end points to XSect of extended curves
                ignore_status(bsp0.trim_gap(k, bsp1, GapFix::Both, tol))?;
            }
        } // end tiny curve check

        if !removed {
            ii += 1;
        }
    } // end iter every curve - looking short segments

    // all done
    Ok(CleanedCurves {
        removed: num_removed,
        origin,
    })
}

/// Result of [`crvs_cleanup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanedCurves {
    /// The return value: the number of tiny curves removed.
    pub removed: u64,
    /// The input index of every remaining curve (not reported upstream).
    pub origin: Vec<usize>,
}

/// `SmCurve::RemoveDuplicateCurves(rInputCurves)`: drops every curve whose points at
/// 8 fixed fractions of its natural interval match (within `SM_EFF_ZERO_SQ`, squared)
/// those of an earlier curve, and the empty (`NULL`) entries; lists of fewer than two
/// entries are left as they are. A point that cannot be evaluated does not show a
/// duplicate, as the fork (tangency-labs/smlib 8311f8e). Returns the input index of
/// every remaining entry (not reported upstream).
///
/// # Errors
///
/// [`SolidError::Unported`] from the evaluations.
pub fn remove_duplicate_curves(k: &Kernel, curves: &mut Vec<Option<Curve>>) -> Result<Vec<usize>> {
    let num_curves = curves.len();
    if num_curves < 2 {
        return Ok((0..num_curves).collect());
    }

    let mut keep: Vec<usize> = Vec::new();
    let params = [0.0, 1.0, 0.456, 0.687, 0.231, 0.744, 0.355, 0.899];

    for i in 0..num_curves {
        if curves.get(i).is_none_or(Option::is_none) {
            continue;
        }
        keep.push(i);

        for j in (i + 1)..num_curves {
            let (Some(Some(crv1)), Some(Some(crv2))) = (curves.get(i), curves.get(j)) else {
                continue;
            };

            let ivl1 = crv1.natural_interval();
            let ivl2 = crv2.natural_interval();

            let mut duplicate = true;
            for &t in &params {
                // (as the fork, points that cannot be evaluated do not show a
                // duplicate, tangency-labs/smlib 8311f8e)
                let Some(p1) = ignored(crv1.evaluate_point(k, ivl1.evaluate(t)))? else {
                    duplicate = false;
                    break;
                };
                let Some(p2) = ignored(crv2.evaluate_point(k, ivl2.evaluate(t)))? else {
                    duplicate = false;
                    break;
                };
                if p1.distance_squared(p2) > EFF_ZERO_SQ {
                    duplicate = false;
                    break;
                }
            }
            if duplicate {
                // then they are duplicates
                if let Some(slot) = curves.get_mut(j) {
                    *slot = None;
                }
            }
        }
    }

    let mut kept = Vec::with_capacity(keep.len());
    for &i in &keep {
        if let Some(slot) = curves.get_mut(i) {
            kept.push(slot.take());
        }
    }
    *curves = kept;
    Ok(keep)
}

// ---- EvaluateSTEPPoint, IsDomainBoundary, IsPeriodic -----------------------------------

impl Curve {
    /// `EvaluateSTEPPoint(dSTEPParameter, rPoint)`: the point at a STEP parameter. The
    /// base class evaluates `EvaluateSTEP` without derivatives (the line, hyperbola
    /// and parabola STEP evaluators, else the NURBS evaluation); the ellipse overrides
    /// it.
    ///
    /// # Errors
    ///
    /// Those of the STEP evaluation.
    pub fn evaluate_step_point(&self, k: &Kernel, step_param: f64) -> Result<Point3> {
        let pts = match self.kind() {
            CurveKind::Ellipse(e) => return e.evaluate_step_point(step_param),
            CurveKind::Line(l) => l.evaluate_step(step_param, 0),
            CurveKind::Hyperbola(h) => h.evaluate_step(step_param, 0)?,
            CurveKind::Parabola(p) => p.evaluate_step(step_param, 0)?,
            _ => evaluate_step(k, self, step_param, 0, true)?,
        };
        Ok(pts.first().copied().unwrap_or(Vec3::UNDEF))
    }

    /// `IsDomainBoundary(rDomain, dTol)`: which side of the 2D `domain` the curve lies
    /// on (`x` / `y` within `tol` of `UMin`, `UMax`, `VMin` or `VMax` at both ends
    /// and at 3 interior samples, whose tangents must also have no component across
    /// that side), else `Neither`. The ellipse and line override it.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluations (their other failures are
    /// ignored, as upstream).
    pub fn is_domain_boundary(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        tol: f64,
    ) -> Result<SurfParamType> {
        match self.kind() {
            CurveKind::Ellipse(e) => Ok(e.is_domain_boundary()),
            CurveKind::Line(l) => Ok(l.is_domain_boundary(domain, tol)),
            _ => self.is_domain_boundary_base(k, domain, tol),
        }
    }

    /// The base-class `SmCurve::IsDomainBoundary` (see [`Curve::is_domain_boundary`]).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the evaluations.
    pub fn is_domain_boundary_base(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        tol: f64,
    ) -> Result<SurfParamType> {
        let ret = SurfParamType::Neither;

        // First an easy check (GetEnds has no status upstream)
        let (pt0, pt1) = match ignored(self.ends(k))? {
            Some(e) => (e.start, e.end),
            None => (Vec3::UNDEF, Vec3::UNDEF),
        };
        let vec = pt1 - pt0;
        if vec.x.abs() > tol && vec.y.abs() > tol {
            return Ok(ret);
        }

        let u_min = domain.u_min();
        let u_max = domain.u_max();
        let v_min = domain.v_min();
        let v_max = domain.v_max();

        let u_min0 = not_above((pt0.x - u_min).abs(), tol);
        let u_max0 = not_above((pt0.x - u_max).abs(), tol);
        let v_min0 = not_above((pt0.y - v_min).abs(), tol);
        let v_max0 = not_above((pt0.y - v_max).abs(), tol);

        if !(u_min0 || u_max0 || v_min0 || v_max0) {
            return Ok(ret);
        }

        let u_min1 = not_above((pt1.x - u_min).abs(), tol);
        let u_max1 = not_above((pt1.x - u_max).abs(), tol);
        let v_min1 = not_above((pt1.y - v_min).abs(), tol);
        let v_max1 = not_above((pt1.y - v_max).abs(), tol);

        if !(u_min1 || u_max1 || v_min1 || v_max1) {
            return Ok(ret);
        }

        let (ret, prm, idx) = if u_min0 && u_min1 {
            (SurfParamType::UMin, u_min, 0)
        } else if u_max0 && u_max1 {
            (SurfParamType::UMax, u_max, 0)
        } else if v_min0 && v_min1 {
            (SurfParamType::VMin, v_min, 1)
        } else if v_max0 && v_max1 {
            (SurfParamType::VMax, v_max, 1)
        } else {
            return Ok(ret);
        };

        // Start and end are on the same boundary.
        // Test a couple of interior points, including tangents.
        let params = [0.19, 0.47, 0.78];
        let mut pt_der = [Vec3::UNDEF; 2];
        let dom = self.natural_interval();
        for &frac in &params {
            let t = dom.evaluate(frac);
            // (status ignored upstream; `SmCurve::Evaluate`'s default
            // `bNonZeroTangents = TRUE`; as the fork a curve that cannot be evaluated is
            // not shown on a boundary, tangency-labs/smlib 8311f8e)
            let Some(v) = ignored(self.evaluate(k, t, 1, false, true))? else {
                return Ok(SurfParamType::Neither);
            };
            for (d, s) in pt_der.iter_mut().zip(v) {
                *d = s;
            }

            if (pt_der[0].component(idx) - prm).abs() > tol {
                return Ok(SurfParamType::Neither);
            }
            if pt_der[1].component(idx).abs() > tol {
                return Ok(SurfParamType::Neither);
            }
        }

        Ok(ret)
    }

    /// `IsPeriodic(crInterval)` ([`is_periodic`]).
    ///
    /// # Errors
    ///
    /// Those of [`is_periodic`].
    pub fn is_periodic(&self, k: &Kernel, interval: &Extent1d) -> Result<bool> {
        is_periodic(k, self, interval)
    }
}

/// `SmCurve::IsPeriodic(crInterval)`: the curve is closed over `interval` (the
/// virtual `IsClosed`, default tolerance) and its end tangents are within 1 degree.
/// A curve whose end tangents cannot be evaluated is not shown periodic, as the fork
/// (tangency-labs/smlib 8311f8e).
///
/// # Errors
///
/// Those of the closure test; [`SolidError::Unported`] from the evaluations.
pub fn is_periodic<C: CurveEvaluate + ?Sized>(
    k: &Kernel,
    curve: &C,
    interval: &Extent1d,
) -> Result<bool> {
    const PERIODICITY_ANGLE_DEGREES: f64 = 1.0;
    if curve.is_closed_virtual(k, interval, 0.0)? {
        // check to see if tangents are nearly aligned
        let mut pv1 = [Vec3::UNDEF; 2];
        let mut pv2 = [Vec3::UNDEF; 2];
        // nonZeroTangent values (statuses ignored upstream; as the fork a curve that
        // cannot be evaluated is not shown periodic, tangency-labs/smlib 8311f8e)
        let Some(v) = ignored(curve.evaluate(k, interval.min(), 1, true, true))? else {
            return Ok(false);
        };
        for (d, s) in pv1.iter_mut().zip(v) {
            *d = s;
        }
        let Some(v) = ignored(curve.evaluate(k, interval.max(), 1, true, true))? else {
            return Ok(false);
        };
        for (d, s) in pv2.iter_mut().zip(v) {
            *d = s;
        }
        let Ok(angle) = pv1[1].angle_between(pv2[1]) else {
            return Ok(false);
        };
        if angle < PERIODICITY_ANGLE_DEGREES * (PI / 180.0) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `!(value > limit)`: false only when `value` is above `limit` (a NaN passes, as
/// upstream's `if (value > limit) flag = FALSE`).
fn not_above(value: f64, limit: f64) -> bool {
    value.partial_cmp(&limit) != Some(core::cmp::Ordering::Greater)
}

// ---- sm_IsPointSolutionAcrossClosedSeamBoundary -------------------------------------

/// `sm_IsPointSolutionAcrossClosedSeamBoundary(rSol, crThisCurve, crInterval,
/// crOtherCurve, crOtherInterval)`: whether the point solution `sol` of a
/// curve/curve coincidence check lies on an end of the closed `this` curve with the
/// tangents of the two curves (end tangents negated to point into their intervals)
/// opposed: it then joins the wrong side of the seam. `this_is_object0` says
/// whether the solution's first object is `this` (upstream compares the object
/// pointers; otherwise the parameters are swapped).
///
/// # Errors
///
/// Those of the closure test and of the evaluations.
pub fn is_point_solution_across_closed_seam_boundary<O: Copy>(
    k: &Kernel,
    sol: &Solution<O>,
    this: &Curve,
    interval: &Extent1d,
    other: &Curve,
    other_interval: &Extent1d,
    this_is_object0: bool,
) -> Result<bool> {
    let (start1, start2) = if this_is_object0 {
        (sol.start.param(0)?, sol.start.param(1)?)
    } else {
        (sol.start.param(1)?, sol.start.param(0)?)
    };

    // when point solution is on a closedCurve endPoint
    if sol.solution_type == SolutionType::SingleValue
        && this.is_closed(k, interval, 0.0)?
        && interval.is_value_on_boundary(start1, EFF_ZERO).0
    {
        // get Curves' pos and vec at solution point (NonZeroTangent values;
        // statuses ignored)
        // (as the fork, a solution whose tangents cannot be evaluated is not shown
        // across the seam, tangency-labs/smlib 8311f8e)
        let mut pv1 = [Vec3::UNDEF; 2];
        let mut pv2 = [Vec3::UNDEF; 2];
        let Some(v) = ignored(this.evaluate(k, start1, 1, true, true))? else {
            return Ok(false);
        };
        for (d, s) in pv1.iter_mut().zip(v) {
            *d = s;
        }
        let Some(v) = ignored(other.evaluate(k, start2, 1, true, true))? else {
            return Ok(false);
        };
        for (d, s) in pv2.iter_mut().zip(v) {
            *d = s;
        }

        // negate endPoint tangents so that they point into their intervals
        if are_same(start1, interval.max()) {
            pv1[1] = -pv1[1];
        }
        if are_same(start2, other_interval.max()) {
            pv2[1] = -pv2[1];
        }

        // When Curve Tangents oppose - assume sol is connecting
        // different sides of a seam
        if pv1[1].dot(pv2[1]) < 0.0 {
            return Ok(true);
        }
    } // end clsed curve endPoint solution
    Ok(false)
}

// ---- CacheMakeOrValidate ----------------------------------------------------------------

/// `SmCurve::CacheMakeOrValidate` without building: `SM_ERR` for a cache type other
/// than [`ObjectCacheType::Curve`], else the existing cache `old`; `None` when a new
/// cache must be built ([`make_curve_cache`], which needs the curve).
///
/// # Errors
///
/// `SM_ERR` ([`SolidError::Upstream`]) for a cache type other than `SM_OC_CURVE`.
pub fn validate_curve_cache(
    cache_type: ObjectCacheType,
    old: Option<CacheId>,
) -> Result<Option<CacheId>> {
    // when requested ObjectCache Type is not Curve return NULL
    if cache_type != ObjectCacheType::Curve {
        return Err(SolidError::curve(OP_CACHE, CurveFailure::CacheTypeNotCurve));
    }
    // low work - use OldCache when its given
    Ok(old)
}

// ---- sm_FindAdditionalCpGuess -------------------------------------------------------------

/// `sm_FindAdditionalCpGuess(crCurve, crInterval, crABC, dTsectT, ..)`: a second
/// curve/plane intersection guess near the intersection at `tsect_t` when the curve
/// crosses the plane (normal `abc`) within 10 degrees of tangency: the other
/// intersection of the plane with the osculating circle, stepped back onto the
/// curve tangent ([`convert_to_parameter_delta`]) and clamped to `interval`. `None`
/// for a steep crossing, a straight curve, a vanishing circle normal or line, fewer
/// than two line/circle intersections or a guess outside the interval.
///
/// # Errors
///
/// Those of the evaluations, the unitizations and the line/circle intersection.
pub fn find_additional_cp_guess<C: CurveEvaluate + ?Sized>(
    k: &Kernel,
    curve: &C,
    interval: &Extent1d,
    abc: Vec3,
    tsect_t: f64,
) -> Result<Option<f64>> {
    let pv = eval2(k, curve, tsect_t)?; // nonZeroTangent values

    // First do a quick test to determine the angle of
    // intersection between the curve and  and see if we need to look
    // for a tangency.  If within 10 degrees look for tangency.
    if !pv[1].is_perpendicular_to(abc, 10.0) {
        return Ok(None);
    }

    // Get the geometric properties of the curve at the intersection
    let geom_vec = geom3(k, curve, tsect_t)?;
    let mut curvature_vector = geom_vec[2];
    let curve_curvature = curvature_vector.length();
    if curve_curvature > EFF_ZERO {
        curvature_vector = curvature_vector.unitize()?;
    }

    // If the curve curvature is zero then no other intersections near here
    if curve_curvature.abs() < EFF_ZERO {
        return Ok(None);
    }

    // Otherwise intersect plane and circle.
    let circle_radius = (1.0 / curve_curvature).abs();
    let circle_center = pv[0] + curvature_vector * circle_radius;
    let mut circle_normal = geom_vec[1].cross(geom_vec[2]);
    if circle_normal.length_squared() < EFF_ZERO_SQ {
        return Ok(None);
    }
    circle_normal = circle_normal.unitize()?;
    let mut line_vec = abc.cross(circle_normal);
    if line_vec.length_squared() < EFF_ZERO_SQ {
        return Ok(None);
    }
    line_vec = line_vec.unitize_or_z();
    let line_point = pv[0];

    let tsect = line_coplanar_circle_intersect(
        line_point,
        line_vec,
        circle_center,
        circle_normal,
        circle_radius,
        EFF_ZERO,
    )?;
    // If only have one or zero intersections we are done without
    // picking up extra guess
    let [a0, a1] = match tsect.as_slice() {
        [a0, a1] => [*a0, *a1],
        _ => return Ok(None),
    };
    // Find the other intersection -- i.e. the one we don't have
    let mut line_t = a0;
    if a1.abs() > a0.abs() {
        line_t = a1;
    }
    let found_vector = line_t * line_vec;

    let new_t_guess = tsect_t + convert_to_parameter_delta(pv[1], found_vector);

    if !interval.contains_value(new_t_guess, 0.0) {
        // If the guess is outside of the domain we'll be able to pick it up using
        // another method.
        return Ok(None);
    }
    Ok(Some(interval.clamp_value(new_t_guess))) // Found a guess
}

// ---- IsArc --------------------------------------------------------------------------------

/// `SmCurve::IsArc(lNumberOfSamplePoints, dTol3d, ..)` (the base-class body) for
/// `curve`, whose virtual `IsDegenerate(dTol3d)` is `is_degenerate`: the circle
/// through the points at `0`, `0.45` and `0.9` of the natural interval, accepted when
/// `num_samples` evenly spaced samples (from the second) lie within `tol` of its
/// radius and plane. Returns the frame (X towards the start point, Y towards the
/// `0.45` point), the average radius, the start angle `0` and the end angle in
/// degrees (`(0, 360]`; near-zero snaps to `360`); `None` for a degenerate curve,
/// coincident or collinear samples, a radius too large for the arc length, or a
/// failed sample.
///
/// # Errors
///
/// Those of `is_degenerate`; [`SolidError::Unported`] from the evaluations (their
/// other failures are ignored where upstream ignores them, or mean "not an arc").
pub fn is_arc_base<C, D>(
    k: &Kernel,
    curve: &C,
    is_degenerate: D,
    num_samples: u64,
    tol: f64,
) -> Result<Option<ArcData>>
where
    C: CurveEvaluate + ?Sized,
    D: FnOnce(&C, f64) -> Result<bool>,
{
    const OP_IS_ARC: &str = "curve::curve::p5::is_arc_base";
    crate::curve::curve::p3::charge_query_work(k, Some(512), OP_IS_ARC)?;
    // no work - degenerate curve
    if is_degenerate(curve, tol)? {
        return Ok(None);
    }

    // get 3 samplePoints [.00, .45, .90] from the curve
    // Don't use [0, .5, 1] in case of closed curve.
    // (as the fork, a curve that cannot be evaluated or framed is not shown an arc,
    // tangency-labs/smlib 8311f8e)
    let interval = curve.natural_interval();
    let point = |t: f64| -> Result<Option<Point3>> { ignored(curve.evaluate_point(k, t)) };
    let Some(p1) = point(interval.evaluate(0.00))? else {
        return Ok(None);
    };
    let Some(p2) = point(interval.evaluate(0.45))? else {
        return Ok(None);
    };
    let Some(p3) = point(interval.evaluate(0.90))? else {
        return Ok(None);
    };

    // get vectors between sample points
    let v1 = p2 - p1;
    let v2 = p3 - p1;
    let approx_length_of_arc = p1.distance(p2) + p2.distance(p3);

    // no work - sample points have no separation (probably a degenerate curve)
    if v1.length_squared() < EFF_ZERO_SQ {
        return Ok(None);
    }

    // create coordinate system: xAxis = sV1, XYPlane = sV1/sV2 plane
    let Ok([x, y, z]) = v1.make_unit_ortho_vectors(Some(v2)) else {
        // fail when sV1/sV2 don't specify a unique coordinate system
        return Ok(None);
    };

    // place coordinate system in SmAxis2Placement object (status ignored upstream)
    let mut plane = Axis2Placement::default();
    if plane.set_canonical(p1, x, y).is_err() {
        return Ok(None);
    }

    // drop 3 points to the plane (they should already be on the plane to tolerances)
    let uv_p1 = plane_drop_point(&plane, p1);
    let uv_p2 = plane_drop_point(&plane, p2);
    let uv_p3 = plane_drop_point(&plane, p3);

    // get circle center from 3Points
    let Ok(uv_circle_center) = circle_center_from_3_points(uv_p1, uv_p2, uv_p3) else {
        return Ok(None);
    };

    let center = plane_evaluate_point(&plane, uv_circle_center);

    // get circle radius
    let radius = center.distance(p1);

    // failure - radius is too large
    if radius > approx_length_of_arc / EFF_ZERO_SQRT {
        // Size of radius too big to make an accurate arc.
        return Ok(None);
    }

    // Now test each point to see if it is correct distance from
    // center of circle and on plane.
    let mut ave_radius = radius;
    for i in 1..num_samples {
        crate::curve::curve::p3::charge_query_work(k, Some(64), OP_IS_ARC)?;
        // get next samplePoint param value
        let param = if i == num_samples - 1 {
            interval.max()
        } else {
            interval.evaluate(i as f64 / (num_samples as f64 - 1.0))
        };

        // get next samplePoint
        let Some(pnt) = ignored(curve.evaluate_point(k, param))? else {
            return Ok(None);
        };

        // get samplePoint/CircleCenter distance
        let test_radius = pnt.distance(center);

        // failure - dist is not close to current radius value
        if (test_radius - radius).abs() > tol {
            return Ok(None);
        }

        ave_radius += test_radius;

        // get dist to plane
        let Ok(dist_to_plane) = plane_point_distance(center, z, pnt) else {
            return Ok(None);
        };

        // failure - samplePoint is too far from circle plane
        if dist_to_plane > tol {
            // Not in plane
            return Ok(None);
        }
    } // end iter every samplePoint

    // get average radius size
    let out_radius = ave_radius / num_samples as f64;

    // If we made it to here then we have a circle.
    let center_to_p1 = p1 - center;
    let center_to_p2 = p2 - center;

    // create final coordinate system - xAxis = CenterPoint to SP1
    //                                  yAxis = perp to xAxis in direction of sCenterToP2
    let Ok([x, y, z]) = center_to_p1.make_unit_ortho_vectors(Some(center_to_p2)) else {
        return Ok(None);
    };

    let mut frame = Axis2Placement::default();
    if frame.set_canonical(center, x, y).is_err() {
        return Ok(None);
    }

    // arc start is 0.0
    let start_ang_deg = 0.0;

    // get arc stop in degrees (statuses ignored)
    let Some(end) = point(interval.max())? else {
        return Ok(None);
    };
    let v_to_end = end - center;
    let Ok(mut end_ang_deg) = z.ccw_angle_between(x, v_to_end) else {
        return Ok(None);
    };
    end_ang_deg = end_ang_deg * 180.0 / PI;

    // snap near closed circles to closed circles and
    // make interval positive
    if end_ang_deg.abs() < EFF_ZERO_SQRT {
        end_ang_deg = 360.0;
    } else if end_ang_deg < 0.0 {
        end_ang_deg += 360.0;
    }

    // all done
    Ok(Some((frame, out_radius, start_ang_deg, end_ang_deg)))
}

impl Curve {
    /// `IsArc(lNumberOfSamplePoints, dTol3d, ..)`: the circular arc the curve is (see
    /// [`is_arc_base`]); never for a line, parabola or hyperbola; a circle is its own
    /// arc ([`crate::curve::ellipse::Ellipse::is_arc`]).
    ///
    /// # Errors
    ///
    /// Those of [`is_arc_base`].
    pub fn is_arc(&self, k: &Kernel, num_samples: u64, tol: f64) -> Result<Option<ArcData>> {
        match self.kind() {
            CurveKind::Line(_) | CurveKind::Parabola(_) | CurveKind::Hyperbola(_) => Ok(None),
            CurveKind::Ellipse(e) => e.is_arc(k, num_samples, tol),
            CurveKind::BSpline(c) => is_arc_base(
                k,
                c,
                |c, tol| c.is_degenerate(k, tol, None),
                num_samples,
                tol,
            ),
            _ => is_arc_base(
                k,
                self,
                |c, tol| c.is_degenerate(k, tol, None),
                num_samples,
                tol,
            ),
        }
    }
}

// ---- Length -------------------------------------------------------------------------------

impl Curve {
    /// `Length(crInterval, dDesiredAccuracy)`: the arc length over `interval` (the
    /// line override, else [`Curve::length_base`]). Not upstream: a circle (an
    /// [`Ellipse`] whose radii agree) is its radius times the angle its B-spline turns
    /// through over `interval`, to a rounding that scales with the radius, not with the
    /// distance from the origin, whatever the accuracy asked (`circle_length`; upstream
    /// integrates it as any B-spline). A circle stored as a plain B-spline still
    /// integrates.
    ///
    /// # Errors
    ///
    /// Those of [`Curve::length_base`], and for a circle those of
    /// [`BSplineCurve::span_speed`].
    pub fn length(&self, k: &Kernel, interval: &Extent1d, desired_accuracy: f64) -> Result<f64> {
        self.length_with_zone_tol(k, interval, desired_accuracy, self.owner_zone_tol_3d())
    }

    /// Arc length with the owning edge's resolved zone tolerance, independent of
    /// the desired integration accuracy. Retains the virtual line override and the
    /// circle's closed form ([`Curve::length`]).
    pub fn length_with_zone_tol(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        desired_accuracy: f64,
        owner_zone_tol_3d: Option<f64>,
    ) -> Result<f64> {
        if let CurveKind::Line(l) = self.kind() {
            return Ok(l.length(interval));
        }
        if let CurveKind::Ellipse(e) = self.kind() {
            if let Some(length) = circle_length(e, interval)? {
                return Ok(length);
            }
        }
        self.length_base_with_zone_tol(k, interval, desired_accuracy, owner_zone_tol_3d)
    }

    /// The base-class `SmCurve::Length`: the sum over the spans of a curve cache
    /// (chord height `ApproximateLength(5) / 10`, 90 degrees) of the span chord for a
    /// degree 1 curve, else the Romberg integral of `|C'|`; the end point distance
    /// for an interval shorter than `SM_EFF_ZERO` or a curve that does not
    /// tessellate (kinds not derived from `SmBSplineCurve`). Not upstream: each span's
    /// end is evaluated in its own knot span (upstream: the span above), and the
    /// integral's steps are accepted on the quadrature estimate
    /// ([`crate::mass::integrator::integrate_rounded_with_kernel`]). For the kinds with
    /// control points the speed is evaluated in difference form on the span's knot span
    /// ([`BSplineCurve::span_speed`]), so its rounding scales with the curve's size, not
    /// with its distance from the origin, and a span whose control points are one point
    /// has length 0 exactly.
    ///
    /// The contract: the length is within `desired_accuracy` relative to itself by the
    /// step control's estimates. Not upstream: each step is held to half the accuracy relative
    /// to its share of the curve, its parameter step times the 5-sample length estimate
    /// (a chord polygon: at most the length) per unit of parameter, plus its own
    /// increment ([`crate::mass::integrator::OdeOptions::rate`]). Over the whole curve
    /// those shares add up to at most twice the length, so the steps' errors together
    /// stay within the accuracy asked. Upstream held each span to `desired_accuracy /
    /// spans` relative to the span's integral so far, so each of its `N` steps could err
    /// by nearly that and the steps together by up to `N` times it. The steps accepted
    /// at the rounding of the computed speed are included (their errors, together,
    /// within half the accuracy of the span's share of the curve and its length:
    /// [`crate::mass::integrator::OdeOptions::rounding`]), or the span is
    /// refused (`SM_ERR`, operation `mass::integrator::step_control`): the accuracy asks
    /// for less than the computed speed resolves. The refusal is returned, as every
    /// failed span integration (WR-94; upstream counts a failed span as zero length).
    ///
    /// # Errors
    ///
    /// Those of the length estimate, of the degree query and of the span
    /// integration (WR-94); those of [`BSplineCurve::span_speed`];
    /// [`SolidError::Unported`] from the tessellation or curve evaluator, and for an
    /// edge's curve borrowed from its record (`SmTol::GetZoneTol3d`: the cache's
    /// tolerance is the edge's, which the curve cannot reach; use
    /// [`crate::topology::edge::evaluation_curve`]).
    ///
    /// The cache is built at the tolerance of the curve's edge when one is recorded on
    /// the curve ([`Curve::owner_zone_tol_3d`]), as upstream reads it through the owner.
    pub fn length_base(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        desired_accuracy: f64,
    ) -> Result<f64> {
        self.length_base_with_zone_tol(k, interval, desired_accuracy, self.owner_zone_tol_3d())
    }

    fn length_base_with_zone_tol(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        desired_accuracy: f64,
        owner_zone_tol_3d: Option<f64>,
    ) -> Result<f64> {
        // Now compute a reasonable a chord height tolerance based on
        // approximate total size of the curve.
        // Sample at 5 points to get an Idea of how big the curve is.
        let length = self.approximate_length(k, interval, 5, false)?.0;

        let chord_height_tol = length / 10.0; // 0.01 of length may be too tight

        // Pick an angular tolerance - need to experiment a little to see
        // which values are optimal for the length function.
        let angular_tol = 90.0; // 90 degrees might be ok

        // Create the cache (over the curve itself upstream: an exact copy that keeps
        // the owner, not the copy constructor's fixed-up knots)
        let mut cache: CurveCache<()> = CurveCache::new(
            self.clone_for_evaluation()?,
            *interval,
            CurveCacheOptions {
                make_full_tree: true,
                chord_height_tolerance: chord_height_tol,
                angle_tol_deg: angular_tol,
                off_axis_tolerance: 0.0,
                min_segments: 0,
                compute_aux_tree_data: false,
                max_3d_distance: 0.0,
                min_parametric_ratio: 0.0001,
            },
        );
        cache.set_owner_zone_tol_3d(owner_zone_tol_3d);
        let degenerate = interval.length() < EFF_ZERO;
        let tessellated = degenerate || ignored(cache.tessellate(k))?.is_some();

        // for degenerate intervals and for all curves that don't tessellate
        //  note: only curves derived from SmBSplineCurve tessellate
        if degenerate || !tessellated {
            // let the length equal the end-point distance (statuses ignored upstream;
            // passed on as the fork, tangency-labs/smlib 8311f8e)
            let p1 = self.evaluate_point(k, interval.min())?;
            let p2 = self.evaluate_point(k, interval.max())?;
            return Ok(p1.distance(p2));
        }

        let mut total_length = 0.0;
        let span_count = cache.span_count();
        // Not upstream (`dDesiredAccuracy / span count` relative to each span's integral
        // so far): every step held to half the accuracy relative to its share of the
        // estimated length, per unit of parameter, plus its own increment.
        let span_accuracy = desired_accuracy / 2.0;
        let rate = length / interval.length();

        let bsp = cache.curve();
        // (a kind with control points; a Hermite curve tessellates without them, and its
        // speed's rounding is not bounded here)
        let nurb = bsp.b_spline_base();
        for i in 0..span_count {
            let bez_elem = cache.span(i)?;
            let (p1, p2, seg_ivl) = bez_elem.aux.ends_on(k, bsp)?;

            // Linear segment
            if bsp.degree()? == 1 {
                // Just need to sum start and end point
                total_length += p1.distance(p2);
                continue;
            }

            // The speed in difference form on the span's knot span, with the bound on its
            // rounding; a span whose control points are one point is that point: length
            // 0, exactly.
            let speed = match nurb.map(|n| n.span_speed(&seg_ivl)).transpose()? {
                Some(None) => continue,
                Some(Some(speed)) => Some(speed),
                None => None,
            };

            // Greater than degree 1 if make it to here
            // Do an integration to get the length of the
            // first derivatives integrated over the entire curve, refused where the
            // accuracy asks for less than the computed speed resolves.
            total_length += crate::mass::integrator::integrate_rounded_with_kernel(
                k,
                seg_ivl.min(),
                seg_ivl.max(),
                span_accuracy,
                speed.as_ref().map(SpanSpeed::rounding_bound),
                Some(rate),
                |t| {
                    if let Some(speed) = &speed {
                        // the span's own piece, its end (a knot) included
                        return speed.speed(t);
                    }
                    // The span's end, `x2` exactly as the integrator's last node, is
                    // evaluated from below (`bFromLeft = FALSE`), every other t as
                    // upstream (`TRUE`).
                    let pv = bsp.evaluate(k, t, 1, t != seg_ivl.max(), false)?;
                    pv.get(1).map(|v| v.length()).ok_or_else(|| {
                        SolidError::curve(
                            "curve::length",
                            CurveFailure::Defect {
                                why: "an evaluation asked for one derivative returns the \
                                      point and that derivative",
                            },
                        )
                    })
                },
            )?;
        }

        Ok(total_length)
    }
}

/// The length of `interval` of the circle `e` (an ellipse whose radii agree, see
/// [`Ellipse::is_circle`]): its radius at the X axis times the angle its NURB turns
/// through. The angle is summed over the pieces of `interval` between the NURB's knots,
/// each `atan2(|a x b|, a . b)` of its end points `a`, `b` about the centre: a span of a
/// rational quadratic NURB with positive weights is an arc of less than 180 degrees, so
/// the angle has no seam or period to resolve. Each end point about the centre is the
/// span's first control point about the centre, once, plus the point about that control
/// point in difference form ([`SpanSpeed::from_first_point`]): the latter rounds to a few
/// ulps of the radius, and the rounding of the former, a few ulps of the distance from
/// the origin, moves both `a` and `b` alike, so the angle only by that times the angle
/// over the radius. `None` (the caller integrates) for an ellipse that is not a circle, a
/// radius not positive, a NURB of another degree, polynomial or with a weight not
/// positive, or an interval past the NURB's ends.
///
/// # Errors
///
/// Those of the NURB's degree, control points and knots, and of
/// [`BSplineCurve::span_speed`].
fn circle_length(e: &Ellipse, interval: &Extent1d) -> Result<Option<f64>> {
    let nurb = e.base();
    let radius = e.x_radius();
    let natural = nurb.natural_interval();
    if !e.is_circle()
        || radius.is_nan()
        || radius <= 0.0
        || nurb.degree()? != 2
        || !nurb.is_rational()?
        || nurb
            .control_points()?
            .iter()
            .any(|p| p.w.is_nan() || p.w <= 0.0)
        || !natural.contains_value(interval.min(), 0.0)
        || !natural.contains_value(interval.max(), 0.0)
    {
        return Ok(None);
    }
    let center = e.position().origin();
    let (knots, _) = nurb.knots(Some(interval))?;
    let mut ends = vec![interval.min()];
    ends.extend(
        knots
            .into_iter()
            .filter(|&t| t > interval.min() && t < interval.max()),
    );
    ends.push(interval.max());
    let mut angle = 0.0;
    for (&a, &b) in ends.iter().zip(ends.iter().skip(1)) {
        // (`None`: the span's control points are one point, which turns through nothing)
        let Some(span) = nurb.span_speed(&Extent1d::from_min_max(a, b))? else {
            continue;
        };
        let (Some(from), Some(to)) = (span.from_first_point(a)?, span.from_first_point(b)?) else {
            return Ok(None);
        };
        let [x, y, z] = span.first_point();
        let first = Point3::new(x, y, z) - center;
        let (from, to) = (
            first + Vec3::new(from[0], from[1], from[2]),
            first + Vec3::new(to[0], to[1], to[2]),
        );
        angle += det::atan2(from.cross(to).length(), from.dot(to));
    }
    Ok(Some(radius * angle))
}

// ---- LocalPropertyAnalysis --------------------------------------------------------------

/// `SmCurve::LocalPropertyAnalysis(crInterval, eCurveProperty, dGuessParameter,
/// cpdPropertyValue, cpOptVectors, rbFoundAnswer, rSolution)`: a Newton (or Brent,
/// for the minimise / maximise properties) search from `guess` on `interval` for a
/// zero of the curve property ([`CurvePropertyEfo`]), accuracy `SM_EFF_ZERO_SQ`,
/// accepted at `SM_EFF_ZERO_SQRT`. Returns whether an answer was found; then
/// `solution` is a single value at the parameter with the property value (for the
/// angle properties the signed angle, for the projected point properties the
/// projected distance). An empty `vectors` stands for `NULL`. The min / max
/// properties always report the point they stopped at. Not upstream: a projected
/// maximum is only found where the projected distance really has a maximum. When the
/// Newton search from `guess` reaches a minimum instead, or no root at all, the
/// interval is sampled for a bracketed interior maximum and that one is polished
/// ([`projected_maximum_from_samples`]); a distance largest at an end of the interval
/// is no answer (WR-768).
///
/// # Errors
///
/// `SM_ERR` when the solver fails (an evaluation error or the iteration limit);
/// `InvalidInput` for missing option vectors that the angle and projected point
/// properties read; [`SolidError::Unported`] from the evaluations.
pub fn local_property_analysis<C: CurveEvaluate + ?Sized, O: Copy>(
    k: &Kernel,
    curve: &C,
    interval: &Extent1d,
    property: CurvePropertyType,
    guess: f64,
    value: Option<f64>,
    vectors: &[Vec3],
    solution: &mut Solution<O>,
) -> Result<bool> {
    // Only PointInversion is reached by the optional finite-domain query.
    if let Some(work) = k.context.proof_work() {
        if property != CurvePropertyType::PointInversion {
            work.disable();
            return Err(work.stopped(OP_LPA));
        }
        crate::curve::curve::p3::charge_local_scalar_work(k, OP_LPA)?;
    }

    let vec = |i: usize| -> Result<Vec3> {
        vectors
            .get(i)
            .copied()
            .ok_or(SolidError::invalid_input(OP_LPA, "missing option vector"))
    };

    // construct CurveProperty evaluator object
    let opt_vectors = if vectors.is_empty() {
        None
    } else {
        Some(vectors)
    };
    let mut efo = CurvePropertyEfo::new(k, curve, property, value, opt_vectors, EFF_ZERO_SQ);

    // construct NewtonRaphson solver
    // Note, since this is a local solve, we don't want it to jump seams. [B90]
    let set_periodic = false; // IsPeriodic( crInterval );

    let mut ls = LocalSolve1d::with_interval(*interval, set_periodic);

    // select the solver and the desired accuracy.
    if property == CurvePropertyType::MinimizeFirstDerivative
        || property == CurvePropertyType::MinimizeRadiusOfCurvature
    {
        ls.set_solver_algorithm(SolverAlgorithm::BrentMinimize);
    }
    // Note: the objective functions for these two are set up with
    // the reciprocal of the property to be maximized,
    // so we minimize those functions.
    if property == CurvePropertyType::MaximizeFirstDerivative
        || property == CurvePropertyType::MaximizeRadiusOfCurvature
    {
        ls.set_solver_algorithm(SolverAlgorithm::BrentMinimize); // not MAXIMIZE.
    }

    // Set desired accuracy for very tight convergence.
    ls.set_desired_accuracy(EFF_ZERO_SQ);

    // solve with NewtonRaphson iteration
    let solved = ls.solve_it(&mut efo, guess, EFF_ZERO_SQRT);
    crate::curve::curve::p3::charge_query_work(k, Some(0), OP_LPA)?;
    let outcome = match solved {
        Ok(o) => o,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        // Something went wrong in 1d solver return error
        Err(e) => {
            return Err(Failure::new(OP_LPA, CurveFailure::LocalSolveFailed)
                .caused_by(e)
                .into_error())
        }
    };
    let mut found_t = outcome.t;

    // The projected maximum's equation is zero at every stationary point of the
    // projected distance, minima included. Only where the distance turns down is the
    // point a maximum: there the equation (the negated distance slope) has a positive
    // derivative. Not upstream, whose Newton step cannot reach a root (WR-768): with
    // the derivative corrected it reaches the nearest stationary point, whichever it
    // is, or runs off where the equation turns back between the guess and its root.
    // Either way the interval is then searched for the maximum itself.
    if property == CurvePropertyType::ProjectedPointMaximize {
        let at_maximum = outcome.found && projected_maximum_at(&mut efo, found_t)?;
        if !at_maximum {
            match projected_maximum_from_samples(k, curve, interval, vec(0)?, vec(1)?, &mut efo)? {
                Some(t) => found_t = t,
                None => return Ok(false),
            }
        }
    } else if !outcome.found {
        // A search that found nothing has no solution to report, with one exception: the
        // minimisations and maximisations stop at the extremum they reached, and their
        // `found` is decided by `|F| < acceptable_accuracy`, a test their objectives are not
        // built for (a radius of curvature or a derivative length is not near zero at an
        // extremum). For them the stop point is the solution, but only when `F` there is a
        // value the search really has: `BIG_DOUBLE` is what the objective answers where it
        // has no finite value (an uncurved piece), and a failed evaluation leaves no value
        // at all. Upstream reports the stop point whatever `ls.curr.f` holds, which on a
        // straight trim is the zero a failed evaluation left behind (#2574).
        let stops_at_its_extremum = matches!(
            property,
            CurvePropertyType::MinimizeFirstDerivative
                | CurvePropertyType::MaximizeFirstDerivative
                | CurvePropertyType::MinimizeRadiusOfCurvature
                | CurvePropertyType::MaximizeRadiusOfCurvature
        );
        let value = ls.curr.f.abs();
        if !stops_at_its_extremum || !value.is_finite() || value >= BIG_DOUBLE {
            return Ok(false);
        }
    } // end no solution check

    // else a solution was found - set the outputs
    solution.solution_type = SolutionType::SingleValue;
    *solution.start.param_mut(0)? = found_t;
    solution.start.solution_value = ls.curr.f;

    // For certain operations we need to adjust the returned solution value.
    // for min directed angle problems
    if property == CurvePropertyType::MinimizeAngleToPlane
        || property == CurvePropertyType::MinimizeDirectedAngle
        || property == CurvePropertyType::MinimizeCcwAngle
    {
        // get the solution point and the vector between it and testPoint projected to the appropriate plane
        // (status ignored upstream; passed on as the fork, tangency-labs/smlib 8311f8e)
        let found_pnt = curve.evaluate_point(k, found_t)?;
        let mut v = found_pnt - vec(0)?;
        v = vec(1)?.cross(v).cross(vec(1)?);

        // when the projected vector is not zeroLength
        if v.length_squared() > EFF_ZERO_SQ {
            v = v.unitize()?;

            // compute and save appropriate signed angle as solution value
            let cos_theta = if property == CurvePropertyType::MinimizeAngleToPlane {
                PI / 2.0 - acos(v.dot(vec(2)?).abs())
            } else {
                // SM_CP_MINIMIZE_DIRECTED_ANGLE (status ignored upstream; passed on as
                // the fork)
                let mut c = vec(1)?.ccw_angle_between(vec(2)?, v)?;
                if c > PI {
                    c = 2.0 * PI - c; // make range 0 to -180
                }
                if property == CurvePropertyType::MinimizeCcwAngle && c < 0.0 {
                    c += 2.0 * PI;
                }
                c
            };
            solution.start.solution_value = cos_theta;
        } // end nonZeroLength projected solution vector check
    } // end min directed angle problem check to set solution angle values

    // for Projected point cases
    if property == CurvePropertyType::ProjectedPointMinimize
        || property == CurvePropertyType::ProjectedPointMaximize
    {
        // get the solution point and the vector between it and testPoint projected to the appropriate plane
        let found_pnt = curve.evaluate_point(k, found_t)?;
        let v = found_pnt - vec(0)?;
        let v_proj = vec(1)?.cross(v).cross(vec(1)?);

        // set solutionValue = length projected vector
        solution.start.solution_value = v_proj.length();
    } // end projected point problem check to set solution ProjectedVector length

    Ok(true)
}

/// Whether the projected distance has a maximum at the root `t` of the
/// `ProjectedPointMaximize` equation: its derivative there, the negated second
/// derivative of half the squared distance over the tangent length, is not negative.
/// A degenerate root (a zero tangent, where the evaluator answers `F' = 0`) passes, as
/// upstream accepts it.
///
/// # Errors
///
/// `SM_ERR` when the evaluation fails; [`SolidError::Unported`] from the evaluation.
fn projected_maximum_at<C: CurveEvaluate + ?Sized>(
    efo: &mut CurvePropertyEfo<'_, C>,
    t: f64,
) -> Result<bool> {
    let mut at_root = FunctionValue::default();
    match efo.evaluate(t, &mut at_root, true) {
        Ok(()) => Ok(at_root.f_prime >= 0.0),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(e) => Err(Failure::new(OP_LPA, CurveFailure::RootNotEvaluated { t })
            .caused_by(e)
            .into_error()),
    }
}

/// The number of equal steps `projected_maximum_from_samples` cuts an interval into.
/// Its Newton polish is confined to one of them, well within the local solver's own
/// step limit of 8 percent of an interval.
const PROJECTED_MAXIMUM_STEPS: usize = 16;

/// A place `projected_maximum_from_samples` can take its maximum from: an interior
/// sample that is a root with a positive derivative, or a step bracketing a root.
enum Candidate {
    Sample(usize),
    Step(usize),
}

/// Searches `interval` for an interior maximum of the distance from `point`, seen
/// along `normal`, when a Newton search from the caller's guess did not reach one.
/// The maximum's equation `F`, the negated slope of the projected distance over the
/// tangent length, is sampled at [`PROJECTED_MAXIMUM_STEPS`] equal steps. Two kinds
/// of sample hold a maximum: an interior sample where `F` is zero with a positive
/// derivative is one already, and a step where `F` goes from negative to positive
/// brackets one (the distance rises, then falls). Among them the one that reaches
/// the largest squared distance at its samples wins. A bracketing step is polished
/// by a Newton search of `F` confined to the step, from its midpoint; when that does
/// not land on a maximum, the sign change is bisected to adjacent floating point
/// parameters. A smooth root is then found to machine precision, and a corner of the
/// distance (a polyline vertex, where `F` jumps from negative to positive without a
/// root) is placed at its parameter: its slope turns from rising to falling there,
/// which is a maximum.
///
/// `None` when no sample or step holds a maximum: the distance is largest at an end
/// of the interval, which is no root. The ends themselves are never answers, and a
/// zero tangent (where the evaluator answers `F = 0`, `F' = 0`) is no sample maximum.
///
/// # Errors
///
/// `SM_ERR` when the solver fails; [`SolidError::Unported`] from the evaluations.
/// A sample the evaluator cannot produce takes no part in a bracket, and a failed
/// evaluation during the bisection ends the search with `None`.
fn projected_maximum_from_samples<C: CurveEvaluate + ?Sized>(
    k: &Kernel,
    curve: &C,
    interval: &Extent1d,
    point: Vec3,
    normal: Vec3,
    efo: &mut CurvePropertyEfo<'_, C>,
) -> Result<Option<f64>> {
    let (a, b) = (interval.min(), interval.max());
    let length = b - a;
    if !length.is_finite() || length <= 0.0 {
        return Ok(None);
    }
    let at = |i: usize| a + length * (i as f64 / PROJECTED_MAXIMUM_STEPS as f64);

    // Each sample: the equation and its derivative, and the squared projected distance.
    let mut samples: [Option<(FunctionValue, f64)>; PROJECTED_MAXIMUM_STEPS + 1] =
        [const { None }; PROJECTED_MAXIMUM_STEPS + 1];
    for (i, sample) in samples.iter_mut().enumerate() {
        let t = at(i);
        let mut value = FunctionValue::default();
        let p = match efo.evaluate(t, &mut value, false) {
            Ok(()) => curve.evaluate_point(k, t),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => Err(e),
        };
        match p {
            Ok(p) if value.f.is_finite() && value.f_prime.is_finite() => {
                let d = normal.cross(p - point).cross(normal).length_squared();
                *sample = Some((value, d));
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            _ => {}
        }
    }

    // The candidates, each with the squared distance it reaches.
    let mut best: Option<(Candidate, f64)> = None;
    for (i, sample) in samples.iter().enumerate() {
        let interior = i > 0 && i < PROJECTED_MAXIMUM_STEPS;
        if let Some((value, d)) = sample {
            if interior
                && value.f == 0.0
                && value.f_prime > 0.0
                && best.as_ref().is_none_or(|(_, reach)| *d > *reach)
            {
                best = Some((Candidate::Sample(i), *d));
            }
        }
    }
    for (i, pair) in samples.windows(2).enumerate() {
        let [Some((lower, d_lower)), Some((upper, d_upper))] = pair else {
            continue;
        };
        let reach = d_lower.max(*d_upper);
        if lower.f < 0.0
            && upper.f > 0.0
            && best
                .as_ref()
                .is_none_or(|(_, best_reach)| reach > *best_reach)
        {
            best = Some((Candidate::Step(i), reach));
        }
    }
    let i = match best {
        None => return Ok(None),
        Some((Candidate::Sample(i), _)) => return Ok(Some(at(i))),
        Some((Candidate::Step(i), _)) => i,
    };

    // Newton inside the bracketing step.
    let (mut lower, mut upper) = (at(i), at(i + 1));
    let mut ls = LocalSolve1d::with_interval(Extent1d::from_min_max(lower, upper), false);
    ls.set_desired_accuracy(EFF_ZERO_SQ);
    let outcome = match ls.solve_it(efo, 0.5 * (lower + upper), EFF_ZERO_SQRT) {
        Ok(o) => o,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(e) => {
            return Err(Failure::new(OP_LPA, CurveFailure::LocalSolveFailed)
                .caused_by(e)
                .into_error())
        }
    };
    if outcome.found && projected_maximum_at(efo, outcome.t)? {
        return Ok(Some(outcome.t));
    }

    // Else bisect the sign change down to adjacent parameters: a smooth root to
    // machine precision, or the parameter of a corner.
    loop {
        let mid = 0.5 * (lower + upper);
        if mid <= lower || mid >= upper {
            break;
        }
        let mut value = FunctionValue::default();
        match efo.evaluate(mid, &mut value, false) {
            Ok(()) if value.f.is_finite() => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            _ => return Ok(None),
        }
        if value.f < 0.0 {
            lower = mid;
        } else if value.f > 0.0 {
            upper = mid;
        } else {
            return Ok((value.f_prime >= 0.0).then_some(mid));
        }
    }
    Ok(Some(upper))
}

// ---- SmCCIntersectENFO::Evaluate ---------------------------------------------------------

impl<C1: CurveEvaluate + ?Sized, C2: CurveEvaluate + ?Sized> CcIntersectEnfo<'_, C1, C2> {
    /// `SmCCIntersectENFO::Evaluate`: at `x = [t1, t2]`, `F = [gap . u1, gap . u2]`
    /// with `gap = C1 - C2` and the unit tangents `u` ([`unitize_tangent`]; the
    /// Jacobian's second order terms limited to half the first order ones), or the
    /// tangent intersection equations ([`CcTangentIntEnfo::static_evaluate`], status
    /// ignored) when the gap is below `0.1` and the tangents are parallel within
    /// 0.001 degree. Records the gap length as the solution size. Returns
    /// `rbFoundAnswer` (false).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for `x` or `f` shorter than 2 (upstream asserts their size);
    /// those of the evaluations and of the Jacobian writes.
    pub fn evaluate_equations(
        &mut self,
        k: &Kernel,
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        let (Some(&x0), Some(&x1)) = (x.first(), x.get(1)) else {
            return Err(SolidError::invalid_input(OP_CCI, "need two parameters"));
        };
        if f.len() < 2 {
            return Err(SolidError::invalid_input(
                OP_CCI,
                "need two function values",
            ));
        }

        // init output
        let mut found = false;

        // Evaluate both curves; need two derivatives.
        let pvv1: [Vec3; 3] = eval_n(k, self.curve1, x0, 2, true, true)?; // nonZeroTangent values
        let pvv2: [Vec3; 3] = eval_n(k, self.curve2, x1, 2, true, true)?; // nonZeroTangent values

        // get the gap - save the SolutionSize
        let gap_vec = pvv1[0] - pvv2[0];
        self.solution_size = gap_vec.length();
        self.scaled_zero =
            EFF_ZERO * (1.0 + max2(pvv1[0].max_dimension(), pvv2[0].max_dimension()));

        // Check for nearby tangent intersection cases - this allows
        // large near-maximum conditions to 'fall off' the hill. [B98 B115 B567]
        let switch_to_tan_fcns = true;

        let ang_lim_deg = 0.001; // See note above.
        let dist_lim_sq = 0.01;
        let is_tangent = switch_to_tan_fcns
            && gap_vec.length_squared() < dist_lim_sq
            && pvv1[1].is_parallel_to(pvv2[1], ang_lim_deg);

        // when near a tangent curve/curve intersection
        if is_tangent {
            // switch to the TangentIntersection Solver Objective Functions
            // (status ignored upstream; passed on as the fork, tangency-labs/smlib
            // 8311f8e)
            found = CcTangentIntEnfo::static_evaluate(k, self.curve1, self.curve2, x, f, jacobian)?;
        } else {
            // the usual case, not tangent.
            // Get the unitized derivatives.
            let (c1_t_unit, _) = unitize_tangent(pvv1, -gap_vec);
            let (c2_t_unit, _) = unitize_tangent(pvv2, gap_vec);

            // Function values:
            if let [f0, f1, ..] = f {
                *f0 = gap_vec.dot(c1_t_unit);
                *f1 = gap_vec.dot(c2_t_unit);
            }

            // Derivatives:
            if let Some(j) = jacobian {
                // Deriv of the unitized C_t  ( C_t / || C_t || )
                let c1_t_unit_t = pvv1[1].unitized_derivative(pvv1[2]);
                let c2_t_unit_t = pvv2[1].unitized_derivative(pvv2[2]);

                let term11 = pvv1[1].dot(c1_t_unit);
                let mut term12 = gap_vec.dot(c1_t_unit_t);
                let term21 = -pvv2[1].dot(c2_t_unit);
                let mut term22 = gap_vec.dot(c2_t_unit_t);

                if term12 < -term11 / 2.0 {
                    // note, dTerm11 > 0 always
                    term12 = -term11 / 2.0;
                }
                if term22 > -term21 / 2.0 {
                    // note, dTerm21 < 0 always
                    term22 = -term21 / 2.0;
                }
                j.set_at(0, 0, term11 + term12)?;
                j.set_at(0, 1, -pvv2[1].dot(c1_t_unit))?;
                j.set_at(1, 0, pvv1[1].dot(c2_t_unit))?;
                j.set_at(1, 1, term21 + term22)?;
            }
        } // end not near tangent branch

        Ok(found)
    }
}

// ---- SmFindCCNormalENFO::Evaluate --------------------------------------------------------

impl<C1: CurveEvaluate + ?Sized, C2: CurveEvaluate + ?Sized> FindCcNormalEnfo<'_, C1, C2> {
    /// `SmFindCCNormalENFO::Evaluate`: the curve/curve extremum equations of the
    /// solver operation at `x = [t1, t2]` (normalise / minimise / maximise by
    /// default: both tangents perpendicular to the gap; projected tangency, projected
    /// and directed min / max, at distance, signed pivot and surface projected
    /// intersection have their own equations, see upstream). Counts the evaluations
    /// with a Jacobian; on the first one (and from then on once triggered) a gap
    /// below the squared tolerance is moved off by a unit curvature vector. Returns
    /// `rbFoundAnswer`: the (projected) gap or its projections on both tangents are
    /// below the squared tolerance (normalise and projected min / max only).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for (nearly) zero tangents, a missing option vector where upstream
    /// checks it, a projected gap below the tolerance (projected tangency) or a
    /// second curve that is not a curve on a surface (surface projected
    /// intersection); `InvalidInput` for `x` or `f`
    /// shorter than 2 and for a missing pivot point (signed pivot, which upstream
    /// reads unchecked); those of the evaluations and of the Jacobian writes.
    #[allow(clippy::too_many_lines)] // one upstream function, one branch per operation
    pub fn evaluate_equations(
        &mut self,
        k: &Kernel,
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        let (Some(&x0), Some(&x1)) = (x.first(), x.get(1)) else {
            return Err(SolidError::invalid_input(OP_NORMAL, "need two parameters"));
        };
        if f.len() < 2 {
            return Err(SolidError::invalid_input(
                OP_NORMAL,
                "need two function values",
            ));
        }
        let opt_vec = |i: usize| -> Result<Vec3> {
            self.opt_vectors
                .and_then(|v| v.get(i).copied())
                .ok_or_else(|| {
                    SolidError::curve(
                        OP_NORMAL,
                        CurveFailure::PropertyOptionMissing {
                            option: PropertyOption::Vectors,
                        },
                    )
                })
        };

        // count iterations
        if jacobian.is_some() {
            self.count += 1;
        }

        // init output
        let mut found = false;

        // curve evals
        let pvv1: [Vec3; 3] = eval_n(k, self.curve1, x0, 2, true, true)?; // this curve  nonZeroTangent values
        let pvv2: [Vec3; 3] = eval_n(k, self.curve2, x1, 2, true, true)?; // other curve nonZeroTangent values

        // curve/curve distance
        let mut vec_f_minus_g = pvv1[0] - pvv2[0];

        // failure - zero length tangents
        let tan_len_sq1 = pvv1[1].length_squared();
        let tan_len_sq2 = pvv2[1].length_squared();

        if tan_len_sq1 < EFF_ZERO_SQ || tan_len_sq2 < EFF_ZERO_SQ {
            let t = if tan_len_sq1 < EFF_ZERO_SQ { x0 } else { x1 };
            return Err(SolidError::curve(
                OP_NORMAL,
                CurveFailure::ZeroTangent { t },
            ));
        }

        // Try a little trick here if the distance between them
        // gets very small.  Try to translate a curve by its
        // curvature vector in the appropriate direction.
        if (self.count == 1 || self.step_back)
            && vec_f_minus_g.length_squared() < self.squared_tolerance
            && self.solver_operation != SolverOperation::AtDistance
            && self.solver_operation != SolverOperation::ProjectedTangency
        {
            self.step_back = true;
            let mut trans = Vec3::new(0.0, 0.0, 0.0);

            // curve 1 curvature
            let pv = geom3(k, self.curve1, x0)?;
            // (Unitize statuses ignored upstream; passed on as the fork,
            // tangency-labs/smlib 8311f8e)
            if pv[2].length_squared() > EFF_ZERO_SQ {
                trans = pv[2].unitize()?;
            } else {
                // curve 2 curvature
                let pv = geom3(k, self.curve2, x1)?;
                if pv[2].length_squared() > EFF_ZERO_SQ {
                    trans = pv[2].unitize()?;
                }
            }

            if trans.dot(vec_f_minus_g) >= 0.0 {
                vec_f_minus_g = pvv1[0] + trans - pvv2[0];
            } else {
                vec_f_minus_g = pvv1[0] - trans - pvv2[0];
            }
        } // end m_lCount == 1 || m_bStepBack check

        let zero_vec = Vec3::new(0.0, 0.0, 0.0);
        let values: [f64; 2];
        let mut jac: Option<[[f64; 2]; 2]> = None;
        let want_jac = jacobian.is_some();

        match self.solver_operation {
            SolverOperation::ProjectedTangency => {
                let n = opt_vec(0)?;
                // fun[0] = (f' x v) . (f' x v)
                // fun[1] = (g' x v) . (g' x v)
                let fp = n.cross(pvv1[1]).cross(n);
                let fpp = n.cross(pvv1[2]).cross(n);
                let gp = n.cross(pvv2[1]).cross(n);
                let gpp = n.cross(pvv2[2]).cross(n);
                let v = n.cross(vec_f_minus_g).cross(n);

                // If projection of vector between curves is too small just error out
                if v.length_squared() < self.squared_tolerance {
                    return Err(SolidError::curve(
                        OP_NORMAL,
                        CurveFailure::FunctionUndefined {
                            t: x0,
                            why: FunctionGap::ProjectedGapShort,
                        },
                    ));
                }

                let f0 = fp.cross(v);
                let f1 = gp.cross(v);
                let f0df = fp.derivative_of_cross_product(v, fpp, fp);
                let f0dg = fp.derivative_of_cross_product(v, zero_vec, -gp);
                let f1df = gp.derivative_of_cross_product(v, zero_vec, fp);
                let f1dg = gp.derivative_of_cross_product(v, gpp, -gp);

                if want_jac {
                    jac = Some([
                        [2.0 * f0.dot(f0df), 2.0 * f0.dot(f0dg)],
                        [2.0 * f1.dot(f1df), 2.0 * f1.dot(f1dg)],
                    ]);
                }

                values = [f0.dot(f0), f1.dot(f1)];
            } // end SM_SO_PROJECTED_TANGENCY

            SolverOperation::ProjectedMinimize | SolverOperation::ProjectedMaximize => {
                let n = opt_vec(0)?;
                // fun[0] = |f'| . v ; fun[1] = |g'| . v (unit projected tangents)
                let v = n.cross(vec_f_minus_g).cross(n);
                let fp = n.cross(pvv1[1]).cross(n);
                let fpp = n.cross(pvv1[2]).cross(n);
                let gp = n.cross(pvv2[1]).cross(n);
                let gpp = n.cross(pvv2[2]).cross(n);

                let v_dot_v = v.dot(v);
                let v_dot_fp = v.dot(fp);
                let v_dot_fpp = v.dot(fpp);
                let v_dot_gp = v.dot(gp);
                let v_dot_gpp = v.dot(gpp);
                let fp_dot_fp = fp.dot(fp);
                let fp_dot_fpp = fp.dot(fpp);
                let fp_dot_gp = fp.dot(gp);
                let gp_dot_gp = gp.dot(gp);
                let gp_dot_gpp = gp.dot(gpp);
                let fp_len = sqrt(fp_dot_fp);
                let gp_len = sqrt(gp_dot_gp);

                if want_jac {
                    // projected tangent might be zero
                    let row0 = if fp_len > EFF_ZERO {
                        [
                            ((v_dot_fpp + fp_dot_fp) * fp_len - (v_dot_fp * fp_dot_fpp) / fp_len)
                                / fp_dot_fp,
                            -fp_dot_gp / fp_len,
                        ]
                    } else {
                        [0.0, 0.0]
                    };

                    // projected tangent might be zero
                    let row1 = if gp_len > EFF_ZERO {
                        [
                            fp_dot_gp / gp_len,
                            ((v_dot_gpp - gp_dot_gp) * gp_len - (v_dot_gp * gp_dot_gpp) / gp_len)
                                / gp_dot_gp,
                        ]
                    } else {
                        [0.0, 0.0]
                    };
                    jac = Some([row0, row1]);
                }

                // fun[0] = f'(v), fun[1] = g'(v)
                values = [
                    if fp_len > EFF_ZERO {
                        fp.dot(v) / fp_len
                    } else {
                        0.0
                    },
                    if gp_len > EFF_ZERO {
                        gp.dot(v) / gp_len
                    } else {
                        0.0
                    },
                ];

                if v_dot_v < self.squared_tolerance {
                    found = true;
                } else {
                    let proj_dist_squared1 = (values[0] * values[0]) / v_dot_v;
                    let proj_dist_squared2 = (values[1] * values[1]) / v_dot_v;

                    if proj_dist_squared1 < self.squared_tolerance
                        && proj_dist_squared2 < self.squared_tolerance
                    {
                        found = true;
                    }
                }
            } // end SM_SO_PROJECTED_MINIMIZE or SM_SO_PROJECTED_MAXIMIZE

            SolverOperation::SignedDirectedMinimize
            | SolverOperation::DirectedMinimize
            | SolverOperation::DirectedMaximize => {
                let n = opt_vec(0)?;
                let dir = opt_vec(1)?;
                // fun[0] = (f' x N) . g'
                // fun[1] = (f-g) . V
                let vec_f_minus_g_local = pvv1[0] - pvv2[0];
                let v = dir.cross(n);
                let fpxn = pvv1[1].cross(n);

                if want_jac {
                    let fpxnp = pvv1[1].derivative_of_cross_product(n, pvv1[2], zero_vec);
                    jac = Some([
                        [fpxnp.dot(pvv2[1]), fpxn.dot(pvv2[2])],
                        [pvv1[1].dot(v), -pvv2[1].dot(v)],
                    ]);
                }

                values = [fpxn.dot(pvv2[1]), vec_f_minus_g_local.dot(v)];
            } // end SM_SO_SIGNED_DIRECTED_MINIMIZE or SM_SO_DIRECTED_MINIMIZE or SM_SO_DIRECTED_MAXIMIZE

            SolverOperation::AtDistance => {
                // fun[0] = g'/|g'| . (g-f)
                // fun[1] = (g-f)^2 - c^2
                let vec_g_minus_f = pvv2[0] - pvv1[0];

                // (both squared lengths are at least SM_EFF_ZERO_SQ, checked above, the bound
                // under which Unitize fails, so the tangents unitize)
                let _ufp = pvv1[1].unitize_or_z();
                let ugp = pvv2[1].unitize_or_z();
                let _ufpp = pvv1[1].unitized_derivative(pvv1[2]);
                let ugpp = pvv2[1].unitized_derivative(pvv2[2]);

                if want_jac {
                    jac = Some([
                        [
                            -ugp.dot(pvv1[1]),
                            ugpp.dot(vec_g_minus_f) + ugp.dot(pvv2[1]),
                        ],
                        [
                            -2.0 * pvv1[1].dot(vec_g_minus_f),
                            2.0 * pvv2[1].dot(vec_g_minus_f),
                        ],
                    ]);
                }

                // function values
                values = [
                    ugp.dot(vec_g_minus_f),
                    vec_g_minus_f.dot(vec_g_minus_f) - self.squared_at_distance,
                ];
            } // end SM_SO_AT_DISTANCE

            SolverOperation::SignedPivotMinimize => {
                // (upstream reads the vectors without a NULL check)
                let vecs = self.opt_vectors.ok_or(SolidError::invalid_input(
                    OP_NORMAL,
                    "signed pivot needs the option vectors",
                ))?;
                let (Some(&n), Some(&pivot)) = (vecs.first(), vecs.get(1)) else {
                    return Err(SolidError::invalid_input(
                        OP_NORMAL,
                        "signed pivot needs the option vectors",
                    ));
                };
                let fp = n.cross(pvv1[1]).cross(n);
                let fpp = n.cross(pvv1[2]).cross(n);
                let gp = n.cross(pvv2[1]).cross(n);
                let gpp = n.cross(pvv2[2]).cross(n);
                // (statuses ignored upstream; passed on as the fork, tangency-labs/smlib
                // 8311f8e)
                let ufp = fp.unitize()?;
                let ugp = gp.unitize()?;
                let piv_f = n.cross(pvv1[0] - pivot).cross(n);
                let piv_g = n.cross(pvv2[0] - pivot).cross(n);
                let mut sign = 1.0;
                if fp.dot(piv_f) * gp.dot(piv_g) < 0.0 {
                    // Flip the tangent vector so that two tangents point to same 'side'
                    sign = -1.0;
                }
                let ufpp = fp.unitized_derivative(fpp);
                let ugpp = gp.unitized_derivative(gpp);
                if want_jac {
                    jac = Some([
                        [2.0 * piv_f.dot(fp), -2.0 * piv_g.dot(gp)],
                        [
                            fp.dot(ufp) + piv_f.dot(ufpp),
                            -sign * (gp.dot(ugp) + piv_g.dot(ugpp)),
                        ],
                    ]);
                }

                // Compute function values
                values = [
                    piv_f.dot(piv_f) - piv_g.dot(piv_g),
                    piv_f.dot(ufp) - sign * piv_g.dot(ugp),
                ];
            } // end SM_SO_SIGNED_PIVOT_MINIMIZE

            SolverOperation::SurfaceProjectedIntersect => {
                let Some(crv_on_surf) = self.curve2.as_crv_on_surf() else {
                    return Err(SolidError::curve(
                        OP_NORMAL,
                        CurveFailure::SecondCurveNotOnSurface,
                    ));
                };

                let ct = pvv1[1];
                let ss = pvv2[1]; // deriv of 3-d surface curve w.r.t. s

                let gap = -vec_f_minus_g;

                // Surface quantities (status ignored upstream; this and the
                // unitizations below are passed on as the fork, tangency-labs/smlib
                // 8311f8e)
                let (u_ders, v_ders) =
                    crv_on_surf.evaluate_surface_1st_deriv_derivs(k, x1, false)?;
                let [su, sus] = u_ders;
                let [sv, svs] = v_ders;

                // Unitize derivatives (statuses ignored upstream):
                let su_unit = su.unitize()?;
                let su_unit_s = su.unitized_derivative(sus);
                let sv_unit = sv.unitize()?;
                let sv_unit_s = sv.unitized_derivative(svs);

                // Compute function values
                values = [gap.dot(su_unit), gap.dot(sv_unit)];

                if want_jac {
                    jac = Some([
                        [-ct.dot(su_unit), ss.dot(su_unit) + gap.dot(su_unit_s)],
                        [-ct.dot(sv_unit), ss.dot(sv_unit) + gap.dot(sv_unit_s)],
                    ]);
                }
            } // end SM_SO_SURFACE_PROJECTED_INTERSECT

            _ => {
                // use normalization function
                // fun[0] = f'(f-g)
                // fun[1] = g'(f-g)
                if want_jac {
                    let j01 = -pvv1[1].dot(pvv2[1]);
                    jac = Some([
                        [pvv1[2].dot(vec_f_minus_g) + pvv1[1].dot(pvv1[1]), j01],
                        [-j01, pvv2[2].dot(vec_f_minus_g) - pvv2[1].dot(pvv2[1])],
                    ]);
                }

                values = [pvv1[1].dot(vec_f_minus_g), pvv2[1].dot(vec_f_minus_g)];

                if vec_f_minus_g.length_squared() < self.squared_tolerance {
                    found = true;
                } else {
                    let proj_dist_squared1 =
                        (values[0] * values[0]) / vec_f_minus_g.length_squared();
                    let proj_dist_squared2 =
                        (values[1] * values[1]) / vec_f_minus_g.length_squared();

                    if proj_dist_squared1 < self.squared_tolerance
                        && proj_dist_squared2 < self.squared_tolerance
                    {
                        found = true;
                    }
                }
            } // end default
        } // end switch on m_eSolverOperation

        if let (Some(j), Some(m)) = (jacobian, jac) {
            for (r, row) in m.iter().enumerate() {
                for (c, &v) in row.iter().enumerate() {
                    j.set_at(r, c, v)?;
                }
            }
        }
        if let [f0, f1, ..] = f {
            *f0 = values[0];
            *f1 = values[1];
        }

        // all done
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::hermite_curve::HermiteCurve;
    use crate::geom::local_solve_nd::EvalNFunctions;
    use crate::nurbs::b_spline_curve::NurbCircleParam;
    use crate::nurbs::nurbs_crv::allocate_nurb_curve;

    /// A degree 1 B-spline from `a` to `b`.
    fn bseg(a: [f64; 3], b: [f64; 3]) -> Curve {
        let mut cur = allocate_nurb_curve(1, 1, 3).unwrap();
        for (d, s) in cur.cpts_mut().iter_mut().zip([a, b]) {
            d.x = s[0];
            d.y = s[1];
            d.z = s[2];
            d.w = -f64::MAX;
        }
        cur.knots_mut().copy_from_slice(&[0.0, 0.0, 1.0, 1.0]);
        Curve::from(BSplineCurve::from_nurb(cur, 3, false))
    }

    fn hermite(p1: [f64; 3], d1: [f64; 3], p2: [f64; 3], d2: [f64; 3]) -> Curve {
        Curve::from(HermiteCurve::new(
            Vec3::from_array(p1),
            Vec3::from_array(d1),
            Vec3::from_array(p2),
            Vec3::from_array(d2),
            3,
        ))
    }

    fn arc(radius: f64, a0: f64, a1: f64) -> Curve {
        let frame = Axis2Placement::new(
            Vec3::new(1.0, 2.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        Curve::from(
            BSplineCurve::create_circle_segment(
                3,
                &frame,
                radius,
                a0,
                a1,
                NurbCircleParam::Quadratic,
            )
            .unwrap(),
        )
    }

    /// A curve that cannot be evaluated: a B-spline without its NURB.
    fn unevaluable() -> Curve {
        Curve::from(BSplineCurve::new(3))
    }

    #[test]
    fn issue_2009_unevaluable_curve_is_kept_by_cleanup() {
        // tangency-labs/smlib 8311f8e (SmCurve::CrvsCleanup): a curve that cannot be
        // evaluated is not shown tiny, it is kept; upstream compares unset points,
        // which coincide, and removes it.
        let on = Kernel::default();
        let mut b = vec![unevaluable(), bseg([0.0; 3], [1.0, 0.0, 0.0])];
        let r_on = crvs_cleanup(&on, &mut b, 1e-3).unwrap();
        assert_eq!((r_on.removed, b.len()), (0, 2));
    }

    #[test]
    fn issue_2009_unevaluable_curves_are_not_duplicates() {
        // tangency-labs/smlib 8311f8e (SmCurve::RemoveDuplicateCurves): points that
        // cannot be evaluated do not show a duplicate; upstream compares unset points
        // and drops the second curve.
        let on = Kernel::default();
        let mut b = vec![Some(unevaluable()), Some(unevaluable())];
        assert_eq!(remove_duplicate_curves(&on, &mut b).unwrap().len(), 2);
    }

    #[test]
    fn issue_2009_unevaluable_curve_is_not_linear_arc_or_line() {
        // tangency-labs/smlib 8311f8e (IsLinear, IsArc, IsLine): a curve that cannot
        // be evaluated is shown none of these.
        let k = &Kernel::default();
        let c = unevaluable();
        assert!(!c.is_linear(k, 1e-6, false).unwrap().linear);
        assert!(is_arc_base(k, &c, |_, _| Ok(false), 10, 1e-6)
            .unwrap()
            .is_none());
        assert!(curve_is_line_base(k, &c, 5, 1e-6).unwrap().is_none());
    }

    #[test]
    fn issue_2009_unevaluable_end_length_is_passed_on() {
        // tangency-labs/smlib 8311f8e (SmCurve::Length): the end-point distance of a
        // curve that does not tessellate passes on its evaluations; upstream measures
        // between unset points.
        let on = Kernel::default();
        let c = unevaluable();
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        assert!(c.length(&on, &ivl, 1e-6).is_err());
    }

    #[test]
    fn cleanup_removes_tiny_curves() {
        let k = Kernel::default();
        let mut curves = vec![
            bseg([0.0, 0.0, 0.0], [5.0, 0.0, 0.0]),
            bseg([5.0, 0.0, 0.0], [5.0, 1e-4, 0.0]),
            bseg([5.0, 0.0, 0.0], [5.0, 3.0, 0.0]),
        ];
        let r = crvs_cleanup(&k, &mut curves, 1e-3).unwrap();
        assert_eq!(r.removed, 1);
        assert_eq!(r.origin, vec![0, 2]);
        assert_eq!(curves.len(), 2);
    }

    #[test]
    fn duplicates_are_removed() {
        let k = &Kernel::default();
        let mut curves = vec![
            Some(bseg([0.0; 3], [1.0, 0.0, 0.0])),
            None,
            Some(bseg([0.0; 3], [1.0, 0.0, 0.0])),
            Some(bseg([0.0; 3], [0.0, 1.0, 0.0])),
        ];
        let origin = remove_duplicate_curves(k, &mut curves).unwrap();
        assert_eq!(origin, vec![0, 3]);
        assert_eq!(curves.len(), 2);
        let mut single = vec![None];
        assert_eq!(remove_duplicate_curves(k, &mut single).unwrap(), vec![0]);
        assert_eq!(single.len(), 1);
    }

    #[test]
    fn arc_and_line_recognition() {
        let k = &Kernel::default();
        let c = arc(3.0, 0.0, 90.0);
        let (frame, r, s, e) = c.is_arc(k, 5, 1e-9).unwrap().unwrap();
        assert!((r - 3.0).abs() < 1e-9);
        assert!(frame.origin().distance(Vec3::new(1.0, 2.0, 0.0)) < 1e-9);
        assert_eq!(s, 0.0);
        assert!((e - 90.0).abs() < 1e-6, "{e}");
        let l = bseg([0.0; 3], [2.0, 1.0, 0.0]);
        assert!(l.is_arc(k, 5, 1e-9).unwrap().is_none());
        assert!(l.is_line(k, 5, 1e-9).unwrap().is_some());
        assert!(c.is_line(k, 5, 1e-9).unwrap().is_none());
    }

    #[test]
    fn periodicity_and_domain_boundary() {
        let k = &Kernel::default();
        let full = arc(2.0, 0.0, 360.0);
        assert!(full.is_periodic(k, &full.natural_interval()).unwrap());
        let half = arc(2.0, 0.0, 180.0);
        assert!(!half.is_periodic(k, &half.natural_interval()).unwrap());
        let domain = Extent2d::from_bounds(-5.0, -3.0, 5.0, 3.0);
        let edge = bseg([-5.0, -3.0, 0.0], [-5.0, 3.0, 0.0]);
        assert_eq!(
            edge.is_domain_boundary(k, &domain, 1e-12).unwrap(),
            SurfParamType::UMin
        );
        let inner = bseg([0.0, -3.0, 0.0], [0.0, 3.0, 0.0]);
        assert_eq!(
            inner.is_domain_boundary(k, &domain, 1e-12).unwrap(),
            SurfParamType::Neither
        );
    }

    #[test]
    fn length_of_linear_and_curved_spans() {
        let k = Kernel::default();
        let l = bseg([0.0; 3], [3.0, 4.0, 0.0]);
        let len = l
            .length(&k, &Extent1d::from_min_max(0.0, 1.0), 1e-8)
            .unwrap();
        assert!((len - 5.0).abs() < 1e-12);
        // a degenerate interval: the end point distance
        let h = hermite([0.0; 3], [1.0, 1.0, 0.0], [1.0, 0.0, 0.0], [1.0, -1.0, 0.0]);
        let r = h.length(&k, &Extent1d::from_min_max(0.5, 0.5), 1e-8);
        assert_eq!(r.unwrap(), 0.0);
        let c = arc(1.0, 0.0, 90.0);
        let length = c.length(&k, &c.natural_interval(), 1e-8).unwrap();
        assert!((length - core::f64::consts::FRAC_PI_2).abs() < 1e-8);
    }

    /// The parabola `(2t, 4t(1 - t))` seen from `P = (1, 0.2)` along `z`: its apex
    /// `t = 0.5` is a maximum of the projected distance (0.8) and `t = 0.5 +- 0.274` are
    /// minima. A projected maximum search finds the apex from a guess on its side, and
    /// still finds it from a guess that Newton takes to a minimum. On a segment, whose
    /// only stationary point is a minimum, it finds nothing.
    #[test]
    fn projected_maximum_is_a_maximum_of_the_projected_distance() {
        let k = &Kernel::default();
        let parabola = hermite([0.0; 3], [2.0, 4.0, 0.0], [2.0, 0.0, 0.0], [2.0, -4.0, 0.0]);
        let vectors = [Vec3::new(1.0, 0.2, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        for guess in [0.45, 0.75] {
            let mut sol: Solution<()> = Solution::new();
            let found = local_property_analysis(
                k,
                &parabola,
                &ivl,
                CurvePropertyType::ProjectedPointMaximize,
                guess,
                None,
                &vectors,
                &mut sol,
            )
            .unwrap();
            assert!(found, "from {guess}");
            assert!(
                (sol.start.param(0).unwrap() - 0.5).abs() < 1e-7,
                "from {guess}"
            );
            assert!(
                (sol.start.solution_value - 0.8).abs() < 1e-7,
                "from {guess}"
            );
        }

        let segment = bseg([0.0; 3], [2.0, 0.0, 0.0]);
        let mut sol: Solution<()> = Solution::new();
        let found = local_property_analysis(
            k,
            &segment,
            &ivl,
            CurvePropertyType::ProjectedPointMaximize,
            0.4,
            None,
            &vectors,
            &mut sol,
        )
        .unwrap();
        assert!(
            !found,
            "a segment's stationary point is its nearest point, no maximum"
        );

        // The polyline (0, 0), (1, 1), (2, 0) seen from (1, -1): the distance has a
        // corner maximum at its vertex, t = 0.5, where F jumps without a root.
        let mut cur = allocate_nurb_curve(2, 1, 4).unwrap();
        for (d, s) in cur
            .cpts_mut()
            .iter_mut()
            .zip([[0.0, 0.0], [1.0, 1.0], [2.0, 0.0]])
        {
            d.x = s[0];
            d.y = s[1];
            d.z = 0.0;
            d.w = -f64::MAX;
        }
        cur.knots_mut().copy_from_slice(&[0.0, 0.0, 0.5, 1.0, 1.0]);
        let polyline = Curve::from(BSplineCurve::from_nurb(cur, 3, false));
        let vectors = [Vec3::new(1.0, -1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let mut sol: Solution<()> = Solution::new();
        let found = local_property_analysis(
            k,
            &polyline,
            &ivl,
            CurvePropertyType::ProjectedPointMaximize,
            0.2,
            None,
            &vectors,
            &mut sol,
        )
        .unwrap();
        assert!(found, "a corner maximum is found");
        assert!((sol.start.param(0).unwrap() - 0.5).abs() <= 1e-15);
        assert!((sol.start.solution_value - 2.0).abs() < 1e-9);
    }

    #[test]
    fn point_inversion_and_plane_guess() {
        let k = &Kernel::default();
        let h = hermite([0.0; 3], [3.0, 3.0, 0.0], [4.0, 0.0, 0.0], [3.0, -3.0, 0.0]);
        let mut sol: Solution<()> = Solution::new();
        let target = h.evaluate_point(k, 0.3).unwrap();
        let found = local_property_analysis(
            k,
            &h,
            &Extent1d::from_min_max(0.0, 1.0),
            CurvePropertyType::PointInversion,
            0.5,
            None,
            &[target],
            &mut sol,
        )
        .unwrap();
        assert!(found);
        assert!((sol.start.param(0).unwrap() - 0.3).abs() < 1e-7);
        // a plane nearly tangent at the apex of the hermite: no extra guess for a
        // perpendicular crossing
        let g = find_additional_cp_guess(
            k,
            &h,
            &Extent1d::from_min_max(0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            0.5,
        )
        .unwrap();
        assert!(g.is_none());
    }

    #[test]
    fn curve_curve_equations() {
        let k = &Kernel::default();
        let a = bseg([0.0, 0.0, 0.0], [2.0, 0.0, 0.0]);
        let b = bseg([1.0, -1.0, 0.0], [1.0, 1.0, 0.0]);
        let mut e = CcIntersectEnfo::new(k, &a, &b, EFF_ZERO_SQ);
        let mut f = [9.0; 2];
        let mut j = Matrix::new(2, 2);
        assert!(!e.evaluate(&[0.5, 0.5], &mut f, Some(&mut j)).unwrap());
        assert!(f[0].abs() < 1e-15 && f[1].abs() < 1e-15);
        assert!(e.is_converged());
        let mut n = FindCcNormalEnfo::new(k, &a, &b, 1e-12, 0.0, SolverOperation::Normalize, None);
        let mut f = [9.0; 2];
        assert!(n.evaluate_equations(k, &[0.25, 0.5], &mut f, None).is_ok());
        assert_eq!(n.count, 0);
        assert!(n
            .evaluate_equations(k, &[0.25, 0.5], &mut f, Some(&mut j))
            .is_ok());
        assert_eq!(n.count, 1);
        // a missing pivot point is invalid input, a missing plane normal SM_ERR
        let mut p = FindCcNormalEnfo::new(
            k,
            &a,
            &b,
            1e-12,
            0.0,
            SolverOperation::SignedPivotMinimize,
            None,
        );
        assert!(matches!(
            p.evaluate_equations(k, &[0.25, 0.5], &mut f, None),
            Err(SolidError::InvalidInput { .. })
        ));
        let mut q = FindCcNormalEnfo::new(
            k,
            &a,
            &b,
            1e-12,
            0.0,
            SolverOperation::ProjectedMinimize,
            None,
        );
        assert!(matches!(
            q.evaluate_equations(k, &[0.25, 0.5], &mut f, None),
            Err(e) if crate::error::upstream_status(&e).is_some()
        ));
    }

    #[test]
    fn seam_and_cache_validation() {
        let k = &Kernel::default();
        let full = arc(2.0, 0.0, 360.0);
        let ivl = full.natural_interval();
        let line = bseg([3.0, -1.0, 0.0], [3.0, 5.0, 0.0]);
        let mut sol: Solution<()> = Solution::new();
        sol.solution_type = SolutionType::SingleValue;
        sol.start.parameters[0] = ivl.max();
        sol.start.parameters[1] = 0.5;
        let r = is_point_solution_across_closed_seam_boundary(
            k,
            &sol,
            &full,
            &ivl,
            &line,
            &line.natural_interval(),
            true,
        );
        assert!(r.is_ok());
        assert!(validate_curve_cache(ObjectCacheType::Brep, None).is_err());
        assert_eq!(
            validate_curve_cache(ObjectCacheType::Curve, None).unwrap(),
            None
        );
        let pt = line.evaluate_step_point(k, 0.5).unwrap();
        assert!(pt.distance(Vec3::new(3.0, 2.0, 0.0)) < 1e-12);
    }

    /// A closed cubic through 8 points of an ellipse.
    fn ellipse_spline() -> Curve {
        let mut pts: Vec<Point3> = (0..8)
            .map(|i| {
                let t = core::f64::consts::PI * f64::from(i) / 4.0;
                Point3::new(5.0 * det::cos(t), 3.0 * det::sin(t), 0.5 * t)
            })
            .collect();
        pts.push(pts[0]);
        let c = BSplineCurve::interpolate_points(
            &pts,
            None,
            3,
            None,
            None,
            true,
            crate::nurbs::crv_fit::p1::ParamMethod::ChordLength,
        )
        .unwrap();
        Curve::from(c)
    }

    #[test]
    fn memo_hit_is_the_fresh_build() {
        let k = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        for c in [
            bseg([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]),
            ellipse_spline(),
            hermite([0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]),
        ] {
            let fresh = format!("{:?}", make_curve_cache(&off, &c, Some(7u32)).unwrap());
            let key = CurveMemoKey::of(&k, &c, None).unwrap();
            assert!(c.memo().lookup(&key, None::<u32>).is_none());
            let miss = format!("{:?}", make_curve_cache(&k, &c, Some(7u32)).unwrap());
            assert!(c.memo().lookup(&key, None::<u32>).is_some());
            let hit = format!("{:?}", make_curve_cache(&k, &c, Some(7u32)).unwrap());
            // another handle space and a clone: the same as their fresh builds
            let copy = c.clone();
            let hit_copy = format!("{:?}", make_curve_cache(&k, &copy, Some(-1i64)).unwrap());
            let fresh_copy = format!("{:?}", make_curve_cache(&off, &copy, Some(-1i64)).unwrap());
            assert_eq!(miss, fresh);
            assert_eq!(hit, fresh);
            assert_eq!(hit_copy, fresh_copy);
            // the memo was off for `off`, so it stored nothing
            assert!(CurveMemoKey::of(&off, &c, None).is_none());
        }
    }

    #[test]
    fn memo_hit_shares_completed_curve_tree_data() {
        let k = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let curve = ellipse_spline();
        let first = make_curve_cache(&k, &curve, Some(7u32)).unwrap();
        let hit = make_curve_cache(&k, &curve, Some(-1i64)).unwrap();
        assert!(!first.spans().is_empty());
        assert!(!first.parents().is_empty());
        assert_eq!(first.spans(), hit.spans());
        assert_eq!(first.parents(), hit.parents());
        assert!(
            std::ptr::eq(first.spans().as_ptr(), hit.spans().as_ptr()),
            "memo hit copied completed curve spans"
        );
        assert!(
            std::ptr::eq(first.parents().as_ptr(), hit.parents().as_ptr()),
            "memo hit copied completed curve parents"
        );
        assert_eq!(first.tree().unwrap().owner_object().unwrap(), Some(7));
        assert_eq!(hit.tree().unwrap().owner_object().unwrap(), Some(-1));
    }

    /// A curve on a bilinear patch.
    fn on_patch(k: &Kernel) -> crate::curve::crv_on_surf::CrvOnSurf {
        let patch = crate::nurbs::b_spline_surface::BSplineSurface::create_bilinear_surface(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 1.0, 1.0),
        )
        .unwrap();
        crate::curve::crv_on_surf::CrvOnSurf::new(k, uv_line(0.9), patch.into(), None, 0).unwrap()
    }

    fn uv_line(end: f64) -> Curve {
        let line = BSplineCurve::create_line_segment(
            2,
            Vec3::new(0.1, 0.2, 0.0),
            Vec3::new(end, 0.7, 0.0),
        );
        Curve::from(line.unwrap())
    }

    /// The caches this thread builds of curves on surfaces in `work`.
    fn builds_in(work: impl FnOnce()) -> usize {
        let before = ON_SURFACE_BUILDS.with(std::cell::Cell::get);
        work();
        ON_SURFACE_BUILDS.with(std::cell::Cell::get) - before
    }

    /// Solves on a curve on a surface, on its copies and through its drops read one cache,
    /// the one a fresh build gives; an edited copy builds its own. The kept cache does not
    /// keep the curve's memo alive.
    #[test]
    fn a_curve_on_a_surface_builds_its_cache_once() {
        use crate::curve::crv_on_surf::CrvOnSurf;
        let solve = |k: &Kernel, curve: &Curve| {
            make_curve_cache(k, curve, Some(7u32)).unwrap();
            make_curve_cache(k, &curve.clone(), Some(-1i64)).unwrap();
            let CurveKind::CrvOnSurf(c) = curve.kind() else {
                panic!("a curve on a surface")
            };
            // (as the curve's own drops: on a copy, and without a guess on the curve's cache)
            Curve::from(CrvOnSurf::clone(c))
                .drop_point_base_cached(
                    k,
                    &curve.natural_interval(),
                    curve.evaluate_point(k, 0.4).unwrap(),
                    None,
                    1e-6,
                    None,
                    SolverOperation::Normalize,
                    &mut None,
                )
                .unwrap();
        };
        let k = Kernel::default();
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let curve = Curve::from(on_patch(&k));
        let fresh_curve = Curve::from(on_patch(&off));
        assert_eq!(builds_in(|| solve(&k, &curve)), 1);
        assert_eq!(builds_in(|| solve(&off, &fresh_curve)), 3);
        let kept = make_curve_cache(&k, &curve, Some(7u32)).unwrap();
        let fresh = make_curve_cache(&off, &fresh_curve, Some(7u32)).unwrap();
        assert_eq!(kept.spans(), fresh.spans());
        drop(kept);

        let CurveKind::CrvOnSurf(c) = curve.kind() else {
            panic!("a curve on a surface")
        };
        assert_eq!(Arc::strong_count(c.curve_memo().0.get().unwrap()), 1);
        let mut edited = CrvOnSurf::clone(c);
        edited.set_uv_curve(uv_line(0.5)).unwrap();
        let edited = Curve::from(edited);
        let own = |c: &Curve| drop(make_curve_cache(&k, c, Some(7u32)).unwrap());
        assert_eq!(builds_in(|| own(&edited)), 1);
        assert_eq!(builds_in(|| own(&curve)), 0);
    }

    /// The kept cache answers only the accuracy it was built for: a blend's net or its
    /// definition ([`crate::surface::procedural_blend::NetScope`]).
    #[test]
    fn a_kept_cache_is_not_read_at_another_net_tolerance() {
        use crate::surface::procedural_blend::NetScope;
        let k = Kernel::default();
        let curve = Curve::from(on_patch(&k));
        let build = || drop(make_curve_cache(&k, &curve, Some(7u32)).unwrap());
        assert_eq!(builds_in(build), 1);
        assert_eq!(NetScope::with_net(&k, || builds_in(build)), 1);
        assert_eq!(NetScope::with_net(&k, || builds_in(build)), 0);
        assert_eq!(builds_in(build), 1);
    }

    #[test]
    fn memo_follows_edits_and_kernel_state() {
        let k = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let mut c = ellipse_spline();
        let key = CurveMemoKey::of(&k, &c, None).unwrap();
        let _ = make_curve_cache(&k, &c, None::<u32>).unwrap();
        let copy = c.clone();
        assert!(copy.memo().lookup(&key, None::<u32>).is_some());
        // an edit of one copy empties its memo only
        c.reverse_parameterization(&k, &c.natural_interval())
            .unwrap();
        assert!(c.memo().lookup(&key, None::<u32>).is_none());
        assert!(copy.memo().lookup(&key, None::<u32>).is_some());
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let edited = format!("{:?}", make_curve_cache(&k, &c, None::<u32>).unwrap());
        let edited_fresh = format!("{:?}", make_curve_cache(&off, &c, None::<u32>).unwrap());
        assert_eq!(edited, edited_fresh);
        // other tolerances do not match the stored key
        let mut loose = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        loose.tolerances.zone_tol_3d *= 10.0;
        let loose_key = CurveMemoKey::of(&loose, &copy, None).unwrap();
        assert!(copy.memo().lookup(&loose_key, None::<u32>).is_none());
        // a Hermite curve is a pure value and memoised
        let h = hermite([0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]);
        assert!(CurveMemoKey::of(&k, &h, None).is_some());
    }

    #[test]
    fn owner_zone_tol_sets_the_approximation_tolerance_and_the_memo_key() {
        let k = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        // at 1e10 the Bezier spans' rounding (above half the system tolerance) splits
        // spans, half an edge tolerance of 1 does not; a Hermite curve, since spans cut
        // from a B-spline skip the distance check (v1.0.1)
        let big = hermite(
            [1.2e9, 0.0, 0.0],
            [3e10, 6e10, 0.0],
            [6.1e10, 0.0, 2e10],
            [3e10, -6e10, 3e10],
        );
        let system = make_curve_cache(&k, &big, None::<u32>).unwrap();
        let edge = make_curve_cache_with_zone_tol(&k, &big, None::<u32>, Some(1.0)).unwrap();
        assert!(system.span_count() > edge.span_count());
        // each tolerance has its own key: no hit across them
        let again = make_curve_cache(&k, &big, None::<u32>).unwrap();
        assert_eq!(again.span_count(), system.span_count());
        let key = CurveMemoKey::of(&k, &big, Some(1.0)).unwrap();
        assert!(big.memo().lookup(&key, None::<u32>).is_none());
    }

    /// A planar degree-4 B-spline `C(t) = (x(s(t)), s(t), 0)` over `[-1, 12]` with
    /// `x(s) = (1-s)^3 - 2(1-s) + 2` integrated, so `C'(t) . (1, 0, 0) =
    /// (1-s)^3 - 2(1-s) + 2` where `s(t) = t`: from 0, Newton on it cycles between
    /// 0 and 1 (`F = 1, F' = -1` at 0; `F = 2, F' = 2` at 1; the mirror of the
    /// `t^3 - 2t + 2` cycle) without a root nearby (`F > 0.9` on `[0, 1]`). `s` is
    /// piecewise linear with C0 joints: it stalls (`C' = 0`, so the perpendicular
    /// property cannot be evaluated) on `[stall, 0.992]`, catches up on
    /// `[0.992, 0.996]`, and is `s = t` elsewhere. The pieces holding 0 and 1 do not
    /// depend on `stall`, so neither do the Newton iterates.
    fn stalled_quartic(stall: f64) -> Curve {
        let (a, b, c) = (stall, 0.992, 0.996);
        // (s0, s1) per Bezier piece; the knots are -1, 0.5, a, b, c, 12
        let pieces = [(-1.0, 0.5), (0.5, a), (a, a), (a, c), (c, 12.0)];
        // x(s) = -(1-s)^4/4 + (1-s)^2 + 2s and its derivatives
        let x = |s: f64| {
            (-((1.0 - s) * (1.0 - s) * (1.0 - s) * (1.0 - s)) / 4.0 + (1.0 - s) * (1.0 - s))
                + 2.0 * s
        };
        let dx = |s: f64| ((1.0 - s) * (1.0 - s) * (1.0 - s) - 2.0 * (1.0 - s)) + 2.0;
        let d2x = |s: f64| -3.0 * (1.0 - s) * (1.0 - s) + 2.0;
        let d3x = |s: f64| 6.0 * (1.0 - s);
        let binom = |n: usize, k: usize| -> f64 {
            (0..k).fold(1.0, |acc, j| acc * (n - j) as f64 / (j + 1) as f64)
        };
        let mut cps = Vec::new();
        for (i, &(s0, s1)) in pieces.iter().enumerate() {
            // Bezier points of q(u) = P(s0 + d u) from its Taylor coefficients
            let d = s1 - s0;
            let cx = [
                x(s0),
                dx(s0) * d,
                d2x(s0) / 2.0 * d * d,
                d3x(s0) / 6.0 * d * d * d,
                -(d * d * d * d) / 4.0,
            ];
            let cy = [s0, d, 0.0, 0.0, 0.0];
            for j in usize::from(i > 0)..=4 {
                let bx: f64 = (0..=j).map(|k| binom(j, k) / binom(4, k) * cx[k]).sum();
                let by: f64 = (0..=j).map(|k| binom(j, k) / binom(4, k) * cy[k]).sum();
                cps.push([bx, by]);
            }
        }
        let mut cur = allocate_nurb_curve(20, 4, 25).unwrap();
        for (dst, src) in cur.cpts_mut().iter_mut().zip(&cps) {
            dst.x = src[0];
            dst.y = src[1];
            dst.z = 0.0;
            dst.w = -f64::MAX;
        }
        let mut knots = vec![-1.0; 5];
        for t in [0.5, a, b, c] {
            knots.extend([t; 4]);
        }
        knots.extend([12.0; 5]);
        cur.knots_mut().copy_from_slice(&knots);
        Curve::from(BSplineCurve::from_nurb(cur, 3, false))
    }

    /// `PerpendicularToVector` to `(1, 0, 0)` on [`stalled_quartic`] from 0.
    fn perpendicular_on_stalled_quartic(k: &Kernel, stall: f64) -> Result<(bool, f64, f64)> {
        let curve = stalled_quartic(stall);
        let mut sol: Solution<()> = Solution::new();
        let found = local_property_analysis(
            k,
            &curve,
            &Extent1d::from_min_max(-1.0, 12.0),
            CurvePropertyType::PerpendicularToVector,
            0.0,
            None,
            &[Vec3::new(1.0, 0.0, 0.0)],
            &mut sol,
        )?;
        Ok((found, sol.start.param(0).unwrap(), sol.start.solution_value))
    }

    /// Where the Newton cycle of [`stalled_quartic`] puts `SolveOscillating`'s last
    /// interior guess (0.99 of the way from 0 to 1, as the iterates round): the
    /// stall starts exactly there, so that guess alone cannot be evaluated, and
    /// every point the bisection tries below it can.
    const STALL_AT_LAST_GUESS: f64 = 0.989_999_999_999_999_2;

    /// WR-253 (tangency-labs/solidcore#481, #2574): the failed last guess is no sign
    /// change, so the perpendicular solve on a curve whose `F` stays above 0.9 finds
    /// nothing. Upstream reads the failed guess's zeroed `F` as a sign change, brackets
    /// it, and reports a root exactly at the unevaluable point with value 0, although
    /// `F` is near 1.98 on both sides of it.
    #[test]
    fn issue_481_the_failed_last_guess_is_no_root() {
        let k = Kernel::default();
        let (found, _, _) = perpendicular_on_stalled_quartic(&k, STALL_AT_LAST_GUESS).unwrap();
        assert!(!found);

        // the point really cannot be evaluated, and its neighbour below is far from 0
        let curve = stalled_quartic(STALL_AT_LAST_GUESS);
        let v = [Vec3::new(1.0, 0.0, 0.0)];
        let mut efo = CurvePropertyEfo::new(
            &k,
            &curve,
            CurvePropertyType::PerpendicularToVector,
            None,
            Some(&v),
            EFF_ZERO_SQ,
        );
        let mut out = FunctionValue::default();
        assert!(efo.evaluate(STALL_AT_LAST_GUESS, &mut out, true).is_err());
        efo.evaluate(
            f64::from_bits(STALL_AT_LAST_GUESS.to_bits() - 1),
            &mut out,
            true,
        )
        .unwrap();
        assert!(out.f > 1.9, "{out:?}");
        // a stall that misses the guess finds no root either
        assert!(!perpendicular_on_stalled_quartic(&k, 0.991).unwrap().0);
    }

    #[test]
    fn optional_finite_proof_preserves_empty_and_populated_source_memos() {
        use crate::geom::context::ProofWork;
        pub type Snapshot = Option<(usize, Option<(CurveMemoKey, usize, usize, String)>)>;
        fn snapshot(curve: &Curve) -> Snapshot {
            let slot = curve.memo().0.get()?;
            let state = slot.lock().unwrap();
            let entry = state.build.as_ref().map(|e| {
                (
                    e.key,
                    e.cache.spans().as_ptr() as usize,
                    e.cache.parents().as_ptr() as usize,
                    format!("{:?}", e.cache),
                )
            });
            Some((Arc::as_ptr(slot) as usize, entry))
        }
        fn native_bits(curve: &Curve) -> (Vec<[u64; 4]>, Vec<u64>) {
            let CurveKind::BSpline(b) = curve.kind() else {
                panic!("the fixture is a native spline")
            };
            let n = b.gw_nurb().unwrap();
            (
                n.cpts()
                    .iter()
                    .map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits(), p.w.to_bits()])
                    .collect(),
                n.knots().iter().map(|v| v.to_bits()).collect(),
            )
        }
        for populated in [false, true] {
            let k = Kernel {
                memoize_curve_caches: true,
                ..Kernel::default()
            };
            let a = bseg([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
            let b = bseg([10.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
            if populated {
                make_curve_cache::<()>(&k, &a, None).unwrap();
                make_curve_cache::<()>(&k, &b, None).unwrap();
            }
            let before_a = snapshot(&a);
            let before_b = snapshot(&b);
            assert_eq!(before_a.is_some(), populated);
            assert_eq!(before_b.is_some(), populated);
            let native_a = native_bits(&a);
            let native_b = native_bits(&b);
            let ia = a.natural_interval();
            let ib = b.natural_interval();
            let allowance = crate::prism::sheet::READ_WORK;
            for headroom in [0, 512, allowance] {
                let work = ProofWork::new(allowance);
                let _ = work.charge(Some((allowance - headroom) as u64));
                let proved = a
                    .proved_together_with_work(&k, &ia, (&b, &ib), 1e-4, &[], &work)
                    .unwrap();
                assert_eq!(proved, !work.is_disabled());
                if headroom == allowance {
                    assert!(proved);
                }
                assert_eq!(
                    snapshot(&a),
                    before_a,
                    "query changed the first source memo (populated={populated})"
                );
                assert_eq!(
                    snapshot(&b),
                    before_b,
                    "query changed the second source memo (populated={populated})"
                );
                assert_eq!(native_bits(&a), native_a);
                assert_eq!(native_bits(&b), native_b);
                assert!(a.notify_key().is_none());
                assert!(b.notify_key().is_none());
            }
            // Check the old path after observing the source state, so the cold control stays cold.
            assert!(a.proved_together(&k, &ia, &b, &ib, 1e-4, &[]).unwrap());
        }
    }

    #[test]
    fn arc_recognition_names_its_own_optional_work_stop() {
        use crate::geom::context::ProofWork;
        let mut query = Kernel::default();
        query.context.set_proof_work(Some(ProofWork::new(0)));
        let error = is_arc_base(&query, &unevaluable(), |_, _| Ok(false), 10, 1e-6).unwrap_err();
        assert!(matches!(error, SolidError::OutOfFuel { operation, .. }
            if operation == "curve::curve::p5::is_arc_base"));
    }

    #[test]
    fn curve_memo_key_binary_digest_distinguishes_every_field_and_fix_flag() {
        let digest_of = |k: &Kernel, key: CurveMemoKey| {
            let mut d = crate::geom::content::Digest::new();
            key.write_debug(k, &mut d);
            d.finish()
        };

        let k = Kernel::default();
        let base_key = CurveMemoKey::of_kernel(&k).unwrap();
        let base = digest_of(&k, base_key);

        // Determinism across repeated calls.
        assert_eq!(base, digest_of(&k, base_key));

        // Signed zero distinction on tolerances and owner zone tolerance.
        let mut neg_zero = base_key;
        neg_zero.tolerances.zone_tol_3d = 0.0;
        let d_pos = digest_of(&k, neg_zero);
        neg_zero.tolerances.zone_tol_3d = -0.0;
        let d_neg = digest_of(&k, neg_zero);
        assert_ne!(d_pos, d_neg);

        // None vs Some(0.0) on owner_zone_tol_bits.
        assert_ne!(base, digest_of(&k, base_key.with_owner_zone_tol(Some(0.0))));
        assert_ne!(
            digest_of(&k, base_key.with_owner_zone_tol(Some(0.0))),
            digest_of(&k, base_key.with_owner_zone_tol(Some(-0.0)))
        );

        // Each context bit and doing_boolean flag changes the digest.
        for i in 0..base_key.context_bits.len() {
            let mut changed = base_key;
            changed.context_bits[i] ^= 1;
            assert_ne!(base, digest_of(&k, changed), "context_bits[{i}]");
        }
        let mut flipped_bool = base_key;
        flipped_bool.context_flags[0] = !flipped_bool.context_flags[0];
        assert_ne!(base, digest_of(&k, flipped_bool));

        // Flipping every single UpstreamFixes flag produces a distinct digest from base.
        for &name in crate::kernel::UpstreamFixes::NAMES {
            let mut changed = base_key;
            let flag = changed.fixes.flag_mut(name).unwrap();
            *flag = !*flag;
            assert_ne!(base, digest_of(&k, changed), "UpstreamFixes::{name}");
        }
    }
}
