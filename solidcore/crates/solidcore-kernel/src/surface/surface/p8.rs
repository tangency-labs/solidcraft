//! Surface coincidence, continuity knots, blends, line/curve intersection and the
//! point inversion near a singularity.
//!
//! Upstream: `source/SMLib/src/SmSurface.cpp`, `source/SMLib/inc/SmSurface.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`Surface::find_knots_by_max_continuity`] | `SmSurface::FindKnotsByMaxContinuity` |
//! | [`Surface::coincidence_check`], [`Surface::base_coincidence_check`] | `SmSurface::CoincidenceCheck` (virtual; `SmPlane` overrides it) |
//! | [`Surface::create_blend_surface`] | `SmSurface::CreateBlendSurface` |
//! | [`Surface::global_curve_intersect`], [`Surface::global_curve_intersect_in`] | `SmSurface::GlobalCurveIntersect` |
//! | [`Surface::global_line_intersect`], [`Surface::global_line_intersect_in`], [`Surface::global_line_intersect_held`], [`Surface::global_line_intersect_built`], [`Surface::base_global_line_intersect`], [`Surface::base_global_line_intersect_in`] | `SmSurface::GlobalLineIntersect` (virtual; `SmPlane` overrides it) |
//! | [`SpGlobalSolver::local_solve_branch`] | `SmSPGlobalSolver::LocalSolve` |
//! | [`Surface::invert_point_near_singularity`] | `SmSurface::InvertPointNearSingularity` |
//! | [`Surface::local_line_intersect`] | `SmSurface::LocalLineIntersect` |
//! | [`extract_iso_curve`] | `sm_ExtractIsoCurve` (static) |
//! | [`intersect_srf_bndry_crv`] | `sm_IntersectSrfBndryCrv` (static) |
//!
//! Deviations (not upstream, beyond the port): `CoincidenceCheck` keeps the surfaces'
//! natural boundary curves in a memo in each surface value (`BoundaryMemo`), where
//! upstream makes them again for every check. The curves are a function of the surface
//! value, the domain and the kernel's tolerances, so a hit gives what a fresh build
//! gives; `Kernel::memoize_curve_caches` turns it off with the curve cache memo.
//! The partial coincidence check excludes isolated tangent rulings of parallel
//! extrusions (#32311) and distinguishes cones and tori by their analytic
//! definitions, including at a contact where the second-order shapes agree.
//! [`SpGlobalSolver::local_solve_branch`] counts the leaves it solves or skips without
//! an enclosure excluding them ([`SpGlobalSolver::leaves_solved`], #23057).
//!
//! Deviations: out-parameters become return values. The caller's object handles
//! (`O`, the objects named in solutions) replace the `this` and `&crCurve` pointers
//! upstream stores in them. Solvers read the patches of the surface cache they were
//! built over, which is built fresh for each call
//! ([`crate::surface::surface::p1::get_surface_cache`]); upstream shares it (one
//! cache per surface, `smsurf_GetSurfaceCache`). A caller that holds the surface's
//! cache passes it to [`Surface::global_curve_intersect_in`] /
//! [`Surface::global_line_intersect_in`], so the line and tree solves run on that
//! cache's tree as upstream's do, and so do the coincident `DropAndTrimCurve` traces
//! ([`Surface::drop_and_trim_curve_in`]; the degenerate-curve point solve and the
//! `DropCurve` fallback still fetch their own). A caller that makes many line solves
//! on one unchanged surface keeps its cache in a [`HeldSolveCache`]
//! ([`Surface::global_line_intersect_held`]), built on the first solve and reused as
//! upstream reuses the surface's cache (its coincident traces fetch their own, as
//! without a cache); a failed build is kept as well and its error returned again
//! (upstream retries the build, which fails the same way: the build is
//! deterministic). A caller that can reach the face owning the surface gives
//! [`Surface::global_line_intersect_built`] the build of upstream's cache (the trimmed
//! cache of the face, [`crate::surface::surface::p1::get_surface_cache_with_face`]),
//! run when the solve fetches its cache (`smsurf_GetSurfaceCache`), so the tree is
//! the face's and the coincident traces share it. The
//! optional `SmDerivSurfDefinition` of `CreateBlendSurface` is copied, so its caller
//! does not see the fields upstream overwrites. Where upstream ignores a status the
//! fork passes on (WR-663, tangency-labs/smlib 21dcf69: `CreateBlendSurface`'s
//! sampling and cross sections, the coincidence check's boxes and points,
//! the line intersector's normal evaluations and combination, the singularity
//! inversion's derivatives) the port returns it; a leaf outside the domain of interest
//! has no answers, and an iso curve that cannot be trimmed, reversed or
//! reparameterized is no output curve. A coincidence sample where either surface's
//! derivatives cannot be evaluated (a degenerate corner) shows no coincidence and the
//! check goes on to its other samples; the whole-surface check's seam direction test
//! at such a corner leaves the direction guess unchanged.
//! `CreateBlendSurface` of a curve that is not a B-spline kind
//! returns `InvalidInput` (upstream signals the error and casts anyway).
//! `SmSPGlobalSolver::LocalSolve` returns `InvalidInput` when the original surface of
//! the leaf node is not the surface of the cache the solver was given (upstream reads
//! the patch through the node's owner whatever it is). `GlobalPointSolve` gained the
//! out-parameter form [`Surface::global_point_solve_into`] so that a caller ignoring
//! its status keeps what was found before the failure. `CoincidenceCheck` keeps the
//! curve cache of each boundary curve for all its intersections, as upstream keeps
//! it on the curve, so each boundary curve builds one cache per check.
//! `InvertPointNearSingularity` refuses an answer proven farther from the test point
//! than its guess, the evaluations' rounding bounded from the net (upstream reports it
//! found); a maximize keeps the farthest drop, or its guess reported unconverged.
//! Solutions carry a contact upstream has none of
//! ([`crate::geom::solution_array::Contact`]): the line solve's removal of repeated
//! solutions leaves the one kept with the [`Contact::merged`] of both, a crossing for two
//! crossings only where one lies in the other's certified unique box, and its join across a
//! coincident stretch gives the range it builds or extends the [`Contact::absorbed`] of
//! both (unclassified only when both are).
//! The solutions of the line solve carry the side record of its certified pass
//! ([`crate::geom::solution_array::SideRecord`]), scaled back with them and, for a ray,
//! kept to what starts before the one solution it keeps; nothing reads it yet.
//! Unported callees return [`SolidError::Unported`], also where upstream ignores the
//! status. Recursion: none.

use super::p1::{
    get_surface_cache, is_node_valid, is_point_valid_with as is_point_valid, LentSurfaceCache,
    OperandDomain, SolveOperands, SurfaceSolveContext,
};
use super::p2::{
    original_surface, CrossSectionValues, DerivSurfDefinition, LsiGlobalSolver, Surface,
    SurfaceEval, SurfaceKind, TangencyType,
};
use super::p4::{is_point_on_normal, NoObject};
use super::p5::DropPointOptions;
use super::p6::SampleOptions;
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::p5::CurveMemoKey;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::curve_cache::CurveCache;
use crate::curve::line::Line;
use crate::error::surface::{SolverPart, SurfaceFailure};
use crate::error::{
    ignore_status, ignored, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER,
};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::{line_closest_point, line_plane_intersect_uv};
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::{GlobalSolve, SolutionRequested, SolveRequest, SolverOperation};
use crate::geom::interval_vector::{cross, dot};
use crate::geom::local_solve_nd::TerminationReason;
use crate::geom::polar_box::{PolarBox, PolarBoxState};
use crate::geom::solution_array::{
    Contact, OperandObject, SideRecord, Solution, SolutionArray, SolutionObject, SolutionType,
    SortKey,
};
use crate::geom::tol::are_same;
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::surface_drop_lib::p3::DropSolveContext;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{
    max2, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_RAD, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE,
};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
use crate::surface::plane::Coincidence;
use crate::surface::surface::p7::SpGlobalSolver;
use crate::surface::surface_cache::p1::{SolveModes, SurfaceCache};
use crate::surface::surface_cache::BezierPatch;
use std::borrow::Cow;
use std::sync::OnceLock;

thread_local! {
    /// The point inversions near a singularity this thread ran that built iso curves: a count of
    /// work read by tests, the same on every machine. Only counting: nothing reads it to decide
    /// anything.
    static SINGULAR_INVERSIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many point inversions near a singularity ([`Surface::invert_point_near_singularity`]) this
/// thread has run so far that built iso curves (a count of work, never of time). Tests read it
/// before and after a call to see the work the call did; nothing else reads it.
#[must_use]
pub fn singular_inversions() -> u64 {
    SINGULAR_INVERSIONS.with(std::cell::Cell::get)
}

/// A surface's solve cache kept by a caller across [`Surface::global_line_intersect_held`]
/// calls (upstream keeps one cache on each surface): `None` until the first call
/// builds it, then the outcome of that build.
pub type HeldSolveCache<O> = Option<Result<SurfaceCache<O>>>;

/// Where `GlobalLineIntersect` takes its surface cache from.
enum LineCacheSource<'c, O: Copy + PartialEq> {
    /// Built for this call.
    Fresh,
    /// The caller's cache of the surface (its tree is built if it has none).
    Caller(&'c mut SurfaceCache<O>),
    /// Built on the first call and kept by the caller.
    Held(&'c mut HeldSolveCache<O>),
    /// Built by the caller, which can reach the surface's face.
    Face(&'c mut (dyn FaceSolveCache<O> + 'c)),
}

/// The cache of a face's surface as a caller holding the face gives it to a solve:
/// upstream's `smsurf_GetSurfaceCache` returns the face's trimmed cache
/// (`SmTrimSrfCache`), whose virtual `PointTest` classifies a potential solution
/// against the face.
pub trait FaceSolveCache<O> {
    /// `smsurf_GetSurfaceCache` of the face's surface, its tree built: the trimmed
    /// cache with every handle naming the solve's surface object (the line solve
    /// reads only node classes, boxes and patches).
    ///
    /// # Errors
    ///
    /// Those of the cache build.
    fn build(&mut self, k: &Kernel) -> Result<SurfaceCache<O>>;

    /// `SmTrimSrfCache::PointTest(uv, ok, NULL, NULL)` of the built cache: whether
    /// `uv` classifies to the face, one of its edges or vertices (true when point
    /// testing is off or the face was modified).
    ///
    /// # Errors
    ///
    /// Those of `SmFace::PointClassify`.
    fn point_test(&mut self, k: &Kernel, uv: Point2) -> Result<bool>;

    /// The fast drop's trim test of the face's surface in a point solve the line solve
    /// makes on it (`pFace->PointClassify(uv, src_tol, TRUE, FALSE, ..)` in
    /// `SmSurface::GlobalPointSolve`, upstream through the surface's `GetFace`): whether
    /// the solution at `uv` is kept (true when the test does not run: the cache is not
    /// trimmed, point testing is off or the face was modified).
    ///
    /// # Errors
    ///
    /// Those of `SmFace::PointClassify` that upstream does not ignore.
    fn fast_drop_test(&mut self, k: &Kernel, uv: Point2, src_tol: f64) -> Result<bool>;
}

const OP_KNOTS: &str = "surface::surface::p8::Surface::find_knots_by_max_continuity";
const OP_BNDRY: &str = "surface::surface::p8::intersect_srf_bndry_crv";
const OP_COINC: &str = "surface::surface::p8::Surface::base_coincidence_check";
const OP_BLEND: &str = "surface::surface::p8::Surface::create_blend_surface";
const OP_CURVE: &str = "surface::surface::p8::Surface::global_curve_intersect";
const OP_LINE: &str = "surface::surface::p8::Surface::base_global_line_intersect";
const OP_SP: &str = "surface::surface::p8::SpGlobalSolver::local_solve_branch";
const OP_INVERT: &str = "surface::surface::p8::Surface::invert_point_near_singularity";
const OP_LOCAL_LINE: &str = "surface::surface::p8::Surface::local_line_intersect";

/// The 6 x 6 grid of `CoincidenceCheck` (`lNumSamples`).
const NUM_SAMPLES: usize = 6;

// ---- calls into other units (the only unported one is DropCurve, below) ---------------------

/// `smsurf_CheckShapeMatch(sPVV0, sPVV1, tol, angTolRad, bSuccess)`: `bSuccess`. The
/// evaluation matrices are modified in place, as upstream's arrays are (its section
/// evaluations pass on their statuses, as the fork, WR-663).
fn check_shape_match(
    pvv0: &mut [[Vec3; 3]; 3],
    pvv1: &mut [[Vec3; 3]; 3],
    tol_3d: f64,
    ang_tol_rad: f64,
) -> Result<bool> {
    super::p3::check_shape_match(pvv0, pvv1, tol_3d, ang_tol_rad)
}

/// `SmSurface::DropPoint(pt, domain, guess, bSuccess, uv, dist, bIsMulti, op)`: success,
/// the UV point (the guess when none was found) and the distance.
fn surface_drop_point(
    k: &Kernel,
    surface: &Surface,
    pt: Point3,
    domain: &Extent2d,
    guess: Option<Point2>,
    op: SolverOperation,
) -> Result<(bool, Point2, f64)> {
    let r = surface.drop_point::<NoObject>(
        k,
        pt,
        domain,
        &DropPointOptions {
            guess_uv: guess,
            operation: op,
            ..DropPointOptions::default()
        },
    )?;
    Ok((r.success, r.result_uv, r.gap))
}

/// `SmSurface::LocalPointSolve(domain, op, pt, guess, bSuccess, sol)`:
/// success and the solution.
fn surface_local_point_solve<O: SolutionObject>(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    op: SolverOperation,
    pt: Point3,
    guess: Point2,
) -> Result<(bool, Solution<O>)> {
    let r = surface.local_point_solve::<O>(k, domain, op, pt, guess)?;
    Ok((r.found, r.solution))
}

/// `sm_SpLocalSolve(pSurfaceNode, pBezPatch, uvDomain, uConts, vConts, testPnt, tol,
/// op, bSolveForSurface, bProcessBoundaryCurves, sSolutions)`: the solutions `[u, v]`
/// of the leaf. `eval_surface` is `sm_GetSurfaceToEvaluate(node, patch surface)`, the
/// original surface of the node's cache (the patch itself is not read by the port).
fn sp_local_solve<O: SolutionObject>(
    k: &Kernel,
    _patch: &BezierPatch<O>,
    eval_surface: &Surface,
    domain: &Extent2d,
    u_conts: [ContinuityType; 2],
    v_conts: [ContinuityType; 2],
    point: Point3,
    tol_3d: f64,
    operation: SolverOperation,
    solve_for_surface: bool,
    process_boundary_curves: bool,
) -> Result<SolutionArray<O>> {
    super::p5::sp_local_solve::<O>(
        k,
        eval_surface,
        domain,
        u_conts,
        v_conts,
        point,
        tol_3d,
        operation,
        solve_for_surface,
        process_boundary_curves,
    )
}

/// `SmSurface::DropCurve(ctx, domain, curve, interval, tol, .., keepAll, NULL, FALSE)`
/// (virtual): the UV curves of the drop, the largest drop distance and the deviation.
fn surface_drop_curve<O: SolutionObject>(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    tol: f64,
    keep_all: bool,
    context: Option<DropSolveContext<'_, O>>,
) -> Result<(Vec<Curve>, f64, f64)> {
    let d = match context {
        Some(context) => surface.drop_curve_with_context::<O>(
            k, domain, curve, interval, tol, keep_all, None, false, context,
        )?,
        None => surface.drop_curve::<O>(k, domain, curve, interval, tol, keep_all, None, false)?,
    };
    Ok((d.uv_curves, d.max_drop_to_surf, d.max_approx_dev))
}

// ---- helpers --------------------------------------------------------------------------------

/// `Evaluate(uv, 2, 2, TRUE, TRUE, TRUE (bOnlyUpperHalf), &sPVV[0][0])` into `out`,
/// whose status upstream ignores (its array is then left as it was); the failure is
/// returned, as the fork (WR-663, tangency-labs/smlib 21dcf69).
fn evaluate_3x3_into(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    out: &mut [[Vec3; 3]; 3],
) -> Result<()> {
    // bOnlyUpperHalf = TRUE: only the entries with i + j <= 2 are written
    let flags = EvaluateFlags {
        only_upper_half: true,
        ..EvaluateFlags::default()
    };
    let m = surface.evaluate(k, uv, 2, 2, flags)?;
    for (i, row) in out.iter_mut().enumerate() {
        for (j, slot) in row.iter_mut().enumerate() {
            if i + j > 2 {
                continue;
            }
            if let Some(v) = m.get(i).and_then(|r| r.get(j)) {
                *slot = *v;
            }
        }
    }
    Ok(())
}

/// [`evaluate_3x3_into`] of two surfaces at one coincidence sample: `false` (the sample
/// shows nothing) when either cannot be evaluated there. Upstream ignores both statuses
/// and compares whatever the arrays held; the fork passes them on and fails the whole
/// check (WR-663, tangency-labs/smlib 21dcf69).
///
/// Not upstream (#16870): `false` too where one surface's parameterisation is singular at its
/// sample (one first derivative vanishing against the other: a sphere's pole) and the other's
/// is not. Normal curvatures are read from the first fundamental form, which is degenerate at
/// the singular one, so its readings say nothing of its shape to compare with the regular
/// one's: at a sphere's pole the curvature along a cylinder's axis read so is 0, the
/// cylinder's, and a cylinder whose rim is a great circle of the sphere through its poles was
/// taken for the sphere itself. Where both are singular (a surface with a pole against itself)
/// the sample is compared as upstream compares it.
fn evaluate_pair(
    k: &Kernel,
    (sa, uva, pa): (&Surface, Point2, &mut [[Vec3; 3]; 3]),
    (sb, uvb, pb): (&Surface, Point2, &mut [[Vec3; 3]; 3]),
) -> Result<bool> {
    Ok(ignored(evaluate_3x3_into(k, sa, uva, pa))?.is_some()
        && ignored(evaluate_3x3_into(k, sb, uvb, pb))?.is_some()
        && regular(pa) == regular(pb))
}

/// Whether a surface sampled into `p` ([`evaluate_3x3_into`]: `p[1][0]` is `S_u`, `p[0][1]`
/// is `S_v`) is regular there: neither first derivative vanishes against the other, to the
/// square root of effective zero.
fn regular(p: &[[Vec3; 3]; 3]) -> bool {
    let (su, sv) = (p[1][0].length(), p[0][1].length());
    su.min(sv) > EFF_ZERO_SQRT * su.max(sv)
}

/// The B-spline part of a curve of a kind derived from `SmBSplineCurve`.
fn b_spline_part(curve: &Curve) -> Option<&BSplineCurve> {
    match curve.kind() {
        CurveKind::BSpline(b) => Some(b),
        CurveKind::Line(l) => Some(l.base()),
        CurveKind::Ellipse(e) => Some(e.base()),
        CurveKind::Hyperbola(h) => Some(h.base()),
        CurveKind::Parabola(p) => Some(p.base()),
        _ => None,
    }
}

/// The 3D side curves of the natural UV trim loop of `surface` over `domain`
/// (`CreateNaturalUVTrimCurves(ctx, domain, SM_SP_V, FALSE, ..)`); the status is
/// not checked upstream.
/// The key of a memoised [`trim_curves`] result (not upstream): the kernel inputs of the
/// build ([`CurveMemoKey::of_kernel`]) and the domain's bits.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BoundaryMemoKey {
    kernel: CurveMemoKey,
    domain: [u64; 4],
}

impl BoundaryMemoKey {
    /// The key of `trim_curves(k, surface, domain)`, or `None` when it must not be
    /// memoised: the memo is off, or the surface is not a pure value. B-spline, plane,
    /// cone, sphere and torus surfaces build their sides from their own value (their
    /// `CreateIsoParametricCurve` overrides read nothing else); the other kinds hold
    /// curves, other surfaces or volumes, or approximate through the base body.
    fn of(k: &Kernel, surface: &Surface, domain: &Extent2d) -> Option<Self> {
        let pure_kind = matches!(
            surface.kind(),
            SurfaceKind::BSpline(_)
                | SurfaceKind::Plane(_)
                | SurfaceKind::Cone(_)
                | SurfaceKind::Sphere(_)
                | SurfaceKind::Torus(_)
        );
        if !pure_kind {
            return None;
        }
        Some(Self {
            kernel: CurveMemoKey::of_kernel(k)?,
            domain: [
                domain.min().x.to_bits(),
                domain.min().y.to_bits(),
                domain.max().x.to_bits(),
                domain.max().y.to_bits(),
            ],
        })
    }
}

/// One memoised [`trim_curves`] result.
#[derive(Debug)]
struct BoundaryMemoEntry {
    key: BoundaryMemoKey,
    curves: Vec<Option<Curve>>,
}

/// The memo of a surface's natural boundary curves for `CoincidenceCheck` (not
/// upstream: upstream makes the four curves again for every check, here every face
/// pair of a boolean). It lives in the [`Surface`] value and is filled once; a copy
/// starts an empty one and an edit through `&mut Surface` replaces it. The curves are a
/// function of the surface value and the key, so a hit gives what a fresh build gives,
/// and the curves carry their own curve cache memos, so their caches are built once
/// too. Lent by reference: the check only reads the curves. One entry per live surface,
/// freed with it; no `unsafe`, and the surface stays `Send`. The entry is boxed so the
/// memo adds only a small cell, not the whole entry, to every `Surface` value.
///
/// Its second cell keeps the digest of the surface's exact net
/// ([`Surface::exact_net_digest`]) under the same rules: filled once, empty in a copy,
/// replaced by an edit. (It lives here, not in a field of its own, so the surface's `Debug`
/// text, which some goldens hash, stays as it was.)
#[derive(Default)]
pub(crate) struct BoundaryMemo(
    OnceLock<Box<BoundaryMemoEntry>>,
    pub(super) OnceLock<crate::geom::content::ContentId>,
);

impl core::fmt::Debug for BoundaryMemo {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // the memo is not part of the surface's observable state
        f.write_str("BoundaryMemo")
    }
}

impl BoundaryMemo {
    /// An empty memo.
    pub(crate) const fn new() -> Self {
        Self(OnceLock::new(), OnceLock::new())
    }
}

/// [`trim_curves`] through the surface's [`BoundaryMemo`]: borrowed from the memo on a
/// hit (or after filling it), built and owned when the key differs or the surface is
/// not memoised.
fn boundary_curves<'s>(
    k: &Kernel,
    surface: &'s Surface,
    domain: &Extent2d,
) -> Result<Cow<'s, [Option<Curve>]>> {
    let Some(key) = BoundaryMemoKey::of(k, surface, domain) else {
        return trim_curves(k, surface, domain).map(Cow::Owned);
    };
    let memo = &surface.boundary_memo().0;
    if let Some(entry) = memo.get() {
        if entry.key == key {
            return Ok(Cow::Borrowed(&entry.curves));
        }
        return trim_curves(k, surface, domain).map(Cow::Owned);
    }
    let curves = trim_curves(k, surface, domain)?;
    if let Err(entry) = memo.set(Box::new(BoundaryMemoEntry { key, curves })) {
        return Ok(Cow::Owned(entry.curves));
    }
    match memo.get() {
        Some(entry) => Ok(Cow::Borrowed(&entry.curves)),
        None => trim_curves(k, surface, domain).map(Cow::Owned),
    }
}

fn trim_curves(k: &Kernel, surface: &Surface, domain: &Extent2d) -> Result<Vec<Option<Curve>>> {
    // (status ignored upstream; passed on as the fork does, WR-663,
    // tangency-labs/smlib 21dcf69)
    let t = surface.create_natural_uv_trim_curves(k, domain, SurfParamType::V, false)?;
    Ok(t.curves_3d.into_iter().map(Some).collect())
}

/// The UV point and the inward UV binormal of parameter `t` on boundary `index` of
/// `domain` (0: v min, 1: u max, 2: v max, 3: u min).
fn boundary_uv(domain: &Extent2d, index: usize, t: f64) -> (Point2, Vec2) {
    match index {
        0 => (Point2::new(t, domain.min().y), Vec2::new(0.0, 1.0)),
        1 => (Point2::new(domain.max().x, t), Vec2::new(-1.0, 0.0)),
        2 => (Point2::new(t, domain.max().y), Vec2::new(0.0, -1.0)),
        3 => (Point2::new(domain.min().x, t), Vec2::new(1.0, 0.0)),
        // the switch upstream leaves the values unset; there are never more than 4 sides
        _ => (Point2::new(t, domain.min().y), Vec2::new(0.0, 0.0)),
    }
}

/// `eStat = GlobalCurveIntersect(..)`: the intersections of two boundary curves, none
/// when the call fails. `cache0` and `cache1` hold the curves' caches across the
/// calls of one coincidence check, as upstream keeps them on the boundary curves.
#[allow(clippy::too_many_arguments)]
fn boundary_intersections(
    k: &Kernel,
    crv0: &Curve,
    dom0: &Extent1d,
    crv1: &Curve,
    dom1: &Extent1d,
    tol: f64,
    cache0: &mut Option<CurveCache<OperandObject>>,
    cache1: &mut Option<CurveCache<OperandObject>>,
) -> Result<SolutionArray<NoObject>> {
    Ok(ignored(
        crv0.global_curve_intersect_unnamed_cached(k, dom0, crv1, dom1, tol, false, cache0, cache1),
    )?
    .unwrap_or_default())
}

// ---- SmSurface members ------------------------------------------------------------------------

// A common ruling can pass both the curvature and binormal tests even
// when the profiles separate across the overlap. Only use the generator
// proof on the domain it covers.
fn extrusions_touch_only_at_boundary(a: &Surface, b: &Surface, tol: f64) -> bool {
    use crate::surface::bspline_coincide::extrusion::{tangent_end, wall};
    if let (Some((c, ea)), Some((d, eb))) = (wall(a), wall(b)) {
        return tangent_end(&c, ea, &d, eb, tol).is_some();
    }
    let (SurfaceKind::SurfOfExtrusion(a), SurfaceKind::SurfOfExtrusion(b)) = (a.kind(), b.kind())
    else {
        return false;
    };
    let ((Some(c), ea), (Some(d), eb)) = (a.canonical(), b.canonical()) else {
        return false;
    };
    a.step_uv_domain().u_interval() == c.natural_interval()
        && b.step_uv_domain().u_interval() == d.natural_interval()
        && tangent_end(c, ea, d, eb, tol).is_some()
}

/// A regular cone's rulings preclude a shared open patch with a torus. This also covers
/// cylinders: their rulings are parallel to the axis. For a cone, the direction of each
/// ruling has a unit axial component and a radial component in the placement's XY plane.
/// Outward-rounded determinants certify that neither placement collapses its surface.
///
/// In the torus frame the ruling is still a line `P + t D` with `D != 0`.
/// Substitution into the torus implicit equation leaves `|D|^4` as the coefficient
/// of `t^4`. The coefficient stays positive when the contact has matching curvatures,
/// so no interval of a ruling lies on the torus.
fn cone_and_torus_are_distinct(a: &Surface, b: &Surface) -> bool {
    let ((SurfaceKind::Cone(cone), SurfaceKind::Torus(torus))
    | (SurfaceKind::Torus(torus), SurfaceKind::Cone(cone))) = (a.kind(), b.kind())
    else {
        return false;
    };
    if !(cone.rev.planar_generator && torus.base.planar_generator) {
        return false;
    }
    let enclosed = |v: Vec3| [v.x, v.y, v.z].map(Ivl::from);
    [&cone.rev.position, &torus.base.position]
        .into_iter()
        .all(|frame| {
            let normal = cross(enclosed(frame.x_axis()), enclosed(frame.y_axis()));
            let determinant = dot(normal, enclosed(frame.z_axis()));
            determinant.is_finite() && determinant.mig() > 0.0
        })
}

/// Not upstream: a cone (a cylinder is a cone of semi-angle 0) or a sphere as the points
/// at distance `|radius(p)|` from its axis (from its centre for a sphere), the radius
/// affine in the height along the axis.
#[derive(Clone, Copy)]
struct Revolved {
    /// A point of the axis, the sphere's centre.
    origin: Point3,
    /// The unit axis; `None` for a sphere.
    axis: Option<Vec3>,
    /// The radius at `origin`.
    radius: f64,
    /// The radius's change per unit of height along `axis` (0 for a sphere).
    slope: f64,
}

impl Revolved {
    /// The cone's axis, radius and slope.
    fn cone(c: &crate::surface::cone::p1::Cone) -> Self {
        Self {
            origin: c.rev.position.origin(),
            axis: Some(c.rev.position.z_axis()),
            radius: c.base_radius(),
            slope: c.tan_semi_angle(),
        }
    }

    /// The sphere of centre and radius `ball`.
    const fn ball(ball: (Point3, f64)) -> Self {
        Self {
            origin: ball.0,
            axis: None,
            radius: ball.1,
            slope: 0.0,
        }
    }

    /// The part of `v` across the axis (all of it for a sphere).
    fn across(&self, v: Vec3) -> Vec3 {
        self.axis.map_or(v, |a| v - a * v.dot(a))
    }

    /// The radius at the height of `p`.
    fn radius_at(&self, p: Point3) -> f64 {
        self.radius
            + self
                .axis
                .map_or(0.0, |a| self.slope * (p - self.origin).dot(a))
    }
}

/// Not upstream: an upper bound on the distance from any point of either surface inside
/// `region` to the other surface, from the definitions alone (no sampling). NaN or
/// infinite where it cannot bound: an undefined region, a region reaching an axis (or a
/// centre), or a radius changing sign in it (a cone's apex).
///
/// With `d_x(p)` the distance from `p` to the axis of `x` (to its centre) and `r_x(p)` its
/// radius at `p`'s height, a point of `a` has `d_a = |r_a|`, and its distance to `b` is at
/// most `|d_b - |r_b||` (the generator of `b` in the half plane through `p` is part of `b`,
/// and the gap along the radius is at least the gap to that line). On `a` that is
/// `|G + |r_a| - |r_b||` with `G = d_b - d_a`. Over the box with centre `c`:
/// - `|r_a| - |r_b|` is affine where both radii keep their signs, so `|G(c) + |r_a| - |r_b||`
///   is convex and largest at a corner.
/// - `G(p) - G(c)` is at most `L · e_a + sin θ · e` (mean value theorem), with `e` the largest
///   corner distance from `c`, `e_a` the largest across `a`'s axis, `θ` the angle between
///   the axes and `L` a bound on `|u_b - u_a|`, the difference of the unit radial directions
///   (`∇d_x = u_x`): `|u_b - u_a| ≤ 2 |w| / ρ` for the radial vectors' difference `w` (affine
///   in `p`, at most `|w(c)| + sin θ · e`) and `ρ`, the larger lower bound on the two radial
///   distances in the box; both must be positive (`e_b` may stand for `e_a`).
///
/// Every rounding is counted ([`revolved_rounding`]): each computed length is taken larger, and
/// each `ρ` smaller, by the most it can be off.
///
/// The bound is symmetric in `a` and `b`. Two cylinders through the same points whose axes
/// part by `δ` stay within `≈ δ · s / R` of each other over a patch of width `s` at radius
/// `R`.
fn revolved_separation_bound(a: Revolved, b: Revolved, region: &Extent3d) -> f64 {
    if !region.is_defined() {
        return f64::NAN;
    }
    let off = revolved_rounding(a, b, region);
    let c = region.mid();
    let corners = region.corners();
    let (qa, qb) = (a.across(c - a.origin), b.across(c - b.origin));
    let (mut e, mut e_a, mut e_b) = (0.0_f64, 0.0_f64, 0.0_f64);
    for &p in &corners {
        let v = p - c;
        e = e.max(v.length());
        e_a = e_a.max(a.across(v).length());
        e_b = e_b.max(b.across(v).length());
    }
    let sin_theta = match (a.axis, b.axis) {
        (Some(x), Some(y)) => x.cross(y).length(),
        _ => 0.0,
    };
    // both radial directions are defined over the whole box
    let (rho_a, rho_b) = (qa.length() - e_a - 2.0 * off, qb.length() - e_b - 2.0 * off);
    if rho_a.is_nan() || rho_b.is_nan() || rho_a <= 0.0 || rho_b <= 0.0 {
        return f64::NAN;
    }
    let rho = rho_a.max(rho_b);
    let lip = 2.0 * ((qb - qa).length() + sin_theta * e + 3.0 * off) / rho;
    let g = qb.length() - qa.length();
    // the radii's signs at the centre hold at every corner, or there is no bound
    let (sa, sb) = (a.radius_at(c).signum(), b.radius_at(c).signum());
    let mut at_corners = 0.0_f64;
    for &p in &corners {
        let (ra, rb) = (a.radius_at(p) * sa, b.radius_at(p) * sb);
        if ra.is_nan() || rb.is_nan() || ra <= 0.0 || rb <= 0.0 {
            return f64::NAN;
        }
        at_corners = at_corners.max((g + ra - rb).abs());
    }
    // (the sum's own terms are nonnegative: their rounding is relative)
    (at_corners + 4.0 * off + lip * (e_a.min(e_b) + off) + sin_theta * e + off) * (1.0 + gamma(32))
}

/// Not upstream (#36787): the most by which a length read from the definitions of `a` and `b`
/// at a point of `region` is off by rounding: a distance across an axis, a height, a radius,
/// and the sine of the axes' angle times a length of the region. Each is a difference of a
/// point and an origin, correct to its own size, taken through at most 64 further operations
/// on terms no larger than the sizes summed here, so the bound is `γ_64` of that sum. It is
/// measured from the surfaces' own origins: moving both and the region changes nothing.
fn revolved_rounding(a: Revolved, b: Revolved, region: &Extent3d) -> f64 {
    let size = |s: Revolved| {
        let far = region
            .corners()
            .iter()
            .map(|&p| (p - s.origin).length())
            .fold(0.0_f64, f64::max);
        far * (1.0 + s.slope.abs()) + s.radius.abs()
    };
    gamma(64) * (size(a) + size(b))
}

/// Not upstream: whether two cones (a cylinder is a cone of semi-angle 0), each as its axis
/// placement, its radius at the placement's origin and its slope (the tangent of its
/// semi-angle, the radius's change per unit of height along the Z axis), are one surface inside
/// `region` by their definitions alone ([`Surface::same_analytic_surface`]). `None` when their
/// axes are not one line within `tol` at the box's diagonal
/// ([`Axis2Placement::are_coaxial`]); otherwise whether their radii differ by at most `tol` at
/// both ends of the box along the first's axis (a radius is linear in the height), in either
/// sense: both nappes are one surface, so the radius and slope may both flip sign.
#[must_use]
pub fn coaxial_cones_agree(
    a: (&Axis2Placement, f64, f64),
    b: (&Axis2Placement, f64, f64),
    tol: f64,
    region: &Extent3d,
) -> Option<bool> {
    let ((pa, r0, s0), (pb, rb, sb)) = (a, b);
    if !pa.are_coaxial(pb, tol, region.size().length()) {
        return None;
    }
    // The second cone on the first's axis: its radius at the first's origin and its slope
    // per unit of the first's height.
    let sense = pa.z_axis().dot(pb.z_axis()).signum();
    let height = (pa.origin() - pb.origin()).dot(pb.z_axis());
    let (radius, slope) = (rb + sb * height, sense * sb);
    // The box's extent along the first's axis; the radii gap is linear in it.
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for corner in 0..8 {
        let at = |i: usize| {
            if (corner >> i) & 1 == 1 {
                region.max_at(i)
            } else {
                region.min_at(i)
            }
        };
        let p = Point3::new(at(0), at(1), at(2));
        let h = (p - pa.origin()).dot(pa.z_axis());
        lo = lo.min(h);
        hi = hi.max(h);
    }
    let close = |r: f64, s: f64| {
        [lo, hi]
            .iter()
            .all(|h| ((r0 + s0 * h) - (r + s * h)).abs() <= tol)
    };
    Some(close(radius, slope) || close(-radius, -slope))
}

/// Not upstream: whether two tori with holes, each as its placement (centre and axis) and its
/// major and minor radii, are one surface by their definitions
/// ([`Surface::same_analytic_surface`]): coaxial within `tol` at `reach`
/// ([`Axis2Placement::are_coaxial`]), centres and both radii within `tol`.
#[must_use]
pub fn tori_agree(
    a: (&Axis2Placement, f64, f64),
    b: (&Axis2Placement, f64, f64),
    tol: f64,
    reach: f64,
) -> bool {
    let ((pa, major_a, minor_a), (pb, major_b, minor_b)) = (a, b);
    pa.are_coaxial(pb, tol, reach)
        && (pa.origin() - pb.origin()).length() <= tol
        && (major_a - major_b).abs() <= tol
        && (minor_a - minor_b).abs() <= tol
}

/// Not upstream: whether two spheres, as (centre, radius), are one surface by their
/// definitions ([`Surface::same_analytic_surface`]): centres and radii within `tol`.
#[must_use]
pub fn balls_agree(a: (Point3, f64), b: (Point3, f64), tol: f64) -> bool {
    (a.0 - b.0).length() <= tol && (a.1 - b.1).abs() <= tol
}

/// Not upstream: the most boxes [`revolved_within`] reads before it gives up.
const REVOLVED_MAX_BOXES: usize = 256;

/// Not upstream: whether the box surely holds no point within `tol` of the surface: the
/// distances from its points to the axis (the centre) and the radii at their heights do not
/// overlap. A NaN anywhere answers no (the box is kept).
fn revolved_misses(s: Revolved, region: &Extent3d, tol: f64) -> bool {
    let c = region.mid();
    let q = s.across(c - s.origin).length();
    let mut reach = 0.0_f64;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in region.corners() {
        let (across, r) = (s.across(p - c).length(), s.radius_at(p));
        if across.is_nan() || r.is_nan() {
            return false;
        }
        reach = reach.max(across);
        lo = lo.min(r);
        hi = hi.max(r);
    }
    // |r| over the box: the radius is affine, so it runs between its corner values
    let (r_lo, r_hi) = if lo > 0.0 {
        (lo, hi)
    } else if hi < 0.0 {
        (-hi, -lo)
    } else {
        (0.0, hi.max(-lo))
    };
    (q - reach).max(0.0) > r_hi + tol || q + reach < r_lo - tol
}

/// Not upstream: whether the surfaces `a` and `b` stay within `tol` of each other at every
/// point of either inside `region`. The box is halved across the axes (along the side the
/// surfaces vary most over) until [`revolved_separation_bound`] is within `tol` on each part
/// that may hold a point of either surface (not [`revolved_misses`]); at most
/// [`REVOLVED_MAX_BOXES`] boxes are read, and a part still undecided then answers no. A part
/// holding a point of one surface farther than `tol` from the other never passes, as the
/// bound is never below the separation it bounds.
fn revolved_within(a: Revolved, b: Revolved, tol: f64, region: &Extent3d) -> bool {
    if !region.is_defined() || region.has_negative_volume() {
        return false;
    }
    let mut todo = vec![*region];
    let mut read = 0_usize;
    while let Some(part) = todo.pop() {
        read += 1;
        if read > REVOLVED_MAX_BOXES {
            return false;
        }
        if revolved_misses(a, &part, tol) && revolved_misses(b, &part, tol) {
            continue;
        }
        // a NaN bound is no bound: the part is halved
        let bound = revolved_separation_bound(a, b, &part);
        let undecided = bound.is_nan() || bound > tol;
        if !undecided {
            continue;
        }
        // halve the side whose length counts most across the axes
        let (min, max) = (part.min(), part.max());
        let mut best = (0_usize, 0.0_f64);
        for i in 0..3 {
            let mut unit = Vec3::new(0.0, 0.0, 0.0);
            if let Ok(x) = unit.component_mut(i) {
                *x = 1.0;
            }
            let weight = (part.max_at(i) - part.min_at(i))
                * a.across(unit).length().max(b.across(unit).length());
            if weight > best.1 {
                best = (i, weight);
            }
        }
        if best.1.is_nan() || best.1 <= tol {
            return false;
        }
        let half = 0.5 * (part.min_at(best.0) + part.max_at(best.0));
        let (mut upper_min, mut lower_max) = (min, max);
        for (point, value) in [(&mut upper_min, half), (&mut lower_max, half)] {
            if let Ok(x) = point.component_mut(best.0) {
                *x = value;
            }
        }
        todo.push(Extent3d::from_points(min, lower_max));
        todo.push(Extent3d::from_points(upper_min, max));
    }
    true
}

impl Surface {
    /// The interior knots of both directions where the surface continuity is at most
    /// `max_continuity` (exactly, with `at_continuity`): `(u knots, v knots)`
    /// (`FindKnotsByMaxContinuity`).
    ///
    /// # Errors
    ///
    /// Those of `CalculateContinuities` and `GetKnots`.
    pub fn find_knots_by_max_continuity(
        &self,
        k: &Kernel,
        max_continuity: ContinuityType,
        at_continuity: bool,
    ) -> Result<(Vec<f64>, Vec<f64>)> {
        self.find_knots_by_max_continuity_within(k, max_continuity, at_continuity, None)
    }

    /// [`Surface::find_knots_by_max_continuity`] with, for `Some(angle_deg)`, the continuities
    /// read with tangents that differ by no more than `angle_deg` degrees taken as one
    /// ([`Surface::calculate_continuities_within`]); `None` is upstream's half a degree.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::find_knots_by_max_continuity`].
    pub(crate) fn find_knots_by_max_continuity_within(
        &self,
        k: &Kernel,
        max_continuity: ContinuityType,
        at_continuity: bool,
        angle_deg: Option<f64>,
    ) -> Result<(Vec<f64>, Vec<f64>)> {
        let mut found = [Vec::new(), Vec::new()];
        for (dir, out) in [SurfParamType::U, SurfParamType::V]
            .into_iter()
            .zip(found.iter_mut())
        {
            let (_, continuities) = match angle_deg {
                Some(angle) => self.calculate_continuities_within(k, dir, angle, &mut None)?,
                None => self.calculate_continuities(k, dir)?,
            };
            let (knots, _) = self.knots_with_nurb(k, dir, None)?;
            // note: can't say knots.len() - 1
            let mut i = 1;
            while i + 1 < knots.len() {
                let c = continuities.get(i).copied().ok_or_else(|| {
                    SolidError::surface(
                        OP_KNOTS,
                        SurfaceFailure::KnotsAndContinuitiesDisagree {
                            knots: knots.len(),
                            continuities: continuities.len(),
                        },
                    )
                })?;
                if (!at_continuity && (c as i32) <= (max_continuity as i32))
                    || (at_continuity && c == max_continuity)
                {
                    out.push(knots.get(i).copied().ok_or_else(|| {
                        SolidError::surface(
                            OP_KNOTS,
                            SurfaceFailure::KnotsAndContinuitiesDisagree {
                                knots: knots.len(),
                                continuities: continuities.len(),
                            },
                        )
                    })?);
                }
                i += 1;
            }
        }
        let [u, v] = found;
        Ok((u, v))
    }

    /// Whether `other` coincides with this surface within `tol_3d` over both whole
    /// domains (`whole_surface`) or over any overlap (`CoincidenceCheck`): the plane
    /// override for a plane, else [`Surface::base_coincidence_check`].
    ///
    /// # Errors
    ///
    /// Those of the kind's body.
    pub fn coincidence_check(
        &self,
        k: &Kernel,
        other: &Self,
        tol_3d: f64,
        whole_surface: bool,
    ) -> Result<Coincidence> {
        match self.kind() {
            SurfaceKind::Plane(p) => p.coincidence_check(k, other, tol_3d, whole_surface),
            _ => self.base_coincidence_check(k, other, tol_3d, whole_surface),
        }
    }

    /// Not upstream (WR-755): whether two quadrics of one kind (cone and cylinder, sphere,
    /// torus) are the same surface within `tol_3d` inside the box `region`, decided from
    /// their definitions, not by sampling. `None` for any other pair: two planes (their
    /// gap is measured by the plane's own check), a kind with no definition to compare,
    /// and two different kinds. Different kinds are never one surface, but where they
    /// touch tangentially they can stay within `tol_3d` of each other over a patch (a
    /// sphere cap thinner than the tolerance on a plane, #2412), which a comparison of
    /// definitions cannot see.
    ///
    /// - Cone (a cylinder is a cone of semi-angle 0): coaxial lines within `tol_3d` at the
    ///   box's diagonal away (parallel in either sense), and radii that differ by at most
    ///   `tol_3d` at both ends of the box along the axis (a radius is linear in the height).
    ///   Both nappes are one surface, so the radius and slope may both flip sign.
    /// - Sphere: centres and radii within `tol_3d`.
    /// - Torus: coaxial, centres and both radii within `tol_3d`. A torus whose major
    ///   radius is within `tol_3d` of 0 is the sphere of its minor radius and is
    ///   compared with spheres as such.
    ///
    /// Two cones, or two spheres, that fail that comparison are still the same surface
    /// inside `region` when an enclosed bound on their separation over the parts of
    /// `region` that may hold them keeps them within `tol_3d` there (not upstream): two arcs drawn through the same end points about centres a little apart
    /// (cylinders whose axes part by 8.4e-5) stay within 1e-10 of each other over the
    /// sliver they share, though not over their whole circles.
    #[must_use]
    pub fn same_analytic_surface(
        &self,
        other: &Self,
        tol_3d: f64,
        region: &Extent3d,
    ) -> Option<bool> {
        let tol = tol_3d.abs();
        let reach = region.size().length();
        // The sphere a surface is, as (centre, radius): a sphere, or a torus with no hole.
        let ball = |s: &Self| match s.kind() {
            SurfaceKind::Sphere(p) => Some((p.base.position.origin(), p.radius)),
            SurfaceKind::Torus(t) if t.major_radius.abs() <= tol => {
                Some((t.base.position.origin(), t.minor_radius))
            }
            _ => None,
        };
        match (self.kind(), other.kind()) {
            (SurfaceKind::Cone(a), SurfaceKind::Cone(b)) => {
                let agree = coaxial_cones_agree(
                    (&a.rev.position, a.base_radius(), a.tan_semi_angle()),
                    (&b.rev.position, b.base_radius(), b.tan_semi_angle()),
                    tol,
                    region,
                );
                Some(
                    agree == Some(true)
                        || revolved_within(Revolved::cone(a), Revolved::cone(b), tol, region),
                )
            }
            (SurfaceKind::Torus(a), SurfaceKind::Torus(b)) => {
                if a.major_radius.abs() <= tol || b.major_radius.abs() <= tol {
                    return Some(
                        ball(self)
                            .zip(ball(other))
                            .is_some_and(|(x, y)| balls_agree(x, y, tol)),
                    );
                }
                Some(tori_agree(
                    (&a.base.position, a.major_radius, a.minor_radius),
                    (&b.base.position, b.major_radius, b.minor_radius),
                    tol,
                    reach,
                ))
            }
            // A sphere against a sphere or a hole-less torus; any other pair is left to the
            // caller.
            _ => ball(self).zip(ball(other)).map(|(x, y)| {
                balls_agree(x, y, tol)
                    || revolved_within(Revolved::ball(x), Revolved::ball(y), tol, region)
            }),
        }
    }

    /// Not upstream (tangency-labs/solidcraft#36787): whether two cones (a cylinder is a cone of
    /// semi-angle 0) are one wall inside `region`: their axes are one line within `tol_3d` over
    /// the heights of `region`, and the surfaces stay within `tol_3d` of each other there
    /// (`revolved_within`, an enclosed bound). The distance from a point of one line to another
    /// line is convex along the first, so the two end heights bound every height between.
    ///
    /// Unlike [`Surface::same_analytic_surface`], two cylinders that touch along a line from
    /// outside, or one inside the other, are never one wall here, however thin `region` is:
    /// their axes stand apart. `false` for any other pair of surfaces.
    #[must_use]
    pub fn is_one_wall_inside(&self, other: &Self, tol_3d: f64, region: &Extent3d) -> bool {
        let (SurfaceKind::Cone(a), SurfaceKind::Cone(b)) = (self.kind(), other.kind()) else {
            return false;
        };
        if !region.is_defined() || region.has_negative_volume() {
            return false;
        }
        let tol = tol_3d.abs();
        let (a, b) = (Revolved::cone(a), Revolved::cone(b));
        // the axis of `s` over the region's heights along it, from the axis of `t`; both ways
        // round, since a region thin along one axis need not be thin along the other
        let off = revolved_rounding(a, b, region);
        let axis_stays = |s: Revolved, t: Revolved| {
            let Some(axis) = s.axis else { return false };
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for p in region.corners() {
                let h = (p - s.origin).dot(axis);
                lo = lo.min(h);
                hi = hi.max(h);
            }
            let apart = s.origin - t.origin;
            [lo, hi]
                .iter()
                .all(|&h| t.across(apart + axis * h).length() + 4.0 * off <= tol)
        };
        let axes_are_one = axis_stays(a, b) && axis_stays(b, a);
        axes_are_one && revolved_within(a, b, tol, region)
    }

    /// Not upstream (tangency-labs/solidcraft#36787): whether a straight line longer than
    /// `least`, along this cone's axis, fits in `region`. Two walls standing end to end meet
    /// in a rim, whose box is no thicker along the axis than the tolerances it was grown by:
    /// they share a curve and no part of a wall. `false` for any other kind of surface.
    #[must_use]
    pub fn axis_runs_farther_than(&self, least: f64, region: &Extent3d) -> bool {
        let SurfaceKind::Cone(c) = self.kind() else {
            return false;
        };
        let axis = c.rev.position.z_axis();
        let size = region.size();
        // the line leaves the box by the side it crosses first (a side it runs level with
        // gives an infinite length, or NaN where the box is flat there: no limit)
        [(size.x, axis.x), (size.y, axis.y), (size.z, axis.z)]
            .iter()
            .map(|&(side, along)| side / along.abs())
            .fold(f64::INFINITY, f64::min)
            > least
    }

    /// Not upstream: whether `other` is of another kind than this surface among plane, cone
    /// (a cylinder is a cone of semi-angle 0), sphere and torus. Two such surfaces share no
    /// region: where they touch tangentially they part as the square of the distance from
    /// the contact, and they count as one only over a patch on which they stay within the
    /// tolerance (a sphere cap thinner than it on a plane), which is a distance for the
    /// caller to measure, never a property of their directions at the contact. `false` for
    /// two surfaces of one kind ([`Surface::same_analytic_surface`] compares those), for a
    /// kind with no definition to compare, and for a sphere against a torus (a torus with no
    /// hole is a sphere).
    #[must_use]
    pub fn is_other_analytic_kind(&self, other: &Self) -> bool {
        // plane, cone, then the two a torus with no hole joins
        let rank = |s: &Self| match s.kind() {
            SurfaceKind::Plane(_) => Some(0_u8),
            SurfaceKind::Cone(_) => Some(1),
            SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => Some(2),
            _ => None,
        };
        rank(self).zip(rank(other)).is_some_and(|(a, b)| a != b)
    }

    /// `SmSurface::CoincidenceCheck` (the base body): a plane `other` runs its own
    /// check. The same object is coincident. Disjoint boxes are not. For whole
    /// surfaces the four corners must match (in either orientation of the
    /// parameterisation, which is then worked out) and a 6x6 grid of this surface's
    /// points must drop within tolerance onto `other`. A cone and a torus cannot
    /// share an open patch. For other overlaps a boundary curve of one must meet a
    /// boundary curve of the other where the surfaces agree in second order shape,
    /// or the middle of one must drop onto the other where they agree.
    /// `max_distance` is the largest drop distance of a whole surface check.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a surface without domain; [`SolidError::Unported`] from the
    /// callees of the point drops, the evaluations and the shape checks.
    #[allow(clippy::too_many_lines)]
    pub fn base_coincidence_check(
        &self,
        k: &Kernel,
        other: &Self,
        tol_3d: f64,
        whole_surface: bool,
    ) -> Result<Coincidence> {
        // init output
        let mut res = Coincidence {
            are_coincident: false,
            max_distance: BIG_DOUBLE,
        };

        // For evaluation (upstream's sPVV0/sPVV1 start undefined)
        let mut pvv0 = [[Vec3::UNDEF; 3]; 3];
        let mut pvv1 = [[Vec3::UNDEF; 3]; 3];

        // low work - surfaces are the same
        if core::ptr::eq(self, other) {
            res.are_coincident = true;
            res.max_distance = 0.0;
            return Ok(res);
        }

        // If the other surface is a plane, use its method.
        if let SurfaceKind::Plane(p) = other.kind() {
            return p.coincidence_check(k, self, tol_3d, whole_surface);
        }

        // arrive here when both surfaces are not of type SmPlane_TYPE
        let domain0 = self.natural_uv_domain_with_nurb(k)?;
        let domain1 = other.natural_uv_domain_with_nurb(k)?;

        // Bad input - Surface types that don't have domains.
        if domain0.size().length_squared() < EFF_ZERO_SQ
            || domain1.size().length_squared() < EFF_ZERO_SQ
        {
            return Err(SolidError::surface(OP_COINC, SurfaceFailure::EmptyDomain));
        }

        // Check bounding boxes (statuses ignored upstream; passed on as the fork does,
        // WR-663, tangency-labs/smlib 21dcf69)
        let box_of = |s: &Self, d: &Extent2d| -> Result<Extent3d> {
            Ok(s.calculate_bounding_box(k, d, [true, false, false], true)?
                .normal_box
                .unwrap_or_default())
        };
        let bbox0 = box_of(self, &domain0)?;
        let bbox1 = box_of(other, &domain1)?;
        if bbox0.are_disjoint(&bbox1, 0.0) {
            return Ok(res);
        }

        // Not upstream (#4547): certified exact B-spline/B-spline algebraic identity
        // (`X1 W2 - X2 W1 == 0` proved over exact `ExactRat` arithmetic across an explicit affine
        // map covering the overlap; guarded on exact B-spline definitions, never fitted nets).
        // Tolerance proximity is kept strictly separate from exact identity (`base_coincidence_check`
        // falls through to upstream's distance + normal + curvature checks for non-identical pairs).
        k.check_cancelled(OP_COINC)?;
        if let (SurfaceKind::BSpline(a), SurfaceKind::BSpline(b)) = (self.kind(), other.kind()) {
            if crate::surface::bspline_coincide::is_exact_bspline_definition(self)
                && crate::surface::bspline_coincide::is_exact_bspline_definition(other)
            {
                if let (Some(na), Some(nb)) = (a.gw_nurb(), b.gw_nurb()) {
                    if crate::surface::bspline_coincide::certify_nurbs_full_coincidence_cancellable(
                        na,
                        nb,
                        whole_surface,
                        &|| k.is_cancelled(),
                        &|| k.check_real_cancelled(OP_COINC).is_err(),
                        &|n| k.work_counters.add_coincidence_direction_tests(n),
                    ) == Some(true)
                    {
                        res.are_coincident = true;
                        // Only the whole-surface result carries a measured maximum.
                        // Keep the overlap-mode sentinel: face intersection uses it
                        // to distinguish a coincidence result without that measurement.
                        if whole_surface {
                            res.max_distance = 0.0;
                        }
                        return Ok(res);
                    }
                }
            }
        }
        // A cancelled exact check answers "not certified"; report the cancellation instead.
        k.check_cancelled(OP_COINC)?;

        if whole_surface {
            return self.whole_surface_coincidence(k, other, &domain0, &domain1, tol_3d, res);
        }

        if cone_and_torus_are_distinct(self, other)
            || extrusions_touch_only_at_boundary(self, other, tol_3d)
        {
            return Ok(res);
        }

        if let (SurfaceKind::Torus(a), SurfaceKind::Torus(b)) = (self.kind(), other.kind()) {
            if a.base.planar_generator
                && b.base.planar_generator
                && self.same_analytic_surface(other, tol_3d, &bbox0.union(&bbox1)) == Some(false)
            {
                return Ok(res);
            }
        }

        // Now we're looking for any partial overlap.

        // Create two sets of boundary curves.
        // (not upstream: kept on the surfaces across checks, see BoundaryMemo)
        let all0 = boundary_curves(k, self, &domain0)?;
        let all1 = boundary_curves(k, other, &domain1)?;
        let mut bdrys0: Vec<Option<&Curve>> = all0.iter().map(Option::as_ref).collect();
        let mut bdrys1: Vec<Option<&Curve>> = all1.iter().map(Option::as_ref).collect();

        // We check angles a lot, so get a good angular tolerance.
        let bbox = bbox0.union(&bbox1);
        let ang_tol_rad = tol_3d / bbox.size().length();

        // The inner loop gets called four times for each curve.
        // Factor out some things that are better done just once for each.
        for slot in &mut bdrys1 {
            let degenerate = match slot {
                Some(c) => c.is_degenerate(k, EFF_ZERO, None)?,
                None => false,
            };
            if degenerate {
                *slot = None;
            }
        }

        // The boundary curves' caches, built at their first intersection and kept
        // for the rest of the check (upstream keeps them on the curves).
        let mut caches0: Vec<Option<CurveCache<OperandObject>>> = Vec::new();
        caches0.resize_with(bdrys0.len(), || None);
        let mut caches1: Vec<Option<CurveCache<OperandObject>>> = Vec::new();
        caches1.resize_with(bdrys1.len(), || None);

        // Not upstream (#15702): a sample where the two match to second order counts only where
        // they are not proved apart beside it.
        let one_point = |uv0: Point2, uv1: Point2| {
            super::one_point_match::match_is_one_point(
                k,
                (self, &domain0, uv0),
                (other, &domain1, uv1),
                tol_3d,
            )
        };

        // Set this True as default, so that we can just return if found.
        res.are_coincident = true;

        // Double loop over the two surface's boundary curves.
        for ((ii, crv0), cache0) in bdrys0.iter_mut().enumerate().zip(caches0.iter_mut()) {
            let Some(crv0) = crv0.as_ref() else { continue };
            if crv0.is_degenerate(k, EFF_ZERO, None)? {
                continue;
            }
            let crv_dom0 = if ii == 0 || ii == 2 {
                domain0.u_interval()
            } else {
                domain0.v_interval()
            };

            for ((jj, crv1), cache1) in bdrys1.iter().enumerate().zip(caches1.iter_mut()) {
                let Some(crv1) = crv1.as_ref() else { continue };
                let crv_dom1 = if jj == 0 || jj == 2 {
                    domain1.u_interval()
                } else {
                    domain1.v_interval()
                };

                // Check for intersections.
                let sols = boundary_intersections(
                    k, crv0, &crv_dom0, crv1, &crv_dom1, tol_3d, cache0, cache1,
                )?;

                // Check each boundary intersection for surface coincidence.
                for sol in sols.as_slice() {
                    // Note, for range sols we might think to use the midpoints.
                    // However, the parameterizations of the curves might well be
                    // different enough to make that invalid. So just use an end point.
                    let t0 = sol.start.param(0)?;
                    let t1 = sol.start.param(1)?;

                    // Get the surface uv's from the edge curve params.
                    let (uv0, uv_binorm0) = boundary_uv(&domain0, ii, t0);
                    let (uv1, uv_binorm1) = boundary_uv(&domain1, jj, t1);

                    // Now check the surfaces for coincidence at this point. A point
                    // where either surface cannot be evaluated (a degenerate corner)
                    // shows no coincidence; the other points still decide.
                    if !evaluate_pair(k, (self, uv0, &mut pvv0), (other, uv1, &mut pvv1))? {
                        continue;
                    }

                    // Now check 2nd order terms.
                    let matched =
                        ignored(check_shape_match(&mut pvv0, &mut pvv1, tol_3d, ang_tol_rad))?
                            .unwrap_or(false);
                    if !matched {
                        continue;
                    }

                    if sol.solution_type == SolutionType::SingleValue {
                        // If this hits the interior of both boundaries
                        if !crv_dom0.is_value_on_boundary(t0, EFF_ZERO).0
                            && !crv_dom1.is_value_on_boundary(t1, EFF_ZERO).0
                            && !one_point(uv0, uv1)?
                        {
                            return Ok(res);
                        }
                    } else {
                        // Range solution: edge-to-edge. Need to check binormals.
                        let binorm0 =
                            uv_binorm0.x * at3(&pvv0, 1, 0) + uv_binorm0.y * at3(&pvv0, 0, 1);
                        let binorm1 =
                            uv_binorm1.x * at3(&pvv1, 1, 0) + uv_binorm1.y * at3(&pvv1, 0, 1);
                        if binorm0.dot(binorm1) > 0.0 && !one_point(uv0, uv1)? {
                            return Ok(res);
                        }
                    }
                }
            }
        }

        // Ok, no edge/edge intersections.
        // If there is coincidence, then one surface completely contains the other.
        // Drop any point from each to the other.
        let mut uv1 = domain1.mid();
        let pt1 = other.evaluate_point(k, uv1)?;
        let in_box = bbox0.contains_point(pt1, 0.0);
        let dropped = if in_box {
            ignored(surface_drop_point(
                k,
                self,
                pt1,
                &domain0,
                None,
                SolverOperation::Intersect,
            ))?
        } else {
            None
        };
        if let Some((true, uv0, dist)) = dropped {
            if dist <= tol_3d {
                // Point coincidence, check normals and curvature (a point either
                // surface cannot evaluate there shows no coincidence).
                if evaluate_pair(k, (self, uv0, &mut pvv0), (other, uv1, &mut pvv1))?
                    && ignored(check_shape_match(&mut pvv0, &mut pvv1, tol_3d, ang_tol_rad))?
                        .unwrap_or(false)
                    && !one_point(uv0, uv1)?
                {
                    return Ok(res);
                }
            }
        }

        // Repeat the other way around.
        let uv0 = domain0.mid();
        let pt0 = self.evaluate_point(k, uv0)?;
        let in_box = bbox1.contains_point(pt0, 0.0);
        let dropped = if in_box {
            ignored(surface_drop_point(
                k,
                other,
                pt0,
                &domain1,
                None,
                SolverOperation::Intersect,
            ))?
        } else {
            None
        };
        if let Some((true, found_uv1, dist)) = dropped {
            uv1 = found_uv1;
            if dist <= tol_3d {
                // Point coincidence, check normals and curvature (a point either
                // surface cannot evaluate there shows no coincidence).
                if evaluate_pair(k, (self, uv0, &mut pvv0), (other, uv1, &mut pvv1))?
                    && ignored(check_shape_match(&mut pvv0, &mut pvv1, tol_3d, ang_tol_rad))?
                        .unwrap_or(false)
                    && !one_point(uv0, uv1)?
                {
                    return Ok(res);
                }
            }
        }

        // If we arrive here, we haven't found coincidence.
        res.are_coincident = false;
        Ok(res)
    }

    /// The whole surface branch of [`Surface::base_coincidence_check`]: matches the
    /// corners to find how the parameterisations map onto each other, then drops a
    /// 6x6 grid of this surface's points to `other`.
    #[allow(clippy::too_many_lines)]
    fn whole_surface_coincidence(
        &self,
        k: &Kernel,
        other: &Self,
        domain0: &Extent2d,
        domain1: &Extent2d,
        tol_3d: f64,
        mut res: Coincidence,
    ) -> Result<Coincidence> {
        // (the statuses upstream ignores here are passed on as the fork does, WR-663,
        // tangency-labs/smlib 21dcf69)
        // First collect the corner points: Eval Surfaces at normalized domain corners
        let mut pts1 = [[Vec3::UNDEF; 2]; 2];
        let mut pts2 = [[Vec3::UNDEF; 2]; 2];
        for ii in 0..2 {
            for jj in 0..2 {
                let (fi, fj) = (f64::from(ii as u8), f64::from(jj as u8));
                // surface1 corners
                if let Some(slot) = pts1.get_mut(ii).and_then(|r| r.get_mut(jj)) {
                    *slot = self.evaluate_point(k, domain0.evaluate(fi, fj))?;
                }
                // surface2 corners
                if let Some(slot) = pts2.get_mut(ii).and_then(|r| r.get_mut(jj)) {
                    *slot = other.evaluate_point(k, domain1.evaluate(fi, fj))?;
                }
            }
        }
        let p1 = |i: usize, j: usize| {
            pts1.get(i)
                .and_then(|r| r.get(j))
                .copied()
                .unwrap_or(Vec3::UNDEF)
        };
        let p2 = |i: usize, j: usize| {
            pts2.get(i)
                .and_then(|r| r.get(j))
                .copied()
                .unwrap_or(Vec3::UNDEF)
        };

        // Find out which other corner matches this->corner[0][0].
        let mut idx00: i32 = -1;
        let mut jdx00: i32 = -1;
        'search: for ii in 0..2 {
            for jj in 0..2 {
                if p1(0, 0).closer_than(tol_3d, p2(ii, jj)) {
                    idx00 = ii as i32;
                    jdx00 = jj as i32;
                    break 'search;
                }
            }
        }

        // not coincident - when no other->corner matches this->corner[0][0]
        if idx00 < 0 {
            return Ok(res);
        }
        let (i00, j00) = (idx00 as usize, jdx00 as usize);

        // not coincident - When opposite corners don't match
        if !p1(1, 1).closer_than(tol_3d, p2(1 - i00, 1 - j00)) {
            return Ok(res);
        }

        // There are now 2 possible this->corners can match other->Corner[idx00][1-jdx00]
        let (idx10, jdx10): (i32, i32);
        if p1(1, 0).closer_than(tol_3d, p2(i00, 1 - j00)) {
            // not coincident - when this->corner[0][1] does not match opposite
            // other->corner[1-idx00][jdx00]
            if !p1(0, 1).closer_than(tol_3d, p2(1 - i00, j00)) {
                return Ok(res);
            }
            idx10 = idx00;
            jdx10 = 1 - jdx00;
        } else if p1(1, 0).closer_than(tol_3d, p2(1 - i00, j00)) {
            // not coincident - when this->corner[1][0] does not match opposite
            // other->corner[idx00][1-jdx00]
            if !p1(0, 1).closer_than(tol_3d, p2(i00, 1 - j00)) {
                return Ok(res);
            }
            idx10 = 1 - idx00;
            jdx10 = jdx00;
        } else {
            // not coincident - when other->Corner[idx00][1-jdx00] has no this->corner
            // matches
            return Ok(res);
        }

        // arrive here when 4 thisSurface->Corners are coincident with some
        // otherSurface->corners.

        // Set eOrient, dDirU, dDirV.
        let mut dir_u = 1.0;
        let mut dir_v = 1.0;
        let match00 = 2 * idx00 + jdx00;
        let match10 = 2 * idx10 + jdx10;
        let orient = if super::p2::is_even(match00 + match10) {
            OrientType::Same
        } else {
            OrientType::Opposite
        };
        if match00 > match10 {
            dir_u = -1.0;
        }
        if match00 > 0 && match10 > 0 {
            dir_v = -1.0;
        }

        // Now check V seams - periodic in U (this will work for singularities with
        // nonZeroTangent evaluations)
        if p1(0, 0).closer_than(tol_3d, p1(1, 0)) {
            // Closed in u (on surf 1).
            // (a corner either surface cannot differentiate, such as a degenerate
            // one, leaves the direction guess as it is: the grid of drops below
            // decides coincidence, the direction only seeds their guesses)
            let uv1 = domain0.evaluate(0.0, 0.0);
            let uv2 = domain1.evaluate(f64::from(idx00 as u8), f64::from(jdx00 as u8));
            if let (Some((_, su0, _)), Some((_, su1, sv1))) = (
                ignored(self.evaluate_1st_derivatives(k, uv1, true, true))?,
                ignored(other.evaluate_1st_derivatives(k, uv2, true, true))?,
            ) {
                let other_dir = if orient == OrientType::Same { su1 } else { sv1 };
                if su0.dot(other_dir) < 0.0 {
                    dir_u = -1.0;
                }
            }
        }

        // Now check U seams - periodic in V
        if p1(0, 0).closer_than(tol_3d, p1(0, 1)) {
            // Closed in v (on surf 1).
            // (as for the u direction above)
            let uv1 = domain0.evaluate(0.0, 0.0);
            let uv2 = domain1.evaluate(f64::from(idx00 as u8), f64::from(jdx00 as u8));
            if let (Some((_, _, sv0)), Some((_, su1, sv1))) = (
                ignored(self.evaluate_1st_derivatives(k, uv1, true, true))?,
                ignored(other.evaluate_1st_derivatives(k, uv2, true, true))?,
            ) {
                let other_dir = if orient == OrientType::Same { sv1 } else { su1 };
                if sv0.dot(other_dir) < 0.0 {
                    dir_v = -1.0;
                }
            }
        }

        // arrive here when - parameterization-mapping info is complete: eOrient, dDirU,
        // dDirV. Now just check a grid of sample points. No reason to do boundaries
        // specially. We'll evaluate our surface, and DropPoint to the other, using
        // guess points derived from the parameterization-mapping info.
        res.max_distance = 0.0;

        // For a grid of 6x6 sample points
        let denom = (NUM_SAMPLES - 1) as f64;
        for ii in 0..NUM_SAMPLES {
            let u = ii as f64 / denom;
            for jj in 0..NUM_SAMPLES {
                // skip corners - already did the corners
                if (ii == 0 || ii == NUM_SAMPLES - 1) && (jj == 0 || jj == NUM_SAMPLES - 1) {
                    continue;
                }
                let v = jj as f64 / denom;

                // this surface(dU,dV) point
                let uv1 = domain0.evaluate(u, v);
                let pt1 = self.evaluate_point(k, uv1)?;

                // sUV1 =map=> sUV2
                let normalized_uv2 = super::p2::map_uv(u, v, orient, dir_u, dir_v);
                let guess_uv2 = domain1.evaluate(normalized_uv2.x, normalized_uv2.y);

                let dropped = ignored(surface_drop_point(
                    k,
                    other,
                    pt1,
                    domain1,
                    Some(guess_uv2),
                    SolverOperation::Minimize,
                ))?;

                // Not Coincident - when DropPoint can't find an otherSurface point
                // within dThisXSectTol3d.
                let Some((success, _, dist)) = dropped else {
                    return Ok(res);
                };
                if !success || dist > tol_3d {
                    return Ok(res);
                }

                // Save max dist between surfaces
                if dist > res.max_distance {
                    res.max_distance = dist;
                }
            }
        }

        // all done - Everything matches.
        res.are_coincident = true;
        Ok(res)
    }
}

/// `m[i][j]` of an evaluation matrix.
fn at3(m: &[[Vec3; 3]; 3], i: usize, j: usize) -> Vec3 {
    m.get(i)
        .and_then(|r| r.get(j))
        .copied()
        .unwrap_or(Vec3::UNDEF)
}

// ---- CreateBlendSurface -------------------------------------------------------------------------

impl Surface {
    /// The G1/G2/G3 blend between boundary curve `curve1` of this surface and boundary
    /// curve `curve2` of `surface2` (`CreateBlendSurface`): cross derivatives sampled
    /// along both curves (each with the other as tangent reference), interpolated
    /// into cross sections that are skinned with the curves as rails.
    /// `off_to_the_right` picks the side of `curve1`, `in_from_the_left` that of
    /// `curve2`; `tolerance` `0` interpolates the samples, else approximates. The
    /// optional definition must describe a blend from surface boundary curves; its
    /// tangency type and start/end angles are overridden as upstream does.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a curve that is not a B-spline kind; `SM_ERR` for an invalid
    /// definition or a failing skin; count-safety failures from the sampler;
    /// [`SolidError::Unported`] from the evaluations (`surface.surface_p5`,
    /// `DropPoint`).
    #[allow(clippy::too_many_arguments)]
    pub fn create_blend_surface(
        &self,
        k: &Kernel,
        curve1: &Curve,
        ivl1: &Extent1d,
        off_to_the_right: bool,
        surface2: &Self,
        curve2: &Curve,
        ivl2: &Extent1d,
        in_from_the_left: bool,
        tolerance: f64,
        opt_ds_def: Option<&DerivSurfDefinition<'_>>,
    ) -> Result<Self> {
        // check assumptions - curves currently must be BSplineCurves
        let (Some(rail1), Some(rail2)) = (b_spline_part(curve1), b_spline_part(curve2)) else {
            return Err(SolidError::invalid_input(
                OP_BLEND,
                "input curves must currently be SmBSplineCurves",
            ));
        };

        // select blending options
        let mut def = if let Some(d) = opt_ds_def {
            let mut def = *d;
            if !def.is_from_surface_boundary_curve() {
                return Err(SolidError::surface(
                    OP_BLEND,
                    SurfaceFailure::BlendDefinitionNotFromBoundary,
                ));
            }
            def.tangency_type = TangencyType::DirToReferenceCurve;
            def.start_angle_deg = 0.0; // no rotations about boundary curves wanted
            def.end_angle_deg = 0.0; // no rotations about boundary curves wanted
            def
        } else {
            DerivSurfDefinition {
                num_samples: 100,
                tangency_type: TangencyType::DirToReferenceCurve,
                start_deriv_dir_angle_deg: 0.0,
                end_deriv_dir_angle_deg: 0.0,
                tangent_reference: None,
                start_tan_length: 1.0,
                end_tan_scale: 1.0,
                start_angle_deg: 0.0,
                end_angle_deg: 0.0,
                vector: Vec3::new(0.0, 0.0, 0.0),
                curvature_type: super::p2::CurvatureType::G2FromSurface,
                blend_end_type: super::p2::BlendEndType::NoCusp,
                start_radius: 0.0,
                end_rad_scale: 0.0,
                curvature_reference: None,
                flip_curvature: false,
            }
        };

        // Sample locals
        let num_derivs = def.num_derivs();
        let want_higher = [num_derivs >= 2, num_derivs >= 3];

        // Get Sample Values from Face1/Edge1 using edge2 as tangentReference
        def.tangent_reference = Some(curve2);
        let (start, start_status) = def.sample_values_with_status(
            k,
            self,
            curve1,
            ivl1,
            SampleOptions {
                off_to_the_right,
                start_at_boundary: true, // blend starts at crCurve1 and moves to the reference
                want_higher,
            },
        )?;
        // (status ignored upstream; passed on as the fork does, WR-663,
        // tangency-labs/smlib 21dcf69)
        start_status?;

        // Get Sample Values from Face2/Edge2 using edge1 as tangentReference
        def.tangent_reference = Some(curve1);
        // Native reuses sParams, but GetSampleValues first calls ReSet, which
        // zeroes its previous contents. The independent end.params matches that.
        let (end, end_status) = def.sample_values_with_status(
            k,
            surface2,
            curve2,
            ivl2,
            SampleOptions {
                off_to_the_right: in_from_the_left,
                start_at_boundary: false, // blend stops at crCurve2 starting from the reference
                want_higher,
            },
        )?;
        end_status?;

        // use samples to build cross-section curves that capture the G1/G2/G3 shapes
        // (the status is not checked upstream; passed on as the fork does)
        let cross_sections = def.create_cross_section_curves(&CrossSectionValues {
            start_pos: &start.positions,
            start_1st_derivs: &start.first_derivs,
            start_2nd_derivs: start.second_derivs.as_deref(),
            start_3rd_derivs: start.third_derivs.as_deref(),
            end_pos: Some(&end.positions),
            end_1st_derivs: Some(&end.first_derivs),
            end_2nd_derivs: end.second_derivs.as_deref(),
            end_3rd_derivs: end.third_derivs.as_deref(),
        })?;

        // Skin cross sections with blend endCurves as Rail constraints to build the
        // G1/G2/G3 blend
        let mut start_rail = rail1.copy();
        let mut end_rail = rail2.copy();
        // (the status is not checked upstream: a NULL blend surface is SM_ERR below)
        let blend = match def.skin_deriv_surface(
            k,
            &cross_sections,
            &end.params,
            &mut start_rail,
            Some(&mut end_rail),
            tolerance,
        ) {
            Ok(blend) => blend,
            // too few intersection parameters: upstream reads and writes past the end of
            // its array here (UB-157), which the port does not reproduce
            Err(e @ (SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. })) => {
                return Err(e)
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // a NULL blend surface
            Err(e) => {
                return Err(Failure::new(OP_BLEND, SurfaceFailure::BlendSurfaceNotMade)
                    .caused_by(e)
                    .into_error())
            }
        };
        Ok(Self::from(blend))
    }
}

// ---- GlobalLineIntersect / GlobalCurveIntersect -----------------------------------------------------

impl Surface {
    /// The cache of this surface for a solve (`smsurf_GetSurfaceCache`, `NER`).
    pub(super) fn solve_cache<O: SolutionObject>(
        &self,
        k: &Kernel,
        handle: O,
        op: &'static str,
    ) -> Result<SurfaceCache<O>> {
        self.solve_cache_of(k, Some(handle), op)
    }

    /// The caller's cache of this surface with its tree built (`GetTree`, `NER`).
    fn held_cache<'c, O: SolutionObject>(
        k: &Kernel,
        cache: &'c mut SurfaceCache<O>,
        op: &'static str,
    ) -> Result<&'c SurfaceCache<O>> {
        match cache.get_tree(k) {
            Ok(_) => Ok(cache),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(e) => Err(Failure::new(op, SurfaceFailure::SolveCacheNotMade)
                .caused_by(e)
                .into_error()),
        }
    }

    /// [`Surface::solve_cache`] for an optional handle.
    fn solve_cache_of<O: SolutionObject>(
        &self,
        k: &Kernel,
        handle: Option<O>,
        op: &'static str,
    ) -> Result<SurfaceCache<O>> {
        let mut cache = match get_surface_cache::<O>(k, self, handle) {
            Ok(c) => c,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => {
                return Err(Failure::new(op, SurfaceFailure::SolveCacheNotMade)
                    .caused_by(e)
                    .into_error())
            }
        };
        // the solves' GetTree (NER): a reused cache whose tree is not built yet
        // (the surface's cache slot) builds it now
        if cache.tree().is_none() {
            Self::held_cache(k, &mut cache, op)?;
        }
        Ok(cache)
    }

    fn solve_cache_from_context<O: SolutionObject>(
        &self,
        k: &Kernel,
        handle: Option<O>,
        op: &'static str,
        context: Option<&mut dyn SurfaceSolveContext<O>>,
    ) -> Result<SurfaceCache<O>> {
        match context {
            None => self.solve_cache_of(k, handle, op),
            Some(context) => context.build_surface_cache(k, self, handle),
        }
    }

    /// [`Surface::solve_cache_from_context`] for a solve that only reads the cache: the
    /// context's lent cache ([`SurfaceSolveContext::lend_surface_cache`]).
    fn lent_cache_from_context<O: SolutionObject>(
        &self,
        k: &Kernel,
        handle: Option<O>,
        op: &'static str,
        context: Option<&mut dyn SurfaceSolveContext<O>>,
    ) -> Result<LentSurfaceCache<O>> {
        match context {
            None => self
                .solve_cache_of(k, handle, op)
                .map(LentSurfaceCache::Owned),
            Some(context) => context.lend_surface_cache(k, self, handle),
        }
    }

    /// Intersections of the line `line_point + t * line_vector` with the surface over
    /// `uv_domain` (`GlobalLineIntersect`): the plane override for a plane, else
    /// [`Surface::base_global_line_intersect`]. `surface` is this surface's handle in
    /// the solutions' objects.
    ///
    /// # Errors
    ///
    /// Those of the kind's body.
    #[allow(clippy::too_many_arguments)]
    pub fn global_line_intersect<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: O,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        self.global_line_intersect_in(
            k,
            Some(surface),
            None,
            uv_domain,
            line_point,
            line_vector,
            line_interval,
            fire_ray,
            distance_tolerance,
        )
    }

    /// [`Surface::global_line_intersect`] over `cache`, this surface's cache when the
    /// caller holds it (upstream's `smsurf_GetSurfaceCache` hands every caller the
    /// one cache of the surface, with whatever tree and flags its holder set); `None`
    /// builds one. `surface` (optional) is this surface's handle.
    ///
    /// # Errors
    ///
    /// Those of the kind's body.
    #[allow(clippy::too_many_arguments)]
    pub fn global_line_intersect_in<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: Option<O>,
        cache: Option<&mut SurfaceCache<O>>,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        self.global_line_intersect_under(
            k,
            surface,
            cache,
            None,
            None,
            uv_domain,
            line_point,
            line_vector,
            line_interval,
            fire_ray,
            distance_tolerance,
            None,
        )
    }

    /// [`Surface::global_line_intersect`] with caller-supplied topology prepared
    /// only if the inherited base solver requests a surface cache. Analytic
    /// overrides keep their existing dispatch and early-return behavior.
    ///
    /// # Errors
    /// Those of the line solve, cache preparation and trimmed point classification.
    #[allow(clippy::too_many_arguments)]
    pub fn global_line_intersect_with_context<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: Option<O>,
        cache: Option<&mut SurfaceCache<O>>,
        context: &mut dyn SurfaceSolveContext<O>,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        self.global_line_intersect_under(
            k,
            surface,
            cache,
            Some(context),
            None,
            uv_domain,
            line_point,
            line_vector,
            line_interval,
            fire_ray,
            distance_tolerance,
            None,
        )
    }

    /// [`Surface::global_line_intersect_in`] (no `context`) or
    /// [`Surface::global_line_intersect_with_context`], the solve running in `modes`
    /// (`None`: the surface cache's own, [`SolveModes::of`]). The caller's cache keeps
    /// its flags. `operand_interval` carries the original segment ends through any
    /// clipping of `line_interval` by the plane's dispatch.
    ///
    /// # Errors
    ///
    /// Those of the kind's body.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn global_line_intersect_under<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: Option<O>,
        cache: Option<&mut SurfaceCache<O>>,
        context: Option<&mut dyn SurfaceSolveContext<O>>,
        modes: Option<SolveModes>,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
        operand_interval: Option<Extent1d>,
    ) -> Result<SolutionArray<O>> {
        let source = match cache {
            Some(cache) => LineCacheSource::Caller(cache),
            None => LineCacheSource::Fresh,
        };
        match (self.kind(), context) {
            // (the plane's base solve runs on this surface, its face's, with the
            // caller's cache and context)
            (SurfaceKind::Plane(p), Some(context)) => p.global_line_intersect_with_base(
                uv_domain,
                line_point,
                line_vector,
                line_interval,
                fire_ray,
                distance_tolerance,
                |sub_interval| {
                    self.base_global_line_intersect_from(
                        k,
                        surface,
                        source,
                        Some(context),
                        modes,
                        uv_domain,
                        line_point,
                        line_vector,
                        Some(sub_interval),
                        fire_ray,
                        distance_tolerance,
                        operand_interval,
                    )
                },
            ),
            // (without a context, `Plane::global_line_intersect_in`: the base solve
            // runs on the bare plane)
            (SurfaceKind::Plane(p), None) => p.global_line_intersect_with_base(
                uv_domain,
                line_point,
                line_vector,
                line_interval,
                fire_ray,
                distance_tolerance,
                |sub_interval| {
                    Surface::from(p.clone()).base_global_line_intersect_from(
                        k,
                        surface,
                        source,
                        None,
                        modes,
                        uv_domain,
                        line_point,
                        line_vector,
                        Some(sub_interval),
                        fire_ray,
                        distance_tolerance,
                        operand_interval,
                    )
                },
            ),
            (_, context) => self.base_global_line_intersect_from(
                k,
                surface,
                source,
                context,
                modes,
                uv_domain,
                line_point,
                line_vector,
                line_interval,
                fire_ray,
                distance_tolerance,
                operand_interval,
            ),
        }
    }

    /// `SmSurface::GlobalLineIntersect` (the base body): the line can be a ray
    /// (`fire_ray`, only the closest intersection is kept), an infinite line or a
    /// segment (`line_interval`). The solutions are `[line t, surface u, surface v]`,
    /// in increasing `t`. The line-surface leaf solves of the surface cache's tree are
    /// merged (duplicates dropped, solution pairs that bracket a stretch of line on
    /// the surface become ranges), and a line coincident with the surface becomes the
    /// range(s) of its drop onto it.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` for a zero line vector; `SM_ERR_NULL_POINTER` when the cache
    /// cannot be built; [`SolidError::Unported`]: `LocalPointSolve`
    /// (`surface.surface_p5`), `DropCurve` (`intersect.surface_drop_lib_p3`) and the
    /// callees of the leaf solves.
    #[allow(clippy::too_many_arguments)]
    pub fn base_global_line_intersect<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: O,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        self.base_global_line_intersect_in(
            k,
            Some(surface),
            None,
            uv_domain,
            line_point,
            line_vector,
            line_interval,
            fire_ray,
            distance_tolerance,
        )
    }

    /// [`Surface::base_global_line_intersect`] over `cache` (see
    /// [`Surface::global_line_intersect_in`]).
    ///
    /// # Errors
    ///
    /// Those of [`Surface::base_global_line_intersect`].
    #[allow(clippy::too_many_arguments)]
    pub fn base_global_line_intersect_in<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: Option<O>,
        cache: Option<&mut SurfaceCache<O>>,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        let source = match cache {
            Some(c) => LineCacheSource::Caller(c),
            None => LineCacheSource::Fresh,
        };
        self.base_global_line_intersect_from(
            k,
            surface,
            source,
            None,
            None,
            uv_domain,
            line_point,
            line_vector,
            line_interval,
            fire_ray,
            distance_tolerance,
            None,
        )
    }

    /// [`Surface::global_line_intersect`] with the surface's cache kept in `held`
    /// across calls, as upstream keeps it on the surface (`smsurf_GetSurfaceCache`):
    /// the first call builds it ([`get_surface_cache`]) and stores the outcome, later
    /// calls reuse it. A failed build is kept too: the build is deterministic, so
    /// building again from the same surface fails the same way (upstream retries it).
    /// A plane builds its own cache (only its coincident-line branch needs one).
    /// `held` must only ever be used with this surface, unchanged, and `surface`.
    ///
    /// # Errors
    ///
    /// As [`Surface::global_line_intersect`]; a kept failed build returns its error
    /// again.
    #[allow(clippy::too_many_arguments)]
    pub fn global_line_intersect_held<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: O,
        held: &mut HeldSolveCache<O>,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        self.global_line_intersect_held_from(
            k,
            surface,
            held,
            None,
            uv_domain,
            line_point,
            line_vector,
            line_interval,
            fire_ray,
            distance_tolerance,
        )
    }

    /// [`Self::global_line_intersect_held`] with an independent topology service.
    /// A retained trimmed cache receives classification even when no build occurs.
    /// `held` and the context must name the same unchanged geometry and topology.
    ///
    /// # Errors
    /// Those of the solve, cache preparation and face classification.
    pub fn global_line_intersect_held_with_context<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: O,
        held: &mut HeldSolveCache<O>,
        context: &mut dyn SurfaceSolveContext<O>,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        self.global_line_intersect_held_from(
            k,
            surface,
            held,
            Some(context),
            uv_domain,
            line_point,
            line_vector,
            line_interval,
            fire_ray,
            distance_tolerance,
        )
    }

    fn global_line_intersect_held_from<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: O,
        held: &mut HeldSolveCache<O>,
        context: Option<&mut dyn SurfaceSolveContext<O>>,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        match self.kind() {
            SurfaceKind::Plane(p) => p.global_line_intersect_in(
                k,
                Some(surface),
                None,
                uv_domain,
                line_point,
                line_vector,
                line_interval,
                fire_ray,
                distance_tolerance,
            ),
            _ => self.base_global_line_intersect_from(
                k,
                Some(surface),
                LineCacheSource::Held(held),
                context,
                None,
                uv_domain,
                line_point,
                line_vector,
                line_interval,
                fire_ray,
                distance_tolerance,
                None,
            ),
        }
    }

    /// [`Surface::global_line_intersect`] whose surface cache, when the solve fetches
    /// one (`smsurf_GetSurfaceCache`), is `face_cache`'s: the caller that holds the
    /// face owning this surface builds the face's trimmed cache, and the solve's
    /// `sm_IsPointValid` runs its point test. A plane builds its own cache (only its
    /// coincident-line branch needs one), as in [`Surface::global_line_intersect_held`].
    /// The cache is built at most once.
    ///
    /// # Errors
    ///
    /// As [`Surface::global_line_intersect`]; a failed build is `SM_ERR_NULL_POINTER`
    /// (upstream's `NER`), [`SolidError::Unported`] passes through.
    #[allow(clippy::too_many_arguments)]
    pub fn global_line_intersect_built<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: O,
        face_cache: &mut dyn FaceSolveCache<O>,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        match self.kind() {
            SurfaceKind::Plane(p) => p.global_line_intersect_in(
                k,
                Some(surface),
                None,
                uv_domain,
                line_point,
                line_vector,
                line_interval,
                fire_ray,
                distance_tolerance,
            ),
            _ => self.base_global_line_intersect_from(
                k,
                Some(surface),
                LineCacheSource::Face(face_cache),
                None,
                None,
                uv_domain,
                line_point,
                line_vector,
                line_interval,
                fire_ray,
                distance_tolerance,
                None,
            ),
        }
    }

    /// The body of [`Surface::base_global_line_intersect_in`] with the cache from
    /// `source`, the solve running in `modes` (`None`: the cache's own).
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn base_global_line_intersect_from<O: SolutionObject>(
        &self,
        k: &Kernel,
        surface: Option<O>,
        source: LineCacheSource<'_, O>,
        mut context: Option<&mut dyn SurfaceSolveContext<O>>,
        modes: Option<SolveModes>,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Vec3,
        line_interval: Option<&Extent1d>,
        fire_ray: bool,
        distance_tolerance: f64,
        operand_interval: Option<Extent1d>,
    ) -> Result<SolutionArray<O>> {
        // check input - LineVector must be NonZero
        // (`SER(SM_ERR_INVALID_INPUT)`: the exact status, which callers may ignore)
        if line_vector.length_squared() < EFF_ZERO_SQ {
            return Err(SolidError::surface(
                OP_LINE,
                SurfaceFailure::LineDirectionZero,
            ));
        }

        // init output
        let mut sols: SolutionArray<O> = SolutionArray::new();

        // local Surface Cache
        // (`held`: the caller's cache, which the coincident traces below share)
        let mut held: Option<&mut SurfaceCache<O>> = None;
        let mut built;
        let mut owned;
        // the trimmed cache's point test (`sm_IsPointValid` -> `PointTest`)
        let mut face_cache: Option<&mut (dyn FaceSolveCache<O> + '_)> = None;
        let cache = match source {
            LineCacheSource::Face(source) => {
                owned = match source.build(k) {
                    Ok(c) => c,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(e) => {
                        return Err(Failure::new(OP_LINE, SurfaceFailure::SolveCacheNotMade)
                            .caused_by(e)
                            .into_error())
                    }
                };
                face_cache = Some(source);
                // the face's source ran the trimmed cache's own GetTree: the base
                // cache's cannot rebuild a face-owned tree
                let has_tree = owned.tree().is_some();
                let c = &mut **held.insert(&mut owned);
                if has_tree {
                    &*c
                } else {
                    Self::held_cache(k, c, OP_LINE)?
                }
            }
            LineCacheSource::Caller(c) => {
                // A caller solving through a face-aware context holds a cache that
                // context built, which already ran the owning face's virtual GetTree;
                // the bare base cache cannot rebuild a face-owned tree.
                let ready = context.is_some() && c.tree().is_some();
                let c = &mut **held.insert(c);
                if ready {
                    &*c
                } else {
                    Self::held_cache(k, c, OP_LINE)?
                }
            }
            LineCacheSource::Fresh => {
                built = self.lent_cache_from_context(
                    k,
                    surface,
                    OP_LINE,
                    context
                        .as_mut()
                        .map(|context| &mut **context as &mut dyn SurfaceSolveContext<O>),
                )?;
                // pSurfaceCache->GetTree() (NER): a cache made while a boolean operation
                // delays its tree builds it now
                // The context already performed the owning face's virtual GetTree.
                // Re-entering the bare base cache cannot rebuild a face-owned tree.
                // (only a context lends a shared cache, and with its tree)
                let ready = match &built {
                    LentSurfaceCache::Shared(_) => true,
                    LentSurfaceCache::Owned(c) => context.is_some() && c.tree().is_some(),
                };
                if ready {
                    &*built
                } else {
                    match &mut built {
                        LentSurfaceCache::Owned(c) => Self::held_cache(k, c, OP_LINE)?,
                        LentSurfaceCache::Shared(c) => &**c,
                    }
                }
            }
            LineCacheSource::Held(kept) => {
                match kept.get_or_insert_with(|| {
                    self.solve_cache_from_context(
                        k,
                        surface,
                        OP_LINE,
                        context
                            .as_mut()
                            .map(|context| &mut **context as &mut dyn SurfaceSolveContext<O>),
                    )
                }) {
                    Ok(c) => &*c,
                    Err(e) => return Err(e.clone()),
                }
            }
        };
        let face_queries = context
            .as_deref()
            .and_then(SurfaceSolveContext::face_queries);
        // (not upstream) the searches of the certified pass the operation keeps (none with
        // the memos off: every solve searches)
        let line_passes = context
            .as_deref()
            .and_then(SurfaceSolveContext::line_passes)
            .filter(|_| k.memoize_curve_caches);
        let tree = cache.tree().ok_or_else(|| {
            Failure::new(
                OP_LINE,
                SurfaceFailure::Defect {
                    why: "the surface cache has no tree, though each source gives one: \
                          GetTree builds it, or a solve context's build_surface_cache \
                          returns its cache with the tree ready",
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
        })?;
        let top = tree.top_node().ok_or_else(|| {
            Failure::new(
                OP_LINE,
                SurfaceFailure::Defect {
                    why: "the surface cache's tree has no top node, though a successful \
                          build makes one for the surface's domain",
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
        })?;
        let tree_box = tree.node(top)?.bbox;

        // scale LineVec so that its length is about 1 to improve solution tolerances
        let scale = max2(line_vector.length(), 0.1);
        let vec = line_vector / scale;
        let scaled_ivl = Extent1d::from_min_max(
            line_interval.map_or(0.0, |i| i.min() * scale),
            line_interval.map_or(1.0, |i| i.max() * scale),
        );
        // instance the Solver
        let mut gs = LsiGlobalSolver::new(
            k,
            tree,
            Some(cache.surface()),
            *uv_domain,
            line_point,
            vec, // preScale line: crLinePoint, crLineVector
            line_interval.map(|_| scaled_ivl),
            fire_ray,
            distance_tolerance,
        );
        gs.surface_cache = Some(cache);
        gs.modes = modes;
        gs.face_queries = face_queries;
        gs.face_cache = match face_cache.as_mut() {
            Some(f) => Some(&mut **f),
            None => None,
        };
        // (not upstream) the net the certified pass runs on, for the kinds whose net is
        // the surface; a net that cannot be made leaves the guesses alone, as upstream
        let net = match super::certified_line::LineNet::of(k, cache.surface()) {
            Ok(net) => net,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => None,
        };
        let scaled_operand =
            operand_interval.map(|i| Extent1d::from_min_max(i.min() * scale, i.max() * scale));
        let mut gs = super::p10::CertifiedLsi::new(gs, net, line_passes, scaled_operand);

        // traverse curve and surface sub-division trees
        // for each sub-division leaf pair that has intersecting boundaries
        //   call SmLSIGlobalSolver::LocalSolve()
        gs.solve_it(
            &SolveRequest {
                operation: SolverOperation::Intersect,
                solution_requested: SolutionRequested::All,
                tolerance_3d: distance_tolerance,
                best_answer_so_far_sq: BIG_DOUBLE,
                opt_vectors: &[],
            },
            &mut sols,
        )?;
        // (not upstream) the certified pass: the crossings the leaves' guesses left
        // (`surface::surface::p10`, module docs), added to the solve's solutions
        // with what it left undecided beside them, the side record
        std::mem::swap(&mut gs.solver.base.solutions, &mut sols);
        let certified = gs.certified_pass(k);
        std::mem::swap(&mut gs.solver.base.solutions, &mut sols);
        sols.set_side_record(certified?);
        // restore the original scaling to solution parameters
        for sol in sols.as_mut_slice() {
            *sol.start.param_mut(0)? /= scale;
            if sol.solution_type == SolutionType::RangeOfValues {
                *sol.end.param_mut(0)? /= scale;
            }
        }
        // (not upstream) and to the side record's
        let record = sols.take_side_record().unscaled(scale);
        sols.set_side_record(record);

        // If we are rayfiring then we need only the solution closest to the start of
        // the line.
        if fire_ray && !sols.is_empty() {
            // (not upstream) the side record keeps what starts before that solution
            let first = sols.get_at(0)?.start.param(0)?;
            let record = sols.take_side_record().before(first);
            sols.set_side_record(record);
            sols.set_size(1);
        }

        // Post process checking for coincidences over the intervals between solutions.
        // (This is generally the same code as in GlobalCurveIntersect(), encapsulated in
        // sm_GlobalCurveIntersectCombineSolutions().)

        // Remove duplicate solutions: re-execute the same solution check using the
        // line parameter length test.
        let param_tol = [
            max2(
                EFF_ZERO_SQRT * (1.0 + line_interval.map_or(1.0, Extent1d::max)).abs(),
                line_interval.map_or(1.0, Extent1d::length) * 0.0001,
            ),
            max2(
                EFF_ZERO_SQRT * (1.0 + uv_domain.max().x).abs(),
                (uv_domain.max().x - uv_domain.min().x) * 0.0001,
            ),
            max2(
                EFF_ZERO_SQRT * (1.0 + uv_domain.max().y).abs(),
                (uv_domain.max().y - uv_domain.min().y) * 0.0001,
            ),
        ];

        remove_repeated_solutions(&mut sols, &param_tol)?;
        // Now classify SolutionPoints to exclude a total coincident case.
        //  Points are not coincident when
        //   1. line tangent is not perp to surface normal,
        //   2. Surface's NormalSection curvature in direction of line is far from linear.
        let num_sols = sols.len();
        let mut might_be_coincident = num_sols > 0;
        let mut sr_eval = SurfaceEval::with_uv_and_sect_dir(k, Some(self), 0.0, 0.0, line_vector);

        // for every solution - classify solution points as Coincident/NotCoincident
        for ii in 0..num_sols {
            let sol = sols.get_at(ii)?;
            for (end, check) in [
                (&sol.start, true),
                (&sol.end, sol.solution_type == SolutionType::RangeOfValues),
            ] {
                if !check {
                    continue;
                }
                sr_eval.set_uv_coords(end.param(1)?, end.param(2)?);

                // When line tangent not perp to surfNormal - can't be coincident (the
                // fork's `SER(SetUV)` passes the evaluation's status on, WR-663,
                // tangency-labs/smlib 21dcf69)
                sr_eval.eval_normal(k)?;
                let normal = sr_eval.values()[2][2];
                if line_vector.is_perpendicular_to(normal, EFF_ZERO_RAD) {
                    // if SurfaceNormalSection curvature is far from linear - can't be
                    // coincident
                    ignore_status(sr_eval.eval_normal_section(k))?;
                    let curvature = sr_eval.stored_section().1;
                    let surf_size = 2.0 * tree_box.max_dimension();
                    if curvature.abs() > (1.0 / surf_size) {
                        might_be_coincident = false;
                    }
                } else {
                    might_be_coincident = false;
                }
            }
        }

        // when all solution points might be coincident, check for total coincidence
        if might_be_coincident {
            // Do a really fast although not extremely robust check for coincidence

            // create a SmBSplineLine segment with current line interval parameterization
            let mut line_start = line_point;
            let mut line_end = line_point + line_vector;
            let mut line_interval_used = Extent1d::from_min_max(0.0, 1.0);
            if let Some(i) = line_interval {
                line_start = line_point + i.min() * line_vector;
                line_end = line_point + i.max() * line_vector;
                line_interval_used = *i;
            }
            let Ok(mut line) = BSplineCurve::create_line_segment(3, line_start, line_end) else {
                return Ok(sols);
            };
            // (status ignored upstream; passed on as the fork does)
            line.edit_parameterization(&line_interval_used)?;
            let line = Curve::from(line);

            // Check Surface/LineSegment Coincidence (its point solve reaches the
            // surface's face through the caller's context, when there is one, else
            // through the caller holding the face: upstream's surface knows its face)
            // (its fast drop tests the face only when the solve's point testing is on)
            let found = if let Some(context) = context.as_deref_mut() {
                self.simple_coincidence_checker_from::<O>(
                    k,
                    uv_domain,
                    &line,
                    &line_interval_used,
                    distance_tolerance,
                    true, // bAllowPartialCoinc [B122]
                    [None, surface],
                    Some(cache),
                    Some(context),
                    modes.is_some_and(|m| !m.point_test_enabled),
                    None,
                )?
            } else if let Some(face) = face_cache {
                self.simple_coincidence_checker_face_tested::<O>(
                    k,
                    uv_domain,
                    &line,
                    &line_interval_used,
                    distance_tolerance,
                    true, // bAllowPartialCoinc [B122]
                    [None, surface],
                    &mut |k, uv, tol| face.fast_drop_test(k, uv, tol),
                )?
            } else {
                self.simple_coincidence_checker::<O>(
                    k,
                    uv_domain,
                    &line,
                    &line_interval_used,
                    distance_tolerance,
                    true, // bAllowPartialCoinc [B122]
                    [None, surface],
                )?
            };

            // Put the end points of the intersection into separate solutions
            if found.is_some() {
                // (not upstream) the side record outlives the reset: a pass that ran stays
                // a pass that ran. The points it added go with the guesses', as upstream
                // replaces every point by the coincident ranges (each point here has the
                // line square to the normal within EFF_ZERO_RAD, so a crossing the pass
                // certified, of a regular Jacobian, reaches here only that near tangency),
                // and what it typed was typed against those points: nothing it decided
                // stands for the ranges, so the whole line is undecided (a crossing dropped
                // is never read as absent). A pass that did not run stays not run.
                let record = match sols.take_side_record() {
                    SideRecord::NotRun => SideRecord::NotRun,
                    _ => SideRecord::undecided(Vec::new()),
                };
                sols.reset();
                sols.set_side_record(record);

                // (the drop's trace gets the surface's cache, `smsurf_GetSurfaceCache`:
                // the caller's, else the face's through a face-aware context)
                let mut from_context;
                let held = match (held, context.as_deref_mut()) {
                    (Some(c), _) => Some(c),
                    (None, Some(context)) if self.face()?.is_some() => {
                        from_context = context.build_surface_cache(k, self, surface)?;
                        Some(&mut from_context)
                    }
                    (None, _) => None,
                };
                let dropped = self.drop_and_trim_curve_in::<NoObject, O>(
                    k,
                    held,
                    uv_domain,
                    &line,
                    &line_interval_used,
                    distance_tolerance,
                    false,
                    true,
                    None,
                )?;
                let mut dist_to_surface = dropped.max_drop_to_surf;
                let mut uv_curves: Vec<Curve> = dropped.uv_curves;

                // If the curve is entirely interior to the surface, then
                // DropAndTrimCurve won't find it; in that case use DropCurve. (Its trace
                // gets the surface's cache as above: the face's through a face-aware
                // context, whose point test classifies against the face.)
                if uv_curves.is_empty() {
                    let (curves, dist, _deviation) = surface_drop_curve(
                        k,
                        self,
                        uv_domain,
                        &line,
                        &line_interval_used,
                        distance_tolerance,
                        false,
                        context.as_mut().map(|solver| DropSolveContext {
                            solver: &mut **solver,
                            handle: surface,
                        }),
                    )?;
                    uv_curves = curves;
                    dist_to_surface = dist;
                }

                // for every UVCurve - add a range solution to rSolutions array
                for uv_curve in &uv_curves {
                    let ivl = uv_curve.natural_interval();
                    let mut sol = Solution::<O>::new();
                    sol.num_variables = 3;
                    sol.solution_type = SolutionType::RangeOfValues;

                    let pnt = uv_curve.evaluate_point(k, ivl.min())?;
                    sol.start.solution_value = dist_to_surface;
                    *sol.start.param_mut(0)? = ivl.min();
                    *sol.start.param_mut(1)? = pnt.x;
                    *sol.start.param_mut(2)? = pnt.y;

                    let pnt = uv_curve.evaluate_point(k, ivl.max())?;
                    sol.end.solution_value = dist_to_surface;
                    *sol.end.param_mut(0)? = ivl.max();
                    *sol.end.param_mut(1)? = pnt.x;
                    *sol.end.param_mut(2)? = pnt.y;

                    sols.add(&sol);
                }
                return Ok(sols);
            }
        }
        // arrive here when: 1. line is not totally coincident with surface and
        //                   2. all rSolutions are ordered with increasing LineParam values.
        //    note: Repeated equal LineParam value rSolutions are expected when the
        //          curve intersects a surface seam or singularity.

        // next: Find and combine solution pairs that bracket line intervals that are
        // coincident with the surface.

        // lProcessEnd :== Index of LastSolution. Increments as solutions are processed
        let mut processed_end = 0;

        // for every unprocessed solution - see if it and LastSolution bracket a
        // coincident line interval
        let mut ii = 1;
        while ii < sols.len() {
            // part 1. Set bDoCombine for LastSolution to CurrentSolution BetweenIvl
            let mut do_combine = false;

            // LastSol locals
            let last_sol = sols.get_at(processed_end)?;
            let last_is_range = last_sol.solution_type == SolutionType::RangeOfValues;
            let last_end = if last_is_range {
                last_sol.end
            } else {
                last_sol.start
            };
            let last_uv = Point2::new(last_end.param(1)?, last_end.param(2)?);

            // When multiple sols have SameLineParam due to curve/SurfSeam or
            // curve/SurfSingularity xsects - use closest to LastEnd in SurfParam space
            let mut jj = ii + 1;
            while jj < sols.len() {
                let si = sols.get_at(ii)?;
                let sj = sols.get_at(jj)?;
                // when next solution has SameLineParam, set Closest = Sol closest to
                // LastEnd in SurfParam space
                if (si.start.param(0)? - sj.start.param(0)?).abs() < EFF_ZERO {
                    // get surfParam space distances to the LastEnd
                    let u_diff1 = (si.start.param(1)? - last_end.param(1)?).abs();
                    let v_diff1 = (si.start.param(2)? - last_end.param(2)?).abs();
                    let u_diff2 = (sj.start.param(1)? - last_end.param(1)?).abs();
                    let v_diff2 = (sj.start.param(2)? - last_end.param(2)?).abs();

                    // target the solution closest to LastEnd in SurfParam space
                    if u_diff2 + v_diff2 < u_diff1 + v_diff1 {
                        // swap solution ordering placing closest solution into ii slot
                        sols.swap(ii, jj)?;
                    }
                } else {
                    // quit at the first NotSameLineParam value sol
                    break;
                }
                jj += 1;
            }

            // Current Solution Locals
            let curr_sol = sols.get_at(ii)?;
            let curr_start = curr_sol.start;
            let curr_uv = Point2::new(curr_start.param(1)?, curr_start.param(2)?);

            // Between Last/Current Solution Locals
            let mut between_ivl = Extent1d::from_value(last_end.param(0)?);
            between_ivl.add_value(curr_start.param(0)?);
            let mut between_uv_domain = Extent2d::new();
            between_uv_domain.add_point(last_uv);
            between_uv_domain.add_point(curr_uv);

            'decide: {
                // NoCoincidentIvlTest: lastEnd LineParamValue > CurrentStart
                // LineParamValue + tol
                if last_end.param(0)? > curr_start.param(0)? + EFF_ZERO_SQRT {
                    // Have a case of range including the next solution (probably a
                    // point solution). That's ok to have a range with a closest point
                    // solution so save both. Or have a case of curve falling along seam
                    // or something nasty like that - don't combine
                    break 'decide;
                }

                // NoCoincidentIvlTest: Solutions across seams, same LineParams, very
                // different SurfParams.
                if between_ivl.length() < EFF_ZERO_SQRT
                    && ((last_uv.x - curr_uv.x).abs() > 0.99 * uv_domain.x_length()
                        || (last_uv.y - curr_uv.y).abs() > 0.99 * uv_domain.y_length())
                {
                    break 'decide;
                }

                // NoCoincidentIvlTest: BetweenUVDomain adjoint to intersection's
                // surfaceTargetUVDomain (disjoint extents return an error)
                match between_uv_domain.intersect(uv_domain) {
                    Ok(d) => between_uv_domain = d,
                    Err(_) => break 'decide,
                }

                // NoCoincidentIvlTest: Line's BetweenIvl MidPoint too far from surface
                {
                    // expand BetweenUVDomain for upcoming LocalPointSolve call.
                    let expand_dist = 1.1
                        * EFF_ZERO
                        * (1.0
                            + max2(
                                max2(last_end.param(1)?.abs(), curr_start.param(1)?.abs()),
                                max2(last_end.param(2)?.abs(), curr_start.param(2)?.abs()),
                            ));
                    between_uv_domain.expand_absolute(expand_dist);

                    // However, the domain must not spill out of the given domain.
                    match between_uv_domain.intersect(uv_domain) {
                        Ok(d) => between_uv_domain = d,
                        Err(_) => break 'decide,
                    }

                    let curve_ivl_mid_pt = line_point + between_ivl.evaluate(0.5) * line_vector;
                    let uv_guess = between_uv_domain.evaluate(0.5, 0.5);

                    // when Line's BetweenIvl MidPoint distance to surface is bigger
                    // than tolerance
                    let (success, solution) = surface_local_point_solve::<O>(
                        k,
                        self,
                        &between_uv_domain,
                        SolverOperation::Minimize,
                        curve_ivl_mid_pt,
                        uv_guess,
                    )?;
                    if !success || solution.start.solution_value > distance_tolerance {
                        break 'decide;
                    }
                }

                // If make it to here we assume the Line's BetweenIvl is coincident to
                // the surface because the Line's BetweenIvl mid point is within
                // tolerance of the surface.
                do_combine = true;
            }

            // Part 2: Arrive here when Line BetweenIvl is classified as
            // Coincident/NotCoincident
            if do_combine {
                let joined = join_across_coincidence(last_sol, &curr_sol, line_interval)?;
                sols.set_at(processed_end, &joined)?;
            } else {
                // Move current solution down to end of processed list - increment
                // processed count
                processed_end += 1;
                if ii != processed_end {
                    sols.set_at(processed_end, &curr_sol)?;
                }
            }
            ii += 1;
        }

        // Shrink solutions down to the proper size after all of resizing has been done.
        if sols.len() > processed_end + 1 {
            sols.set_size(processed_end + 1);
        }

        Ok(sols)
    }

    /// The intersections of `curve` over `interval` with the surface over `uv_domain`
    /// within `tol_3d` (`GlobalCurveIntersect`), sorted along the curve: solutions are
    /// `[curve t, surface u, surface v]`, naming `handles` (the curve, the surface).
    /// A degenerate curve is a point solve; a straight B-spline is a line
    /// intersection; a curve coincident with the surface becomes the range(s) of its
    /// drop onto it; otherwise the curve and surface cache trees are solved and the
    /// solutions combined ([`super::p10::global_curve_intersect_combine_solutions`]).
    /// A curve that lies on the surface over some knot spans only gives those spans
    /// as ranges, and the trees are solved over the rest (not upstream, #19912).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` when a cache cannot be built; those of the evaluations,
    /// the sub-solves and the drops; [`SolidError::Unported`] from unported callees
    /// (`surface.surface_p5`, `intersect.surface_drop_lib_p3`, ...).
    pub fn global_curve_intersect<O: SolutionObject>(
        &self,
        k: &Kernel,
        handles: [O; 2],
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        let [curve_handle, surface_handle] = handles;
        self.global_curve_intersect_in(
            k,
            [Some(curve_handle), Some(surface_handle)],
            None,
            uv_domain,
            curve,
            interval,
            distance_tolerance,
        )
    }

    /// [`Surface::global_curve_intersect`] over `cache`, this surface's cache when the
    /// caller holds it (upstream's `smsurf_GetSurfaceCache` hands every caller the
    /// one cache of the surface, with whatever tree and flags its holder set; here the
    /// line, point and tree solves use it); `None` builds one. The `handles` (curve,
    /// surface) are optional.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::global_curve_intersect`].
    #[allow(clippy::too_many_lines)]
    pub fn global_curve_intersect_in<O: SolutionObject>(
        &self,
        k: &Kernel,
        handles: [Option<O>; 2],
        cache: Option<&mut SurfaceCache<O>>,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        self.global_curve_intersect_from(
            k,
            handles,
            cache,
            None,
            None,
            uv_domain,
            curve,
            interval,
            distance_tolerance,
        )
    }

    /// [`Surface::global_curve_intersect`] using real owning-face cache context
    /// supplied by the caller. The context is not consulted before the existing
    /// numerical fast paths reach their cache acquisition point.
    ///
    /// # Errors
    /// Those of the intersection, topology preparation and face classification.
    #[allow(clippy::too_many_arguments)]
    pub fn global_curve_intersect_with_context<O: SolutionObject>(
        &self,
        k: &Kernel,
        handles: [Option<O>; 2],
        cache: Option<&mut SurfaceCache<O>>,
        context: &mut dyn SurfaceSolveContext<O>,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        self.global_curve_intersect_from(
            k,
            handles,
            cache,
            Some(context),
            None,
            uv_domain,
            curve,
            interval,
            distance_tolerance,
        )
    }

    /// [`Surface::global_curve_intersect_in`] (no `context`) or
    /// [`Surface::global_curve_intersect_with_context`], the solve running in `modes`
    /// (`None`: the surface cache's own, [`SolveModes::of`]): its tree solves, line
    /// solve and point solves read them, and the caller's cache keeps its flags. The
    /// point solves' fast drop tests the face only when the solve's point testing is
    /// on and the cache's is too.
    ///
    /// # Errors
    ///
    /// Those of [`Surface::global_curve_intersect`].
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub(crate) fn global_curve_intersect_from<O: SolutionObject>(
        &self,
        k: &Kernel,
        handles: [Option<O>; 2],
        mut cache: Option<&mut SurfaceCache<O>>,
        mut context: Option<&mut dyn SurfaceSolveContext<O>>,
        modes: Option<SolveModes>,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        distance_tolerance: f64,
    ) -> Result<SolutionArray<O>> {
        let [curve_handle, surface_handle] = handles;
        let point_test_off = modes.is_some_and(|m| !m.point_test_enabled);

        // Special case DegenerateCurve/Surface intersections
        if curve.is_degenerate(k, EFF_ZERO, Some(interval))? {
            let pnt = curve.evaluate_point(k, interval.min())?;

            // pass call to global surface/point intersect (status not checked: what the
            // call found before failing stays in the solutions)
            let mut sols: SolutionArray<O> = SolutionArray::new();
            let solve = if let Some(context) = context {
                let point_solve = if point_test_off {
                    Self::global_point_solve_into_with_context_point_test_off
                } else {
                    Self::global_point_solve_into_with_context
                };
                point_solve(
                    self,
                    k,
                    surface_handle,
                    cache.as_deref(),
                    context,
                    uv_domain,
                    SolverOperation::Intersect,
                    pnt,
                    distance_tolerance,
                    None,
                    SolutionRequested::Single,
                    &mut sols,
                )
            } else {
                self.global_point_solve_into::<O>(
                    k,
                    surface_handle,
                    uv_domain,
                    SolverOperation::Intersect,
                    pnt,
                    distance_tolerance,
                    None,
                    SolutionRequested::Single,
                    &mut sols,
                )
            };
            // (passed on as the fork does, WR-663, tangency-labs/smlib 21dcf69)
            solve?;

            // set output values
            for sol in sols.as_mut_slice() {
                sol.num_objects = 2;
                sol.objects[0] = curve_handle;
                sol.objects[1] = surface_handle;
                *sol.start.param_mut(2)? = sol.start.param(1)?;
                *sol.start.param_mut(1)? = sol.start.param(0)?;
                *sol.start.param_mut(0)? = interval.min();
            }
            return Ok(sols);
        }

        // Special case Line/Surface intersections
        if b_spline_part(curve).is_some() {
            // Note: cannot use IsLinear() here: for GlobalLineIntersect(), we also
            // require constant speed. Use IsLine(). [B196] Tolerance: whatever we use
            // here can result in errors of that magnitude, so use a very tight one.
            if curve.is_line(k, 10, EFF_ZERO)?.is_some() {
                // get Line value at param=0.0 avoiding interval boundary problems
                let pv = curve.evaluate(k, interval.min(), 1, true, false)?;
                let (Some(&p0), Some(&d1)) = (pv.first(), pv.get(1)) else {
                    return Err(SolidError::surface(
                        OP_CURVE,
                        SurfaceFailure::Defect {
                            why: "the line's evaluation returned no point or first \
                                  derivative, though it returns the derivatives 0..=1 asked \
                                  of it",
                        },
                    ));
                };
                let line_point = p0 - interval.min() * d1;
                let operand_interval = context.as_deref().and_then(|context| {
                    curve_handle
                        .and_then(|curve| context.line_operand_interval(curve))
                        .or_else(|| interval.is_bounded().then_some(*interval))
                });

                // pass call to global surface/line intersect
                let mut sols = self.global_line_intersect_under(
                    k,
                    surface_handle,
                    cache,
                    context,
                    modes,
                    uv_domain,
                    line_point,
                    d1,
                    Some(interval),
                    false,
                    distance_tolerance,
                    operand_interval,
                )?;

                // for every solution set the object values
                for sol in sols.as_mut_slice() {
                    sol.num_objects = 2;
                    sol.objects[0] = curve_handle;
                    sol.objects[1] = surface_handle;
                }
                return Ok(sols);
            }
        }

        // init output
        let mut sols: SolutionArray<O> = SolutionArray::new();

        // Run quick not robust coincidence check.
        let coincident = self.curve_coincidence_found(
            k,
            handles,
            cache.as_deref(),
            context.as_deref_mut(),
            uv_domain,
            curve,
            interval,
            distance_tolerance,
            true,
            point_test_off,
        )?;

        // the parts of the curve the general solve looks at: all of it, unless parts
        // of it lie on the surface
        let mut gaps = vec![*interval];

        // When Coincident - make 3Dcurve projection an interval solution
        //                   more than 1 when curve wanders in and out of surface
        //                   boundary by more than dDistanceTolerance
        if coincident {
            let (uv_curves, dist_to_surface) = self.coincident_drop(
                k,
                surface_handle,
                cache.as_deref_mut(),
                context.as_deref_mut(),
                uv_domain,
                curve,
                interval,
                distance_tolerance,
            )?;

            // A curve that lies in a plane over some knot spans and leaves it over
            // others (#19912): those spans become ranges, and the general solve looks for
            // crossings over the rest.
            let split = if dist_to_surface <= distance_tolerance {
                None
            } else {
                self.spans_in_plane(k, handles, curve, interval, distance_tolerance)?
            };

            // A curve with no span in the plane only touches it at places. It is taken for on
            // the plane all along, as upstream does, and where it is farthest from it is noted,
            // so that a boolean that lost a wave there is done again with the touches alone
            // (`crate::kernel::AddedCrossings::with_touches`).
            let split = match (split, self.kind()) {
                (Some((ranges, _)), SurfaceKind::Plane(plane))
                    if ranges.is_empty() && !k.contact_readings().crossings().takes_touches() =>
                {
                    if let Some(nurb) = b_spline_part(curve).and_then(BSplineCurve::gw_nurb) {
                        let (origin, normal, _) = plane.is_planar();
                        let dips = super::plane_crossings::dips_between(
                            k,
                            curve,
                            nurb,
                            interval,
                            (origin, normal),
                            distance_tolerance,
                        )?;
                        k.contact_readings().crossings().note_withheld(&dips);
                    }
                    None
                }
                (split, _) => split,
            };

            // Otherwise: a range solution per dropped curve
            let Some((ranges, span_gaps)) = split else {
                for uv_curve in &uv_curves {
                    sols.add(&coincident_range(k, handles, uv_curve, dist_to_surface)?);
                }
                return Ok(sols);
            };
            for range in &ranges {
                sols.add(range);
            }
            gaps = span_gaps;
        }

        // arrive here - need to do a general surf/curve intersection

        // Get surface cache before the curve cache. (SmSurfaceCache::GetTree() can
        // cause lots of additions to the curve cache, which could push this curve's
        // cache right out of the queue. So get the curve's cache afterwards.)
        let built;
        let surface_cache = if let Some(c) = cache {
            // (a cache of a face-aware context already ran the face's GetTree, as in
            // the line intersection)
            if context.is_some() && c.tree().is_some() {
                &*c
            } else {
                Self::held_cache(k, c, OP_CURVE)?
            }
        } else {
            built = self.lent_cache_from_context(
                k,
                surface_handle,
                OP_CURVE,
                context
                    .as_mut()
                    .map(|context| &mut **context as &mut dyn SurfaceSolveContext<O>),
            )?;
            &*built
        };
        let face_queries = context
            .as_deref()
            .and_then(SurfaceSolveContext::face_queries);
        let surface_tree = surface_cache.tree().ok_or_else(|| {
            Failure::new(
                OP_CURVE,
                SurfaceFailure::Defect {
                    why: "the surface cache has no tree, though each source gives one: \
                          GetTree builds it, or a solve context's build_surface_cache \
                          returns its cache with the tree ready",
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
        })?;
        let curve_cache =
            match crate::curve::curve::p5::make_curve_cache::<O>(k, curve, curve_handle) {
                Ok(c) => c,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    return Err(Failure::new(OP_CURVE, SurfaceFailure::SolveCacheNotMade)
                        .caused_by(e)
                        .into_error())
                }
            };
        let curve_tree = curve_cache.tree().ok_or_else(|| {
            Failure::new(OP_CURVE, SurfaceFailure::SolveCacheNotMade).into_error()
        })?;

        // the solutions name the trees' owners (LocalSolve: the curve, sm_GetOriginalSurface)
        let surface_domain = surface_cache.surface().natural_uv_domain_with_nurb(k)?;
        let operands = SolveOperands {
            operands: [
                curve_tree
                    .owner_object()?
                    .map(|h| (h, OperandDomain::Curve(curve.natural_interval()))),
                surface_tree
                    .owner_object()?
                    .map(|h| (h, OperandDomain::Surface(surface_domain))),
            ],
        };

        // the curve parameters where the coincident ranges (all of `sols` so far)
        // start and end
        let mut range_ends = Vec::new();
        for sol in sols.as_slice() {
            range_ends.push(sol.start.param(0)?);
            range_ends.push(sol.end.param(0)?);
        }

        // One solve per gap between the coincident ranges, each into its own array
        // (the solver inserts in its own order and would compare with the ranges).
        let mut found: Vec<Solution<O>> = sols.as_slice().to_vec();
        let solve_over = |part: &Extent1d| -> Result<SolutionArray<O>> {
            // instance the Solver (not coincident: a coincident part is a range already)
            let mut gs = super::p1::CsiGlobalSolver::new(
                k,
                curve_tree,
                surface_tree,
                Some(surface_cache.surface()),
                false,
                *part,
                *uv_domain,
            );
            gs.curve = Some(curve);
            gs.surface_cache = Some(surface_cache);
            gs.modes = modes;
            gs.face_queries = face_queries;
            gs.operands = Some(operands);

            // traverse curve and surface sub-division trees
            // for each sub-division leaf pair that has intersecting boundaries
            //   call SmCSIGlobalSolver::LocalSolve()
            let mut gap_sols = SolutionArray::new();
            gs.solve_it(
                &SolveRequest {
                    operation: SolverOperation::Intersect,
                    solution_requested: SolutionRequested::All,
                    tolerance_3d: distance_tolerance,
                    best_answer_so_far_sq: BIG_DOUBLE,
                    opt_vectors: &[],
                },
                &mut gap_sols,
            )?;
            Ok(gap_sols)
        };
        let nurb = b_spline_part(curve).and_then(BSplineCurve::gw_nurb);
        let mut added = false;
        for gap in &gaps {
            let gap_sols = solve_over(gap)?;

            // A point at a range's end parameter is that end, where the curve leaves
            // the surface. (A point elsewhere on the curve stays, even where the curve
            // comes back to the same place.)
            for sol in gap_sols.as_slice() {
                if sol.solution_type == SolutionType::SingleValue {
                    let t = sol.start.param(0)?;
                    if range_ends.iter().any(|&end| are_same(t, end)) {
                        continue;
                    }
                }
                found.push(*sol);
            }

            // Not upstream (#36862): the crossings of a plane the solve left out, where it
            // reached another answer in the same leaf (module docs of `plane_crossings`),
            // each solved for again on its own part of the curve. A boolean refused with them
            // is done again without (`crate::kernel::AddedCrossings`)
            let readings = k.contact_readings();
            if let (SurfaceKind::Plane(plane), Some(nurb), true) =
                (self.kind(), nurb, readings.adds_crossings())
            {
                let (origin, normal, _) = plane.is_planar();
                let answers = gap_sols.as_slice();
                let on_face = |p: Point3| {
                    uv_domain
                        .contains_point(plane.project_point_to_uv_domain(p), distance_tolerance)
                };
                let left_out = super::plane_crossings::crossings_left_out(
                    k,
                    curve,
                    nurb,
                    gap,
                    (origin, normal),
                    distance_tolerance,
                    on_face,
                    |crossing| {
                        answers.iter().any(|sol| {
                            let [start, ..] = sol.start.parameters;
                            let end = match sol.solution_type {
                                SolutionType::RangeOfValues => sol.end.parameters[0],
                                _ => start,
                            };
                            let near = 0.5 * crossing.alone;
                            crossing.t >= start.min(end) - near
                                && crossing.t <= start.max(end) + near
                        })
                    },
                    readings.crossings().takes_thin(),
                )?;
                let dips_over = |part: &Extent1d| {
                    super::plane_crossings::dips_between(
                        k,
                        curve,
                        nurb,
                        part,
                        (origin, normal),
                        distance_tolerance,
                    )
                };
                if left_out.withheld {
                    // a dip past a stretch that lies on the plane is lost with it too
                    readings.crossings().note_withheld(&dips_over(interval)?);
                }
                if readings.crossings().notes_every_dip() {
                    readings.crossings().note_dips(&dips_over(gap)?);
                }
                for crossing in left_out.crossings {
                    let point = curve.evaluate_point(k, crossing.t)?;
                    if !on_face(point) {
                        continue;
                    }
                    let reach = 0.25 * crossing.alone;
                    let part = Extent1d::from_min_max(crossing.t - reach, crossing.t + reach);
                    let again = solve_over(&part)?;
                    let known = found.len();
                    found.extend(
                        again
                            .as_slice()
                            .iter()
                            .filter(|sol| sol.solution_type == SolutionType::SingleValue)
                            .copied(),
                    );
                    if found.len() == known {
                        // the solve can miss a shallow crossing here too (#41551); it stays left out
                        // unless thin ones are asked for: another low wave beside it can be lost
                        // with it added, where the body without is refused
                        if !readings.crossings().takes_thin() {
                            readings.crossings().note_withheld(&dips_over(interval)?);
                            continue;
                        }
                        // where it is on the curve is known, and with it where it is on the plane
                        let uv = plane.project_point_to_uv_domain(point);
                        found.push(crossing_solution(handles, crossing.t, uv)?);
                    }
                    added = true;
                    readings.crossings().note();
                    readings.crossings().note_dips(&dips_over(interval)?);
                }
            }
        }

        // the combining below wants the solutions in curve parameter order (one gap,
        // no range and no crossing added is the solver's own order, kept as it was)
        if gaps.len() != 1 || !sols.is_empty() || added {
            found.sort_by(|a, b| a.start.parameters[0].total_cmp(&b.start.parameters[0]));
        }
        sols.reset();
        for sol in &found {
            sols.add(sol);
        }

        // combine duplicate solutions - find coincident regions (the call is not
        // checked upstream, which returns SM_SUCCESS; passed on as the fork does,
        // WR-663, tangency-labs/smlib 21dcf69)
        super::p10::global_curve_intersect_combine_solutions(
            k,
            self,
            uv_domain,
            curve,
            interval,
            distance_tolerance,
            &super::p10::CombineContext {
                curve_tree: Some(curve_tree),
                surface_cache: Some(surface_cache),
                curve_handle,
                surface_handle,
                edge_tolerance: super::p9::curve_edge_tolerance(curve, curve_handle, face_queries)?,
            },
            &mut sols,
        )?;
        Ok(sols)
    }

    /// `SimpleCoincidenceChecker` of `curve` over `interval` against this surface,
    /// under the caller's face solve `context` when there is one: whether its samples
    /// lie on the surface (all of them, or with `partial_coincidence_ok` enough of them).
    /// `point_test_off`: the solve's point testing is off.
    #[allow(clippy::too_many_arguments)] // the solve's operands and options
    fn curve_coincidence_found<'c, O: SolutionObject>(
        &self,
        k: &Kernel,
        handles: [Option<O>; 2],
        cache: Option<&SurfaceCache<O>>,
        context: Option<&mut (dyn SurfaceSolveContext<O> + 'c)>,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        distance_tolerance: f64,
        partial_coincidence_ok: bool,
        point_test_off: bool,
    ) -> Result<bool> {
        let coincidence = if let Some(context) = context {
            self.simple_coincidence_checker_from(
                k,
                uv_domain,
                curve,
                interval,
                distance_tolerance,
                partial_coincidence_ok,
                handles,
                cache,
                Some(context),
                point_test_off,
                None,
            )?
        } else {
            self.simple_coincidence_checker::<O>(
                k,
                uv_domain,
                curve,
                interval,
                distance_tolerance,
                partial_coincidence_ok,
                handles,
            )?
        };
        Ok(coincidence.is_some())
    }

    /// The drop of a coincident `curve` over `interval` onto this surface: its UV
    /// curves and the largest drop distance. `DropAndTrimCurve` keeps every curve;
    /// when it finds none, `DropCurve` keeps those within `distance_tolerance`. The
    /// drop's trace gets the surface's cache (`smsurf_GetSurfaceCache`: the face's,
    /// through a face-aware context).
    #[allow(clippy::too_many_arguments)] // the solve's operands and options
    fn coincident_drop<'c, O: SolutionObject>(
        &self,
        k: &Kernel,
        surface_handle: Option<O>,
        cache: Option<&mut SurfaceCache<O>>,
        mut context: Option<&mut (dyn SurfaceSolveContext<O> + 'c)>,
        uv_domain: &Extent2d,
        curve: &Curve,
        interval: &Extent1d,
        distance_tolerance: f64,
    ) -> Result<(Vec<Curve>, f64)> {
        let mut from_context;
        let cache = match (cache, context.as_mut()) {
            (Some(c), _) => Some(c),
            (None, Some(context)) if self.face()?.is_some() => {
                from_context = context.build_surface_cache(k, self, surface_handle)?;
                Some(&mut from_context)
            }
            (None, _) => None,
        };
        let dropped = self.drop_and_trim_curve_in_context::<NoObject, O>(
            k,
            cache,
            uv_domain,
            curve,
            interval,
            distance_tolerance,
            true,
            true,
            None,
            context.as_mut().map(|solver| DropSolveContext {
                solver: &mut **solver,
                handle: surface_handle,
            }),
        )?;
        let mut dist_to_surface = dropped.max_drop_to_surf;
        let mut uv_curves: Vec<Curve> = dropped.uv_curves;

        // DropAndTrimCurve() will miss curves that lie entirely within the
        // boundaries of the surface. Use DropCurve() for that. [090827]
        if uv_curves.is_empty() {
            // To find totally interior curves, try dropping the whole curve to the
            // surface asking only for those curves within dDistanceTolerance of the
            // surface in the output.
            if let Some((curves, dist, _deviation)) = ignored(surface_drop_curve(
                k,
                self,
                uv_domain,
                curve,
                interval,
                distance_tolerance,
                false,
                context.as_mut().map(|solver| DropSolveContext {
                    solver: &mut **solver,
                    handle: surface_handle,
                }),
            ))? {
                uv_curves = curves;
                dist_to_surface = dist;
            }
        }
        Ok((uv_curves, dist_to_surface))
    }

    /// The knot spans of `curve` over `interval` proved to lie within
    /// `distance_tolerance` of this surface, when it is a plane, as range solutions,
    /// and the intervals between them for the general solve (#19912). `None` when the
    /// surface is not a plane, or the curve has no 3D NURB form or a weight that is not
    /// positive: the curve then keeps the ranges of its whole drop, as before.
    ///
    /// With no span in the plane there is no range, and one gap over the whole interval
    /// (#41551): the caller's drop is farther than the tolerance somewhere, so a range of the
    /// whole curve claims a wave between two places where the curve only touches the plane.
    ///
    /// A B-spline span lies in the convex hull of its `p + 1` control points (a rational
    /// one, of their points with positive weights), so it lies within the tolerance of
    /// the plane when each of them does ([`control_point_distance`], rounding counted).
    /// Every other span is left to the general solve.
    fn spans_in_plane<O: SolutionObject>(
        &self,
        k: &Kernel,
        handles: [Option<O>; 2],
        curve: &Curve,
        interval: &Extent1d,
        distance_tolerance: f64,
    ) -> Result<Option<SpanSplit<O>>> {
        let SurfaceKind::Plane(plane) = self.kind() else {
            return Ok(None);
        };
        let Some(nurb) = b_spline_part(curve).and_then(BSplineCurve::gw_nurb) else {
            return Ok(None);
        };
        let (p, cpts, knots) = (nurb.degree(), nurb.cpts(), nurb.knots());
        let rational = nurb.is_rational();
        if cpts
            .iter()
            .any(|q| q.z == NOZ || (rational && !certified::above(q.w, 0.0)))
        {
            return Ok(None);
        }
        let (origin, normal, _) = plane.is_planar();

        let mut ranges = Vec::new();
        let mut gaps: Vec<Extent1d> = Vec::new();
        let mut last_was_gap = false;
        for s in p..cpts.len() {
            // the span [U_s, U_s+1] within the interval, and its control points
            let (Some(&lo), Some(&hi)) = (knots.get(s), knots.get(s + 1)) else {
                continue;
            };
            let (lo, hi) = (lo.max(interval.min()), hi.min(interval.max()));
            if !certified::above(hi, lo) {
                continue;
            }
            let hull = s.checked_sub(p).and_then(|first| cpts.get(first..=s));
            let mut farthest = Some(0.0_f64);
            for q in hull.unwrap_or(&[]) {
                let d = control_point_distance(q, rational, origin, normal);
                farthest = farthest
                    .filter(|_| d.at_most(distance_tolerance).is_yes())
                    .map(|f| f.max(d.value + d.bound));
            }
            if let Some(dist) = farthest.filter(|_| hull.is_some()) {
                let end = |t| -> Result<(f64, Point2)> {
                    Ok((
                        t,
                        plane.project_point_to_uv_domain(curve.evaluate_point(k, t)?),
                    ))
                };
                ranges.push(range_solution(handles, [end(lo)?, end(hi)?], dist)?);
                last_was_gap = false;
            } else {
                match gaps.last_mut() {
                    Some(gap) if last_was_gap => gap.add_value(hi),
                    _ => gaps.push(Extent1d::from_min_max(lo, hi)),
                }
                last_was_gap = true;
            }
        }
        Ok(Some((ranges, gaps)))
    }
}

/// A curve split into knot spans in and out of a plane: the range solutions of the
/// spans in it, and the intervals between them.
type SpanSplit<O> = (Vec<Solution<O>>, Vec<Extent1d>);

/// The distance of the B-spline control point `q` from the plane through `origin`
/// with normal `normal` (of any length), certified. Its point `p = q / w` rounds once
/// per coordinate (not at all for a non-rational `q`), `p - o` once more and the dot
/// with `n` in three products and two sums, so the height is within
/// `gamma_6 * sum |n_i| (2 |p_i| + |o_i|)` of exact. Dividing by `|n|` (within
/// `gamma_5`) and the quotient's rounding add `gamma_7` of the value, and the bound's
/// own arithmetic is covered by a factor `1 + gamma_8`.
fn control_point_distance(
    q: &CPoint,
    rational: bool,
    origin: Point3,
    normal: Vec3,
) -> certified::Bounded {
    let w = if rational { q.w } else { 1.0 };
    let point = Point3::new(q.x / w, q.y / w, q.z / w);
    let height = normal.dot(point - origin).abs();
    let size = normal.x.abs() * (2.0 * point.x.abs() + origin.x.abs())
        + normal.y.abs() * (2.0 * point.y.abs() + origin.y.abs())
        + normal.z.abs() * (2.0 * point.z.abs() + origin.z.abs());
    let length = normal.length();
    let value = height / length;
    certified::Bounded {
        value,
        bound: (gamma(6) * size / length + gamma(7) * value) * (1.0 + gamma(8)),
    }
}

/// The solution of a curve that goes through a surface at its parameter `t`, where the surface's
/// parameters are `uv`.
fn crossing_solution<O: SolutionObject>(
    handles: [Option<O>; 2],
    t: f64,
    uv: Point2,
) -> Result<Solution<O>> {
    let mut sol = Solution::new();
    sol.solution_type = SolutionType::SingleValue;
    sol.num_variables = 3;
    *sol.start.param_mut(0)? = t;
    *sol.start.param_mut(1)? = uv.x;
    *sol.start.param_mut(2)? = uv.y;
    sol.num_objects = 2;
    sol.objects[0] = handles[0];
    sol.objects[1] = handles[1];
    Ok(sol)
}

/// The range solution of a curve lying on a surface over the drop `uv_curve`
/// (parameterised as the curve), at the drop distance `dist_to_surface`.
fn coincident_range<O: SolutionObject>(
    k: &Kernel,
    handles: [Option<O>; 2],
    uv_curve: &Curve,
    dist_to_surface: f64,
) -> Result<Solution<O>> {
    let ivl = uv_curve.natural_interval();
    let end = |t| -> Result<(f64, Point2)> {
        let uv = uv_curve.evaluate_point(k, t)?;
        Ok((t, Point2::new(uv.x, uv.y)))
    };
    range_solution(handles, [end(ivl.min())?, end(ivl.max())?], dist_to_surface)
}

/// The post-solve removal of repeated solutions of [`Surface::global_line_intersect`]:
/// of two solutions of one type whose line and surface parameters (and a range's ends)
/// agree within `param_tol`, the one with the smaller value is kept, in the first's
/// place. (Not upstream) the solution kept carries the [`Contact::merged`] of both (two
/// crossings undecided), and stays a crossing for two crossings only where one lies in the
/// unique box of the other's certified root and neither carries a shared contact id (a seam
/// pair's point merged is not shown that seam point any more: the one kept never keeps an
/// id, [`crate::geom::solution_array::ContactId`]): otherwise they may be two contacts, and one
/// solution standing for both would turn a full line's parity. Two such solutions are
/// still merged, as upstream merges them, so that no result but the contact changes; not
/// merging two crossings in unique boxes apart is the consumers' change. A solution kept
/// that is not a crossing keeps no unique box (it carries no root any more).
fn remove_repeated_solutions<O: SolutionObject>(
    sols: &mut SolutionArray<O>,
    param_tol: &[f64; 3],
) -> Result<()> {
    // for every pair of solutions - find and remove repeated solutions
    let mut ii = 0;
    while ii < sols.len() {
        let mut jj = ii + 1;
        while jj < sols.len() {
            let si = sols.get_at(ii)?;
            let sj = sols.get_at(jj)?;
            let mut same = si.solution_type == sj.solution_type;
            for (kk, tol) in param_tol.iter().enumerate() {
                if !same {
                    break;
                }
                // check type and params to see if they are the same
                if (si.start.param(kk)? - sj.start.param(kk)?).abs() > *tol
                    || (si.solution_type == SolutionType::RangeOfValues
                        && (si.end.param(kk)? - sj.end.param(kk)?).abs() > *tol)
                {
                    same = false;
                }
            }
            // (not upstream) two crossings are one contact only where one lies in the unique
            // box of the other's certified root (that box holds one root)
            let one = |a: &Solution<O>, b: &Solution<O>| -> Result<bool> {
                let Some([[u0, u1], [v0, v1]]) = b.unique else {
                    return Ok(false);
                };
                let (u, v) = (a.start.param(1)?, a.start.param(2)?);
                Ok(u0 <= u && u <= u1 && v0 <= v && v <= v1)
            };
            let one_contact = one(&si, &sj)? || one(&sj, &si)?;

            // remove duplicates
            if same {
                // save the best solution
                let mut kept = if si.start.solution_value > sj.start.solution_value {
                    sj
                } else {
                    si
                };
                // (a seam pair's point merged is not shown that seam point any more: its
                // shared contact is cleared, and it stays a crossing only off every pair)
                let paired = si.shared_contact.is_some() || sj.shared_contact.is_some();
                kept.contact = match (si.contact, sj.contact) {
                    (Contact::Crossing, Contact::Crossing) if one_contact && !paired => {
                        Contact::Crossing
                    }
                    (a, b) => a.merged(b),
                };
                kept.limit_root = si.limit_root || sj.limit_root;
                kept.shared_contact = None;
                // (a unique box is a crossing's, by the root it carries: a solution merged
                // into anything else carries none)
                if kept.contact != Contact::Crossing {
                    kept.unique = None;
                }
                sols.set_at(ii, &kept)?;

                // remove the worst duplicate
                sols.remove_at(jj, 1);
            } else {
                jj += 1;
            }
        }
        ii += 1;
    }
    Ok(())
}

/// The post-solve join of [`Surface::global_line_intersect`]: `last_sol` and the next
/// solution `curr_sol` bracket a stretch of the line found coincident with the
/// surface, so `last_sol` becomes the range over both (a range `curr_sol` extends
/// it), unless `curr_sol` is a point too close to `last_sol`'s start for a range,
/// which `last_sol` then absorbs unchanged. (Not upstream) a range made or extended here,
/// or one that absorbs the point, takes the [`Contact::absorbed`] of both (unclassified
/// when both are, undecided otherwise: a stretch is neither of its ends' contacts), and a
/// point that absorbs another takes the [`Contact::merged`] of both. Either way the solution
/// made keeps no shared contact id (nothing shows it is still that one contact).
fn join_across_coincidence<O: SolutionObject>(
    mut last_sol: Solution<O>,
    curr_sol: &Solution<O>,
    line_interval: Option<&Extent1d>,
) -> Result<Solution<O>> {
    let last_original_type = last_sol.solution_type;
    let last_original_contact = last_sol.contact;
    let last_end = if last_original_type == SolutionType::RangeOfValues {
        last_sol.end
    } else {
        last_sol.start
    };
    let curr_start = curr_sol.start;

    // Set last solution to range
    last_sol.solution_type = SolutionType::RangeOfValues;
    last_sol.contact = last_original_contact.absorbed(curr_sol.contact);
    // (a range carries no unique box, nor does a point merged with another: it is no
    // crossing any more)
    last_sol.unique = None;
    // (no point merged or absorbed is shown the seam point it was identified as)
    last_sol.shared_contact = None;
    // (a limit root joined in, by a range or a point, leaves its mark on what holds it)
    last_sol.limit_root |= curr_sol.limit_root;

    // if CurrSol is a range
    if curr_sol.solution_type == SolutionType::RangeOfValues {
        // When LastEnd < rCurrStart - set LastEnd = CurrStart
        //  note: need to check because may have opposite sorting due to
        //  tolerances
        if last_end.param(0)? < curr_start.param(0)? {
            last_sol.end = curr_sol.end;
            let (start, end) = (last_sol.start.param(0)?, last_sol.end.param(0)?);
            if start > end {
                return Err(SolidError::surface(
                    OP_LINE,
                    SurfaceFailure::MergedRangeReversed { start, end },
                ));
            }
        }
    } else {
        // if CurrSol is a point

        // shortIvl tolerance: Note, SM_EFF_ZERO is too small to use here.
        let tol = line_interval.map_or(EFF_ZERO * 100.0, |i| EFF_ZERO * 100.0 * i.length());

        // when interval is too short - don't create really short range
        // solution
        if (last_sol.start.param(0)? - curr_sol.start.param(0)?).abs() < tol {
            // restore last interval
            last_sol.solution_type = last_original_type;
            // (not upstream) a range takes the point in; a point stands for both (neither a
            // crossing, so neither keeps a unique box)
            last_sol.contact = if last_original_type == SolutionType::RangeOfValues {
                last_original_contact.absorbed(curr_sol.contact)
            } else {
                last_original_contact.merged(curr_sol.contact)
            };
        } else {
            // set LastSolution end value
            last_sol.end = curr_sol.start;

            // If have opposite sorting because of tolerancing, swap the
            // ends of rLastSol.
            if last_sol.start.param(0)? > last_sol.end.param(0)? {
                std::mem::swap(&mut last_sol.end, &mut last_sol.start);
            }
        }
    }
    Ok(last_sol)
}

/// The range solution of a curve and a surface from the curve parameter and surface
/// point at its two ends, at the distance `dist_to_surface`.
fn range_solution<O: SolutionObject>(
    [curve_handle, surface_handle]: [Option<O>; 2],
    ends: [(f64, Point2); 2],
    dist_to_surface: f64,
) -> Result<Solution<O>> {
    let mut sol = Solution::<O>::new();
    sol.num_variables = 3;
    sol.solution_type = SolutionType::RangeOfValues;
    sol.num_objects = 2;
    sol.objects[0] = curve_handle;
    sol.objects[1] = surface_handle;
    let [(t0, uv0), (t1, uv1)] = ends;

    sol.start.solution_value = dist_to_surface;
    *sol.start.param_mut(0)? = t0;
    *sol.start.param_mut(1)? = uv0.x;
    *sol.start.param_mut(2)? = uv0.y;

    sol.end.solution_value = dist_to_surface;
    *sol.end.param_mut(0)? = t1;
    *sol.end.param_mut(1)? = uv1.x;
    *sol.end.param_mut(2)? = uv1.y;
    Ok(sol)
}

// ---- SmSPGlobalSolver::LocalSolve --------------------------------------------------------------------

impl<O: SolutionObject> SpGlobalSolver<'_, '_, O> {
    /// `SmSPGlobalSolver::LocalSolve`: solves the point against the Bezier patch of the
    /// surface leaf node `branch[1]` and adds the solutions `[u, v]` kept (inside the
    /// solver's domain and passing the cache's point test) to `base.solutions`.
    /// Patches whose domain misses the solver's, or that are too far from the point
    /// (or, for the normal-based operations, whose normal cone cannot reach it), are
    /// skipped. Returns the request for more subdivision (always false).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without `surface_cache`; `InvalidInput` when the node is
    /// not a patch node of that cache; [`SolidError::Unported`]: `sm_SpLocalSolve`
    /// (`surface.surface_p5`).
    #[allow(clippy::too_many_lines)]
    pub fn local_solve_branch(
        &mut self,
        branch: &crate::geom::global_solver::Branch,
    ) -> Result<bool> {
        let k = self.kernel;
        // locals
        let point_node = *self.base.branch_node(branch, 0)?;
        let (surface_id, surface_node) = self.base.branch_entry(branch, 1)?;
        let surface_node = *surface_node;
        let cache = self.surface_cache.ok_or_else(|| {
            SolidError::surface(
                OP_SP,
                SurfaceFailure::SolverWithout {
                    part: SolverPart::SurfaceCache,
                },
            )
        })?;
        let patch = cache.patch(surface_id)?.clone();
        let test_pnt = point_node.bbox.min();
        let tree1 = self.base.tree(1)?;

        // If the classification of the node is outside then we can quit here
        let modes = SolveModes::of(cache, self.modes);
        if !is_node_valid(tree1.owner(), cache, modes, &surface_node)? {
            return Ok(false);
        }

        // when BezierPatch is approximate get original Surface else use BezierPatch
        let original = original_surface(tree1, &surface_node)?;
        if Some(original) != cache.surface_handle() {
            return Err(SolidError::invalid_input(
                OP_SP,
                "surface cache does not own the tree's surface",
            ));
        }
        let mut uv_domain = patch.aux.uv_domain;

        // skip nodes whose domains are not in the Solver domain limit
        if uv_domain.are_disjoint(&self.uv_domain, 0.0) {
            return Ok(false);
        }

        // copy patch decomposition continuities, set problem boundaries to
        // DISCONTINUOUS
        let mut u_conts = patch.u_curve_conts;
        let mut v_conts = patch.v_curve_conts;
        if self.uv_domain.min().x >= uv_domain.min().x {
            u_conts[0] = ContinuityType::Discontinuous;
        }
        if self.uv_domain.max().x <= uv_domain.max().x {
            u_conts[1] = ContinuityType::Discontinuous;
        }
        if self.uv_domain.min().y >= uv_domain.min().y {
            v_conts[0] = ContinuityType::Discontinuous;
        }
        if self.uv_domain.max().y <= uv_domain.max().y {
            v_conts[1] = ContinuityType::Discontinuous;
        }

        // Do interval tests and reject if disjoint or adjust if sUVDomain is not
        // completely inside of m_crUVDomain
        if !uv_domain.is_contained_by(&self.uv_domain, EFF_ZERO) {
            // Need to adjust continuities (the status is ignored upstream; as the fork, a
            // branch outside the domain of interest has no answers, WR-663,
            // tangency-labs/smlib 21dcf69)
            match ignored(uv_domain.intersect(&self.uv_domain))? {
                Some(d) => uv_domain = d,
                None => return Ok(false),
            }
            // Check for zero in either domain bound
            if are_same(uv_domain.max().x, uv_domain.min().x)
                || are_same(uv_domain.max().y, uv_domain.min().y)
            {
                // not upstream (#23057): a sliver of the patch is skipped unsolved,
                // not excluded by its enclosure
                self.leaves_solved += 1;
                return Ok(false);
            }
        }

        let op = self.base.operation;
        let tol = self.base.tolerance_3d;

        // skip solving for points too far away to generate a solution (not upstream: a single
        // best minimum culls with at most the margin within which a solution merges into the
        // best, [`GlobalSolver::cull_tolerance`])
        if op == SolverOperation::Minimize || op == SolverOperation::Normalize {
            let mut dist =
                patch.pseudo_box.distance_to_point(test_pnt) - self.base.cull_tolerance();
            if dist < 0.0 {
                dist = 0.0;
            }
            if dist * dist > self.base.best_answer_so_far_sq {
                return Ok(false);
            }
        }

        // skip solving for points too far away for an intersection
        if op == SolverOperation::Intersect && !patch.pseudo_box.contains_point(test_pnt, tol) {
            return Ok(false);
        }

        // assume that we will be solving for SurfacePoints
        let mut solve_for_surface = true;

        // skip solving for SurfacePoints that can't project to surface along surface
        // normals (we can still solve for surfaceBoundary CurvePoints)
        if (op == SolverOperation::Minimize
            || op == SolverOperation::Maximize
            || op == SolverOperation::Normalize)
            && !patch.pseudo_box.contains_point(test_pnt, tol)
        {
            // build a polar box of TestPoint/PseudoBox Vector directions
            let corners = patch.pseudo_box.corners();
            let mut tmp_polar = PolarBox::default();
            for corner in corners {
                if tmp_polar.state() == PolarBoxState::Unbounded {
                    break;
                }
                tmp_polar.add_vector(corner - test_pnt, None);
            }

            // when SurfacePatch/Temp PolarBoxes are disjoint
            if tmp_polar.state() != PolarBoxState::Unbounded
                && tmp_polar.are_disjoint(&cache.polar_box_unstored(k, surface_id)?)
            {
                // no solution possible based on polar box check
                solve_for_surface = false;
            }
        }

        // not upstream (#23057): no enclosure excluded this leaf, and its solve may find
        // nothing, so an empty answer no longer proves that there is no point
        self.leaves_solved += 1;

        // solve
        let solutions = sp_local_solve::<O>(
            k,
            &patch,
            cache.surface(),
            &uv_domain,
            u_conts,
            v_conts,
            test_pnt,
            tol,
            op,
            solve_for_surface,
            modes.process_boundary_curves,
        )?;

        // For every solution, set some solution parameters, and then check whether to
        // keep the point, based on whether it's within the trimmed surface boundaries
        // (i.e., the surface's Face boundaries), if the surface is trimmed.
        let owner0 = self.base.tree(0)?.owner_object()?;
        for found in solutions.as_slice() {
            let mut solution = *found;
            let uv_found = Point2::new(solution.start.param(0)?, solution.start.param(1)?);

            // set solution parameters
            solution.nodes[0] = branch.first().copied().flatten();
            solution.nodes[1] = branch.get(1).copied().flatten();
            solution.num_variables = 2;
            solution.num_objects = 2;
            solution.objects[0] = owner0;
            solution.objects[1] = Some(original);

            // Keep this solution if: Solution Point is within surface->Owner
            // trimBoundaries, or: surface has no owner trimBoundaries, or: Point
            // testing is off.
            if is_point_valid(
                k,
                self.base.tree(1)?.owner(),
                cache,
                modes,
                uv_found,
                None,
                self.face_queries,
            )? {
                let key = if op == SolverOperation::Minimize || op == SolverOperation::Maximize {
                    SortKey::ByValueWithParameter
                } else {
                    SortKey::ByFirstTwoParameters
                };
                // (the status is not checked upstream)
                ignore_status(self.add_sorted_solution(&solution, key, true))?;
            }
        }
        Ok(false)
    }
}

// ---- InvertPointNearSingularity ----------------------------------------------------------------------

/// The result of [`Surface::invert_point_near_singularity`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SingularityInversion {
    /// `rUVGuess`: the parameters of the closest point.
    pub uv: Point2,
    /// `reReason`: `FoundAnswerConverged` on success (upstream's only value), or, not
    /// upstream, `UnableToConverge` for a maximize that keeps its guess: nothing shows
    /// the guess is a maximum.
    pub reason: TerminationReason,
}

impl Surface {
    /// The parameters of the closest point of the surface to `test_pt` near a
    /// singularity (`InvertPointNearSingularity`): Newton steps do not work there, so
    /// the two directions are solved separately. The guess itself, or the pole next
    /// to it, may already be the answer; else the degenerate parameter is found where
    /// the surviving tangent points to the test point
    /// ([`Surface::find_degen_param_for_direction`]), and the other parameter by
    /// dropping the point to the iso curve there. Not upstream: where the surface's
    /// point evaluation has a rounding bound ([`point_rounding`]), an answer proven
    /// farther from `test_pt` than the guess is refused (upstream reports it found),
    /// the evaluations' rounding charged to both distances, and so is one proven farther
    /// than the point the test point drops to on the singular boundary (the method
    /// assumes that boundary is a pole; where a point of it is nearer, it is not).
    ///
    /// # Errors
    ///
    /// The status of a failing degenerate parameter search (`SM_ERR` when it does not
    /// converge) or iso curve creation or curve drop; `SM_ERR` for an answer proven
    /// farther from `test_pt` than the guess or than a point of the singular boundary
    /// (the boundary is then not a pole), or for a distance that is not enclosed (not a
    /// number, or at a point past a rational net's knots);
    /// [`SolidError::Unported`] from the evaluations and drops.
    pub fn invert_point_near_singularity(
        &self,
        k: &Kernel,
        test_pt: Point3,
        uv_domain: &Extent2d,
        uv_guess: Point2,
        tol: f64,
    ) -> Result<SingularityInversion> {
        self.invert_point_near_singularity_for(k, test_pt, uv_domain, uv_guess, tol, false)
    }

    /// [`Surface::invert_point_near_singularity`] for a closest point (`farthest`
    /// false) or for a maximize (`farthest` true, not upstream): of the drops the
    /// farthest from `test_pt` is kept, and where it is proven nearer than the guess
    /// the guess is kept; either is reported [`TerminationReason::UnableToConverge`]
    /// (the point-solve stepper's `Maximize` ends its iteration at an inversion's
    /// answer; the nearest drop ended goldens `surface_point_solve_p3` `matrix_0105` at
    /// 18192 against the guess's 21900, and the drops minimize along their iso curves,
    /// so nothing here shows that the guess or a drop is a maximum).
    ///
    /// # Errors
    ///
    /// Those of [`Surface::invert_point_near_singularity`]; with `farthest`, no
    /// refusal for the distance.
    pub(crate) fn invert_point_near_singularity_for(
        &self,
        k: &Kernel,
        test_pt: Point3,
        uv_domain: &Extent2d,
        uv_guess: Point2,
        tol: f64,
        farthest: bool,
    ) -> Result<SingularityInversion> {
        self.invert_near_singularity_body(k, test_pt, uv_domain, uv_guess, tol, farthest)
    }

    /// [`Surface::invert_point_near_singularity_for`]'s work.
    fn invert_near_singularity_body(
        &self,
        k: &Kernel,
        test_pt: Point3,
        uv_domain: &Extent2d,
        uv_guess: Point2,
        tol: f64,
        farthest: bool,
    ) -> Result<SingularityInversion> {
        let reason = TerminationReason::FoundAnswerConverged;

        // (the statuses SMLib drops here are passed on, as the fork does, WR-663,
        // tangency-labs/smlib 21dcf69)
        let (srf_pt, su, sv) = self.evaluate_1st_derivatives(k, uv_guess, false, false)?;
        if srf_pt.closer_than(tol, test_pt) {
            return Ok(SingularityInversion {
                uv: uv_guess,
                reason,
            });
        }

        SINGULAR_INVERSIONS.with(|n| n.set(n.get().wrapping_add(1)));

        let sing_dir;
        let degen_param; // the one that doesn't move the point
        let good_param; // the one leaving the singularity
        let good_domain;
        let mut sing_uv = Point2::UNDEF;

        if su.length_squared() < sv.length_squared() {
            sing_dir = SurfParamType::U;
            degen_param = uv_guess.x;
            good_param = uv_guess.y;
            good_domain = uv_domain.v_interval();
            sing_uv.x = degen_param;
            sing_uv.y = if good_param < good_domain.mid() {
                good_domain.min()
            } else {
                good_domain.max()
            };
        } else {
            sing_dir = SurfParamType::V;
            degen_param = uv_guess.y;
            good_param = uv_guess.x;
            good_domain = uv_domain.u_interval();
            sing_uv.x = if good_param < good_domain.mid() {
                good_domain.min()
            } else {
                good_domain.max()
            };
            sing_uv.y = degen_param;
        }

        // test crTestPt/SurfaceNormal(sSingUV) dist against dTol (status ignored)
        let on_normal = ignored(is_point_on_normal(
            k,
            self,
            Some(uv_domain),
            sing_uv,
            test_pt,
            None,
            tol,
        ))?;

        // Don't trust this routine's bIsSolution alone: near a singularity, it might
        // return true when it's not (because of dotting with a near-zero deriv).
        // Call it good only if the distance is also small.
        if let Some(n) = on_normal {
            if n.good_point && (n.drop_to_surf < tol || n.drop_to_surf <= EFF_ZERO) {
                return Ok(SingularityInversion {
                    uv: sing_uv,
                    reason,
                });
            }
        }

        // Ok, neither the guess uv nor the pole is a solution. Find the degenerate
        // param, at the pole, where the non-degenerate tangent points towards the
        // test point.
        let pole_pt = self.evaluate_point(k, sing_uv)?;
        let diff_vec = test_pt - pole_pt; // we know this isn't zero.
        let (degen, roots) =
            self.degen_param_search(k, sing_uv, diff_vec, true, sing_dir, tol, true)?;
        // (not upstream) The rounding of this surface's point evaluation: where it has
        // no bound ([`point_rounding`]), no distance comparison below can be proven, and
        // the inversion is upstream's (the search's answer, its drop, no refusal).
        let bounded = point_rounding(k, self, uv_guess)?.is_some();
        // (not upstream) The degenerate parameters to drop onto: the search's answer,
        // then every parameter where upstream's search solve reports found from one of
        // its starts. The iso curve through the closest point is the most aligned one
        // only where the boundary is a collapsed pole; where it is not collapsed, or the
        // alignment is flat along it, a less aligned iso curve can pass nearer the test
        // point (goldens `surface_p8` gen1651, gen1460). The nearest drop is kept, the
        // search's answer unless another is proven nearer; upstream drops onto the
        // search's answer only.
        let mut degen_params: Vec<f64> = Vec::new();
        if degen.converged {
            degen_params.push(if sing_dir == SurfParamType::U {
                degen.uv.x
            } else {
                degen.uv.y
            });
        }
        if bounded {
            for r in roots {
                if !degen_params.contains(&r) {
                    degen_params.push(r);
                }
            }
        }
        if degen_params.is_empty() {
            // Probably out of bounds (SM_TR_OUT_OF_BOUNDS / SM_TR_UNABLE_TO_CONVERGE).
            return Err(SolidError::surface(
                OP_INVERT,
                SurfaceFailure::DegenerateParameterNotFound,
            ));
        }

        // (not upstream) The enclosure of the true distance from `test_pt` to the
        // surface's point at `at`, whose evaluation is `pt`: the computed distance's own
        // rounding ([`certified::distance`]) and the evaluation's ([`point_rounding`]);
        // `None` where the evaluation has no bound or a number is not finite.
        let enclose = |at: Point2, pt: Point3| -> Result<Option<(f64, f64)>> {
            let d = certified::distance(pt, test_pt);
            let Some(e) = point_rounding(k, self, at)? else {
                return Ok(None);
            };
            let reach = d.bound + e;
            let lo = certified::next_down(d.value - reach);
            let hi = certified::next_up(d.value + reach);
            Ok((lo.is_finite() && hi.is_finite()).then_some((lo, hi)))
        };

        // (each kept: the parameters and the enclosure of its distance)
        let mut kept: Option<(Point2, Option<(f64, f64)>)> = None;
        let mut first_err = None;
        for param in degen_params {
            sing_uv = if sing_dir == SurfParamType::U {
                Point2::new(param, sing_uv.y)
            } else {
                Point2::new(sing_uv.x, param)
            };
            // (a failing drop drops that parameter; with none left, the first failure
            // is returned, as upstream returns its one drop's)
            let dropped =
                self.drop_to_degen_iso(k, sing_uv, sing_dir, diff_vec, &good_domain, test_pt, tol);
            let (uv, found_pt) = match dropped {
                Ok(v) => v,
                Err(e)
                    if e.is_unported_or_cancelled()
                        || matches!(e, SolidError::PreparationRequired { .. }) =>
                {
                    return Err(e)
                }
                Err(e) => {
                    first_err.get_or_insert(e);
                    continue;
                }
            };
            // (a later drop replaces the kept one only where it is proven nearer (for a
            // maximize, farther): its enclosure wholly below (above) the kept one's, so
            // drops equally near within the rounding keep the search's answer; one
            // without an enclosure replaces nothing, and is replaced by any with one)
            let d = enclose(uv, found_pt)?;
            let replaces = match (&kept, d) {
                (None, _) | (Some((_, None)), Some(_)) => true,
                (Some((_, Some((klo, khi)))), Some((lo, hi))) => {
                    if farthest {
                        lo > *khi
                    } else {
                        hi < *klo
                    }
                }
                (Some(_), None) => false,
            };
            if replaces {
                kept = Some((uv, d));
            }
        }
        let Some((uv, found_d)) = kept else {
            return Err(first_err.unwrap_or_else(|| {
                SolidError::surface(
                    OP_INVERT,
                    SurfaceFailure::Defect {
                        why: "no drop was kept and none failed, though there is at least one \
                              degenerate parameter and each one's drop is kept or fails",
                    },
                )
            }));
        };
        if !bounded {
            return Ok(SingularityInversion { uv, reason });
        }

        // (not upstream) The answer and the guess compared, each distance enclosed with
        // its evaluation's rounding: the guess's own point (a pole, where every
        // degenerate parameter gives the same point) differs from the answer's only by
        // that rounding, which no comparison below can mistake for a distance. A
        // distance without an enclosure is refused, never compared: one that is not a
        // number, or one at a point past a rational net's knots, where the evaluation's
        // rounding has no bound ([`point_rounding`]; the guess's is bounded here).
        let (Some((found_lo, found_hi)), Some((guess_lo, guess_hi))) =
            (found_d, enclose(uv_guess, srf_pt)?)
        else {
            return Err(SolidError::surface(
                OP_INVERT,
                SurfaceFailure::DistanceNotEnclosed,
            ));
        };
        // (not upstream) For a maximize the guess is kept where the drop kept is proven
        // nearer the test point than it: the stepper ends its iteration at the answer,
        // and stepping on from the guess ends nearer still (goldens
        // `surface_point_solve_p3` matrix_0105: the one drop 18192 away, the guess
        // 21900; matrix_0822 and matrix_0957 end at 0.591 and 0.619 when stepping on).
        // The drops minimize along their iso curves, so nothing here shows that the
        // guess or the farthest drop is a maximum: either is reported unconverged.
        if farthest {
            let uv = if found_hi < guess_lo { uv_guess } else { uv };
            return Ok(SingularityInversion {
                uv,
                reason: TerminationReason::UnableToConverge,
            });
        }
        // (not upstream) The answer is the closest point only if it is not farther from
        // the test point than the guess: one proven farther is not an answer. The method
        // assumes the boundary at `sSingUV` is a pole; where it is not collapsed, the
        // iso curve at the degenerate parameter can lie far from the test point (goldens
        // `surface_p8` gen1191: 35505.9 away, the guess 1395.2), and upstream reports it
        // found.
        if found_lo > guess_hi {
            return Err(SolidError::surface(
                OP_INVERT,
                SurfaceFailure::FartherThanGuess {
                    found: found_lo,
                    guess: guess_hi,
                },
            ));
        }
        // (not upstream) The pole assumption checked: the boundary at `sSingUV` is a
        // pole only if every point of it is the same point. The test point is dropped
        // onto that boundary (the iso curve at the boundary's good parameter, over the
        // uv domain's degenerate interval, from the answer's degenerate parameter), and
        // an answer farther than a boundary point proven nearer is not the closest
        // point (goldens `surface_p8` gen1191: the answer 1163.2 from the test point,
        // the boundary `u = 1` within 9.4 of it, upstream's search found). A failing
        // drop or an enclosure that does not exist proves nothing, and refuses nothing.
        if let Some(near_hi) = self.singular_boundary_distance(
            k, sing_uv, sing_dir, uv, uv_domain, test_pt, tol, &enclose,
        )? {
            if near_hi < found_lo {
                return Err(SolidError::surface(
                    OP_INVERT,
                    SurfaceFailure::SingularBoundaryNotPole {
                        boundary: near_hi,
                        found: found_lo,
                    },
                ));
            }
        }
        Ok(SingularityInversion { uv, reason })
    }

    /// The upper end of the enclosed distance from `test_pt` to the nearest point found
    /// on the singular boundary through `sing_uv` (not upstream, WR-57): `test_pt`
    /// dropped onto the iso curve at `sing_uv`'s good parameter (the boundary along
    /// `sing_dir`), over `uv_domain`'s interval in `sing_dir`, from `answer`'s
    /// parameter in it. `None` where the iso curve, the drop or the evaluation fails,
    /// the boundary point is not inside `uv_domain`, or the distance has no enclosure
    /// (`enclose`, the caller's).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`], cancellation and preparation errors only; any other
    /// failure gives `None`.
    #[allow(clippy::too_many_arguments)]
    fn singular_boundary_distance(
        &self,
        k: &Kernel,
        sing_uv: Point2,
        sing_dir: SurfParamType,
        answer: Point2,
        uv_domain: &Extent2d,
        test_pt: Point3,
        tol: f64,
        enclose: &dyn Fn(Point2, Point3) -> Result<Option<(f64, f64)>>,
    ) -> Result<Option<f64>> {
        let passes = |e: &SolidError| {
            e.is_unported_or_cancelled() || matches!(e, SolidError::PreparationRequired { .. })
        };
        let (boundary_dir, boundary_param, degen_domain, guess) = if sing_dir == SurfParamType::U {
            (
                SurfParamType::V,
                sing_uv.y,
                uv_domain.u_interval(),
                answer.x,
            )
        } else {
            (
                SurfParamType::U,
                sing_uv.x,
                uv_domain.v_interval(),
                answer.y,
            )
        };
        let mut boundary = match self.create_iso_parametric_curve(
            k,
            boundary_dir,
            boundary_param,
            tol,
            None,
            false,
        ) {
            Ok(iso) => iso.curve,
            Err(e) if passes(&e) => return Err(e),
            Err(_) => return Ok(None),
        };
        enable_out_of_bounds(&mut boundary);
        let dropped = match boundary.drop_point(
            k,
            &degen_domain,
            test_pt,
            None,
            tol,
            Some(degen_domain.clamp_value(guess)),
            SolverOperation::Minimize,
        ) {
            Ok(d) => d,
            Err(e) if passes(&e) => return Err(e),
            Err(_) => return Ok(None),
        };
        let t = dropped.parameter;
        if !t.is_finite() {
            return Ok(None);
        }
        let at = if sing_dir == SurfParamType::U {
            Point2::new(t, boundary_param)
        } else {
            Point2::new(boundary_param, t)
        };
        // (a point of the surface only inside its uv domain: the drop runs out of bounds)
        if !(at.x.is_finite() && at.y.is_finite() && uv_domain.contains_point(at, 0.0)) {
            return Ok(None);
        }
        let pt = match self.evaluate_point(k, at) {
            Ok(p) => p,
            Err(e) if passes(&e) => return Err(e),
            Err(_) => return Ok(None),
        };
        Ok(enclose(at, pt)?.map(|(_, hi)| hi))
    }

    /// The drop of `InvertPointNearSingularity` onto the iso curve at the degenerate
    /// parameter of `sing_uv` (singular in `sing_dir`): the parameters of the dropped
    /// point and the point. `diff_vec` is the test point's offset from the pole, which
    /// with the surviving derivative at `sing_uv` gives the drop's guess.
    ///
    /// # Errors
    ///
    /// Those of iso curve creation, the evaluations and the curve drop.
    #[allow(clippy::too_many_arguments)]
    fn drop_to_degen_iso(
        &self,
        k: &Kernel,
        sing_uv: Point2,
        sing_dir: SurfParamType,
        diff_vec: Vec3,
        good_domain: &Extent1d,
        test_pt: Point3,
        tol: f64,
    ) -> Result<(Point2, Point3)> {
        // Now find the non-degenerate param: drop to iso-curve.
        let degen_param = if sing_dir == SurfParamType::U {
            sing_uv.x
        } else {
            sing_uv.y
        };
        // (CreateIsoParametricCurve with the tolerance dTol, status checked)
        let mut iso_curve = self
            .create_iso_parametric_curve(k, sing_dir, degen_param, tol, None, false)?
            .curve;
        enable_out_of_bounds(&mut iso_curve);

        // Get a guess param. First re-evaluate at the param that's going in the right
        // direction.
        let (_, su, sv) = self.evaluate_1st_derivatives(k, sing_uv, false, false)?;
        let good_deriv = if sing_dir == SurfParamType::U { sv } else { su };
        let mut guess_t = diff_vec.dot(good_deriv) / good_deriv.dot(good_deriv);
        guess_t = good_domain.clamp_value(guess_t);

        // same-point tol for close solutions
        let dropped = iso_curve.drop_point(
            k,
            good_domain,
            test_pt,
            None,
            tol,
            Some(guess_t),
            SolverOperation::Minimize,
        )?;
        // DropPoint always writes rdDroppedParameter (initialised to 0.0), used as is
        let good_param = dropped.parameter;

        let uv = if sing_dir == SurfParamType::U {
            Point2::new(degen_param, good_param)
        } else {
            Point2::new(good_param, degen_param)
        };
        Ok((uv, self.evaluate_point(k, uv)?))
    }
}

/// A bound on `|computed - exact|` of [`Surface::evaluate_point`] at `uv` (not upstream,
/// WR-57), for the kinds whose point is their NURB's (`N_SrfEvalPt` on a B-spline,
/// ball patch, sphere, torus, surface of revolution or of extrusion); `None` for any
/// other kind (their evaluations are their own), a power-basis form, a net that is not
/// finite or has a weight that is not positive, and a rational net evaluated past its
/// knots (where its weight sum is not bounded below).
///
/// The bound is derived from the net, not the point (Higham, *Accuracy and Stability of
/// Numerical Algorithms*, 2nd ed., section 3.1, the standard model): `N_SrfEvalPt` takes
/// each homogeneous coordinate through the Cox-de Boor recurrence (`p` levels in u,
/// `q` in v, each a difference, a sum, a quotient, two products and a sum) and two
/// blending sums of `p + 1` and `q + 1` terms, so it is within `gamma(8 (p + q + 2))` of
/// `sum |N_i| |N_j| |P_ij|`. Inside the knots the basis is non-negative and sums to 1, so
/// that is at most the net's largest coordinate; past them (an out-of-bounds
/// evaluation continues the end span `[a, b]` as a polynomial) each recurrence level
/// grows `sum |N|` by at most `1 + 2 d / (b - a)` at a distance `d` past the span, as
/// [`extrapolation`] counts. A rational net's weight sum carries the same relative
/// error, and dividing by it (at least the smallest weight inside the knots) adds
/// `2 g m W / (w - g W)` (`m` the largest Euclidean coordinate, `W`, `w` the largest and
/// smallest weights) and two roundings. The coordinate bound times 2 (above `sqrt 3`,
/// with room for the bound's own rounding) bounds the point.
pub(crate) fn point_rounding(k: &Kernel, surface: &Surface, uv: Point2) -> Result<Option<f64>> {
    Ok(evaluation_net(k, surface)?.and_then(|net| net_point_rounding(&net, uv)))
}

/// The B-spline net whose evaluation is [`Surface::evaluate`]'s for `surface` (WR-57):
/// a B-spline's own, a ball patch's, a sphere's, torus's or surface of revolution's
/// NURB and a surface of extrusion's; `None` for every other kind (their evaluations
/// are their own).
pub(crate) fn evaluation_net<'s>(
    k: &Kernel,
    surface: &'s Surface,
) -> Result<Option<Cow<'s, BSplineSurface>>> {
    Ok(Some(match surface.kind_with_nurb(k)? {
        SurfaceKind::BSpline(s) => Cow::Borrowed(s),
        SurfaceKind::BallPatch(s) => Cow::Borrowed(s.net()),
        SurfaceKind::SurfOfRevolution(_) | SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => {
            Cow::Borrowed(surface.analytic_base_with_nurb(k)?)
        }
        SurfaceKind::SurfOfExtrusion(_) => surface.extrusion_base_with_nurb(k)?,
        _ => return Ok(None),
    }))
}

/// [`point_rounding`] of a B-spline surface's own evaluation.
fn net_point_rounding(s: &BSplineSurface, uv: Point2) -> Option<f64> {
    if s.form() == BSplineSurfaceForm::Polynomial {
        return None;
    }
    let nurb = s.gw_nurb()?;
    let (p, q) = (nurb.p(), nurb.q());
    let grow = extrapolation(nurb.u_knots(), p, uv.x)? * extrapolation(nurb.v_knots(), q, uv.y)?;
    let (mut m, mut w_min, mut w_max, mut rational) = (0.0_f64, f64::INFINITY, 0.0_f64, false);
    for row in nurb.rows() {
        for c in row {
            let w = if c.w == NOW {
                1.0
            } else {
                rational = true;
                c.w
            };
            if !(w > 0.0 && w.is_finite()) {
                return None;
            }
            w_min = w_min.min(w);
            w_max = w_max.max(w);
            let z = if c.z == NOZ { 0.0 } else { c.z };
            for x in [c.x, c.y, z] {
                if !x.is_finite() {
                    return None;
                }
                m = m.max(x.abs() / w);
            }
        }
    }
    let g = gamma(8 * (p + q + 2)) * grow;
    let coordinate = if rational {
        // (the weight sum is at least `w_min - g W` only inside the knots, and only
        // where that is positive, here at least half the smallest weight)
        if grow > 1.0 || g * w_max >= 0.5 * w_min || g.is_nan() {
            return None;
        }
        2.0 * g * m * w_max / (w_min - g * w_max) + gamma(2) * m
    } else {
        g * m
    };
    let bound = 2.0 * coordinate * (1.0 + gamma(8));
    bound.is_finite().then_some(bound)
}

/// The growth of `sum |N_i|` of the degree-`p` basis over `knots` at `t`
/// ([`net_point_rounding`]): 1 inside the knots' domain; past it, `(1 + 2 d / (b - a))^p`
/// at the distance `d` past the end span `[a, b]` (each recurrence level's two ratios
/// `(t - u_i) / (u_(i+k) - u_i)` and `(u_(i+k) - t) / (u_(i+k) - u_i)`, over an
/// interval holding the span, sum in absolute value to at most that). `None` for knots
/// too few for the degree, a span of no length or a `t` that is not finite.
fn extrapolation(knots: &[f64], p: usize, t: f64) -> Option<f64> {
    let lo = *knots.get(p)?;
    let hi = *knots.get(knots.len().checked_sub(p + 1)?)?;
    if !t.is_finite() {
        return None;
    }
    if t >= lo && t <= hi {
        return Some(1.0);
    }
    let (d, span) = if t < lo {
        (lo - t, knots.iter().copied().find(|&x| x > lo)? - lo)
    } else {
        (t - hi, hi - knots.iter().rev().copied().find(|&x| x < hi)?)
    };
    if span <= 0.0 || span.is_nan() {
        return None;
    }
    let ratio = (1.0 + 2.0 * d / span) * (1.0 + gamma(4));
    let exponent = i32::try_from(p).ok()?;
    let grow = det::powi(ratio, exponent) * (1.0 + gamma(p.saturating_add(1)));
    grow.is_finite().then_some(grow)
}

/// `SM_CURVE_ENABLE_OUTOFBOUNDS` for the B-spline part of `curve` (kept for the rest
/// of the scope upstream; this copy of the curve is local).
fn enable_out_of_bounds(curve: &mut Curve) {
    match curve.kind_mut() {
        CurveKind::BSpline(c) => c.set_out_of_bounds_enabled(true),
        CurveKind::Line(c) => c.base_mut().set_out_of_bounds_enabled(true),
        CurveKind::Ellipse(c) => c.base_mut().set_out_of_bounds_enabled(true),
        CurveKind::Hyperbola(c) => c.base_mut().set_out_of_bounds_enabled(true),
        CurveKind::Parabola(c) => c.base_mut().set_out_of_bounds_enabled(true),
        _ => {}
    }
}

// ---- LocalLineIntersect ------------------------------------------------------------------------------

/// The outputs of [`Surface::local_line_intersect`] (`SmSurface::LocalLineIntersect`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineIntersection {
    /// `rbFound`.
    pub found: bool,
    /// `rUVFound`: the surface parameters of the intersection.
    pub uv: Point2,
    /// `rdTFound`: the line parameter.
    pub t: f64,
    /// `rdDeviation`: the distance between the final line and surface points.
    pub deviation: f64,
    /// `rPoint`: the intersection point.
    pub point: Point3,
    /// `rNormal`: the surface normal there (not unitized).
    pub normal: Vec3,
}

impl Surface {
    /// Local intersection of the line `line_point + t * line_vector` with the surface
    /// from the guess `uv_guess` (`LocalLineIntersect`): the line is projected to the
    /// tangent plane and the UV shifts taken from that (quadratic convergence in the
    /// general case, at most 50 steps, three boundary hits stop it). When that does
    /// not converge the general curve/surface local intersector runs, from the last UV
    /// and then from the guess. A result off the boundary is a boundary solution that
    /// may not be precise.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a zero line vector; those of the evaluations and of
    /// [`Surface::local_curve_intersect`].
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn local_line_intersect(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        line_point: Point3,
        line_vector: Point3,
        interval: &Extent1d,
        distance_tolerance: f64,
        accuracy_tolerance: f64,
        uv_guess: Point2,
    ) -> Result<LineIntersection> {
        let mut out = LineIntersection {
            found: false,
            uv: Point2::UNDEF,
            t: UNDEF_DOUBLE,
            deviation: UNDEF_DOUBLE,
            point: Vec3::UNDEF,
            normal: Vec3::UNDEF,
        };

        // Error if zero line vector.
        if line_vector.length_squared() < EFF_ZERO_SQ {
            return Err(
                Failure::new(OP_LOCAL_LINE, SurfaceFailure::LineDirectionZero)
                    .with_status(SM_ERR)
                    .into_error(),
            );
        }

        let mut uv = uv_domain.clamp_point(uv_guess);
        let accuracy_squared = accuracy_tolerance * accuracy_tolerance;

        // Evaluate surface at starting guess (nonZeroTangent values, upper half only).
        let flags = EvaluateFlags {
            only_upper_half: true,
            ..Default::default()
        };
        let pvv = |s: &Self, uv: Point2| -> Result<(Vec3, Vec3, Vec3)> {
            let m = s.evaluate(k, uv, 1, 1, flags)?;
            let at = |i: usize, j: usize| {
                m.get(i).and_then(|r| r.get(j)).copied().ok_or_else(|| {
                    SolidError::surface(
                        OP_LOCAL_LINE,
                        SurfaceFailure::Defect {
                            why: "the surface's evaluation returned too few derivatives, \
                                  though it returns the orders 0..=1 in u and v asked of it",
                        },
                    )
                })
            };
            Ok((at(0, 0)?, at(1, 0)?, at(0, 1)?))
        };
        let (mut srf_pnt, mut du, mut dv) = pvv(self, uv)?;

        // Get corresponding starting guess on line.
        let mut t = line_closest_point(line_point, line_vector, srf_pnt);
        t = interval.clamp_value(t);
        let orig_t = t;

        // Local progress variables.
        let mut num_boundary_hits = 0;
        let mut last_dist = BIG_DOUBLE;
        let uv_tol =
            EFF_ZERO * (1.0 + uv_domain.max().max_dimension() + uv_domain.min().max_dimension());

        let max_iters = 50;
        for i in 0..max_iters {
            // State at top of loop:
            // - Surface has been evaluated at latest uv: srf_pnt, du, dv.
            // - t is set to the current line-parameter guess.
            let line_pnt = line_point + t * line_vector;
            let dist_sq = srf_pnt.distance_squared(line_pnt);
            if dist_sq < accuracy_squared {
                out.found = true;
                out.uv = uv;
                out.t = t;
                out.deviation = crate::geom::vector3d::sqrt(dist_sq);
                out.point = srf_pnt;

                let mut normal = du.cross(dv);
                if normal.length_squared() < EFF_ZERO_SQ {
                    normal = self.evaluate_normal(k, uv, Side::Left, Side::Left)?;
                }
                out.normal = normal;
                return Ok(out);
            }

            // Make sure we are converging - if not just break and use general
            // algorithm.
            if dist_sq >= last_dist && i > 4 {
                break;
            }
            last_dist = dist_sq;

            // This version of LinePlaneIntersect() returns the uv shift explicitly.
            let Ok((new_t, shift_u, shift_v)) =
                line_plane_intersect_uv(line_point, line_vector, srf_pnt, du, dv)
            else {
                break;
            };
            t = new_t;

            uv += Point2::new(shift_u, shift_v);
            if uv_domain.contains_point(uv, uv_tol) {
                num_boundary_hits = 0;
            } else {
                num_boundary_hits += 1;
                if num_boundary_hits >= 3 {
                    return Ok(out);
                }
                uv = uv_domain.clamp_point(uv);
            }

            (srf_pnt, du, dv) = pvv(self, uv)?;
        }

        // If we make it to here then we did not converge. Try a more sophisticated
        // technique that involves curve solving.
        let tmp_line = Curve::from(Line::infinite(line_point, line_vector, 3, false));

        // First try it from the uv value that our iteration ended up at.
        let mut found = self.local_curve_intersect(
            k,
            uv_domain,
            &tmp_line,
            interval,
            distance_tolerance,
            uv,
            t,
        )?;
        if found.is_none() {
            // Try again, from the original uv guess.
            found = self.local_curve_intersect(
                k,
                uv_domain,
                &tmp_line,
                interval,
                distance_tolerance,
                uv_guess,
                orig_t,
            )?;
        }
        if let Some(f) = found {
            out.found = true;
            out.uv = f.uv;
            out.t = f.t;
            out.deviation = f.deviation;
            out.point = self.evaluate_point(k, f.uv)?;
            out.normal = self.evaluate_normal(k, f.uv, Side::Left, Side::Left)?;
        }
        Ok(out)
    }
}

// ---- sm_ExtractIsoCurve / sm_IntersectSrfBndryCrv ------------------------------------------------------

/// Lifts a straight UV curve that runs along an iso line of `surface` to the iso curve
/// (`sm_ExtractIsoCurve`): `None` when `uv_curve` is not a linear curve with two
/// control points along a constant `u` or `v` (a degenerate or diagonal curve), when
/// the iso curve cannot be made or has an end knot of too high multiplicity. The iso
/// curve is trimmed to the UV curve's extent, reversed when the UV curve runs
/// backwards and reparameterised to `interval`; the maximum approximation deviation
/// is always `0`. A degenerate iso curve is returned as is.
///
/// # Errors
///
/// [`SolidError::Unported`] from the iso curve creation (surface kinds without it) and
/// the evaluations; other failures return `None` as upstream.
pub fn extract_iso_curve(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    uv_curve: &BSplineCurve,
    interval: &Extent1d,
    this_approx_tol_3d: f64,
) -> Result<Option<Curve>> {
    // Check to see if the UV curve corresponds to an ISO curve on the surface. If it
    // does then extract it from the surface.
    if uv_curve.degree()? > 1 || uv_curve.number_control_points()? > 2 {
        return Ok(None);
    }

    // get UVCurve endPoints clamped to crUVDomain
    let ends = uv_curve.ends()?;
    let (mut start_pnt, end_pnt) = (ends.start, ends.end);
    let uv_start = uv_domain.clamp_point(Point2::new(start_pnt.x, start_pnt.y));
    let uv_end = uv_domain.clamp_point(Point2::new(end_pnt.x, end_pnt.y));

    // locals
    let x_tol = EFF_ZERO * (1.0 + uv_domain.size().x);
    let y_tol = EFF_ZERO * (1.0 + uv_domain.size().y);
    let reverse;
    let trim_ivl;
    let iso = if (start_pnt.x - end_pnt.x).abs() < x_tol && (start_pnt.y - end_pnt.y).abs() > y_tol
    {
        // when UVCurve is a constant U, varying V isoCurve: make sure UVEndPoints are
        // clamped in X direction
        if start_pnt.x < uv_domain.min().x {
            start_pnt.x = uv_domain.min().x;
        } else if start_pnt.x > uv_domain.max().x {
            start_pnt.x = uv_domain.max().x;
        }
        // get curve trim interval, remember if curve is running reversed
        if start_pnt.y > end_pnt.y {
            trim_ivl = Extent1d::from_min_max(uv_end.y, uv_start.y);
            reverse = true;
        } else {
            trim_ivl = Extent1d::from_min_max(uv_start.y, uv_end.y);
            reverse = false;
        }
        // set up UVSpace min/max points and UVDomain
        let mut min = uv_domain.min();
        let mut max = uv_domain.max();
        min.y = trim_ivl.min();
        max.y = trim_ivl.max();
        let trim_domain = Extent2d::from_points(min, max);

        // Create constant U isoParameterCurve in the trim domain to ApproxTol/3.0
        let Some(iso) = ignored(surface.create_iso_parametric_curve(
            k,
            SurfParamType::U,
            start_pnt.x,
            this_approx_tol_3d / 3.0,
            Some(&trim_domain),
            false,
        ))?
        else {
            return Ok(None);
        };
        iso.curve
    } else if (start_pnt.y - end_pnt.y).abs() < y_tol && (start_pnt.x - end_pnt.x).abs() > x_tol {
        // else if UVCurve varies in U direction: make sure curve is clamped in V
        if start_pnt.y < uv_domain.min().y {
            start_pnt.y = uv_domain.min().y;
        } else if start_pnt.y > uv_domain.max().y {
            start_pnt.y = uv_domain.max().y;
        }
        // get UVTrimCurve, remember when curve runs in negative direction
        if start_pnt.x > end_pnt.x {
            trim_ivl = Extent1d::from_min_max(uv_end.x, uv_start.x);
            reverse = true;
        } else {
            trim_ivl = Extent1d::from_min_max(uv_start.x, uv_end.x);
            reverse = false;
        }

        // set up UVSpace min/max points and UVDomain
        let mut min = uv_domain.min();
        let mut max = uv_domain.max();
        min.x = trim_ivl.min();
        max.x = trim_ivl.max();
        let trim_domain = Extent2d::from_points(min, max);

        // Create constant V isoParameterCurve in the trim domain to ApproxTol/3.0
        let Some(iso) = ignored(surface.create_iso_parametric_curve(
            k,
            SurfParamType::V,
            start_pnt.y,
            this_approx_tol_3d / 3.0,
            Some(&trim_domain),
            false,
        ))?
        else {
            return Ok(None);
        };
        iso.curve
    } else {
        // UVCurve is degenerate
        return Ok(None);
    };
    let mut iso = iso;

    // signal failures and catch degenerate 3dCurves
    if iso.is_degenerate(k, EFF_ZERO, None)? {
        return Ok(Some(iso));
    }

    // Check starting and ending knots for too high multiplicity.
    let Some((_, multiplicities)) = ignored(iso.knots(k, None))? else {
        return Ok(None);
    };
    let degree = iso.degree()?;
    if multiplicities.first().is_some_and(|m| *m > degree + 1)
        || multiplicities.last().is_some_and(|m| *m > degree + 1)
    {
        return Ok(None);
    }

    // Trim ISO curve Trim it to the length of the input UVTrimCurve line (may snap the
    // interval by tol to existing knots).
    // (an iso curve that cannot be trimmed, reversed or reparameterized is no output
    // curve, as the fork, WR-663, tangency-labs/smlib 1612a7d)
    let mut trim = trim_ivl;
    if ignored(iso.trim(k, &mut trim, TrimMode::default()))?.is_none() {
        return Ok(None);
    }

    // when needed - reverse isoParamCurve parameterization to equal input UVTrimcCurve
    // direction
    if reverse {
        let natural = iso.natural_interval();
        if ignored(iso.reverse_parameterization(k, &natural))?.is_none() {
            return Ok(None);
        }
    }

    // Set IsoCurve parameterization to equal input interval
    if ignored(iso.edit_parameterization(k, interval))?.is_none() {
        return Ok(None);
    }
    Ok(Some(iso))
}

/// The outputs of [`intersect_srf_bndry_crv`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundaryIntersection {
    /// `rbFoundSolution`.
    pub found: bool,
    /// `rUVFound`.
    pub uv: Point2,
    /// `rdTFound`.
    pub t: f64,
    /// `rdDeviation`.
    pub deviation: f64,
    /// `rbTangency`: the iso curve tangent is perpendicular to the surface normal at
    /// the solution (the surfaces may be tangent, or the curve coincident or tangent
    /// to the surface).
    pub tangency: bool,
}

/// The boundary curve's evaluation returned no first derivative, though it returns the
/// derivatives `0..=1` asked of it (`SM_ERR`).
fn boundary_tangent_missing() -> SolidError {
    SolidError::surface(
        OP_BNDRY,
        SurfaceFailure::Defect {
            why: "the boundary curve's evaluation returned no first derivative, though it \
                  returns the derivatives 0..=1 asked of it",
        },
    )
}

/// Intersects `surface` with the iso-parameter curve of `curve_surface` at
/// `iso_parameter` in direction `param` near the guess (`sm_IntersectSrfBndryCrv`).
/// A degenerate iso curve, or one lying in the surface at the guess (its tangent
/// perpendicular to the surface normal within 0.05 degrees), has no solution.
///
/// # Errors
///
/// Those of the iso curve and surface evaluations and of
/// [`Surface::local_curve_intersect`]; [`SolidError::Unported`] for a curve surface
/// that is not a B-spline kind.
#[allow(clippy::too_many_arguments)]
pub fn intersect_srf_bndry_crv(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    curve_surface: &Surface,
    param: SurfParamType,
    iso_parameter: f64,
    tol_3d: f64,
    guess_uv: Point2,
    guess_t: f64,
) -> Result<BoundaryIntersection> {
    let mut out = BoundaryIntersection {
        found: false,
        uv: Point2::UNDEF,
        t: UNDEF_DOUBLE,
        deviation: UNDEF_DOUBLE,
        tangency: false,
    };

    // specify CurveSurface 3DIsoParameterCurve
    let iso = super::p6::boundary_iso_curve(k, curve_surface, param, iso_parameter, true)?;

    // skip degenerate curves
    if iso.is_degenerate(k, EFF_ZERO, None)? {
        return Ok(out);
    }

    // If the curve is in the surface, don't even try: the solution can slip all
    // around. When the boundary curve is in the surface, then the regular intersector
    // will work just fine, so just act like nothing happened.
    let pv = iso.evaluate(k, guess_t, 1, true, true)?;
    let tangent = pv.get(1).copied().ok_or_else(boundary_tangent_missing)?;
    let srf_norm = surface.evaluate_normal(k, guess_uv, Side::Right, Side::Right)?;
    if srf_norm.is_perpendicular_to(tangent, 0.05) {
        return Ok(out); // no solutions
    }

    // intersect the surface with specified isoParameterCurve
    let found = surface.local_curve_intersect(
        k,
        uv_domain,
        &iso,
        &iso.natural_interval(),
        tol_3d,
        guess_uv,
        guess_t,
    )?;

    // when a solution was found
    if let Some(f) = found {
        out.found = true;
        out.uv = f.uv;
        out.t = f.t;
        out.deviation = f.deviation;
        let pv = iso.evaluate(k, f.t, 1, true, true)?;
        let tangent = pv.get(1).copied().ok_or_else(boundary_tangent_missing)?;
        let normal = surface.evaluate_normal(k, f.uv, Side::Left, Side::Left)?;

        // when the angle curveTangent/SurfaceNormal angle is perpendicular to +/-5 deg
        let angle = tangent.angle_between(normal)?;
        if (angle - (PI / 2.0)).abs() < 0.01 {
            // ThisSurface/OtherSurface are tangent at this point
            out.tangency = true;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::Vec3;

    /// The fillet's rational patch of #17356 (its base surface, in world coordinates): a line from
    /// M along +x crosses it twice, at t 43.03 and 54.118; both roots must come back.
    #[test]
    fn line_crossing_a_rational_patch_twice_gets_both_roots() {
        use crate::nurbs::math::CPoint;
        let k = Kernel::default();
        let pw: Vec<Vec<CPoint>> = vec![
            vec![
                CPoint {
                    x: -11.24302824013088,
                    y: -48.32938874083239,
                    z: 99.99999999999999,
                    w: 1.0,
                },
                CPoint {
                    x: -7.038022322008203,
                    y: -33.09317890610005,
                    z: 70.71067811865476,
                    w: std::f64::consts::FRAC_1_SQRT_2,
                },
                CPoint {
                    x: -9.953266620068586,
                    y: -46.800822431045916,
                    z: 98.0,
                    w: 1.0,
                },
            ],
            vec![
                CPoint {
                    x: -0.4328218299403017,
                    y: -51.18014615854607,
                    z: 89.1542142332857,
                    w: 0.8915421423328571,
                },
                CPoint {
                    x: 0.017472338200014002,
                    y: -34.81311766152826,
                    z: 63.04154945571454,
                    w: 0.6304154945571454,
                },
                CPoint {
                    x: 0.024709617648828525,
                    y: -49.233183145423595,
                    z: 87.37112994862,
                    w: 0.8915421423328571,
                },
            ],
            vec![
                CPoint {
                    x: 13.188958041108734,
                    y: -54.07084452370621,
                    z: 99.99999999999996,
                    w: 1.0,
                },
                CPoint {
                    x: 8.990872307607335,
                    y: -36.85992912873532,
                    z: 70.71067811865474,
                    w: std::f64::consts::FRAC_1_SQRT_2,
                },
                CPoint {
                    x: 12.715013554982978,
                    y: -52.12781168196859,
                    z: 97.99999999999997,
                    w: 1.0,
                },
            ],
            vec![
                CPoint {
                    x: 23.94984564415679,
                    y: -45.23272697027765,
                    z: 89.15421423328566,
                    w: 0.8915421423328571,
                },
                CPoint {
                    x: 16.014010778930786,
                    y: -30.911242701811666,
                    z: 63.0415494557145,
                    w: 0.6304154945571454,
                },
                CPoint {
                    x: 22.64723123155285,
                    y: -43.71509865870842,
                    z: 87.37112994861995,
                    w: 0.8915421423328571,
                },
            ],
            vec![
                CPoint {
                    x: 32.23332295116151,
                    y: -37.72463905191165,
                    z: 99.99999999999991,
                    w: 1.0,
                },
                CPoint {
                    x: 21.485153980709832,
                    y: -26.135806984698732,
                    z: 70.71067811865471,
                    w: std::f64::consts::FRAC_1_SQRT_2,
                },
                CPoint {
                    x: 30.38459614919413,
                    y: -36.96161270132641,
                    z: 97.99999999999993,
                    w: 1.0,
                },
            ],
        ];
        let u = [
            0.26715715734254886,
            0.26715715734254886,
            0.26715715734254886,
            0.5,
            0.5,
            0.7328428426574513,
            0.7328428426574513,
            0.7328428426574513,
        ];
        let v = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let s = Surface::from(BSplineSurface::from_data(4, 2, 2, 2, 7, 5, &pw, &u, &v).unwrap());
        let uv = s.natural_uv_domain_with_nurb(&k).unwrap();
        let m = Point3::new(-41.95180172423388, -52.769215120747496, 99.32524009643143);
        let roots = s
            .base_global_line_intersect::<NoObject>(
                &k,
                NoObject,
                &uv,
                m,
                Vec3::new(1.0, 0.0, 0.0),
                None,
                false,
                1e-7,
            )
            .unwrap();
        let mut ts: Vec<f64> = roots
            .as_slice()
            .iter()
            .map(|sol| sol.start.param(0).unwrap())
            .collect();
        ts.sort_by(f64::total_cmp);
        assert_eq!(ts.len(), 2, "both roots: {ts:?}");
        assert!(
            (ts[0] - 43.0325171).abs() < 1e-6 && (ts[1] - 54.118237439).abs() < 1e-6,
            "{ts:?}"
        );
    }

    fn bilinear() -> Surface {
        Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(2.0, 3.0, 1.0),
            )
            .unwrap(),
        )
    }

    /// A triangle (the edge u = 0 collapsed to its corner) a billion units from the
    /// origin, `o + (2u, 3uv, uv)`, and a test point 1 above its plane over the point
    /// at (0.1, 0.2).
    fn far_pole_triangle() -> (Surface, Point3) {
        let o = Vec3::new(1e9, -2e9, 3e9);
        let s = Surface::from(
            BSplineSurface::create_bilinear_surface(
                o,
                o + Vec3::new(2.0, 0.0, 0.0),
                o,
                o + Vec3::new(2.0, 3.0, 1.0),
            )
            .unwrap(),
        );
        // (the plane's unit normal: (2, 0, 0) x (2, 3, 1) = (0, -2, 6))
        let n = Vec3::new(0.0, -1.0, 3.0) / 10.0_f64.sqrt();
        (s, o + Vec3::new(0.2, 0.06, 0.02) + n)
    }

    /// A line solve's point solution `[t, u, v]` at distance `value`.
    fn line_point(value: f64, tuv: [f64; 3], contact: Contact) -> Solution<NoObject> {
        let mut s = Solution::new();
        s.solution_type = SolutionType::SingleValue;
        s.num_variables = 3;
        s.start.solution_value = value;
        s.start.parameters[..3].copy_from_slice(&tuv);
        s.contact = contact;
        s
    }

    /// The line solve's removal of repeated solutions keeps the closer of two, with
    /// the merged contact of both; a solution it does not merge keeps its own.
    #[test]
    fn a_repeated_line_solution_merges_its_contact_into_the_kept_one() {
        for (a, b, want) in [
            (Contact::Crossing, Contact::Touching, Contact::Undecided),
            (Contact::Touching, Contact::Touching, Contact::Touching),
            (Contact::Unclassified, Contact::Crossing, Contact::Undecided),
            (
                Contact::Unclassified,
                Contact::Unclassified,
                Contact::Unclassified,
            ),
            (Contact::Crossing, Contact::Undecided, Contact::Undecided),
        ] {
            let mut sols = SolutionArray::new();
            sols.add(&line_point(2e-9, [0.5, 0.2, 0.3], a));
            sols.add(&line_point(1e-9, [0.5 + 1e-6, 0.2, 0.3 - 1e-6], b));
            sols.add(&line_point(1e-9, [0.7, 0.2, 0.3], Contact::Crossing));
            remove_repeated_solutions(&mut sols, &[1e-4; 3]).unwrap();
            let got: Vec<_> = sols
                .as_slice()
                .iter()
                .map(|s| (s.start.parameters[0], s.start.solution_value, s.contact))
                .collect();
            assert_eq!(
                got,
                [(0.5 + 1e-6, 1e-9, want), (0.7, 1e-9, Contact::Crossing)],
                "{a:?} {b:?}"
            );
        }
        // two crossings are one contact where one lies in the other's unique box: merged as
        // before, the one kept a crossing with its box; with unique boxes apart, or one with
        // none, the one kept is undecided and keeps no box (it carries no root)
        for (second, want) in [
            (Some([[0.21, 0.3], [0.2, 0.4]]), Contact::Undecided),
            (None, Contact::Undecided),
            (Some([[0.1, 0.3], [0.2, 0.4]]), Contact::Crossing),
        ] {
            let mut sols = SolutionArray::new();
            let mut a = line_point(2e-9, [0.5, 0.2, 0.3], Contact::Crossing);
            a.unique = Some([[0.1, 0.2], [0.2, 0.4]]);
            let mut b = line_point(1e-9, [0.5 + 1e-6, 0.2 + 1e-6, 0.3], Contact::Crossing);
            b.unique = second;
            sols.add(&a);
            sols.add(&b);
            remove_repeated_solutions(&mut sols, &[1e-4; 3]).unwrap();
            assert_eq!(sols.len(), 1, "{second:?}");
            assert_eq!(sols.as_slice()[0].contact, want, "{second:?}");
            let boxed = if want == Contact::Crossing {
                second
            } else {
                None
            };
            assert_eq!(sols.as_slice()[0].unique, boxed, "{second:?}");
        }
        // a point of a seam pair (a shared contact id) merged with a third point: the one
        // kept loses the id and is undecided, even where one lies in the other's unique box
        // (it is not shown the seam point any more); its twin keeps its crossing and the id,
        // counted once
        let id = core::num::NonZeroU32::new(1).map(crate::geom::solution_array::ContactId);
        let mut sols = SolutionArray::new();
        let mut p = line_point(2e-9, [0.5, 0.2, 0.3], Contact::Crossing);
        p.shared_contact = id;
        let mut r = line_point(1e-9, [0.5 + 1e-6, 0.2 + 1e-6, 0.3], Contact::Crossing);
        r.unique = Some([[0.1, 0.3], [0.2, 0.4]]);
        let mut q = line_point(1e-9, [0.5, 0.9, 0.3], Contact::Crossing);
        q.shared_contact = id;
        for s in [p, r, q] {
            sols.add(&s);
        }
        remove_repeated_solutions(&mut sols, &[1e-4; 3]).unwrap();
        let got: Vec<_> = sols
            .as_slice()
            .iter()
            .map(|s| (s.contact, s.shared_contact))
            .collect();
        assert_eq!(got, [(Contact::Undecided, None), (Contact::Crossing, id)]);
    }

    /// The join across a coincident stretch: a range built from two points, or extended by
    /// a range, is unclassified when both were and undecided once either was typed; a point
    /// too close for a range is absorbed, and the point kept takes the merged contact of
    /// both (a range absorbing it, their absorbed contact).
    #[test]
    fn a_range_joined_from_points_is_unclassified() {
        let unit = Extent1d::from_min_max(0.0, 1.0);
        for (contact, want) in [
            (Contact::Crossing, Contact::Undecided),
            (Contact::Unclassified, Contact::Unclassified),
        ] {
            let last = line_point(0.0, [0.2, 0.1, 0.1], contact);
            let curr = line_point(0.0, [0.6, 0.5, 0.1], contact);
            let joined = join_across_coincidence(last, &curr, Some(&unit)).unwrap();
            assert_eq!(joined.solution_type, SolutionType::RangeOfValues);
            assert_eq!(
                (joined.start.parameters[0], joined.end.parameters[0]),
                (0.2, 0.6)
            );
            assert_eq!(joined.contact, want);

            // (a range extended by another range is a stretch too)
            let mut extended = curr;
            extended.solution_type = SolutionType::RangeOfValues;
            extended.end.parameters[0] = 0.9;
            let joined = join_across_coincidence(last, &extended, Some(&unit)).unwrap();
            assert_eq!((joined.end.parameters[0], joined.contact), (0.9, want));
        }

        // a point closer than the shortest range: the point kept stands for both
        for (a, b, want) in [
            (Contact::Crossing, Contact::Touching, Contact::Undecided),
            (Contact::Unclassified, Contact::Touching, Contact::Undecided),
            (Contact::Touching, Contact::Touching, Contact::Touching),
        ] {
            let last = line_point(0.0, [0.2, 0.1, 0.1], a);
            let near = line_point(0.0, [0.2 + EFF_ZERO, 0.1, 0.1], b);
            let kept = join_across_coincidence(last, &near, Some(&unit)).unwrap();
            assert_eq!(kept.solution_type, SolutionType::SingleValue);
            assert_eq!(kept.contact, want, "{a:?} {b:?}");
            // the same with a unique box on either point: the point kept is no crossing, so
            // it keeps no box
            for (boxed_last, boxed_near) in [(true, false), (false, true), (true, true)] {
                let mut last = last;
                let mut near = near;
                if boxed_last {
                    last.unique = Some([[0.15, 0.25], [0.05, 0.15]]);
                }
                if boxed_near {
                    near.unique = Some([[0.15, 0.25], [0.05, 0.15]]);
                }
                let kept = join_across_coincidence(last, &near, Some(&unit)).unwrap();
                assert_eq!((kept.contact, kept.unique), (want, None), "{a:?} {b:?}");
            }
        }
        // a limit root mark on either input is kept by the range two points make (the second
        // past the shortest range), by a range extended by a range, and by a point that
        // absorbs another; none on either leaves none
        let range_from = |mut s: Solution<NoObject>, end: f64| {
            s.solution_type = SolutionType::RangeOfValues;
            s.end.parameters[0] = end;
            s
        };
        for (on_last, on_curr) in [(false, true), (true, false), (true, true), (false, false)] {
            let mut last = line_point(0.0, [0.2, 0.1, 0.1], Contact::Crossing);
            last.limit_root = on_last;
            let mut far = line_point(0.0, [0.6, 0.5, 0.1], Contact::Crossing);
            far.limit_root = on_curr;
            let mut near = line_point(0.0, [0.2 + EFF_ZERO, 0.1, 0.1], Contact::Crossing);
            near.limit_root = on_curr;
            let want = on_last || on_curr;
            for curr in [far, range_from(far, 0.9), near] {
                let joined = join_across_coincidence(last, &curr, Some(&unit)).unwrap();
                assert_eq!(joined.limit_root, want, "{on_last} {on_curr} {curr:?}");
            }
            let joined = join_across_coincidence(range_from(last, 0.3), &far, Some(&unit)).unwrap();
            assert_eq!(joined.solution_type, SolutionType::RangeOfValues);
            assert_eq!(joined.limit_root, want);
        }

        // a shared contact id is lost by a range and by a point that absorbs another
        let id = core::num::NonZeroU32::new(1).map(crate::geom::solution_array::ContactId);
        let mut last = line_point(0.0, [0.2, 0.1, 0.1], Contact::Crossing);
        last.shared_contact = id;
        let far = line_point(0.0, [0.6, 0.5, 0.1], Contact::Crossing);
        let near = line_point(0.0, [0.2 + EFF_ZERO, 0.1, 0.1], Contact::Crossing);
        for curr in [far, near] {
            let joined = join_across_coincidence(last, &curr, Some(&unit)).unwrap();
            assert_eq!(joined.shared_contact, None);
        }
    }

    /// WR-57 (#17856): a guess that is the closest point, on a net far from the
    /// origin, is its own answer, never refused as farther than itself. The search
    /// drops onto the guess's iso curve, so the answer and the guess are the same
    /// point evaluated twice, apart by the evaluations' rounding (ulps of `4.8e-7`
    /// at `3e9`), far above the ulps of their distance (`2.2e-16` at 1): here the
    /// answer's computed distance exceeds the guess's by about 2.4e9 of those ulps, so
    /// an allowance in ulps of the distance (16 before #17856 r1) refuses it, and only a
    /// bound scaled by the net's magnitude tells it from a farther point.
    #[test]
    fn invert_near_singularity_keeps_the_guess_own_point_on_a_far_net() {
        let k = Kernel::default();
        let (s, test) = far_pole_triangle();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let guess = Point2::new(0.1, 0.2);
        let e = point_rounding(&k, &s, guess).unwrap().unwrap();
        // (the bound grows with the net, not with the point's distance)
        assert!(e > 1e-8 && e < 1e-4, "{e:e}");
        let inv = s
            .invert_point_near_singularity(&k, test, &dom, guess, 1e-9)
            .expect("the guess's own point is not farther than itself");
        let at_guess = s.evaluate_point(&k, guess).unwrap();
        let found = s.evaluate_point(&k, inv.uv).unwrap();
        // (a few ulps of the coordinates, 4.8e-7 each at 3e9)
        assert!(found.distance(at_guess) <= 1e-5, "{inv:?}");
        let (f, g) = (found.distance(test), at_guess.distance(test));
        assert!(f > g + 16.0 * f64::EPSILON * g, "{f} {g}");
        assert!(f - g < e, "{f} {g} {e:e}");
        assert_eq!(inv.reason, TerminationReason::FoundAnswerConverged);
    }

    /// WR-57 (#17856 r2): goldens `surface_p8` gen0158's inversion. The degree (2, 1)
    /// surface's boundary `u = u_min` is collapsed (its control row is one point), but
    /// the guess `(0.4125, 0.9012)` lies far from it; the drop at the search's
    /// degenerate parameter lands at `u = 0.1249`, 9.1456 from the test point, against
    /// the guess's 2.2566. That answer is proven farther than the guess, so it is
    /// refused (`SM_ERR`); upstream (and this test with the refusal removed) answers it.
    #[test]
    fn invert_near_singularity_refuses_a_drop_farther_than_its_guess() {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let k = Kernel::default();
        let rows: [[[f64; 3]; 2]; 6] = [
            [
                [-35.483050698468425, 17.741525349234212, 7.818788891325907],
                [-35.483050698468425, 17.741525349234212, 7.818788891325907],
            ],
            [
                [32.507621345817455, -4.046571938157584, 17.969583229361014],
                [35.81919849788494, 36.638534977766746, -4.400698408821642],
            ],
            [
                [65.75281164802853, -0.6945300360676128, 20.89004839445563],
                [77.05678784270278, 28.750838858371857, -3.0921440790612267],
            ],
            [
                [106.41857367023484, 5.906525165692014, 19.556106044942442],
                [101.46836131428677, 35.546300480416825, -11.126939017671038],
            ],
            [
                [141.24074159750157, 4.0381312349654355, 16.113810566398357],
                [136.96967186601904, 37.93876060737041, -2.5870594151057227],
            ],
            [
                [172.53549211004483, -4.669618867331914, -19.96803802632554],
                [184.19656544797408, 37.01336146994187, -0.15366479946000275],
            ],
        ];
        let net = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect();
        let (u0, u1) = (-1.130128346952732, 1.8419707993298213);
        let u = vec![
            u0,
            u0,
            u0,
            -0.05690903781019041,
            0.3585174179267241,
            1.3801017560592084,
            u1,
            u1,
            u1,
        ];
        let nl = NlSurface::new(net, 2, 1, u, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let mut b = BSplineSurface::from_nurb(nl, false);
        b.set_b_spline_surface_form(BSplineSurfaceForm::from_code(11).unwrap());
        let s = Surface::from(b);
        let dom = Extent2d::from_bounds(u0, 0.0, u1, 1.0);
        let test = Point3::new(83.53257797923465, 27.43436202346898, -2.523781785556575);
        let guess = Point2::new(0.4125072351599867, 0.901196840920948);
        let at_guess = s.evaluate_point(&k, guess).unwrap().distance(test);
        assert!((at_guess - 2.2566).abs() < 1e-3, "{at_guess}");
        let r = s.invert_point_near_singularity(&k, test, &dom, guess, 1e-6);
        let e = r.expect_err("an answer farther than the guess is refused");
        assert!(
            e.to_string()
                .contains("farther from the test point than the guess"),
            "{e}"
        );
    }

    /// WR-57 (#17856 r2, goldens `surface_point_solve_p3` `matrix_0105`'s rule): a
    /// maximize stepping into a pole keeps its guess where every drop is proven nearer
    /// the test point than the guess, and reports it unable to converge. The triangle
    /// `(2u, 3uv, uv)` collapses `u = 0` to the origin; the guess `(1e-3, 0.5)` is
    /// `1.27` from the test point, `0.1` above the triangle's point at `(0.5, 0.5)`,
    /// and the one drop (onto the iso curve `v = 0.5`, the tangent leaving the pole
    /// toward the point) is about `0.1` away. A closest-point inversion answers that
    /// drop, converged; the maximize keeps the guess (it fails with that rule removed,
    /// answering the drop), and neither is shown to be a maximum.
    #[test]
    fn invert_near_singularity_maximize_keeps_a_guess_farther_than_its_drops() {
        let k = Kernel::default();
        let s = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(2.0, 3.0, 1.0),
            )
            .unwrap(),
        );
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let n = Vec3::new(0.0, -1.0, 3.0) / 10.0_f64.sqrt();
        let test = s.evaluate_point(&k, Point2::new(0.5, 0.5)).unwrap() + n * 0.1;
        let guess = Point2::new(1e-3, 0.5);
        let at_guess = s.evaluate_point(&k, guess).unwrap().distance(test);
        assert!(at_guess > 1.2, "{at_guess}");

        let nearest = s
            .invert_point_near_singularity(&k, test, &dom, guess, 1e-9)
            .unwrap();
        let drop = s.evaluate_point(&k, nearest.uv).unwrap().distance(test);
        assert!(drop < 0.11, "{nearest:?} {drop}");
        assert_eq!(nearest.reason, TerminationReason::FoundAnswerConverged);

        let farthest = s
            .invert_point_near_singularity_for(&k, test, &dom, guess, 1e-9, true)
            .unwrap();
        assert_eq!(farthest.uv, guess, "{farthest:?}");
        assert_eq!(farthest.reason, TerminationReason::UnableToConverge);
    }

    /// WR-57 (#17856): a distance that is not a number is never compared; the
    /// inversion refuses it.
    #[test]
    fn invert_near_singularity_refuses_a_distance_that_is_not_a_number() {
        let k = Kernel::default();
        let (s, _) = far_pole_triangle();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let test = Point3::new(f64::NAN, 0.0, 0.0);
        let r = s.invert_point_near_singularity(&k, test, &dom, Point2::new(0.1, 0.2), 1e-9);
        assert!(r.is_err(), "{r:?}");
    }

    /// The point rounding is bounded only for a net's own evaluation, and grows past
    /// the knots by the basis's extrapolation: `(1 + 2 * 0.5)^1` per linear direction.
    #[test]
    fn point_rounding_scales_with_the_net_and_its_extrapolation() {
        let k = Kernel::default();
        let (s, _) = far_pole_triangle();
        let inside = point_rounding(&k, &s, Point2::new(0.5, 0.5))
            .unwrap()
            .unwrap();
        let past = point_rounding(&k, &s, Point2::new(1.5, 0.5))
            .unwrap()
            .unwrap();
        assert!(
            past > 1.9 * inside && past < 2.1 * inside,
            "{inside:e} {past:e}"
        );
        let small = point_rounding(&k, &bilinear(), Point2::new(0.5, 0.5))
            .unwrap()
            .unwrap();
        assert!(inside > 1e8 * small, "{inside:e} {small:e}");
        assert_eq!(
            point_rounding(&k, &s, Point2::new(f64::NAN, 0.5)).unwrap(),
            None
        );
    }

    #[test]
    fn same_surface_is_coincident() {
        let k = Kernel::default();
        let s = bilinear();
        let c = s.base_coincidence_check(&k, &s, 1e-6, true).unwrap();
        assert!(c.are_coincident);
        assert_eq!(c.max_distance, 0.0);
    }

    #[test]
    fn disjoint_boxes_are_not_coincident() {
        let k = Kernel::default();
        let a = bilinear();
        let b = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(10.0, 10.0, 10.0),
                Vec3::new(12.0, 10.0, 10.0),
                Vec3::new(10.0, 13.0, 10.0),
                Vec3::new(12.0, 13.0, 11.0),
            )
            .unwrap(),
        );
        let c = a.base_coincidence_check(&k, &b, 1e-6, true).unwrap();
        assert!(!c.are_coincident);
        assert_eq!(c.max_distance, BIG_DOUBLE);
    }

    /// #19957: the end faces of a thickened twisted strip and of its copy turned a quarter
    /// turn about z. Bilinear patches are exact saddles: the strip along x is z = -xy/100
    /// (|x| <= 50, |y| <= 1), the turned one along y is z = xy/100 (|x| <= 1, |y| <= 50).
    /// They meet along the axes only, where they cross, and part by 2|xy|/100, 0.02 at the
    /// corners of their common square. Their boundaries do not meet within the tolerance
    /// (at (1, -1) they are 0.02 apart), so the overlap check drops the middle of each onto
    /// the other: the middle of the second is the origin, on the first, with the same
    /// normal z. Both have zero normal curvature along x and along y, the first surface's
    /// parameter directions; along the diagonal theirs are -1/100 and 1/100 (z = c x y has
    /// curvature c there), so their shapes differ and they are not coincident.
    fn quarter_turned_saddles() -> (Surface, Surface) {
        let saddle = |c: [[f64; 3]; 4]| {
            let [p00, p10, p01, p11] = c.map(|[x, y, z]| Vec3::new(x, y, z));
            Surface::from(BSplineSurface::create_bilinear_surface(p00, p10, p01, p11).unwrap())
        };
        let along_x = saddle([
            [-50.0, -1.0, -0.5],
            [50.0, -1.0, 0.5],
            [-50.0, 1.0, 0.5],
            [50.0, 1.0, -0.5],
        ]);
        let along_y = saddle([
            [-1.0, -50.0, 0.5],
            [1.0, -50.0, -0.5],
            [-1.0, 50.0, -0.5],
            [1.0, 50.0, 0.5],
        ]);
        (along_x, along_y)
    }

    #[test]
    fn saddles_that_cross_at_a_point_are_not_coincident() {
        let k = Kernel::default();
        let (a, b) = quarter_turned_saddles();
        for (s, o) in [(&a, &b), (&b, &a)] {
            let c = s.base_coincidence_check(&k, o, 1e-5, false).unwrap();
            assert!(!c.are_coincident);
        }
    }

    /// #36787: a pocket's round wall that leans 1e-5 rad and the straight wall raised from its
    /// floor part by 1e-3 over 100 mm, and are one wall over the millimetre both reach. Two
    /// walls that touch from outside, or that stand apart by more than the tolerance, are not.
    #[test]
    fn walls_leaning_by_a_hair_are_one_only_where_both_reach() {
        use crate::surface::cone::Cone;

        // (the axis is X x `y`)
        let wall = |centre: Vec3, y: Vec3| {
            Surface::from(Cone::new_cylinder_bounded(
                centre,
                Vec3::X,
                y,
                2.0,
                0.0,
                360.0,
                100.0,
                false,
                false,
                true,
            ))
        };
        let part = |height: f64| {
            Extent3d::from_points(Vec3::new(-2.0, -2.0, 0.0), Vec3::new(2.0, 2.0, height))
        };
        let upright = wall(Vec3::ZERO, Vec3::Y);
        let leaning = wall(Vec3::ZERO, Vec3::new(0.0, 1.0, 1e-5));
        for (a, b) in [(&upright, &leaning), (&leaning, &upright)] {
            assert!(a.is_one_wall_inside(b, 2e-5, &part(1.0)));
            assert!(!a.is_one_wall_inside(b, 2e-5, &part(100.0)));
        }
        // end to end, the two walls share a rim: the box holds no more of the axis than the
        // tolerances it was grown by, and a millimetre of wall is more than that
        assert!(leaning.axis_runs_farther_than(4e-5, &part(1.0)));
        assert!(!leaning.axis_runs_farther_than(4e-5, &part(2e-5)));
        // the point (2, 0, z) is on both, and near it they part as the square of the distance
        let outside = wall(Vec3::new(4.0, 0.0, 0.0), Vec3::Y);
        let contact = Extent3d::from_points(Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 1.0));
        assert!(!upright.is_one_wall_inside(&outside, 2e-5, &contact));
        let beside = wall(Vec3::new(1e-4, 0.0, 0.0), Vec3::Y);
        assert!(!upright.is_one_wall_inside(&beside, 2e-5, &part(1.0)));
        assert!(!upright.is_one_wall_inside(&leaning, 2e-5, &Extent3d::new()));
        // two walls square to each other that cross in a box thin along the upright one alone
        let lying = Surface::from(Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::Y,
            Vec3::Z,
            2.0,
            0.0,
            360.0,
            100.0,
            false,
            false,
            true,
        ));
        let speck = Extent3d::from_points(
            Vec3::new(-1e-4, 1.99999, -1e-5),
            Vec3::new(1e-4, 2.00001, 1e-5),
        );
        assert!(!upright.is_one_wall_inside(&lying, 2e-5, &speck));
        assert!(!lying.is_one_wall_inside(&upright, 2e-5, &speck));
    }

    /// #36787: the bound on how far two walls part counts its rounding, from the walls' own
    /// place: two coaxial cylinders whose radii differ by exactly 2^-16 part by no less, near
    /// the world origin and far from it.
    #[test]
    fn the_revolved_bound_is_no_less_than_the_walls_part() {
        let step = 1.0 / 65536.0;
        for place in [0.0, 1048576.0] {
            let origin = Vec3::new(place, -place, place);
            let wall = |radius: f64| Revolved {
                origin,
                axis: Some(Vec3::Z),
                radius,
                slope: 0.0,
            };
            let part = Extent3d::from_points(
                origin + Vec3::new(1.75, -0.25, 0.0),
                origin + Vec3::new(2.25, 0.25, 1.0),
            );
            let bound = revolved_separation_bound(wall(2.0), wall(2.0 + step), &part);
            assert!(bound > step && bound < step * (1.0 + 1e-6), "{bound}");
        }
    }

    #[test]
    fn a_cylinder_and_torus_with_matching_second_order_contact_are_distinct() {
        use crate::surface::cone::Cone;
        use crate::surface::torus::{Torus, TorusOptions};

        let k = Kernel::default();
        let mut cylinder = Cone::new_cylinder_bounded(
            Vec3::new(0.0, 0.0, 200.0),
            Vec3::Y,
            Vec3::Z,
            30.0,
            0.0,
            360.0,
            300.0,
            false,
            false,
            true,
        );
        cylinder.make_nurb(&k).unwrap();
        let cylinder = Surface::from(cylinder);
        let mut torus = Torus::new(
            &k,
            Vec3::ZERO,
            Vec3::Z,
            Vec3::X,
            Extent2d::from_bounds(0.0, 90.0, 360.0, 450.0),
            200.0,
            30.0,
            TorusOptions::default(),
        )
        .unwrap();
        torus.make_nurb(&k).unwrap();
        let torus = Surface::from(torus);

        // At (0, 30, 200) both curvatures agree. The cylinder's straight ruling
        // y = 30, z = 200 meets the torus only at x = 0.
        for (a, b) in [(&cylinder, &torus), (&torus, &cylinder)] {
            let result = a.base_coincidence_check(&k, b, 1e-5, false).unwrap();
            assert!(!result.are_coincident, "{result:?}");
        }
    }

    #[test]
    fn linked_tori_with_matching_second_order_contact_are_distinct() {
        use crate::surface::torus::{Torus, TorusOptions};

        let k = Kernel::default();
        let mut torus_a = Torus::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0),
            30.0,
            15.0,
            TorusOptions::default(),
        )
        .unwrap();
        torus_a.make_nurb(&k).unwrap();
        let torus_a = Surface::from(torus_a);

        // Second torus about Y through (30, 0, 0): at (15, 0, 0) both surfaces share the
        // tangent plane and principal curvatures (-1/15 in XY, +1/15 in XZ) with opposite
        // normals, yet their axes are perpendicular.
        let mut torus_b = Torus::new(
            &k,
            Vec3::new(30.0, 0.0, 0.0),
            Vec3::X,
            -Vec3::Z,
            Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0),
            30.0,
            15.0,
            TorusOptions::default(),
        )
        .unwrap();
        torus_b.make_nurb(&k).unwrap();
        let torus_b = Surface::from(torus_b);

        for (a, b) in [(&torus_a, &torus_b), (&torus_b, &torus_a)] {
            let result = a.base_coincidence_check(&k, b, 1e-5, false).unwrap();
            assert!(!result.are_coincident, "{result:?}");
        }

        // Control: an overlapping patch on the same torus still reports coincidence.
        let mut patch = Torus::new(
            &k,
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(45.0, 30.0, 180.0, 210.0),
            30.0,
            15.0,
            TorusOptions::default(),
        )
        .unwrap();
        patch.make_nurb(&k).unwrap();
        let patch = Surface::from(patch);
        for (a, b) in [(&torus_a, &patch), (&patch, &torus_a)] {
            let result = a.base_coincidence_check(&k, b, 1e-5, false).unwrap();
            assert!(result.are_coincident, "{result:?}");
        }
    }

    /// The control of the case above: the same saddle with its parameters swapped (the
    /// corners given in the other order) is one surface with the first, and the overlap
    /// check, which compares the shapes in the first surface's directions, still finds it.
    #[test]
    fn a_saddle_is_coincident_with_itself_reparameterised() {
        let k = Kernel::default();
        let (a, _) = quarter_turned_saddles();
        let swapped = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(-50.0, -1.0, -0.5),
                Vec3::new(-50.0, 1.0, 0.5),
                Vec3::new(50.0, -1.0, 0.5),
                Vec3::new(50.0, 1.0, -0.5),
            )
            .unwrap(),
        );
        for (s, o) in [(&a, &swapped), (&swapped, &a)] {
            let c = s.base_coincidence_check(&k, o, 1e-5, false).unwrap();
            assert!(c.are_coincident);
        }
    }

    #[test]
    fn bilinear_surface_has_no_interior_knots() {
        let k = Kernel::default();
        let s = bilinear();
        let (u, v) = s
            .find_knots_by_max_continuity(&k, ContinuityType::G1, false)
            .unwrap();
        assert!(u.is_empty() && v.is_empty());
    }

    /// A line lying in a flat B-spline is totally coincident with it: its solutions become
    /// the coincident range, and the side record the certified pass made before that
    /// survives the rebuild as a pass that ran (never `NotRun`, which says no pass ran),
    /// undecided over the whole line, since what the pass typed was typed against the
    /// points the range replaced.
    #[test]
    fn a_total_coincidence_keeps_a_pass_that_ran() {
        let k = Kernel::default();
        let s = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(2.0, 3.0, 0.0),
            )
            .unwrap(),
        );
        let domain = s.natural_uv_domain_with_nurb(&k).unwrap();
        let sols = s
            .base_global_line_intersect::<NoObject>(
                &k,
                NoObject,
                &domain,
                Vec3::new(0.5, 1.0, 0.0),
                Vec3::new(1.0, 0.5, 0.0),
                Some(&Extent1d::from_min_max(0.0, 1.0)),
                false,
                1e-6,
            )
            .unwrap();
        assert!(
            sols.as_slice()
                .iter()
                .any(|x| x.solution_type == SolutionType::RangeOfValues),
            "{:?}",
            sols.as_slice()
        );
        assert_eq!(
            sols.side_record(),
            &SideRecord::Undecided(vec![[f64::NEG_INFINITY, f64::INFINITY]])
        );
    }

    #[test]
    fn zero_line_vector_is_rejected() {
        let k = Kernel::default();
        let s = bilinear();
        let r = s.base_global_line_intersect::<NoObject>(
            &k,
            NoObject,
            &s.natural_uv_domain_if_built(),
            Vec3::ZERO,
            Vec3::ZERO,
            None,
            false,
            1e-6,
        );
        // `SER(SM_ERR_INVALID_INPUT)`, the exact status
        assert_eq!(
            r.err().and_then(|e| e.sm_status()),
            Some(crate::error::SM_ERR_INVALID_INPUT)
        );
        assert!(s
            .local_line_intersect(
                &k,
                &s.natural_uv_domain_if_built(),
                Vec3::ZERO,
                Vec3::ZERO,
                &Extent1d::from_min_max(0.0, 1.0),
                1e-6,
                1e-9,
                Point2::new(0.5, 0.5),
            )
            .is_err());
    }

    struct RejectCachePreparation {
        calls: usize,
    }

    impl SurfaceSolveContext<NoObject> for RejectCachePreparation {
        fn build_surface_cache(
            &mut self,
            _k: &Kernel,
            _surface: &Surface,
            _handle: Option<NoObject>,
        ) -> Result<SurfaceCache<NoObject>> {
            self.calls += 1;
            Err(SolidError::invalid_input(
                OP_LINE,
                "unexpected eager cache preparation",
            ))
        }

        fn face_queries(
            &self,
        ) -> Option<&dyn crate::surface::surface_cache::face_context::FaceQueries<NoObject>>
        {
            None
        }
    }

    #[test]
    fn caller_context_does_not_prepare_an_analytic_fast_path() {
        let k = Kernel::default();
        let mut plane = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::Z,
        ));
        // Real ownership with no available trims: analytic work must not request
        // mutable topology merely because an owner is present.
        plane.set_owner(Some(crate::geom::object::ObjectRef {
            type_code: crate::topology::face::p2::TYPE,
            key: crate::geom::attribute::ObjectKey(50_000),
        }));
        plane.set_owner_zone_tol_3d(Some(1e-5));
        let mut context = RejectCachePreparation { calls: 0 };
        let domain = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let hit = plane
            .global_line_intersect_with_context(
                &k,
                Some(NoObject),
                None,
                &mut context,
                &domain,
                Vec3::new(0.0, 0.0, -1.0),
                Vec3::Z,
                None,
                false,
                1e-6,
            )
            .unwrap();
        assert_eq!(hit.len(), 1);
        assert_eq!(context.calls, 0);

        let curve = Curve::from(
            BSplineCurve::create_line_segment(3, Vec3::new(0.0, 0.0, -1.0), Vec3::Z).unwrap(),
        );
        let hit = plane
            .global_curve_intersect_with_context(
                &k,
                [Some(NoObject), Some(NoObject)],
                None,
                &mut context,
                &domain,
                &curve,
                &curve.natural_interval(),
                1e-6,
            )
            .unwrap();
        assert_eq!(hit.len(), 1);
        assert_eq!(context.calls, 0);
    }

    #[test]
    fn invalid_line_is_rejected_before_context_preparation() {
        let k = Kernel::default();
        let surface = bilinear();
        let mut context = RejectCachePreparation { calls: 0 };
        assert!(surface
            .global_line_intersect_with_context(
                &k,
                Some(NoObject),
                None,
                &mut context,
                &surface.natural_uv_domain_if_built(),
                Vec3::ZERO,
                Vec3::ZERO,
                None,
                false,
                1e-6,
            )
            .is_err());
        assert_eq!(context.calls, 0);
    }

    #[test]
    fn degenerate_curve_propagates_malformed_cache_context() {
        let k = Kernel::default();
        let mut plane = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::Z,
        ));
        plane.set_owner(Some(crate::geom::object::ObjectRef {
            type_code: crate::topology::face::p2::TYPE,
            key: crate::geom::attribute::ObjectKey(50_002),
        }));
        plane.set_owner_zone_tol_3d(Some(1e-5));
        let curve = Curve::from(BSplineCurve::create_degenerate_curve(3, Vec3::ZERO).unwrap());
        let mut context = RejectCachePreparation { calls: 0 };
        let result = plane.global_curve_intersect_with_context(
            &k,
            [Some(NoObject), Some(NoObject)],
            None,
            &mut context,
            &Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
            &curve,
            &curve.natural_interval(),
            1e-6,
        );
        assert!(matches!(result, Err(SolidError::InvalidInput { .. })));
        assert_eq!(context.calls, 1);
    }

    #[derive(Debug)]
    struct NumericalTrimContext {
        builds: usize,
        tests: core::cell::Cell<usize>,
        inside: bool,
    }

    impl crate::surface::surface_cache::face_context::FaceQueries<NoObject> for NumericalTrimContext {
        fn face_zone_tol_3d(&self, _face: NoObject) -> Result<f64> {
            Ok(1e-5)
        }

        fn face_has_loopuses(&self, _face: NoObject) -> Result<bool> {
            Ok(true)
        }

        fn face_point_classify(
            &self,
            _k: &Kernel,
            _face: NoObject,
            _uv: Point2,
            _tol: f64,
        ) -> Result<(i32, Option<NoObject>)> {
            self.tests.set(self.tests.get() + 1);
            Ok(if self.inside {
                (102, Some(NoObject))
            } else {
                (100, None)
            })
        }

        fn face_point_classify_fast_drop(
            &self,
            k: &Kernel,
            face: NoObject,
            uv: Point2,
            tol: f64,
        ) -> Result<(i32, Option<NoObject>)> {
            self.face_point_classify(k, face, uv, tol)
        }
    }

    impl SurfaceSolveContext<NoObject> for NumericalTrimContext {
        fn build_surface_cache(
            &mut self,
            k: &Kernel,
            surface: &Surface,
            handle: Option<NoObject>,
        ) -> Result<SurfaceCache<NoObject>> {
            use crate::surface::surface_cache::p1::FaceContainment;
            use crate::surface::surface_cache::SurfaceCacheOptions;
            use crate::surface::trim_srf_cache::TrimSrfCache;
            self.builds += 1;
            let mut cache = TrimSrfCache::new(
                surface.clone_for_evaluation()?,
                SurfaceCacheOptions::default(),
            );
            cache.base_mut().set_surface_handle(handle);
            cache.bind_face(surface.face()?.unwrap(), NoObject, 1e-5)?;
            // This focused adapter isolates solver acceptance. Real topology and
            // containment are independently compared in native_face fixtures.
            cache.base_mut().build_tree(k, false)?;
            cache.base_mut().have_t_surface_cache = true;
            cache.base_mut().face_containment_done = FaceContainment::Done;
            Ok(cache.into_base())
        }

        fn face_queries(
            &self,
        ) -> Option<&dyn crate::surface::surface_cache::face_context::FaceQueries<NoObject>>
        {
            Some(self)
        }
    }

    #[test]
    fn numerical_trim_queries_survive_caller_and_held_cache_reuse() {
        let k = Kernel::default();
        let mut surface = bilinear();
        surface.set_owner(Some(crate::geom::object::ObjectRef {
            type_code: crate::topology::face::p2::TYPE,
            key: crate::geom::attribute::ObjectKey(50_001),
        }));
        surface.set_owner_zone_tol_3d(Some(1e-5));
        let domain = surface.natural_uv_domain_if_built();
        let mut context = NumericalTrimContext {
            builds: 0,
            tests: core::cell::Cell::new(0),
            inside: true,
        };
        let mut held = None;
        let hit = surface
            .global_line_intersect_held_with_context(
                &k,
                NoObject,
                &mut held,
                &mut context,
                &domain,
                Vec3::new(1.0, 1.5, -2.0),
                Vec3::Z,
                None,
                false,
                1e-6,
            )
            .unwrap();
        assert_eq!(hit.len(), 1);
        assert_eq!(context.builds, 1);
        assert!(context.tests.get() > 0);
        context.inside = false;
        let tested = context.tests.get();
        let hit = surface
            .global_line_intersect_held_with_context(
                &k,
                NoObject,
                &mut held,
                &mut context,
                &domain,
                Vec3::new(1.0, 1.5, -2.0),
                Vec3::Z,
                None,
                false,
                1e-6,
            )
            .unwrap();
        assert!(hit.is_empty());
        assert_eq!(context.builds, 1);
        assert!(context.tests.get() > tested);
        let cache = held.as_mut().unwrap().as_mut().unwrap();
        context.inside = true;
        let hit = surface
            .global_line_intersect_with_context(
                &k,
                Some(NoObject),
                Some(cache),
                &mut context,
                &domain,
                Vec3::new(1.0, 1.5, -2.0),
                Vec3::Z,
                None,
                false,
                1e-6,
            )
            .unwrap();
        assert_eq!(hit.len(), 1);
        assert_eq!(context.builds, 1);
    }

    #[test]
    fn local_line_intersect_hits_a_plane_like_patch() {
        let k = &Kernel::default();
        let s = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(2.0, 3.0, 0.0),
            )
            .unwrap(),
        );
        let hit = s
            .local_line_intersect(
                k,
                &s.natural_uv_domain_if_built(),
                Vec3::new(1.0, 1.5, -2.0),
                Vec3::new(0.0, 0.0, 1.0),
                &Extent1d::from_min_max(-10.0, 10.0),
                1e-6,
                1e-9,
                Point2::new(0.4, 0.4),
            )
            .unwrap();
        assert!(hit.found);
        assert!((hit.t - 2.0).abs() < 1e-9);
        assert!((hit.uv.x - 0.5).abs() < 1e-9 && (hit.uv.y - 0.5).abs() < 1e-9);
    }

    #[test]
    /// A "surface" that is a line segment (rows of equal control points): the
    /// `Evaluate` failures of the overlap check are ignored, as upstream does.
    fn degenerate_line_surface_coincidence_check_does_not_fail() {
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let rows: [&[[f64; 3]]; 2] = [
            &[
                [-44.681590021410166, 67.02238503211525, 18.146048194526948],
                [-44.681590021410166, 67.02238503211525, 18.146048194526948],
                [-44.681590021410166, 67.02238503211525, 18.146048194526948],
                [-44.681590021410166, 67.02238503211525, 18.146048194526948],
            ],
            &[
                [89.36318004282033, 67.02238503211525, 0.0],
                [89.36318004282033, 67.02238503211525, 0.0],
                [89.36318004282033, 67.02238503211525, 0.0],
                [89.36318004282033, 67.02238503211525, 0.0],
            ],
        ];
        let net = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| CPoint::new(c[0], c[1], c[2], NOW))
                    .collect()
            })
            .collect();
        let nl = NlSurface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.2902846541158647, 0.5446927402597225, 1.0, 1.0],
        )
        .unwrap();
        let s = Surface::from(BSplineSurface::from_nurb(nl, false));
        let k = Kernel::default();
        let r = s.base_coincidence_check(&k, &s.clone(), 1e-6, false);
        // (the point solve behind the drop is unported: surface.surface_point_solve_p3)
        assert!(
            r.is_ok() || matches!(&r, Err(e) if e.is_unported()),
            "{r:?}"
        );
    }

    /// Opaque solution handles, as a B-rep's: they cannot reach their geometry.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Opaque {
        Curve,
        Surface,
    }

    impl SolutionObject for Opaque {
        fn kind(&self) -> crate::geom::solution_array::ObjectKind {
            match self {
                Self::Curve => crate::geom::solution_array::ObjectKind::Curve,
                Self::Surface => crate::geom::solution_array::ObjectKind::Surface,
            }
        }
    }

    #[test]
    fn tree_intersection_compares_solutions_of_opaque_handles() {
        // A cubic dipping through the bilinear patch crosses it twice: the tree solve
        // compares the two solutions (IdenticalSolutions), whose parameter domains come
        // from the solve's curve and surface, not from the handles.
        let k = Kernel::default();
        let s = bilinear();
        let pts =
            [(0.5, 1.0), (0.8, -1.0), (1.2, -1.0), (1.5, 1.0)].map(|(x, z)| Vec3::new(x, 1.5, z));
        let c = Curve::from(crate::primitive::api_curves::create_curve(&pts).unwrap());
        let sols = s
            .global_curve_intersect(
                &k,
                [Opaque::Curve, Opaque::Surface],
                &s.natural_uv_domain_if_built(),
                &c,
                &c.natural_interval(),
                1e-6,
            )
            .unwrap();
        assert_eq!(sols.as_slice().len(), 2);
        for sol in sols.as_slice() {
            let t = sol.start.param(0).unwrap();
            let uv = Point2::new(sol.start.param(1).unwrap(), sol.start.param(2).unwrap());
            let on_curve = c.evaluate_point(&k, t).unwrap();
            let on_surface = s.evaluate_point(&k, uv).unwrap();
            assert!(
                on_curve.closer_than(1e-6, on_surface),
                "{on_curve:?} {on_surface:?}"
            );
        }
    }

    /// #37600: the circle of radius R = 12.5 about the origin (a torus's outer equator, its
    /// seam at (12.5, 0, 0)) and the upright cylinder of radius r = 4 about x = d = 8.5 + e, whose
    /// wall is e past the circle at that seam. They cross at two points, one on each side of it,
    /// wherever the cylinder's own seam is; the circle's leaf on one side gave the seam point
    /// itself (its gap, e, is under the tolerance), which is refused, and no crossing.
    ///
    /// By hand: both circles pass (x, y) where x^2 + y^2 = R^2 and (x - d)^2 + y^2 = r^2, so
    /// R - x = (r^2 - (R - d)^2) / 2d, with R - d = 4 - e: R - x = e (8 - e) / 2d, and
    /// y^2 = (R - x) (2R - (R - x)). For e = 1e-7: R - x = 4.70588e-8 and y = +-1.084652e-3.
    /// The gap grows by |y| (1/r - 1/R) = 1.8e-4 per unit along the circle there, so a gap at
    /// rounding (1.4e-10) puts y within 1e-6.
    #[test]
    fn a_closed_curve_a_hair_inside_a_cylinder_at_its_seam_crosses_it_twice() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        use crate::surface::cone::Cone;

        let k = Kernel::default();
        let circle = Curve::from(
            Ellipse::new_circle(
                &k,
                Vec3::ZERO,
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent1d::from_min_max(0.0, 360.0),
                12.5,
                &EllipseOptions::default(),
            )
            .unwrap(),
        );
        for past in [1e-7_f64, 1e-6, 4e-6] {
            let d = 8.5 + past;
            let short = past * (8.0 - past) / (2.0 * d);
            let y = (short * (25.0 - short)).sqrt();
            // the contact inside a cylinder patch, on either half of it, and on a patch's edge
            for turn in [0.6131, -0.6131, std::f64::consts::PI] {
                let (sin, cos) = det::sin_cos(turn);
                let cylinder = Surface::from(Cone::new_cylinder_bounded(
                    Vec3::new(d, 0.0, -1.0),
                    Vec3::new(cos, sin, 0.0),
                    Vec3::new(-sin, cos, 0.0),
                    4.0,
                    0.0,
                    360.0,
                    11.0,
                    false,
                    false,
                    false,
                ));
                // the modes the surface intersector solves its boundary curves in
                let sols = cylinder
                    .global_curve_intersect_from(
                        &k,
                        [Some(Opaque::Curve), Some(Opaque::Surface)],
                        None,
                        None,
                        Some(SolveModes {
                            point_test_enabled: false,
                            process_boundary_curves: true,
                        }),
                        &cylinder.natural_uv_domain_with_nurb(&k).unwrap(),
                        &circle,
                        &circle.natural_interval(),
                        5e-6,
                    )
                    .unwrap();
                let at: Vec<Vec3> = sols
                    .as_slice()
                    .iter()
                    .map(|s| {
                        assert_eq!(s.solution_type, SolutionType::SingleValue);
                        circle
                            .evaluate_point(&k, s.start.param(0).unwrap())
                            .unwrap()
                    })
                    .collect();
                // in the order of the circle's parameter, which starts at the seam
                assert_eq!(at.len(), 2, "{past} {turn}: {at:?}");
                for (p, want) in at.iter().zip([y, -y]) {
                    assert!(
                        (p.y - want).abs() < 1e-6 && p.x > 12.0,
                        "{past} {turn}: {p:?}, by hand y = {want}"
                    );
                }
            }
        }
    }

    /// A list long enough for chunks comes out of a solve whole and in order: the zigzag
    /// through (i, 1.5, 1) for even i and (i, 1.5, -1) for odd i, its parameter x, crosses the
    /// patch z = 0 over 201 x 3 halfway along each of its 201 spans, at u = x / 201 and v = 0.5.
    #[test]
    fn a_long_zigzag_crosses_a_patch_once_on_each_span() {
        use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
        let k = Kernel::default();
        let spans = 201_u32;
        let length = f64::from(spans);
        let s = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(length, 0.0, 0.0),
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(length, 3.0, 0.0),
            )
            .unwrap(),
        );
        let points: Vec<Vec3> = (0..=spans)
            .map(|i| Vec3::new(f64::from(i), 1.5, if i % 2 == 0 { 1.0 } else { -1.0 }))
            .collect();
        let knots: Vec<f64> = (0..=spans).map(f64::from).collect();
        let mut multiplicities = vec![1; knots.len()];
        multiplicities[0] = 2;
        multiplicities[spans as usize] = 2;
        let c = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &points,
                form: BSplineCurveForm::PolylineForm,
                knot_multiplicities: &multiplicities,
                knots: &knots,
                knot_type: KnotType::UniformKnots,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );
        let sols = s
            .global_curve_intersect(
                &k,
                [Opaque::Curve, Opaque::Surface],
                &s.natural_uv_domain_if_built(),
                &c,
                &c.natural_interval(),
                1e-6,
            )
            .unwrap();
        assert_eq!(sols.as_slice().len(), spans as usize);
        for (i, sol) in (0..spans).zip(sols.as_slice()) {
            let x = f64::from(i) + 0.5;
            assert!((sol.start.parameters[0] - x).abs() < 1e-6, "{i}: {sol:?}");
            assert!((sol.start.parameters[1] - x / length).abs() < 1e-6, "{i}");
            assert!((sol.start.parameters[2] - 0.5).abs() < 1e-6, "{i}");
        }
    }

    /// Two non-coincident bilinear patches with overlapping bounding boxes so
    /// `base_coincidence_check(..., false)` reaches `boundary_curves` and populates
    /// both surfaces' boundary memos (exact coincident B-spline pairs return earlier
    /// without building boundary curves).
    fn overlapping_pair() -> (Surface, Surface) {
        let a = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(2.0, 3.0, 0.0),
            )
            .unwrap(),
        );
        let b = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(1.0, 0.0, -0.5),
                Vec3::new(3.0, 0.0, 0.5),
                Vec3::new(1.0, 3.0, -0.5),
                Vec3::new(3.0, 3.0, 0.5),
            )
            .unwrap(),
        );
        (a, b)
    }

    #[test]
    fn boundary_memo_hit_is_the_fresh_build() {
        let on = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let (a, b) = overlapping_pair();
        let want = format!(
            "{:?}",
            a.base_coincidence_check(&off, &b, 1e-6, false).unwrap()
        );
        assert!(a.boundary_memo().0.get().is_none());
        let (mut a, b) = overlapping_pair();
        let first = format!(
            "{:?}",
            a.base_coincidence_check(&on, &b, 1e-6, false).unwrap()
        );
        assert!(a.boundary_memo().0.get().is_some());
        assert!(b.boundary_memo().0.get().is_some());
        let second = format!(
            "{:?}",
            a.base_coincidence_check(&on, &b, 1e-6, false).unwrap()
        );
        assert_eq!(first, want);
        assert_eq!(second, want);
        // a copy starts empty, an edit empties the memo
        assert!(a.clone().boundary_memo().0.get().is_none());
        let _ = a.kind_mut();
        assert!(a.boundary_memo().0.get().is_none());
        // other tolerances miss and build again, with the same result
        let mut loose = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        loose.tolerances.zone_tol_3d *= 10.0;
        let (a2, b2) = overlapping_pair();
        let _ = a2.base_coincidence_check(&on, &b2, 1e-6, false).unwrap();
        let fresh = format!(
            "{:?}",
            overlapping_pair()
                .0
                .base_coincidence_check(&loose, &b2, 1e-6, false)
                .unwrap()
        );
        let missed = format!(
            "{:?}",
            a2.base_coincidence_check(&loose, &b2, 1e-6, false).unwrap()
        );
        assert_eq!(missed, fresh);
    }
}
