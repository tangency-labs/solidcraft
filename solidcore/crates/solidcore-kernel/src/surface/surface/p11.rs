//! `SmSurface`, part 11: the local surface/surface intersection from a pair of guess
//! points, and the leaf solves of the curve/surface and surface/surface global
//! solvers.
//!
//! Upstream: `source/SMLib/src/SmSurface.cpp`, `source/SMLib/inc/SmSurface.h`.
//!
//! | Rust                                              | Upstream                                         |
//! |---------------------------------------------------|--------------------------------------------------|
//! | [`Surface::local_surface_intersect`], [`SurfaceIntersection`], [`LocalSurfaceIntersectOptions`] | `SmSurface::LocalSurfaceIntersect` (declared virtual; no class overrides it) |
//! | [`CsGlobalSolver::local_solve_branch`] (and its `GlobalSolve` impl) | `SmCSGlobalSolver::LocalSolve`   |
//! | [`SsGlobalSolver::local_solve_branch`]            | `SmSSGlobalSolver::LocalSolve`                   |
//! | [`Surface::intersect_surface_boundaries`], [`BoundaryIntersections`] | `SmSurface::IntersectSurfaceBoundaries` (not virtual) |
//! | [`Surface::lift_curve`], [`LiftedCurve`]          | `SmSurface::LiftCurve` (not virtual)             |
//!
//! Out-params of the last two: `IntersectSurfaceBoundaries` returns the 3D curves and
//! deviations (its UV curves are always `NULL` and its types `SM_TC_TANGENT`; the
//! context only chooses where upstream allocates and is the kernel here); `LiftCurve`
//! returns the curve and its deviation. `IntersectSurfaceBoundaries` sorts the split
//! parameters with `f64::total_cmp` (upstream's shell sort with `<`; equal for finite
//! values).
//!
//! Deviations:
//! - **Patch data.** The leaf solves read the nodes' `SmBezierPatch` through the
//!   solvers' borrowed surface caches (`CsGlobalSolver::surface_cache`,
//!   `SsGlobalSolver::caches`; upstream casts `m_pData`), as `SmLSIGlobalSolver`'s
//!   (unit `surface.surface_p10`). The surface evaluated and the original surface
//!   (`sm_GetSurfaceToEvaluate`, `sm_GetOriginalSurface`) are the cache's surface; the
//!   patch surface (`mBA_pSurface`) is the node's surface held by the cache. Polar
//!   boxes are computed without being stored
//!   ([`SurfaceCache::polar_box_unstored`]; the values are the same). The curve span's
//!   ends (`GetEnds`) are the ones stored when the curve tree was built.
//! - **Out-param.** `LocalSolve`'s `rbNeedsMoreSubdivision` is the return value
//!   (always false, as upstream).
//! - **Out-params** become return values: `LocalSurfaceIntersect` returns `None` for
//!   `rbFoundAnswer == FALSE` and otherwise the solution it writes (`m_vStart[0..4]`
//!   and its value, the distance between the two surface points) as a
//!   [`SurfaceIntersection`]; the solution's objects (this surface and the other one,
//!   upstream pointers) are the caller's to attach.
//! - **Recursion.** `LocalSurfaceIntersect` calls itself once, with the iteration
//!   solution as guess, when that solution reached a domain boundary and no boundary
//!   was tried (the second call then starts on that boundary). The port carries a
//!   depth and returns `SM_ERR` past [`MAX_RECURSION`] calls (upstream reaches depth 1).
//! - **Statuses.** Every status upstream checks (`SER`) is propagated. Upstream
//!   ignores the statuses of the two `Unitize` calls of the plane normal, of
//!   `SmExtent2d::Intersect` in the leaf solves and of the boundary curve evaluations
//!   and trims; as the fork (WR-663, tangency-labs/smlib 21dcf69) the evaluations and
//!   trims pass them on, and a patch or span outside the solve domain or interval of
//!   interest has no answers. A given plane normal of no length, which upstream's
//!   `Unitize` turns into (0, 0, 1), is treated as no normal: the plane is taken across
//!   the surfaces' normals (steepest descent), so the plane normal's `Unitize` cannot
//!   fail; the answer is still kept only within `distance_tolerance`.
//!   `AddSortedSolution` returns `void` upstream; its Rust errors (bad solution data)
//!   are propagated as in the sibling leaf solves. [`SolidError::Unported`] always
//!   propagates.
//! - **Signed directed solves** without a vector (`m_cpOptVectors == NULL`, which
//!   upstream dereferences) are `InvalidInput`.
//! - **Wired callees** (unit `surface.surface_p8`): the file-static
//!   `sm_IntersectSrfBndryCrv` (`do_boundary_testing`) and `sm_ExtractIsoCurve`
//!   (`LiftCurve`) call [`super::p8`]; a UV curve that is not of a B-spline kind is not an
//!   iso curve (upstream's signature takes an `SmBSplineCurve`).
//! - **Upstream issues.** `IntersectSurfaceBoundaries` dereferences a `NULL` curve
//!   array (UB-121; the port always returns the curves); `LocalSurfaceIntersect`'s
//!   out-of-bounds boundary retries bind `!bFoundSolution` to the minimum test only
//!   (WR-99; the port guards the maximum tests too, so a failed retry at a maximum
//!   boundary never overwrites a boundary solution already found).
//! - **Surface cache history.** `LiftCurve` reads the surface cache's continuity arrays
//!   (its C0 knot splits, and `GetDomainWithContinuity`'s C1 domain around each
//!   segment's start point) without building the cache's tree. Upstream's arrays are
//!   empty while no earlier call has built it: the surface is then not split at its C0
//!   knots, and a point off the natural domain gets the whole domain instead of one the
//!   end-knot discontinuities shrink to nothing, so the lift depends on what ran
//!   before. Both reads take the surface's own arrays ([`Surface::continuities`]) and
//!   no cache: the lift is the same under every history, and makes no cache tree or UV
//!   trim curves of a face during a Boolean operation.
//! - Debug-only work (`SM_ASSERT`, `SM_DEBUG_CODE` drawing) is not ported.

use crate::curve::composite_curve::CompositeCurve;
use crate::curve::crv_on_surf::{CrvOnSurf, CONTINUITY_ANGLE};
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::surface::{SolverPart, SurfaceFailure};
use crate::error::{ignored, Result, SolidError};
use crate::geom::extent1d::{Extent1d, ExtentNd};
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::{
    Branch, GlobalSolve, GlobalSolver, PreferredSolution, SolutionPairType, SolverOperation,
};
use crate::geom::local_solve_nd::{BoundaryHandler, LocalSolveNd, TerminationReason};
use crate::geom::pseudo_box::{Projection, PseudoBox};
use crate::geom::solution_array::{
    ObjectKind, Solution, SolutionArray, SolutionObject, SolutionType, SortKey,
};
use crate::geom::tol::are_same;
use crate::geom::tree::{NodeData, NodeId, Tree};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{max2, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::knots::Side;
use crate::surface::plane::Plane;
use crate::surface::surface_cache::p1::{BezierPatch, SurfaceCache};

use super::p1::{
    is_node_valid, surface_to_evaluate, CsGlobalSolver, SsiNormalizeEnfo, SspIntersectEnfo,
};
use super::p2::{cs_are_perpen_disjoint_in, intersect_and_split, original_surface, set_up_breaks};
use super::p5::{cs_identical_solutions_in, DropPointOptions};
use super::p6::{boundary_iso_curve, sc_local_solve, ScLocalSolveNodes};
use super::p7::{pass_ss_convergence_test, SsGlobalSolver};
use super::{Surface, SurfaceKind};

const OP_LSI: &str = "surface::surface::p11::Surface::local_surface_intersect";
const OP_CS: &str = "surface::surface::p11::CsGlobalSolver::local_solve_branch";
const OP_SS: &str = "surface::surface::p11::SsGlobalSolver::local_solve_branch";
const OP_LIFT: &str = "surface::surface::p11::Surface::lift_curve";
const OP_ISB: &str = "surface::surface::p11::Surface::intersect_surface_boundaries";

/// The deepest `LocalSurfaceIntersect` self call accepted (upstream reaches 1).
pub const MAX_RECURSION: usize = 16;

/// Three degrees, in radians (`3.0 * SM_PI / 180.0`).
fn three_degrees() -> f64 {
    3.0 * PI / 180.0
}

// ---- calls into units that are not ported yet ------------------------------------------------

/// What `sm_IntersectSrfBndryCrv` finds: the surface point and the iso curve
/// parameter (the deviation and tangency flag are not read by this unit).
#[derive(Debug, Clone, Copy)]
struct BoundaryHit {
    uv: Point2,
    t: f64,
}

/// `sm_IntersectSrfBndryCrv(surface, domain, curve_surface, .., param, iso, tol,
/// guess_uv, guess_t, ..)`: the intersection of `surface` with the iso parameter curve
/// of `curve_surface`; `None` when not found. Upstream's `curve_surface` domain and
/// plane normal arguments are unused there and dropped; the guess is a copy.
#[allow(clippy::too_many_arguments)]
fn intersect_srf_bndry_crv(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    curve_surface: &Surface,
    param: SurfParamType,
    iso_parameter: f64,
    tol_3d: f64,
    guess_uv: Point2,
    guess_t: f64,
) -> Result<Option<BoundaryHit>> {
    // (sm_IntersectSrfBndryCrv, surface.surface_p8; the deviation and the tangency flag
    // are not read here)
    let hit = super::p8::intersect_srf_bndry_crv(
        k,
        surface,
        uv_domain,
        curve_surface,
        param,
        iso_parameter,
        tol_3d,
        guess_uv,
        guess_t,
    )?;
    Ok(hit.found.then_some(BoundaryHit {
        uv: hit.uv,
        t: hit.t,
    }))
}

/// `SmSurface::LocalSurfaceSolve(domain, other, other_domain, op, tol, NULL, vectors,
/// uv, other_uv, found, solution)` (unit `surface.surface_p3`; not overridden, and
/// its distance tolerance is unused): `[u, v, other u, other v]` and the solution
/// value; `None` when not found. `opt_vectors` empty is upstream's `NULL`.
#[allow(clippy::too_many_arguments)]
fn local_surface_solve(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    other: &Surface,
    other_uv_domain: &Extent2d,
    op: SolverOperation,
    opt_vectors: &[Vec3],
    uv: Point2,
    other_uv: Point2,
) -> Result<Option<([f64; 4], f64)>> {
    let found = surface.local_surface_solve(
        k,
        uv_domain,
        other,
        other_uv_domain,
        op,
        opt_vectors,
        uv,
        other_uv,
    )?;
    Ok(found.map(|s| ([s.uv.x, s.uv.y, s.other_uv.x, s.other_uv.y], s.distance)))
}

// ---- LocalSurfaceIntersect -------------------------------------------------------------------

/// A surface/surface intersection point found by [`Surface::local_surface_intersect`]
/// (upstream's `rSolution`: four variables, single valued).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceIntersection {
    /// `m_vStart[0..2]`: the point on this surface.
    pub uv: Point2,
    /// `m_vStart[2..4]`: the point on the other surface.
    pub other_uv: Point2,
    /// `m_vStart.m_dSolutionValue`: the distance between the two surface points.
    pub deviation: f64,
}

/// The optional arguments of [`Surface::local_surface_intersect`].
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalSurfaceIntersectOptions {
    /// `cpOptPlaneNormal`: the solution lies on the plane through the guess points
    /// with this normal (else the cross product of the surface normals, recomputed
    /// while iterating: steepest descent).
    pub plane_normal: Option<Vec3>,
    /// `cpOptPreviousUV`: the previous point on this surface when stepping, so a
    /// boundary solution right next to it is not preferred.
    pub previous_uv: Option<Point2>,
    /// `bDoBoundaryTesting`: look for intersections with the surfaces' boundaries.
    pub do_boundary_testing: bool,
}

/// `sSolutionVector[..]` as `Point2`s.
fn split(sv: &[f64; 4]) -> (Point2, Point2) {
    (Point2::new(sv[0], sv[1]), Point2::new(sv[2], sv[3]))
}

/// The four parameters of a local solve's solution vector.
fn four(x: &[f64]) -> Result<[f64; 4]> {
    match x {
        [a, b, c, d, ..] => Ok([*a, *b, *c, *d]),
        _ => Err(SolidError::surface(
            OP_LSI,
            SurfaceFailure::Defect {
                why: "the local solve returned fewer than four values, though its solution \
                      has the length of the four-value guess it starts from",
            },
        )),
    }
}

/// The intervals of the two UV domains (`SmExtentNd(4)`).
fn intervals(uv_domain: &Extent2d, other_uv_domain: &Extent2d) -> ExtentNd {
    let mut ivls = ExtentNd::new(4);
    let values = [
        Extent1d::from_min_max(uv_domain.min().x, uv_domain.max().x),
        Extent1d::from_min_max(uv_domain.min().y, uv_domain.max().y),
        Extent1d::from_min_max(other_uv_domain.min().x, other_uv_domain.max().x),
        Extent1d::from_min_max(other_uv_domain.min().y, other_uv_domain.max().y),
    ];
    for (i, ivl) in values.into_iter().enumerate() {
        if let Some(slot) = ivls.get_mut(i) {
            *slot = ivl;
        }
    }
    ivls
}

impl Surface {
    /// The surface/surface intersection point near the guesses `uv_guess` (on this
    /// surface over `uv_domain`) and `other_uv_guess` (on `other` over
    /// `other_uv_domain`) (`LocalSurfaceIntersect`): a Newton solve of the two
    /// surfaces and a plane (through the guess points, normal to the given normal or to
    /// the cross product of the surface normals), with boundary iso curve solves when
    /// testing boundaries, tangent-touching refinements when the normals are nearly
    /// parallel, and a normalized surface/surface/plane solve when the solution leaves
    /// a gap. `None` when no point within `distance_tolerance` was found (also when the
    /// guess normals are parallel and no plane normal is given).
    ///
    /// Dispatch: `EvaluatePoint`/`EvaluateNormal` are the virtuals of each surface's
    /// own kind ([`Surface::evaluate_point`], [`Surface::evaluate_normal`]). The
    /// out-of-bounds boundary retries guard both minimum and maximum boundary tests of
    /// the subsequent parameter branches with `!bFoundSolution`, as the first does
    /// (WR-99).
    ///
    /// # Errors
    ///
    /// Those of the evaluations, the angle between zero normals and the solves (all
    /// checked upstream); `SM_ERR` past [`MAX_RECURSION`] self calls.
    pub fn local_surface_intersect(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Surface,
        other_uv_domain: &Extent2d,
        distance_tolerance: f64,
        uv_guess: Point2,
        other_uv_guess: Point2,
        opts: &LocalSurfaceIntersectOptions,
    ) -> Result<Option<SurfaceIntersection>> {
        self.local_surface_intersect_at(
            k,
            uv_domain,
            other,
            other_uv_domain,
            distance_tolerance,
            uv_guess,
            other_uv_guess,
            opts,
            0,
        )
    }

    #[allow(clippy::too_many_lines)]
    fn local_surface_intersect_at(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Surface,
        other_uv_domain: &Extent2d,
        distance_tolerance: f64,
        uv_guess: Point2,
        other_uv_guess: Point2,
        opts: &LocalSurfaceIntersectOptions,
        depth: usize,
    ) -> Result<Option<SurfaceIntersection>> {
        if depth > MAX_RECURSION {
            return Err(SolidError::surface(
                OP_LSI,
                SurfaceFailure::RecursionPastBound {
                    bound: MAX_RECURSION,
                },
            ));
        }
        let do_boundary = opts.do_boundary_testing;
        let three_deg = three_degrees();

        // locals for NewtonRaphson Solutions
        let mut found_solution = false;

        // locals for boundary solutions
        let mut tried_boundary = false;
        let mut this_on_boundary = false;
        let mut other_on_boundary = false;
        let mut found_boundary = false;
        let mut uv_boundary = Point2::UNDEF;
        let mut uv_other_boundary = Point2::UNDEF;

        // 1st - When testing boundaries: when guess point is on a natural boundary look
        //       for 1st boundaryCurve/Surface intersection
        if do_boundary {
            // when guessPoint is on Surface1 U Boundary
            if are_same(uv_guess.x, uv_domain.min().x) || are_same(uv_guess.x, uv_domain.max().x) {
                tried_boundary = true;
                this_on_boundary = true;

                // intersect OtherSurface with const u Surface boundary isoParameterCurve
                // (SER: checked; sm_IntersectSrfBndryCrv over the other surface's kind)
                let hit = intersect_srf_bndry_crv(
                    k,
                    other,
                    other_uv_domain,
                    self,
                    SurfParamType::U,
                    uv_guess.x,
                    distance_tolerance,
                    other_uv_guess,
                    uv_guess.y,
                )?;
                found_solution = hit.is_some();

                // save found solutions
                if let Some(h) = hit {
                    found_boundary = true;
                    uv_other_boundary = h.uv;
                    uv_boundary = Point2::new(uv_guess.x, h.t);
                }
            }

            // when guessPoint is on Surface1 V Boundary
            if !found_solution
                && (are_same(uv_guess.y, uv_domain.min().y)
                    || are_same(uv_guess.y, uv_domain.max().y))
            {
                tried_boundary = true;
                this_on_boundary = true;

                // intersect OtherSurface with const v Surface boundary isoParameterCurve
                // (SER: checked)
                let hit = intersect_srf_bndry_crv(
                    k,
                    other,
                    other_uv_domain,
                    self,
                    SurfParamType::V,
                    uv_guess.y,
                    distance_tolerance,
                    other_uv_guess,
                    uv_guess.x,
                )?;
                found_solution = hit.is_some();
                if let Some(h) = hit {
                    found_boundary = true;
                    uv_other_boundary = h.uv;
                    uv_boundary = Point2::new(h.t, uv_guess.y);
                }
            }

            // when guessPoint is on Surface2 U Boundary
            if !found_solution
                && (are_same(other_uv_guess.x, other_uv_domain.min().x)
                    || are_same(other_uv_guess.x, other_uv_domain.max().x))
            {
                other_on_boundary = true;
                tried_boundary = true;

                // intersect Surface with const u OtherSurface boundary isoParameterCurve
                // (SER: checked)
                let hit = intersect_srf_bndry_crv(
                    k,
                    self,
                    uv_domain,
                    other,
                    SurfParamType::U,
                    other_uv_guess.x,
                    distance_tolerance,
                    uv_guess,
                    other_uv_guess.y,
                )?;
                found_solution = hit.is_some();
                if let Some(h) = hit {
                    found_boundary = true;
                    uv_boundary = h.uv;
                    uv_other_boundary = Point2::new(other_uv_guess.x, h.t);
                }
            }

            // when guessPoint is on Surface2 V Boundary
            if !found_solution
                && (are_same(other_uv_guess.y, other_uv_domain.min().y)
                    || are_same(other_uv_guess.y, other_uv_domain.max().y))
            {
                other_on_boundary = true;
                tried_boundary = true;

                // intersect Surface with const v OtherSurface boundary isoParameterCurve
                // (SER: checked)
                let hit = intersect_srf_bndry_crv(
                    k,
                    self,
                    uv_domain,
                    other,
                    SurfParamType::V,
                    other_uv_guess.y,
                    distance_tolerance,
                    uv_guess,
                    other_uv_guess.x,
                )?;
                // (its found flag is overwritten by the solve below before any read)
                if let Some(h) = hit {
                    found_boundary = true;
                    uv_boundary = h.uv;
                    uv_other_boundary = Point2::new(h.t, other_uv_guess.y);
                }
            }
        }

        // 2nd - iterate to Surf/Surf intersection Point from GuessPoint
        let ivls = intervals(uv_domain, other_uv_domain);
        // Do not do periodicity for this function.
        let periodicities = [false; 4];
        let guess = [uv_guess.x, uv_guess.y, other_uv_guess.x, other_uv_guess.y];

        // get Surface GuessPoints (SER: checked; each surface's own EvaluatePoint)
        let pnt1 = self.evaluate_point(k, uv_guess)?;
        let pnt2 = other.evaluate_point(k, other_uv_guess)?;

        // Select through point for plane containing answer
        let plane_orig: Point3 = if this_on_boundary {
            pnt1
        } else if other_on_boundary {
            pnt2
        } else {
            (pnt1 + pnt2) / 2.0
        };

        // Select normal for plane containing answer
        let steepest_descent;
        // A given normal of no length names no plane: upstream's `Unitize` turns it into
        // (0, 0, 1), an arbitrary plane that need not cross the intersection. The port
        // takes the plane across both surfaces' normals instead, as when no normal is
        // given (tangency-labs/smlib 21dcf69 passes the failed `Unitize` on).
        let given_normal = opts.plane_normal.filter(|n| n.unitize().is_ok());
        let mut plane_norm = if let Some(n) = given_normal {
            // In some cases like tracing tangency curves we need to get a normal from
            // outside because of the problems with the surface normals being the same.
            steepest_descent = false;
            n
        } else {
            // (SER: checked; EvaluateNormal(uv, TRUE, TRUE) of each surface's kind)
            let norm1 = self.evaluate_normal(k, uv_guess, Side::Left, Side::Left)?;
            let norm2 = other.evaluate_normal(k, other_uv_guess, Side::Left, Side::Left)?;
            steepest_descent = true;
            let n = norm1.cross(norm2);

            // check for bad starting points
            if n.length_squared() < EFF_ZERO_SQ {
                // Bad starting point - just quit and try a different one
                return Ok(None);
            }
            n
        };

        // build plane containing answers (SE: Unitize status ignored upstream; the normal
        // has length here: a given zero normal was replaced above)
        plane_norm = plane_norm.unitize()?;
        let plane_surface = Plane::from_normal(plane_orig, plane_norm);

        // instance SmSSPIntersectENFO surf/surf/plane NewtonRaphson Solver
        let ssi_node_tol = distance_tolerance / 100.0;
        let mut eval_fun = SspIntersectEnfo::new(
            k,
            self,
            other,
            steepest_descent,
            Some(&plane_surface),
            ssi_node_tol * ssi_node_tol,
        );
        let (ls_found, ls_x, termination) = {
            let mut ls = LocalSolveNd::new(&mut eval_fun, Some(&ivls), Some(&periodicities));
            ls.set_desired_accuracy(EFF_ZERO_SQ);
            ls.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 3);
            ls.set_maximum_iterations(20);

            // Solve at 4 times tolerance for now and cull solutions to tolerance later
            // (SER: checked)
            let r = ls.solve_it(&guess, distance_tolerance * 4.0)?;
            (r.found, r.x, ls.termination_reason())
        };
        found_solution = ls_found;
        let mut sv = four(&ls_x)?;

        // set solution points
        let (mut uv, mut uv_other) = split(&sv);

        // When Solution iterated to a boundary from guessPoints not on the boundary and
        // we are doing BoundaryTesting
        if do_boundary
            && found_solution
            && !tried_boundary
            && (uv_domain.is_point_on_boundary(uv, EFF_ZERO).0
                || other_uv_domain.is_point_on_boundary(uv_other, EFF_ZERO).0)
        {
            // do intersection over with guessPoint = iteration Solution so that
            // BoundarySolutions can be found and selected.
            return self.local_surface_intersect_at(
                k,
                uv_domain,
                other,
                other_uv_domain,
                distance_tolerance,
                uv,
                uv_other,
                opts,
                depth + 1,
            );
        }

        // 3rd - Select Good Boundary Solutions over Iteration Solutions when we have them
        if found_boundary {
            let mut use_boundary = true;

            // skip boundary solutions that are very close to the last solution in favor
            // of iterationSolutions that aren't.
            if let (true, Some(prev)) = (found_solution, opts.previous_uv) {
                let uv_pt = Point2::new(sv[0], sv[1]);
                let dist_interior = prev.distance(uv_pt);
                let dist_boundary = prev.distance(uv_boundary);
                if dist_interior > 100.0 * dist_boundary {
                    use_boundary = false;
                }
            }

            // save the boundarySolution
            if use_boundary {
                found_solution = true;
                sv = [
                    uv_boundary.x,
                    uv_boundary.y,
                    uv_other_boundary.x,
                    uv_other_boundary.y,
                ];
                (uv, uv_other) = split(&sv);
            }
        }

        // 4th - When no Iteration solution was found because boundaries were hit - look
        //       for a surf/BoundaryCurve solution at the iteration stopping point
        if !found_solution && termination == TerminationReason::OutOfBounds && do_boundary {
            // when solution search stopped on Surface1 U Boundary
            if are_same(sv[0], uv_domain.min().x) || are_same(sv[0], uv_domain.max().x) {
                // (SER: checked)
                let hit = intersect_srf_bndry_crv(
                    k,
                    other,
                    other_uv_domain,
                    self,
                    SurfParamType::U,
                    sv[0],
                    distance_tolerance,
                    Point2::new(sv[2], sv[3]),
                    sv[1],
                )?;
                found_solution = hit.is_some();
                if let Some(h) = hit {
                    sv = [sv[0], h.t, h.uv.x, h.uv.y];
                    (uv, uv_other) = split(&sv);
                }
            }

            // when solution search stopped on Surface1 V Boundary (WR-99: upstream's
            // precedence is `(!found && min) || max`; the port guards `max` too)
            if !found_solution
                && (are_same(sv[1], uv_domain.min().y) || are_same(sv[1], uv_domain.max().y))
            {
                // (SER: checked)
                let hit = intersect_srf_bndry_crv(
                    k,
                    other,
                    other_uv_domain,
                    self,
                    SurfParamType::V,
                    sv[1],
                    distance_tolerance,
                    Point2::new(sv[2], sv[3]),
                    sv[0],
                )?;
                found_solution = hit.is_some();
                if let Some(h) = hit {
                    sv = [h.t, sv[1], h.uv.x, h.uv.y];
                    (uv, uv_other) = split(&sv);
                }
            }

            // when solution search stopped on Surface2 U Boundary (WR-99)
            if !found_solution
                && (are_same(sv[2], other_uv_domain.min().x)
                    || are_same(sv[2], other_uv_domain.max().x))
            {
                // (SER: checked)
                let hit = intersect_srf_bndry_crv(
                    k,
                    self,
                    uv_domain,
                    other,
                    SurfParamType::U,
                    sv[2],
                    distance_tolerance,
                    Point2::new(sv[0], sv[1]),
                    sv[3],
                )?;
                found_solution = hit.is_some();
                if let Some(h) = hit {
                    sv = [h.uv.x, h.uv.y, sv[2], h.t];
                    (uv, uv_other) = split(&sv);
                }
            }

            // when solution search stopped on Surface2 V Boundary (WR-99)
            if !found_solution
                && (are_same(sv[3], other_uv_domain.min().y)
                    || are_same(sv[3], other_uv_domain.max().y))
            {
                // (SER: checked)
                let hit = intersect_srf_bndry_crv(
                    k,
                    self,
                    uv_domain,
                    other,
                    SurfParamType::V,
                    sv[3],
                    distance_tolerance,
                    Point2::new(sv[0], sv[1]),
                    sv[2],
                )?;
                found_solution = hit.is_some();
                if let Some(h) = hit {
                    sv = [h.uv.x, h.uv.y, h.t, sv[3]];
                    (uv, uv_other) = split(&sv);
                }
            }
        }

        // 5th - when a solution was found and bSteepestDescent is TRUE and the surface
        //       normals are parallel to one another - look for a solution where the
        //       surfaces are a minDist from one another. A TangentTouching case
        if found_solution && steepest_descent {
            // get angle between surface normals at the solution (SER: checked)
            let norm1 = self.evaluate_normal(k, uv, Side::Left, Side::Left)?;
            let norm2 = other.evaluate_normal(k, uv_other, Side::Left, Side::Left)?;
            let angle = norm1.angle_between(norm2)?;

            // If the angle is within 3 degrees of being parallel then try refining
            // solution with a normalized convergence.
            if angle < three_deg || angle > PI - three_deg {
                // find point of closest approach between the two surfaces in current
                // solution neighborhood (SER: checked)
                let sol_norm = local_surface_solve(
                    k,
                    self,
                    uv_domain,
                    other,
                    other_uv_domain,
                    SolverOperation::Minimize,
                    &[],
                    uv,
                    uv_other,
                )?;
                // (SER: checked)
                let p1 = self.evaluate_point(k, uv)?;
                let p2 = other.evaluate_point(k, uv_other)?;
                let distance_between_points = p1.distance(p2);

                // use new solution when deviation is better
                if let Some((x, value)) = sol_norm {
                    if value < distance_between_points {
                        sv = x;
                        (uv, uv_other) = split(&sv);
                    }
                }
            }
        }

        // 6th - when a Non-Zero Deviation solution has been found
        if found_solution {
            // (SER: checked)
            let p1 = self.evaluate_point(k, uv)?;
            let p2 = other.evaluate_point(k, uv_other)?;
            let mut dist = p1.distance(p2);

            // If we don't converge to an exact answer then try converging to
            // surf/surf/plane intersection with a variation on the set of equations
            if dist > EFF_ZERO {
                // (SER: checked)
                let norm1 = self.evaluate_normal(k, uv, Side::Left, Side::Left)?;
                let norm2 = other.evaluate_normal(k, uv_other, Side::Left, Side::Left)?;
                let angle = norm1.angle_between(norm2)?;

                // If the angle is within 3 degrees of being perpendicular than we should
                // try to do a normalized convergence for minimization.
                if angle < three_deg || angle > PI - three_deg {
                    // Recompute plane normal if needed
                    if given_normal.is_none() {
                        let new_plane_norm = norm1.cross(norm2);
                        if new_plane_norm.length_squared() > EFF_ZERO_SQ {
                            plane_norm = new_plane_norm;
                        }
                    }
                    // (SE: Unitize status ignored upstream; the normal is the unit one from
                    // above or a cross product longer than SM_EFF_ZERO)
                    plane_norm = plane_norm.unitize()?;
                    let plane_d = -p1.dot(plane_norm);

                    let ivls2 = intervals(uv_domain, other_uv_domain);
                    let periodicities2 = [false; 4];
                    let guess2 = [uv.x, uv.y, uv_other.x, uv_other.y];

                    // set up surf/surf/plane intersection NewtonRaphson solver using
                    // different eqns
                    let mut eval_fun2 = SsiNormalizeEnfo::new(
                        k,
                        self,
                        other,
                        EFF_ZERO * EFF_ZERO,
                        plane_norm,
                        plane_d,
                    );
                    let r2 = {
                        let mut ls2 =
                            LocalSolveNd::new(&mut eval_fun2, Some(&ivls2), Some(&periodicities2));
                        ls2.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 8);

                        // solve it (SER: checked)
                        ls2.solve_it(&guess2, EFF_ZERO_SQRT)?
                    };

                    // when an answer was found
                    if r2.found {
                        let sv2 = four(&r2.x)?;
                        let (uv2, uv_other2) = split(&sv2);
                        // (SER: checked)
                        let pt1 = self.evaluate_point(k, uv2)?;
                        let pt2 = other.evaluate_point(k, uv_other2)?;
                        let dist2 = pt1.distance(pt2);

                        // save solution when deviation is better than previous solution
                        // deviation
                        if dist2 < dist {
                            dist = dist2;
                            sv = sv2;
                            (uv, uv_other) = split(&sv);
                        }
                    }

                    // when distance is not exactly zero
                    if dist != 0.0 {
                        // find point of closest approach between the two surfaces in
                        // current solution neighborhood (SER: checked; the found flag
                        // overwrites bFoundSolution upstream)
                        let sol = local_surface_solve(
                            k,
                            self,
                            uv_domain,
                            other,
                            other_uv_domain,
                            SolverOperation::Normalize,
                            &[],
                            uv,
                            uv_other,
                        )?;
                        if let Some((x, _)) = sol {
                            // get the Surf1Point/Surf2Point gap size (SER: checked)
                            let (uv2, uv_other2) = split(&x);
                            let pt1 = self.evaluate_point(k, uv2)?;
                            let pt2 = other.evaluate_point(k, uv_other2)?;
                            let dist2 = pt1.distance(pt2);

                            // save solution when this is a better answer
                            if dist2 < dist {
                                dist = dist2;
                                sv = x;
                            }
                        }
                    }
                }
            }

            // when deviation is within tolerance - save output
            if dist < distance_tolerance {
                let (uv, other_uv) = split(&sv);
                return Ok(Some(SurfaceIntersection {
                    uv,
                    other_uv,
                    deviation: dist,
                }));
            }
        }

        // all done
        Ok(None)
    }
}

// ---- the global solvers' local solves -------------------------------------------------------

/// `SmContinuityType` order (`<=` compares the upstream values).
const fn ct(c: ContinuityType) -> i32 {
    c as i32
}

/// Copies the node ids of `branch` into `solution.nodes[0..2]`.
fn set_nodes<O>(solution: &mut Solution<O>, branch: &Branch) {
    for (slot, id) in solution
        .nodes
        .iter_mut()
        .zip(branch.iter().copied())
        .take(2)
    {
        *slot = id;
    }
}

/// The patch of a surface tree node and the surfaces it refers to: the cache's
/// surface for `sm_GetOriginalSurface` / `sm_GetSurfaceToEvaluate` and the patch's
/// `mBA_pSurface`.
struct PatchView<'c, O> {
    patch: BezierPatch<O>,
    eval: &'c Surface,
    patch_surface: &'c Surface,
}

/// Resolves the patch of surface node `id` in `cache` (upstream casts `m_pData` and
/// reads `mBA_pSurface`; the tree's original surface must be the cache's).
fn patch_view<'c, O: SolutionObject>(
    op: &'static str,
    tree: &Tree<O>,
    cache: &'c SurfaceCache<O>,
    id: NodeId,
) -> Result<PatchView<'c, O>> {
    let node = tree.node(id)?;
    let patch = cache.patch(id)?.clone();
    if Some(surface_to_evaluate(tree, node)?) != cache.surface_handle() {
        return Err(SolidError::invalid_input(
            op,
            "surface cache does not own the tree's surface",
        ));
    }
    let handle = match node.data {
        NodeData::Surface(aux) => aux.surface,
        _ => None,
    };
    let patch_surface = cache.node_surface(handle)?;
    Ok(PatchView {
        patch,
        eval: cache.surface(),
        patch_surface,
    })
}

/// The tight box test of the signed directed solves: the first box, grown by
/// `tol`, and the second projected along `vector` are disjoint
/// (`AreProjectDisjoint(.., SM_PT_PARALLEL, &center, &m_cpOptVectors[0], NULL)`).
fn project_disjoint(first: &PseudoBox, second: &PseudoBox, tol: f64, vector: Vec3) -> bool {
    let mut tmp = *first;
    tmp.expand_absolute(tol);
    let proj_point = tmp.evaluate(0.5, 0.5, 0.5);
    let proj = Projection::Parallel {
        point: proj_point,
        normal: vector,
    };
    tmp.are_project_disjoint(second, &proj)
}

/// `m_cpOptVectors[0]` (upstream dereferences `NULL` without vectors).
fn first_vector(op: &'static str, vectors: &[Vec3]) -> Result<Vec3> {
    vectors
        .first()
        .copied()
        .ok_or_else(|| SolidError::invalid_input(op, "signed directed solve without a vector"))
}

/// The minimize cull of both local solves: the boxes, each grown by half of the best
/// distance so far plus the tolerance, are disjoint.
fn best_answer_disjoint(first: &PseudoBox, second: &PseudoBox, best_sq: f64, tol: f64) -> bool {
    let mut b1 = *first;
    let mut b2 = *second;
    b1.expand_absolute((sqrt(best_sq) + tol) / 2.0);
    b2.expand_absolute((sqrt(best_sq) + tol) / 2.0);
    b1.are_disjoint(&b2, None)
}

/// A patch domain limited to a solve domain, with its `u` and `v` side continuities.
type LimitedDomain = (Extent2d, [ContinuityType; 2], [ContinuityType; 2]);

/// The patch domain limited to the solve domain with the patch side continuities
/// (sides on the solve domain's boundary become discontinuous); `None` when the
/// limited domain has a zero length side (no work), and, as the fork (WR-663;
/// tangency-labs/smlib 21dcf69), also when the patch lies outside the solve domain.
fn limit_domain(
    patch_domain: Extent2d,
    solve_domain: &Extent2d,
    mut u_conts: [ContinuityType; 2],
    mut v_conts: [ContinuityType; 2],
) -> Result<Option<LimitedDomain>> {
    let mut domain = patch_domain;
    if solve_domain.min().x >= domain.min().x {
        u_conts[0] = ContinuityType::Discontinuous;
    }
    if solve_domain.max().x <= domain.max().x {
        u_conts[1] = ContinuityType::Discontinuous;
    }
    if solve_domain.min().y >= domain.min().y {
        v_conts[0] = ContinuityType::Discontinuous;
    }
    if solve_domain.max().y <= domain.max().y {
        v_conts[1] = ContinuityType::Discontinuous;
    }
    if !domain.is_contained_by(solve_domain, EFF_ZERO) {
        // (SE: SmExtent2d::Intersect's status is ignored upstream, which leaves the
        // domain; a failure is no work)
        match ignored(domain.intersect(solve_domain))? {
            Some(d) => domain = d,
            None => return Ok(None),
        }
        // Check for zero in either domain bound
        if are_same(domain.max().x, domain.min().x) || are_same(domain.max().y, domain.min().y) {
            return Ok(None);
        }
    }
    Ok(Some((domain, u_conts, v_conts)))
}

impl<'t, O: SolutionObject + 't> CsGlobalSolver<'t, '_, O> {
    /// `SmCSGlobalSolver::LocalSolve`: solves the curve span of `branch[0]` against
    /// the Bezier patch of `branch[1]` (culling by node class, domains, boxes and, for
    /// signed directed minimizes, the projected boxes and the patch's normal cone; for
    /// minimizes a curve/surface intersection first), then `sm_SCLocalSolve`, adding the
    /// solutions `[t, u, v]` inside the face to `base.solutions`. Returns the request
    /// for more subdivision (always false).
    ///
    /// Dispatch: the evaluations run on the cache's surface (`sm_GetSurfaceToEvaluate`,
    /// its own kind) and `self.curve`.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without `curve` or `surface_cache`; `InvalidInput` when the
    /// nodes are not a span and a patch of those caches, or for a signed directed
    /// solve without a vector; those of the checked (`SER`) calls:
    /// `SmExtent1d::Intersect`, `LocalCurveIntersect` and `sm_SCLocalSolve`.
    #[allow(clippy::too_many_lines)]
    pub fn local_solve_branch(&mut self, branch: &Branch) -> Result<bool> {
        let k = self.kernel;
        let curve_node = *self.base.branch_node(branch, 0)?;
        let (surface_id, surface_node) = self.base.branch_entry(branch, 1)?;
        let surface_node = *surface_node;
        let cache = self.surface_cache.ok_or_else(|| {
            SolidError::surface(
                OP_CS,
                SurfaceFailure::SolverWithout {
                    part: SolverPart::SurfaceCache,
                },
            )
        })?;
        let curve = self.curve.ok_or_else(|| {
            SolidError::surface(
                OP_CS,
                SurfaceFailure::SolverWithout {
                    part: SolverPart::Curve,
                },
            )
        })?;
        let curve_tree = self.base.tree(0)?;
        let surface_tree = self.base.tree(1)?;
        let span = *curve_tree.curve_span(&curve_node)?;
        let view = patch_view(OP_CS, surface_tree, cache, surface_id)?;
        let patch = &view.patch;

        // If the classification of the node is outside then we can quit here
        if !is_node_valid(
            surface_tree.owner(),
            cache,
            cache.solve_modes(),
            &surface_node,
        )? {
            return Ok(false);
        }

        let surface_handle = original_surface(surface_tree, &surface_node)?;
        let curve_handle = curve_tree.owner_object()?;
        let mut ivl = *span.aux.interval();
        let op = self.base.operation;
        let tol = self.base.tolerance_3d;

        // Do interval tests and reject if disjoint
        if patch.aux.uv_domain.are_disjoint(&self.uv_domain, 0.0) {
            return Ok(false);
        }
        if self.interval.are_disjoint(&ivl, 0.0) {
            return Ok(false);
        }

        if op == SolverOperation::Signed3dDirectedMinimize {
            // Do a tight bounding box test in projected space to see if they are
            // disjoint
            let vector = first_vector(OP_CS, &self.base.opt_vectors)?;
            if project_disjoint(&span.pseudo_box, &patch.pseudo_box, tol, vector) {
                return Ok(false);
            }
            // Do a test to see if the range of vectors possible with the curve do not
            // cross the perpendicular of the normal field.
            let polar = cache.polar_box_unstored(k, surface_id)?;
            let [start, end] = span.aux.ends;
            let line_vec = end - start;
            if line_vec.length_squared() > EFF_ZERO_SQ {
                let mut curve_angle = span.aux.max_turning_angle_deg * PI / 180.0;
                curve_angle += 3.0 * PI / 180.0;
                if polar.is_perpendicular_disjoint_with_cone(line_vec, curve_angle) {
                    return Ok(false);
                }
            }
        }

        let mut t_conts = span.aux.conts;
        let Some((uv_domain, u_conts, v_conts)) = limit_domain(
            patch.aux.uv_domain,
            &self.uv_domain,
            patch.u_curve_conts,
            patch.v_curve_conts,
        )?
        else {
            return Ok(false);
        };

        if self.interval.min() >= ivl.min() {
            t_conts[0] = ContinuityType::Discontinuous;
        }
        if self.interval.max() <= ivl.max() {
            t_conts[1] = ContinuityType::Discontinuous;
        }
        if !ivl.is_contained_by(&self.interval, EFF_ZERO) {
            // (SER: checked; as the fork, a branch outside the interval of interest has
            // no answers, WR-663, tangency-labs/smlib 21dcf69)
            ivl = match ivl.intersect(&self.interval) {
                Ok(i) => i,
                Err(e) if !e.is_unported_or_cancelled() => return Ok(false),
                Err(e) => return Err(e),
            };
            // Check for zero length intervals
            if are_same(ivl.max(), ivl.min()) {
                return Ok(false);
            }
        }

        if op == SolverOperation::Minimize {
            // If we are minimizing and the bounding boxes intersect then we should try
            // to intersect the curve and surface to see if we have a zero length
            // minimization.
            let mut box0 = patch.pseudo_box;
            box0.expand_absolute(tol);
            if !box0.are_disjoint(&span.pseudo_box, None) {
                let uv_guess = uv_domain.evaluate(0.5, 0.5);
                let t_guess = ivl.evaluate(0.5);
                // (SER: checked; LocalCurveIntersect is not overridden)
                let hit = view
                    .eval
                    .local_curve_intersect(k, &uv_domain, curve, &ivl, tol, uv_guess, t_guess)?;
                if let Some(h) = hit {
                    // for points within the surface's trim boundary
                    if super::p1::is_point_valid_with(
                        k,
                        surface_tree.owner(),
                        cache,
                        cache.solve_modes(),
                        h.uv,
                        None,
                        self.face_queries,
                    )? {
                        let mut solution = Solution::new();
                        solution.num_variables = 3;
                        *solution.start.param_mut(0)? = h.t;
                        *solution.start.param_mut(1)? = h.uv.x;
                        *solution.start.param_mut(2)? = h.uv.y;
                        solution.start.solution_value = h.deviation;
                        solution.solution_type = SolutionType::SingleValue;
                        solution.num_objects = 2;
                        solution.objects[0] = curve_handle;
                        solution.objects[1] = Some(surface_handle);
                        set_nodes(&mut solution, branch);
                        self.add_sorted_solution(&solution, SortKey::ByValueWithParameter, true)?;
                        // (not upstream) no more work - the one solution asked for is found
                        if self.base.is_answered() {
                            return Ok(false);
                        }
                    }
                }
            }

            if self.base.best_answer_so_far_sq < BIG_DOUBLE / 10.0
                && best_answer_disjoint(
                    &patch.pseudo_box,
                    &span.pseudo_box,
                    self.base.best_answer_so_far_sq,
                    tol,
                )
            {
                return Ok(false);
            }
        }

        // The following loop will do all of the extra work required if there are
        // discontinuities at the ends of the curves or boundaries of the patches.
        let mut skip_normalize = false;
        if (op == SolverOperation::Minimize || op == SolverOperation::Maximize)
            && cs_are_perpen_disjoint_in(
                k,
                curve_tree,
                &curve_node,
                &surface_node,
                cache,
                surface_id,
            )?
        {
            skip_normalize = true;
        }

        let nodes = ScLocalSolveNodes {
            eval_surface: view.eval,
            patch_surface: view.patch_surface,
            surface_box: surface_node.bbox,
            curve_box: Some(curve_node.bbox),
        };

        // (SER: checked)
        let solutions: SolutionArray<O> = sc_local_solve(
            k,
            &nodes,
            &uv_domain,
            u_conts,
            v_conts,
            curve,
            &ivl,
            t_conts,
            tol,
            &self.base.opt_vectors,
            op,
            skip_normalize,
            cache.process_boundary_curves,
        )?;

        for solution in solutions.as_slice() {
            let mut solution = *solution;
            solution.num_variables = 3;
            solution.num_objects = 2;
            solution.objects[0] = curve_handle;
            solution.objects[1] = Some(surface_handle);
            set_nodes(&mut solution, branch);

            // for points within the surface's trim boundary
            let uv_found = Point2::new(solution.start.param(1)?, solution.start.param(2)?);
            if super::p1::is_point_valid_with(
                k,
                surface_tree.owner(),
                cache,
                cache.solve_modes(),
                uv_found,
                None,
                self.face_queries,
            )? {
                let key = if op == SolverOperation::Minimize
                    || op == SolverOperation::Maximize
                    || op == SolverOperation::Signed3dDirectedMinimize
                {
                    SortKey::ByValueWithParameter
                } else {
                    SortKey::ByFirstParameter
                };
                self.add_sorted_solution(&solution, key, true)?;
            }
        }

        Ok(false)
    }
}

impl<'t, O: SolutionObject + 't> GlobalSolve<'t, O> for CsGlobalSolver<'t, '_, O> {
    fn solver(&self) -> &GlobalSolver<'t, O> {
        &self.base
    }

    fn solver_mut(&mut self) -> &mut GlobalSolver<'t, O> {
        &mut self.base
    }

    fn branch_may_contain_answers(&mut self, branch: &Branch) -> Result<bool> {
        // (surface::surface::p1)
        CsGlobalSolver::branch_may_contain_answers(self, branch)
    }

    fn local_solve(&mut self, branch: &Branch) -> Result<bool> {
        self.local_solve_branch(branch)
    }

    fn identical_solutions(
        &self,
        sol1: &Solution<O>,
        sol2: &Solution<O>,
    ) -> Result<(SolutionPairType, Option<PreferredSolution>)> {
        // (surface::surface::p5)
        // the solutions name the solve's curve and surface (`&crCurve`, `this`)
        if let Some(operands) = &self.operands {
            cs_identical_solutions_in(
                self.kernel,
                &self.base,
                self.surface,
                self.curve,
                sol1,
                sol2,
                operands,
            )
        } else {
            let domains = super::p1::SolveOperands {
                operands: [
                    super::p5::curve_operand(&self.base, 0, self.curve),
                    super::p5::surface_operand(&self.base, 1, self.surface_cache, self.surface),
                ],
            };
            cs_identical_solutions_in(
                self.kernel,
                &self.base,
                self.surface,
                self.curve,
                sol1,
                sol2,
                &domains,
            )
        }
    }
}

/// One boundary iso curve solve of `SmSSGlobalSolver::LocalSolve`: which surface's
/// patch side (`own`), in which direction.
#[derive(Debug, Clone, Copy)]
enum Side4 {
    /// Surface 1, constant `u`.
    U1,
    /// Surface 1, constant `v`.
    V1,
    /// Surface 2, constant `u`.
    U2,
    /// Surface 2, constant `v`.
    V2,
}

impl<'t, O: SolutionObject + 't> SsGlobalSolver<'t, '_, O> {
    /// The boundary iso curve solves of `SmSSGlobalSolver::LocalSolve` (minimize and
    /// maximize with boundary processing): the patch sides of one surface with
    /// position discontinuities against the other patch (`sm_SCLocalSolve`), the
    /// solutions remapped to `[u1, v1, u2, v2]`. Upstream's `continue` for an interior
    /// side at `j == 1` skips the rest of that pass.
    #[allow(clippy::too_many_arguments)]
    fn boundary_solves(
        &mut self,
        branch: &Branch,
        views: [&PatchView<'_, O>; 2],
        boxes: [Extent3d; 2],
        domains: [Extent2d; 2],
        conts: [[ContinuityType; 2]; 4],
        objects: [Option<O>; 2],
        process_boundary_curves: bool,
    ) -> Result<()> {
        let k = self.kernel;
        let op = self.base.operation;
        let tol = self.base.tolerance_3d;
        let c0 = ct(ContinuityType::C0);
        let [u_conts, v_conts, u_conts2, v_conts2] = conts;
        let [dom1, dom2] = domains;
        // To prevent from solving same low level solutions twice
        let tmp_conts = [ContinuityType::C1C2; 2];
        let vectors = self.base.opt_vectors.clone();
        let [view1, view2] = views;
        let [box1, box2] = boxes;

        'pass: for j in 0..2_usize {
            // Only do this discontinuity checking if performing min/max
            if op != SolverOperation::Minimize && op != SolverOperation::Maximize {
                continue;
            }
            if !process_boundary_curves {
                continue;
            }
            let from_left = j == 0;
            for side in [Side4::U1, Side4::V1, Side4::U2, Side4::V2] {
                let side_conts = match side {
                    Side4::U1 => u_conts,
                    Side4::V1 => v_conts,
                    Side4::U2 => u_conts2,
                    Side4::V2 => v_conts2,
                };
                // (the pass's end of the side: j is 0 or 1)
                let [c_left, c_right] = side_conts;
                let c = if from_left { c_left } else { c_right };
                if ct(c) > c0 {
                    continue;
                }
                // Only solve for internal curves once
                if j == 1 && c != ContinuityType::Discontinuous {
                    continue 'pass;
                }
                // the iso curve's surface and domain, and the patch it is solved against
                let (own_view, own_dom, other_view, other_dom, other_box) = match side {
                    Side4::U1 | Side4::V1 => (view1, dom1, view2, dom2, box2),
                    Side4::U2 | Side4::V2 => (view2, dom2, view1, dom1, box1),
                };
                let (dir, value, ic_ivl) = match side {
                    Side4::U1 | Side4::U2 => (
                        SurfParamType::U,
                        if from_left {
                            own_dom.min().x
                        } else {
                            own_dom.max().x
                        },
                        Extent1d::from_min_max(own_dom.min().y, own_dom.max().y),
                    ),
                    Side4::V1 | Side4::V2 => (
                        SurfParamType::V,
                        if from_left {
                            own_dom.min().y
                        } else {
                            own_dom.max().y
                        },
                        Extent1d::from_min_max(own_dom.min().x, own_dom.max().x),
                    ),
                };
                // SmIsoCurve(*pSrfEval, dir, value, bFlag) over the evaluated surface
                let ic = boundary_iso_curve(k, own_view.eval, dir, value, from_left)?;
                // (IsDegenerate's default tolerance SM_EFF_ZERO; the iso curve's kind)
                if ic.is_degenerate(k, EFF_ZERO, None)? {
                    continue;
                }
                // the patch continuities and the curve's (the other direction's)
                let (pu, pv, t_conts) = match side {
                    Side4::U1 => (u_conts2, v_conts2, v_conts),
                    Side4::V1 => (u_conts2, v_conts2, u_conts),
                    Side4::U2 => (tmp_conts, tmp_conts, v_conts2),
                    Side4::V2 => (tmp_conts, tmp_conts, u_conts2),
                };
                let nodes = ScLocalSolveNodes {
                    eval_surface: other_view.eval,
                    patch_surface: other_view.patch_surface,
                    surface_box: other_box,
                    curve_box: None,
                };
                // (SER: checked)
                let sols: SolutionArray<O> = sc_local_solve(
                    self.kernel,
                    &nodes,
                    &other_dom,
                    pu,
                    pv,
                    &ic,
                    &ic_ivl,
                    t_conts,
                    tol,
                    &vectors,
                    op,
                    false,
                    process_boundary_curves,
                )?;
                for sol in sols.as_slice() {
                    let mut r = *sol;
                    r.num_variables = 4;
                    set_nodes(&mut r, branch);
                    r.num_objects = 2;
                    r.objects[0] = objects[0];
                    r.objects[1] = objects[1];
                    // the solution [t, u, v] of the iso curve and the other patch
                    let s0 = r.start.param(0)?;
                    let s1 = r.start.param(1)?;
                    let s2 = r.start.param(2)?;
                    let new = match side {
                        Side4::U1 => [value, s0, s1, s2],
                        // (upstream leaves m_vStart[0], the curve parameter: u1)
                        Side4::V1 => [s0, value, s1, s2],
                        Side4::U2 => [s1, s2, value, s0],
                        Side4::V2 => [s1, s2, s0, value],
                    };
                    for (i, v) in new.into_iter().enumerate() {
                        *r.start.param_mut(i)? = v;
                    }
                    r.solution_type = SolutionType::SingleValue;
                    self.add_sorted_solution(&r, SortKey::ByValueWithParameter, true)?;
                }
                // (not upstream) no more work - the one solution asked for is found
                if self.base.is_answered() {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// `SmSSGlobalSolver::LocalSolve`: solves the Bezier patches of `branch[0]` and
    /// `branch[1]` (culling by node class, domains, boxes and the patches' normal
    /// cones; for intersections only the node pair is recorded; for minimizes a local
    /// surface/surface intersection first and the boundary iso curves with position
    /// discontinuities), then the local surface/surface solve from the patch middles,
    /// adding the solutions `[u1, v1, u2, v2]` inside both faces to `base.solutions`.
    /// Returns the request for more subdivision (always false).
    ///
    /// Dispatch: the evaluations run on the caches' surfaces (`sm_GetOriginalSurface`
    /// / `sm_GetSurfaceToEvaluate`, each its own kind).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without both `caches`; `InvalidInput` when a node is not a
    /// patch of its cache or for a signed directed solve without a vector; those of
    /// the checked (`SER`) calls: `ComputeConeBoundTo`, `LocalSurfaceIntersect`,
    /// `sm_SCLocalSolve`, `LocalSurfaceSolve` and `sm_PassSSConvergenceTest`.
    #[allow(clippy::too_many_lines)]
    pub fn local_solve_branch(&mut self, branch: &Branch) -> Result<bool> {
        let k = self.kernel;
        let (id1, node1) = self.base.branch_entry(branch, 0)?;
        let node1 = *node1;
        let (id2, node2) = self.base.branch_entry(branch, 1)?;
        let node2 = *node2;
        let [Some(cache1), Some(cache2)] = self.caches else {
            return Err(SolidError::surface(
                OP_SS,
                SurfaceFailure::SolverWithout {
                    part: SolverPart::SurfaceCaches,
                },
            ));
        };
        let tree1 = self.base.tree(0)?;
        let tree2 = self.base.tree(1)?;
        let view1 = patch_view(OP_SS, tree1, cache1, id1)?;
        let view2 = patch_view(OP_SS, tree2, cache2, id2)?;

        // If the classification of the node is outside then we can quit here
        if !is_node_valid(tree1.owner(), cache1, cache1.solve_modes(), &node1)? {
            return Ok(false);
        }
        if !is_node_valid(tree2.owner(), cache2, cache2.solve_modes(), &node2)? {
            return Ok(false);
        }

        let objects = [tree1.owner_object()?, tree2.owner_object()?];
        let op = self.base.operation;
        let tol = self.base.tolerance_3d;
        let patch1 = &view1.patch;
        let patch2 = &view2.patch;

        // Do interval tests and reject if disjoint
        if patch1.aux.uv_domain.are_disjoint(&self.uv_domain1, 0.0) {
            return Ok(false);
        }
        if patch2.aux.uv_domain.are_disjoint(&self.uv_domain2, 0.0) {
            return Ok(false);
        }

        if op == SolverOperation::Intersect {
            let mut box0 = patch1.pseudo_box;
            box0.expand_absolute(tol);
            if !box0.are_disjoint(&patch2.pseudo_box, None) {
                let mut solution = Solution::new();
                set_nodes(&mut solution, branch);
                solution.start.solution_value = 0.0;
                solution.solution_type = SolutionType::SingleValue;
                solution.num_objects = 2;
                solution.objects[0] = objects[0];
                solution.objects[1] = objects[1];
                solution.num_variables = 0;
                self.add_sorted_solution(&solution, SortKey::BySolutionValue, true)?;
            }
            return Ok(false);
        }

        let Some((dom1, u_conts, v_conts)) = limit_domain(
            patch1.aux.uv_domain,
            &self.uv_domain1,
            patch1.u_curve_conts,
            patch1.v_curve_conts,
        )?
        else {
            return Ok(false);
        };
        let Some((dom2, u_conts2, v_conts2)) = limit_domain(
            patch2.aux.uv_domain,
            &self.uv_domain2,
            patch2.u_curve_conts,
            patch2.v_curve_conts,
        )?
        else {
            return Ok(false);
        };

        if op == SolverOperation::Minimize {
            // If we are minimizing and the bounding boxes intersect then we should try
            // to intersect the curve and surface to see if we have a zero length
            // minimization.
            let mut box0 = patch1.pseudo_box;
            box0.expand_absolute(tol);
            if !box0.are_disjoint(&patch2.pseudo_box, None) {
                let uv_guess1 = dom1.evaluate(0.5, 0.5);
                let uv_guess2 = dom2.evaluate(0.5, 0.5);
                // (SER: checked; cpSurf1/cpSurf2 are the original surfaces, over their
                // natural domains, with boundary testing)
                let found = view1.eval.local_surface_intersect(
                    k,
                    &view1.eval.natural_uv_domain_with_nurb(k)?,
                    view2.eval,
                    &view2.eval.natural_uv_domain_with_nurb(k)?,
                    tol,
                    uv_guess1,
                    uv_guess2,
                    &LocalSurfaceIntersectOptions {
                        plane_normal: None,
                        previous_uv: None,
                        do_boundary_testing: true,
                    },
                )?;
                if let Some(x) = found {
                    if super::p1::is_point_valid_with(
                        k,
                        tree1.owner(),
                        cache1,
                        cache1.solve_modes(),
                        x.uv,
                        None,
                        self.face_queries,
                    )? && super::p1::is_point_valid_with(
                        k,
                        tree2.owner(),
                        cache2,
                        cache2.solve_modes(),
                        x.other_uv,
                        None,
                        self.face_queries,
                    )? {
                        let mut solution = Solution::new();
                        solution.num_variables = 4;
                        solution.solution_type = SolutionType::SingleValue;
                        solution.start.solution_value = x.deviation;
                        for (i, v) in [x.uv.x, x.uv.y, x.other_uv.x, x.other_uv.y]
                            .into_iter()
                            .enumerate()
                        {
                            *solution.start.param_mut(i)? = v;
                        }
                        solution.num_objects = 2;
                        solution.objects[0] = objects[0];
                        solution.objects[1] = objects[1];
                        set_nodes(&mut solution, branch);
                        self.add_sorted_solution(&solution, SortKey::ByValueWithParameter, true)?;
                        // (not upstream) no more work - the one solution asked for is found
                        if self.base.is_answered() {
                            return Ok(false);
                        }
                    }
                }
            }

            if self.base.best_answer_so_far_sq < BIG_DOUBLE / 10.0
                && best_answer_disjoint(
                    &patch1.pseudo_box,
                    &patch2.pseudo_box,
                    self.base.best_answer_so_far_sq,
                    tol,
                )
            {
                return Ok(false);
            }
        }

        // The following loop will do all of the extra work required if there are
        // discontinuities at the ends of the curves or boundaries of the patches.
        // (GetProcessBoundaryCurves of the first node's cache)
        let process_boundary_curves = cache1.process_boundary_curves;
        self.boundary_solves(
            branch,
            [&view1, &view2],
            [node1.bbox, node2.bbox],
            [dom1, dom2],
            [u_conts, v_conts, u_conts2, v_conts2],
            objects,
            process_boundary_curves,
        )?;
        // (not upstream) no more work - the one solution asked for is found
        if self.base.is_answered() {
            return Ok(false);
        }

        let polar1 = cache1.polar_box_unstored(k, id1)?;
        let polar2 = cache2.polar_box_unstored(k, id2)?;
        if op == SolverOperation::Signed3dDirectedMinimize {
            // Do a tight bounding box test in projected space to see if they are
            // disjoint
            let vector = first_vector(OP_SS, &self.base.opt_vectors)?;
            if project_disjoint(&patch1.pseudo_box, &patch2.pseudo_box, tol, vector) {
                return Ok(false); // No answer
            }
            // Check to see if gauss maps are disjoint.
            if polar1.are_disjoint(&polar2) {
                return Ok(false); // No answer
            }
        } else {
            // Minimize, normalize, maximize (SER: checked)
            let (cone_vec, cone_angle) = node1.bbox.cone_bound_to(&node2.bbox)?;
            if polar1.is_disjoint_with_cone(cone_vec, cone_angle) {
                return Ok(false);
            }
            if polar2.is_disjoint_with_cone(cone_vec, cone_angle) {
                return Ok(false);
            }
            if polar1.are_disjoint(&polar2) {
                return Ok(false); // No answer
            }
        }

        // one guess: the patch middles
        let uv_guess1 = dom1.evaluate(0.5, 0.5);
        let uv_guess2 = dom2.evaluate(0.5, 0.5);
        // (SER: checked; pSrfEval1->LocalSurfaceSolve: virtual, never overridden)
        let mut found = local_surface_solve(
            k,
            view1.eval,
            &dom1,
            view2.eval,
            &dom2,
            op,
            &self.base.opt_vectors,
            uv_guess1,
            uv_guess2,
        )?;
        // Have to check for normalized answers here
        if let Some((x, _)) = found {
            if op != SolverOperation::Signed3dDirectedMinimize {
                let (uv, uv2) = split(&x);
                // (SER: checked)
                if !pass_ss_convergence_test(k, view1.eval, uv, view2.eval, uv2)? {
                    found = None;
                }
            }
        }
        if let Some((x, value)) = found {
            let mut solution = Solution::new();
            // (the solution LocalSurfaceSolve writes: single valued, four variables)
            solution.solution_type = SolutionType::SingleValue;
            solution.start.solution_value = value;
            for (i, v) in x.into_iter().enumerate() {
                *solution.start.param_mut(i)? = v;
            }
            solution.num_variables = 4;
            set_nodes(&mut solution, branch);
            solution.num_objects = 2;
            solution.objects[0] = objects[0];
            solution.objects[1] = objects[1];
            let (uv1, uv2) = split(&x);
            if super::p1::is_point_valid_with(
                k,
                tree1.owner(),
                cache1,
                cache1.solve_modes(),
                uv1,
                None,
                self.face_queries,
            )? && super::p1::is_point_valid_with(
                k,
                tree2.owner(),
                cache2,
                cache2.solve_modes(),
                uv2,
                None,
                self.face_queries,
            )? {
                let key = if op == SolverOperation::Minimize || op == SolverOperation::Maximize {
                    SortKey::ByValueWithParameter
                } else {
                    SortKey::ByFirstTwoParameters
                };
                self.add_sorted_solution(&solution, key, true)?;
            }
        }

        Ok(false)
    }
}

// ---- IntersectSurfaceBoundaries --------------------------------------------------------------

/// The boundary curves of the other surface lying on this one, found by
/// [`Surface::intersect_surface_boundaries`] (upstream's output arrays; the UV
/// curves are always `NULL` and the types always `SM_TC_TANGENT`, so they are not
/// returned).
#[derive(Debug, Clone, Default)]
pub struct BoundaryIntersections {
    /// `pOpt3DCurves`: the trimmed copies of the other surface's boundary curves.
    pub curves_3d: Vec<Curve>,
    /// `pOptDeviations`: the drop distance of each curve's middle point.
    pub deviations: Vec<f64>,
}

/// The handles of the boundary curves in their curve/curve intersection.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BoundaryCurveHandle(u8, Extent1d);

impl SolutionObject for BoundaryCurveHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.1)
    }
}

/// `CreateIsoBoundaries` in `U` and `V`: the boundary curves `[u min, v min, u max,
/// v max]` (`pCrv0, pCrv1, pCrv2, pCrv3`) and the list of those used, skipping the
/// maximum boundary in a closed direction (`IsClosed` over `uv_domain`, default
/// tolerance).
fn boundary_curves(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    tol: f64,
) -> Result<Vec<Curve>> {
    // (SER: checked)
    let u = surface.create_iso_boundaries(k, SurfParamType::U, tol)?;
    let v = surface.create_iso_boundaries(k, SurfParamType::V, tol)?;
    let (Some((c0, c2)), Some((c1, c3))) = (u, v) else {
        return Err(SolidError::surface(
            OP_ISB,
            SurfaceFailure::Defect {
                why: "the surface gave no iso boundaries in U or V, though every kind \
                      returns both boundaries of either direction",
            },
        ));
    };
    let mut out = vec![c0, c1];
    // (IsClosed of the surface's own kind, default tolerance, no continuity)
    if !surface
        .is_closed(k, uv_domain, SurfParamType::U, None, false)?
        .0
    {
        out.push(c2);
    }
    if !surface
        .is_closed(k, uv_domain, SurfParamType::V, None, false)?
        .0
    {
        out.push(c3);
    }
    Ok(out)
}

impl Surface {
    /// The boundary curves of `other` (over `other_uv_domain`) that lie on this
    /// surface over `uv_domain` (`IntersectSurfaceBoundaries`, for coincident
    /// surfaces): each boundary curve of `other` is split at its intersections with
    /// this surface's boundary curves, and every piece whose middle point drops into
    /// `uv_domain` (and is longer than `approx_tol_3d`) is kept as a trimmed copy with
    /// that drop distance.
    ///
    /// Dispatch: `CreateIsoBoundaries`, `IsClosed` and `DropPoint` of each surface's
    /// kind; the boundary curves keep the kind of the surface's iso curves (lines,
    /// circles or B-splines).
    ///
    /// # Errors
    ///
    /// Those of the checked (`SER`) calls `CreateIsoBoundaries` and `IsClosed`
    /// (upstream ignores the statuses of `GlobalCurveIntersect`, `EvaluatePoint`,
    /// `DropPoint`, `Copy` and `Trim`); [`SolidError::Unported`] always propagates.
    pub fn intersect_surface_boundaries(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Surface,
        other_uv_domain: &Extent2d,
        approx_tol_3d: f64,
    ) -> Result<BoundaryIntersections> {
        let mut out = BoundaryIntersections::default();
        let this_bdry = boundary_curves(k, self, uv_domain, approx_tol_3d)?;
        let that_bdry = boundary_curves(k, other, other_uv_domain, approx_tol_3d)?;

        // For every other-surface boundary, intersect it with all of our boundaries
        // and classify each segment as In or Out. Save the Ins.
        for other_crv in &that_bdry {
            let domain0 = other_crv.natural_interval();
            let mut params = vec![domain0.min(), domain0.max()];

            for this_crv in &this_bdry {
                let domain1 = this_crv.natural_interval();
                let opts = CurveIntersectOptions {
                    skip_global_coincidence_check: true,
                    handles: [
                        Some(BoundaryCurveHandle(0, domain0)),
                        Some(BoundaryCurveHandle(1, domain1)),
                    ],
                    analytic_handles: [
                        Some(BoundaryCurveHandle(2, domain0)),
                        Some(BoundaryCurveHandle(3, domain1)),
                    ],
                };
                // (SE: status ignored; a failed intersection adds no parameters)
                let sols = ignored(other_crv.global_curve_intersect(
                    k,
                    &domain0,
                    this_crv,
                    &domain1,
                    approx_tol_3d,
                    &opts,
                ))?;
                for sol in sols.iter().flat_map(SolutionArray::as_slice) {
                    params.push(sol.start.param(0)?);
                    if sol.solution_type == SolutionType::RangeOfValues {
                        params.push(sol.end.param(0)?);
                    }
                }
            }

            // Classify each segment as in or out of the this surface.
            // (ShellSort with smgu_DoubleLessThan: ascending)
            params.sort_by(f64::total_cmp);

            for pair in params.windows(2) {
                let [p0, p1] = pair else {
                    continue;
                };
                let mut ivl = Extent1d::from_min_max(*p0, *p1);
                if ivl.length() < domain0.length() * EFF_ZERO {
                    continue;
                }

                let crv_t = ivl.mid();
                // (SE: status ignored upstream; passed on as the fork does, WR-663,
                // tangency-labs/smlib 21dcf69)
                let crv_pt = other_crv.evaluate_point(k, crv_t)?;

                // (SE: status ignored: a failed drop is no success; DropPoint is not
                // virtual, its solves run with the caller's kernel)
                let drop = ignored(self.drop_point::<BoundaryCurveHandle>(
                    k,
                    crv_pt,
                    uv_domain,
                    &DropPointOptions {
                        guess_uv: None,
                        operation: SolverOperation::Intersect,
                        ..DropPointOptions::default()
                    },
                ))?;
                let Some(drop) = drop else {
                    continue;
                };

                if drop.success && uv_domain.contains_point(drop.result_uv, 0.0) {
                    // (Copy's status: a failure skips the piece)
                    let Some(mut copy) = ignored(other_crv.copy(k))? else {
                        continue;
                    };

                    if copy.approximate_length(k, &ivl, 4, false)?.0 < approx_tol_3d {
                        continue;
                    }

                    // may snap sIvl by tol to existing knots (SE: status ignored
                    // upstream; passed on as the fork does)
                    copy.trim(k, &mut ivl, TrimMode::Notify)?;

                    out.curves_3d.push(copy);
                    out.deviations.push(drop.gap);
                }
            }
        }

        Ok(out)
    }
}

// ---- LiftCurve -------------------------------------------------------------------------------

/// `sm_ExtractIsoCurve(ctx, surface, domain, uv_curve, interval, tol, ..)`: the 3D
/// curve and its deviation when the UV curve is an iso parameter line; `None`
/// otherwise.
pub fn extract_iso_curve(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    uv_curve: &Curve,
    interval: &Extent1d,
    approx_tol_3d: f64,
) -> Result<Option<(Curve, f64)>> {
    // `sm_ExtractIsoCurve` takes an `SmBSplineCurve`: every `Curve` kind derived from it
    // has one as base. Other kinds cannot reach upstream's signature, so they are not
    // iso curves here.
    let line_with_nurb;
    let uv_bspline = match uv_curve.kind() {
        CurveKind::BSpline(b) => b,
        // upstream asks the line object itself for its degree, points and ends, which a
        // two-point `SmLine` answers without a NURB made yet: its part comes with its NURB
        // here (the same degree, points and ends)
        CurveKind::Line(l) => {
            line_with_nurb = l.base_with_nurb()?;
            &*line_with_nurb
        }
        CurveKind::Ellipse(e) => e.base(),
        CurveKind::Hyperbola(h) => h.base(),
        CurveKind::Parabola(p) => p.base(),
        _ => return Ok(None),
    };
    // (sm_ExtractIsoCurve, surface.surface_p8; rdMaxApproxDev is always 0.0 there)
    let Some(iso) =
        super::p8::extract_iso_curve(k, surface, uv_domain, uv_bspline, interval, approx_tol_3d)?
    else {
        return Ok(None);
    };
    // rp3dCurve is an SmBSplineCurve: the iso curve keeps its own kind (an SmLine or
    // conic is one; the caller's virtual calls dispatch on it)
    match iso.kind() {
        CurveKind::BSpline(_)
        | CurveKind::Line(_)
        | CurveKind::Ellipse(_)
        | CurveKind::Hyperbola(_)
        | CurveKind::Parabola(_) => Ok(Some((iso, 0.0))),
        _ => Err(SolidError::surface(
            OP_LIFT,
            SurfaceFailure::IsoCurveKindNotLiftable,
        )),
    }
}

/// The lifted curve of [`Surface::lift_curve`].
#[derive(Debug, Clone)]
pub struct LiftedCurve {
    /// `rp3dCurve`: the 3D curve `surface(uv_curve(interval))`, an `SmBSplineCurve`:
    /// a B-spline, or the analytic iso curve (line or conic) `sm_ExtractIsoCurve` made.
    pub curve: Curve,
    /// `rdMaxApproxDev`: the largest distance from the curve to the surface.
    pub max_approx_dev: f64,
}

impl Surface {
    /// The 3D curve of the UV curve `uv_curve` over `interval` on this surface over
    /// `uv_domain`, approximated to `approx_tol_3d` (`LiftCurve`): an iso parameter
    /// curve when the UV curve is an iso line, else the curve on surface approximated
    /// per segment between the surface's C0 knot lines (unless
    /// `skip_continuity_checks`) and joined into one curve.
    ///
    /// Dispatch: `GetKnots` of the surface's own kind; the curve on surface preserves
    /// that concrete surface dispatch.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when no segment could be lifted or a segment's continuous domain is
    /// empty; those of [`Surface::continuities`] (upstream: `SM_ERR_NULL_POINTER`
    /// without a surface cache) and of the checked (`SER`) calls.
    #[allow(clippy::too_many_lines)]
    pub fn lift_curve(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        uv_curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        skip_continuity_checks: bool,
    ) -> Result<LiftedCurve> {
        self.lift_curve_inner(
            k,
            uv_domain,
            uv_curve,
            interval,
            approx_tol_3d,
            skip_continuity_checks,
            false,
            &[],
        )
    }

    /// Like [`Self::lift_curve`], but constrains the 3D approximation so that the lifted
    /// curve matches `uv_curve`'s parameterisation (`||lifted(t) - surface(uv(t))|| <=
    /// approx_tol_3d` at equal `t`) rather than only geometric distance. Needed when the
    /// lifted 3D curve and `uv_curve` are kept as a paired edge curve and UV trim curve or
    /// trimmed at UV-space intersection parameters.
    ///
    /// # Errors
    ///
    /// As [`Self::lift_curve`].
    pub fn lift_curve_matching_parameterization(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        uv_curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        skip_continuity_checks: bool,
    ) -> Result<LiftedCurve> {
        self.lift_curve_inner(
            k,
            uv_domain,
            uv_curve,
            interval,
            approx_tol_3d,
            skip_continuity_checks,
            true,
            &[],
        )
    }

    /// Not upstream (#33282): [`Self::lift_curve_matching_parameterization`] with the
    /// approximation also broken at `breaks`, parameters of `uv_curve` where its trace may
    /// turn sharper than its own knots and the surface's say: where an extended UV curve
    /// leaves its own piece, and runs off the surface onto its extension. A cubic span
    /// across such a point is only accepted when halving it reaches the shortest span the
    /// fit tests, a fixed share of the whole curve, and there it may lie far off: an edge's
    /// curve extended ten of its lengths each way and lifted to a third of its tolerance
    /// was 1.2e-4 mm off at its own ends, where the trace crossed the surface's side.
    ///
    /// # Errors
    ///
    /// As [`Self::lift_curve`]; `InvalidInput` when a break is not finite.
    #[allow(clippy::too_many_arguments)]
    pub fn lift_curve_matching_parameterization_breaking_at(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        uv_curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        skip_continuity_checks: bool,
        breaks: &[f64],
    ) -> Result<LiftedCurve> {
        if breaks.iter().any(|b| !b.is_finite()) {
            return Err(SolidError::invalid_input(
                OP_LIFT,
                "a break parameter is not finite",
            ));
        }
        self.lift_curve_inner(
            k,
            uv_domain,
            uv_curve,
            interval,
            approx_tol_3d,
            skip_continuity_checks,
            true,
            breaks,
        )
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn lift_curve_inner(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        uv_curve: &Curve,
        interval: &Extent1d,
        approx_tol_3d: f64,
        skip_continuity_checks: bool,
        match_parameterization: bool,
        extra_breaks: &[f64],
    ) -> Result<LiftedCurve> {
        let mut max_approx_dev = 0.0;

        // Test to see if the UV curve corresponds to an ISO curve
        if let Some((curve, dev)) =
            extract_iso_curve(k, self, uv_domain, uv_curve, interval, approx_tol_3d)?
        {
            return Ok(LiftedCurve {
                curve,
                max_approx_dev: dev,
            });
        }

        // Exact affine lift of a 2D B-spline curve onto a Plane when its control hull stays
        // inside the plane's evaluation domain (or out-of-bounds evaluation is enabled): avoids
        // cubic Hermite subdivision and preserves exact rational arcs and parameterization at
        // every scale (#34865). Only in an operation run again because the fitted lift failed it
        // ([`Kernel::with_exact_plane_lift`]).
        if let (true, SurfaceKind::Plane(plane)) = (k.caches.exact_plane_lift.get(), self.kind()) {
            if let Some(lifted) =
                lift_bspline_on_plane(k, plane, uv_curve, interval, approx_tol_3d)?
            {
                return Ok(lifted);
            }
        }

        // sSegments: parameter values where the projected 3D curve is only C0
        let mut segments = vec![interval.min(), interval.max()];
        let mut break_params: Vec<f64> = Vec::new();

        // when asked to do continuity checks load the break parameters with all param
        // values where the lifted curve is only C0 continuous
        if skip_continuity_checks {
            // load sBreakParameters with lift curve begin/end points
            break_params.extend_from_slice(&segments);
        } else {
            // Right now step surfaces will not be created that have discontinuities.
            if !matches!(self.kind(), SurfaceKind::Step(_)) {
                // the surface's continuities (upstream reads its cache's arrays without
                // GetTree, empty until the tree is built, and NERs a missing cache: here
                // no cache is needed)
                let conts = self.continuities(k)?;

                // the solutions of sm_IntersectAndSplit name crUVCurveToLift (the
                // curve tree's owner), whose natural interval IdenticalSolutions reads
                let lift_handle = BoundaryCurveHandle(0, uv_curve.natural_interval());

                // for every U knot (SER: checked)
                let (knots, _) = self.knots_with_nurb(k, SurfParamType::U, None)?;
                let u_conts = &conts.u;
                let size = u_conts.len().saturating_sub(1);
                for (iu, u_cont) in u_conts.iter().enumerate().take(size).skip(1) {
                    // when surface U knot is C0 or discontinuous
                    if ct(*u_cont) < ct(ContinuityType::C1) {
                        // split the UVcurve at the Surface discontinuity (SER: checked)
                        let knot = *knots.get(iu).ok_or_else(|| {
                            SolidError::surface(
                                OP_LIFT,
                                SurfaceFailure::KnotsAndContinuitiesDisagree {
                                    knots: knots.len(),
                                    continuities: u_conts.len(),
                                },
                            )
                        })?;
                        intersect_and_split::<BoundaryCurveHandle>(
                            k,
                            uv_curve,
                            interval,
                            Point3::new(knot, 0.0, 0.0),
                            Vec3::new(1.0, 0.0, 0.0),
                            Some(lift_handle),
                            &mut segments,
                        )?;
                    }
                }

                // for every V knot (SER: checked)
                let (knots, _) = self.knots_with_nurb(k, SurfParamType::V, None)?;
                let v_conts = &conts.v;
                let size = v_conts.len().saturating_sub(1);
                for (iv, v_cont) in v_conts.iter().enumerate().take(size).skip(1) {
                    // when surface V knot is C0 or discontinuous
                    if ct(*v_cont) < ct(ContinuityType::C1) {
                        // (SER: checked)
                        let knot = *knots.get(iv).ok_or_else(|| {
                            SolidError::surface(
                                OP_LIFT,
                                SurfaceFailure::KnotsAndContinuitiesDisagree {
                                    knots: knots.len(),
                                    continuities: v_conts.len(),
                                },
                            )
                        })?;
                        intersect_and_split::<BoundaryCurveHandle>(
                            k,
                            uv_curve,
                            interval,
                            Point3::new(0.0, knot, 0.0),
                            Vec3::new(0.0, 1.0, 0.0),
                            Some(lift_handle),
                            &mut segments,
                        )?;
                    }
                }
            }

            // get UVCurve knots and associated continuities (SER: checked; default
            // angle SM_CONTINUITY_ANGLE)
            let (knots, _) = uv_curve.knots(k, None)?;
            let (_, curve_conts) = uv_curve.calculate_continuities(k, CONTINUITY_ANGLE)?;

            // for every curve knot: the projected 3D curve's C0 break points
            for (j, c) in curve_conts.iter().enumerate() {
                if ct(*c) < ct(ContinuityType::C1) {
                    break_params.push(*knots.get(j).ok_or_else(|| {
                        SolidError::surface(
                            OP_LIFT,
                            SurfaceFailure::KnotsAndContinuitiesDisagree {
                                knots: knots.len(),
                                continuities: curve_conts.len(),
                            },
                        )
                    })?);
                }
            }
        }

        // (not upstream, #33282) the caller's breaks, but none within `EFF_ZERO_SQRT` of a
        // break already there, all in order
        if !extra_breaks.is_empty() {
            for &b in extra_breaks {
                if !break_params.iter().any(|&x| (x - b).abs() <= EFF_ZERO_SQRT) {
                    break_params.push(b);
                }
            }
            break_params.sort_by(f64::total_cmp);
        }

        let surface = self.clone_for_evaluation()?;

        let mut curves_3d: Vec<Curve> = Vec::new();

        // For each segment in list trace the curve
        for pair in segments.windows(2) {
            let [s0, s1] = pair else {
                continue;
            };
            // get this segment's interval
            let ivl = Extent1d::from_min_max(*s0, *s1);

            // Remove any break parameters which are outside of domain (SER: checked)
            let mut ivl_breaks = break_params.clone();
            set_up_breaks(&mut ivl_breaks, &ivl)?;

            // skip very small segments
            if ivl_breaks.len() < 2 {
                continue;
            }

            // the UV curve point and (non-zero) tangent just inside the segment
            // (SER: checked)
            let pv = uv_curve.evaluate(k, ivl.min() + EFF_ZERO_SQRT, 1, true, true)?;
            let (Some(p0), Some(p1)) = (pv.first(), pv.get(1)) else {
                return Err(SolidError::surface(
                    OP_LIFT,
                    SurfaceFailure::Defect {
                        why: "the UV curve's evaluation returned no point or first \
                              derivative, though it returns the derivatives 0..=1 asked of it",
                    },
                ));
            };
            let pnt = Point2::new(p0.x, p0.y);
            let vec = Vec2::new(p1.x, p1.y);

            // get surface domain enclosing pnt that is at least SM_CT_C1 continuous
            let seg_domain = self.domain_with_continuity(k, ContinuityType::C1, pnt, vec)?;

            // If we don't get some sort of a domain then error out.
            if seg_domain.size().length_squared() < EFF_ZERO_SQ {
                return Err(SolidError::surface(
                    OP_LIFT,
                    SurfaceFailure::NoContinuousDomain,
                ));
            }

            // define 3DCurve = SmCrvOnSurf(segment, thisSurface)
            let mut trace = CrvOnSurf::new(
                k,
                uv_curve.clone_for_evaluation()?,
                surface.clone_for_evaluation()?,
                Some(seg_domain),
                0,
            )?;

            // Check for degenerate curve segment (SER: checked)
            let pnt1 = trace.evaluate_point(k, ivl.min())?;
            let mut degenerate = true;

            // check 10 sample points until 1 is found that is more than tol dist from
            // begin point
            for ii in 1..=10_u32 {
                // (SER: checked)
                let pnt2 = trace.evaluate_point(k, ivl.evaluate(f64::from(ii) / 10.0))?;
                if pnt2.distance(pnt1) > approx_tol_3d / 100.0 {
                    degenerate = false;
                    break;
                }
            }

            // skip degenerate curves
            if degenerate {
                continue;
            }

            // approximate the trace with a 3D BSplineCurve to approx_tol_3d
            let (curve, max_dist) =
                trace.approximate_curve(k, &ivl_breaks, approx_tol_3d, match_parameterization)?;
            max_approx_dev = max2(max_approx_dev, max_dist);

            // save lifted curve approximations
            curves_3d.push(Curve::from(curve));
        }

        // set output based on the number of lifted segments
        let curve = match curves_3d.len() {
            // signal error
            0 => return Err(SolidError::surface(OP_LIFT, SurfaceFailure::NothingLifted)),
            // output = 1 lifted BSpline approximation curve
            1 => match curves_3d.pop().map(Curve::into_kind) {
                Some(CurveKind::BSpline(b)) => b,
                _ => {
                    return Err(SolidError::surface(
                        OP_LIFT,
                        SurfaceFailure::Defect {
                            why: "the one lifted curve is not a B-spline, though each \
                                  segment's approximation is one",
                        },
                    ))
                }
            },
            // output = 1 composite curve (IsClosed default tolerance 0.0)
            _ => {
                let closed = uv_curve.is_closed(k, interval, 0.0)?;
                let mut composite = CompositeCurve::with_curves(3, curves_3d, closed, None, None)?;
                // (SER: checked)
                composite.make_composite_nurb()?
            }
        };

        Ok(LiftedCurve {
            curve: Curve::from(curve),
            max_approx_dev,
        })
    }
}

/// Exact affine lift of a 2D [`BSplineCurve`](crate::nurbs::b_spline_curve::BSplineCurve) onto a
/// [`Plane`] over `interval`.
///
/// A plane maps `(u, v)` affinely to `origin + (u * uv_scale.x) * x_axis + (v * uv_scale.y) *
/// y_axis`, clamped to `plane.evaluation_domain()` when out-of-bounds evaluation is disabled. For
/// any B-spline curve with finite control points and positive weights (so the curve lies within
/// the convex hull of its control polygon) whose control polygon stays inside the plane's
/// evaluation domain (within `dom.scaled_zero()`), mapping each control point directly through
/// `plane.evaluate_point_fast` gives the exact 3D NURBS curve with zero approximation error,
/// preserving exact rational arcs and parameterization at every scale (#34865).
///
/// Returns `Ok(None)` when the curve cannot take the exact affine path (not a B-spline, missing
/// NURB, interval outside its natural domain, non-positive weights, or control polygon outside a
/// clamping plane's domain), leaving the caller to run the general `CrvOnSurf` approximation.
fn lift_bspline_on_plane(
    k: &Kernel,
    plane: &Plane,
    uv_curve: &Curve,
    interval: &Extent1d,
    approx_tol_3d: f64,
) -> Result<Option<LiftedCurve>> {
    use crate::geom::tol::ScaledZero;
    use crate::nurbs::b_spline_curve::{BSplineCurve, CanonicalData};

    let CurveKind::BSpline(bs) = uv_curve.kind() else {
        return Ok(None);
    };
    if bs.gw_nurb().is_none() {
        return Ok(None);
    }
    let nat = bs.natural_interval();
    if !interval.is_bounded()
        || !interval.min().is_finite()
        || !interval.max().is_finite()
        || interval.min() >= interval.max()
        || !interval.is_contained_by(&nat, EFF_ZERO)
    {
        return Ok(None);
    }

    let mut copy = bs.clone_exact();
    if !interval.are_equal(&nat, EFF_ZERO) {
        let mut ivl = *interval;
        copy.trim(k, &mut ivl, TrimMode::Notify)?;
    }
    let c = copy.canonical()?;
    let rational = copy.is_rational()?;
    if rational && !c.weights.iter().all(|w| w.is_finite() && *w > 0.0) {
        return Ok(None);
    }
    if !c
        .control_points
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite())
    {
        return Ok(None);
    }
    if let Some(dom) = plane.evaluation_domain() {
        let scale = plane.uv_scale();
        let max_scale = max2(max2(scale.x.abs(), scale.y.abs()), 1.0);
        let clamp_budget = if approx_tol_3d.is_finite() && approx_tol_3d > 0.0 {
            approx_tol_3d / (4.0 * max_scale)
        } else {
            0.0
        };
        let uv_tol = max2(dom.scaled_zero(), clamp_budget.min(EFF_ZERO_SQRT / 10.0));
        if !curve_stays_in_domain(k, copy.nurb_ref()?, &dom, uv_tol)? {
            return Ok(None);
        }
    }

    let mut pts_3d = Vec::new();
    for cp in &c.control_points {
        pts_3d.push(plane.evaluate_point_fast(Point2::new(cp.x, cp.y)));
    }
    let lifted = BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: c.degree,
        control_points: &pts_3d,
        form: c.form,
        knot_multiplicities: &c.knot_multiplicities,
        knots: &c.knots,
        knot_type: c.knot_type,
        weights: if rational { Some(&c.weights) } else { None },
        trim: None,
    })?;

    // Match the general lift's degeneracy check so degenerate UV trims still return NothingLifted.
    let lifted_ivl = lifted.natural_interval();
    let pnt1 = lifted.evaluate_point(lifted_ivl.min())?;
    let mut degenerate = true;
    for ii in 1..=10_u32 {
        let pnt2 = lifted.evaluate_point(lifted_ivl.evaluate(f64::from(ii) / 10.0))?;
        if pnt2.distance(pnt1) > approx_tol_3d / 100.0 {
            degenerate = false;
            break;
        }
    }
    if degenerate {
        return Err(SolidError::surface(OP_LIFT, SurfaceFailure::NothingLifted));
    }

    Ok(Some(LiftedCurve {
        curve: Curve::from(lifted),
        max_approx_dev: 0.0,
    }))
}

/// Certifies by Bezier decomposition and de Casteljau convex-hull subdivision that every point
/// of `nurb` lies inside `domain` enlarged by `tol` (matching `uv_piece_in_domain`'s convex-hull
/// proof for rational curves whose tangent-intersection control points extend past `domain` even
/// though the curve stays inside it, such as an extended circular arc tangent to a plane's sides,
/// #34865). Returns `Ok(false)` whenever any point leaves the enlarged domain or the bounded work
/// budget cannot certify containment.
fn curve_stays_in_domain(
    k: &Kernel,
    nurb: &crate::nurbs::crv_basic::Curve,
    domain: &Extent2d,
    tol: f64,
) -> Result<bool> {
    use crate::nurbs::math::NOW;

    const MAX_DEPTH: u32 = 24;
    const MAX_VISITED: usize = 8192;

    let p = nurb.degree();
    let mut stack = Vec::new();
    for seg in nurb.decompose_bez()?.into_iter().rev() {
        stack.push((seg.cpts().to_vec(), 0_u32));
    }
    let lo_d = domain.min();
    let hi_d = domain.max();
    let mut visited = 0_usize;
    while let Some((pw, depth)) = stack.pop() {
        k.check_cancelled(OP_LIFT)?;
        visited += 1;
        for q in [pw.first(), pw.last()].into_iter().flatten() {
            let e = q.to_euclid();
            if !domain.contains_point(Point2::new(e.x, e.y), tol) {
                return Ok(false);
            }
        }
        if pw.iter().any(|c| c.w != NOW && c.w <= 0.0) {
            return Ok(false);
        }
        let mut lo_x = f64::INFINITY;
        let mut lo_y = f64::INFINITY;
        let mut hi_x = f64::NEG_INFINITY;
        let mut hi_y = f64::NEG_INFINITY;
        for c in &pw {
            let e = c.to_euclid();
            lo_x = lo_x.min(e.x);
            lo_y = lo_y.min(e.y);
            hi_x = hi_x.max(e.x);
            hi_y = hi_y.max(e.y);
        }
        if lo_x >= lo_d.x - tol
            && hi_x <= hi_d.x + tol
            && lo_y >= lo_d.y - tol
            && hi_y <= hi_d.y + tol
        {
            continue;
        }
        if depth >= MAX_DEPTH || visited >= MAX_VISITED {
            return Ok(false);
        }
        let (left, right) = crate::nurbs::bezier::split(&pw, p, 0.5)?;
        stack.push((right, depth + 1));
        stack.push((left, depth + 1));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::UpstreamFixes;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;

    fn plane(origin: Point3, normal: Vec3) -> Surface {
        Surface::from(Plane::from_normal(origin, normal))
    }

    fn clamped_knots(deg: usize) -> Vec<f64> {
        let mut knots = vec![0.0; deg + 1];
        knots.resize(2 * (deg + 1), 1.0);
        knots
    }

    fn bspline_surface(p: usize, q: usize, rows: &[&[Vec3]]) -> Surface {
        let n = rows.len() - 1;
        let m = rows[0].len() - 1;
        let u_knots = clamped_knots(p);
        let v_knots = clamped_knots(q);
        let pw: Vec<Vec<CPoint>> = rows
            .iter()
            .map(|row| row.iter().copied().map(CPoint::from_point).collect())
            .collect();
        Surface::from(
            BSplineSurface::from_data(
                n,
                m,
                p,
                q,
                u_knots.len() - 1,
                v_knots.len() - 1,
                &pw,
                &u_knots,
                &v_knots,
            )
            .unwrap(),
        )
    }

    /// A lazy UV line (`Line::from_points`, no NURB yet, as upstream's two-point `SmLine`)
    /// on the bilinear patch `S(u, v)` with corners `(0, 0, 0)`, `(0, 4, 0)`, `(4, 0, 0)`,
    /// `(4, 4, 0)` lifts as an iso curve: `u = 1/4` for `v` in `[0, 1]`. Its middle is
    /// `S(1/4, 1/2)`, which is `(1, 2, 0)` or `(2, 1, 0)` by the patch's orientation.
    #[test]
    fn a_lazy_uv_line_lifts_as_an_iso_curve() {
        for fixes in [UpstreamFixes::default(), UpstreamFixes::all()] {
            let k = &Kernel {
                fixes,
                ..Kernel::default()
            };
            let s = bspline_surface(
                1,
                1,
                &[
                    &[Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0)],
                    &[Vec3::new(4.0, 0.0, 0.0), Vec3::new(4.0, 4.0, 0.0)],
                ],
            );
            let uv_line = crate::curve::line::Line::from_points(
                Point3::new(0.25, 0.0, 0.0),
                Point3::new(0.25, 1.0, 0.0),
                2,
            );
            assert!(uv_line.base().gw_nurb().is_none());
            let dom = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
            let lifted = s
                .lift_curve(
                    k,
                    &dom,
                    &Curve::from(uv_line),
                    &Extent1d::from_min_max(0.0, 1.0),
                    1e-6,
                    false,
                )
                .unwrap();
            let mid = lifted.curve.evaluate_point(k, 0.5).unwrap();
            let want = s.evaluate_point(k, Point2::new(0.25, 0.5)).unwrap();
            assert!(mid.distance(want) <= 1e-12, "{mid:?} vs {want:?}");
            assert!(
                mid.distance(Point3::new(1.0, 2.0, 0.0)) <= 1e-12
                    || mid.distance(Point3::new(2.0, 1.0, 0.0)) <= 1e-12,
                "{mid:?}"
            );
        }
    }

    /// #33282: a break that is not a number is refused, before the iso-line shortcut that
    /// would never look at it; finite breaks and none lift the line as before.
    #[test]
    fn a_lift_broken_at_a_non_finite_parameter_is_refused() {
        let k = &Kernel::default();
        let s = bspline_surface(
            1,
            1,
            &[
                &[Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0)],
                &[Vec3::new(4.0, 0.0, 0.0), Vec3::new(4.0, 4.0, 0.0)],
            ],
        );
        let uv_line = Curve::from(crate::curve::line::Line::from_points(
            Point3::new(0.25, 0.0, 0.0),
            Point3::new(0.25, 1.0, 0.0),
            2,
        ));
        let dom = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let lift = |breaks: &[f64]| {
            s.lift_curve_matching_parameterization_breaking_at(
                k, &dom, &uv_line, &ivl, 1e-6, false, breaks,
            )
        };
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(
                matches!(lift(&[0.5, bad]), Err(SolidError::InvalidInput { .. })),
                "{bad}"
            );
        }
        for good in [&[][..], &[0.5][..]] {
            let mid = lift(good).unwrap().curve.evaluate_point(k, 0.5).unwrap();
            let want = s.evaluate_point(k, Point2::new(0.25, 0.5)).unwrap();
            assert!(mid.distance(want) <= 1e-12, "{mid:?} vs {want:?}");
        }
    }

    #[test]
    fn two_perpendicular_planes_meet_on_their_line() {
        let k = &Kernel::default();
        let a = plane(Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let b = plane(Point3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        let dom = Extent2d::from_points(Point2::new(-5.0, -5.0), Point2::new(5.0, 5.0));
        let r = a
            .local_surface_intersect(
                k,
                &dom,
                &b,
                &dom,
                1e-6,
                Point2::new(0.3, 0.2),
                Point2::new(0.1, 0.4),
                &LocalSurfaceIntersectOptions::default(),
            )
            .unwrap()
            .unwrap();
        let p = a.evaluate_point(k, r.uv).unwrap();
        let q = b.evaluate_point(k, r.other_uv).unwrap();
        assert!(p.distance(q) < 1e-6);
        assert!(p.x.abs() < 1e-9 && p.z.abs() < 1e-9);
    }

    #[test]
    fn parallel_guess_normals_give_no_answer() {
        let k = &Kernel::default();
        let a = plane(Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let b = plane(Point3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 1.0));
        let dom = Extent2d::from_points(Point2::new(-5.0, -5.0), Point2::new(5.0, 5.0));
        let r = a
            .local_surface_intersect(
                k,
                &dom,
                &b,
                &dom,
                1e-6,
                Point2::new(0.3, 0.2),
                Point2::new(0.1, 0.4),
                &LocalSurfaceIntersectOptions::default(),
            )
            .unwrap();
        assert!(r.is_none());
    }

    #[test]
    fn wr99_surface1_u_solution_not_lost_on_v_max_retry() {
        // S1(u, v) = (u, 0, v - 1) on [0, 1]^2; S2(u, v) = (u - 0.5, v^2 - 0.25, 0) on
        // [0, 1]^2. From interior guesses with plane normal (1, 0, 0), the 4D Newton
        // solve repeatedly clamps u1 to 0 while v2 converges quadratically toward 0.5,
        // exiting OutOfBounds at sv ~= [0, 1, 0.35, 0.5]. Step 4's Surface 1 U-min
        // boundary solve finds the exact intersection S1(0, 1) == S2(0.5, 0.5) == (0,0,0),
        // setting sv[1] = 1.0 (v1_max). Upstream's unguarded `|| sv[1] == v_max` then
        // runs Surface 1's v = 1 iso-curve (which lies in S2's plane z = 0) and overwrites
        // `found_solution` with `false`; the guarded retry keeps the solution.
        let s1 = bspline_surface(
            1,
            1,
            &[
                &[Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 0.0)],
                &[Vec3::new(1.0, 0.0, -1.0), Vec3::new(1.0, 0.0, 0.0)],
            ],
        );
        let s2 = bspline_surface(
            1,
            2,
            &[
                &[
                    Vec3::new(-0.5, -0.25, 0.0),
                    Vec3::new(-0.5, -0.25, 0.0),
                    Vec3::new(-0.5, 0.75, 0.0),
                ],
                &[
                    Vec3::new(0.5, -0.25, 0.0),
                    Vec3::new(0.5, -0.25, 0.0),
                    Vec3::new(0.5, 0.75, 0.0),
                ],
            ],
        );
        let dom = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let opts = LocalSurfaceIntersectOptions {
            plane_normal: Some(Vec3::new(1.0, 0.0, 0.0)),
            previous_uv: None,
            do_boundary_testing: true,
        };
        let uv_guess = Point2::new(0.1, 0.5);
        let other_uv_guess = Point2::new(0.1, 0.9);

        let k = Kernel::default();
        let hit = s1
            .local_surface_intersect(&k, &dom, &s2, &dom, 1e-6, uv_guess, other_uv_guess, &opts)
            .unwrap()
            .unwrap();
        assert!((hit.uv.x - 0.0).abs() < 1e-9 && (hit.uv.y - 1.0).abs() < 1e-9);
        assert!((hit.other_uv.x - 0.5).abs() < 1e-9 && (hit.other_uv.y - 0.5).abs() < 1e-9);
        assert!(hit.deviation < 1e-9);
        let p1 = s1.evaluate_point(&k, hit.uv).unwrap();
        let p2 = s2.evaluate_point(&k, hit.other_uv).unwrap();
        assert!(p1.distance(p2) < 1e-9);
        assert!(p1.distance(Point3::new(0.0, 0.0, 0.0)) < 1e-9);
    }

    #[test]
    fn wr99_other_surface_max_retries_do_not_clobber_earlier_boundary_hits() {
        let dom = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let opts = LocalSurfaceIntersectOptions {
            plane_normal: Some(Vec3::new(1.0, 0.0, 0.0)),
            previous_uv: None,
            do_boundary_testing: true,
        };
        let k = Kernel::default();

        // Branch 3 (`SmSurface.cpp:27804`, Surface 2 U-max):
        // S1(u, v) = (v, u^2 - 0.25, 0), S2(u, v) = (v - 0.5, 0, u - 1).
        // Surface 1's v = 0 boundary solve succeeds at uv = (0.5, 0), other_uv = (1, 0.5),
        // placing sv[2] = 1.0 (u2_max) where S2's u = 1 iso-curve lies in S1's plane z = 0.
        let s1_b = bspline_surface(
            2,
            1,
            &[
                &[Vec3::new(0.0, -0.25, 0.0), Vec3::new(1.0, -0.25, 0.0)],
                &[Vec3::new(0.0, -0.25, 0.0), Vec3::new(1.0, -0.25, 0.0)],
                &[Vec3::new(0.0, 0.75, 0.0), Vec3::new(1.0, 0.75, 0.0)],
            ],
        );
        let s2_b = bspline_surface(
            1,
            1,
            &[
                &[Vec3::new(-0.5, 0.0, -1.0), Vec3::new(0.5, 0.0, -1.0)],
                &[Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.5, 0.0, 0.0)],
            ],
        );
        let hit_b = s1_b
            .local_surface_intersect(
                &k,
                &dom,
                &s2_b,
                &dom,
                1e-6,
                Point2::new(0.9, 0.1),
                Point2::new(0.5, 0.1),
                &opts,
            )
            .unwrap()
            .unwrap();
        assert!((hit_b.uv.x - 0.5).abs() < 1e-9 && (hit_b.uv.y - 0.0).abs() < 1e-9);
        assert!((hit_b.other_uv.x - 1.0).abs() < 1e-9 && (hit_b.other_uv.y - 0.5).abs() < 1e-9);
        assert!(hit_b.deviation < 1e-9);

        // Branch 4 (`SmSurface.cpp:27826`, Surface 2 V-max):
        // Swap the two surfaces from `wr99_surface1_u_solution_not_lost_on_v_max_retry` so
        // Surface 2's u = 0 solve succeeds with other_uv = (0, 1) (`sv[3] == v2_max`), and
        // Surface 2's v = 1 retry overwrites `found_solution` unless guarded.
        let s1_c = bspline_surface(
            1,
            2,
            &[
                &[
                    Vec3::new(-0.5, -0.25, 0.0),
                    Vec3::new(-0.5, -0.25, 0.0),
                    Vec3::new(-0.5, 0.75, 0.0),
                ],
                &[
                    Vec3::new(0.5, -0.25, 0.0),
                    Vec3::new(0.5, -0.25, 0.0),
                    Vec3::new(0.5, 0.75, 0.0),
                ],
            ],
        );
        let s2_c = bspline_surface(
            1,
            1,
            &[
                &[Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 0.0)],
                &[Vec3::new(1.0, 0.0, -1.0), Vec3::new(1.0, 0.0, 0.0)],
            ],
        );
        let hit_c = s1_c
            .local_surface_intersect(
                &k,
                &dom,
                &s2_c,
                &dom,
                1e-6,
                Point2::new(0.1, 0.9),
                Point2::new(0.1, 0.5),
                &opts,
            )
            .unwrap()
            .unwrap();
        assert!((hit_c.uv.x - 0.5).abs() < 1e-9 && (hit_c.uv.y - 0.5).abs() < 1e-9);
        assert!((hit_c.other_uv.x - 0.0).abs() < 1e-9 && (hit_c.other_uv.y - 1.0).abs() < 1e-9);
        assert!(hit_c.deviation < 1e-9);
    }

    #[test]
    fn wr99_true_max_boundary_solution_still_found_when_prior_checks_miss() {
        // S1(u, v) = (u, 0, v - 1) and S2(u, v) = (u - 0.5, v^2 - 0.25, 0.7 - u) on
        // [0, 1]^2. Newton clamps both u1 -> 0 and v1 -> 1 (OutOfBounds at sv[0]=0, sv[1]=1).
        // S1's u = 0 boundary misses S2 (gap >= 0.14), leaving `found_solution == false`, so
        // the guarded S1 v = 1 max-boundary check still runs and finds the
        // transverse intersection S1(0.2, 1.0) == S2(0.7, 0.5) == (0.2, 0.0, 0.0).
        let s1 = bspline_surface(
            1,
            1,
            &[
                &[Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 0.0)],
                &[Vec3::new(1.0, 0.0, -1.0), Vec3::new(1.0, 0.0, 0.0)],
            ],
        );
        let s2 = bspline_surface(
            1,
            2,
            &[
                &[
                    Vec3::new(-0.5, -0.25, 0.7),
                    Vec3::new(-0.5, -0.25, 0.7),
                    Vec3::new(-0.5, 0.75, 0.7),
                ],
                &[
                    Vec3::new(0.5, -0.25, -0.3),
                    Vec3::new(0.5, -0.25, -0.3),
                    Vec3::new(0.5, 0.75, -0.3),
                ],
            ],
        );
        let dom = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let opts = LocalSurfaceIntersectOptions {
            plane_normal: Some(Vec3::new(1.0, 0.0, 0.0)),
            previous_uv: None,
            do_boundary_testing: true,
        };
        let uv_guess = Point2::new(0.1, 0.5);
        let other_uv_guess = Point2::new(0.1, 0.9);

        let k = Kernel::default();
        let hit = s1
            .local_surface_intersect(&k, &dom, &s2, &dom, 1e-6, uv_guess, other_uv_guess, &opts)
            .unwrap()
            .unwrap();
        assert!((hit.uv.x - 0.2).abs() < 1e-9 && (hit.uv.y - 1.0).abs() < 1e-9);
        assert!((hit.other_uv.x - 0.7).abs() < 1e-9 && (hit.other_uv.y - 0.5).abs() < 1e-9);
        assert!(hit.deviation < 1e-9);
    }

    /// The intersection and lifting failures keep the operation, status and entity of the
    /// bare `Upstream` statuses they replace (a sample); their class is the cause's.
    #[test]
    fn typed_surface_failures_keep_their_upstream_answers() {
        use crate::error::surface::{SolverPart, SurfaceFailure};
        use crate::error::ErrorKind;
        let samples: [(&'static str, SurfaceFailure, i32, ErrorKind); 3] = [
            (
                OP_LSI,
                SurfaceFailure::RecursionPastBound {
                    bound: MAX_RECURSION,
                },
                crate::error::SM_ERR,
                ErrorKind::Failed,
            ),
            (
                OP_SS,
                SurfaceFailure::SolverWithout {
                    part: SolverPart::SurfaceCaches,
                },
                crate::error::SM_ERR_NULL_POINTER,
                ErrorKind::InvalidInput,
            ),
            (
                OP_LIFT,
                SurfaceFailure::NothingLifted,
                crate::error::SM_ERR,
                ErrorKind::Failed,
            ),
        ];
        for (operation, failure, code, kind) in samples {
            let typed = SolidError::surface(operation, failure);
            let before = SolidError::Upstream {
                operation,
                code,
                entity: None,
            };
            assert_eq!(typed.sm_status(), before.sm_status(), "{typed:?}");
            assert_eq!(typed.upstream_status(), Some(code), "{typed:?}");
            assert_eq!(typed.kind(), kind, "{typed:?}");
            assert_eq!(typed.operation(), before.operation(), "{typed:?}");
            assert_eq!(typed.entity(), None, "{typed:?}");
            assert_eq!(typed.is_port_failure(), before.is_port_failure());
            assert_eq!(typed.is_status_answer(), before.is_status_answer());
            assert_eq!(typed.surface_failure(), Some(&failure));
        }
    }

    /// A given plane normal of no length names no plane: the solve runs as with no
    /// normal (across the surfaces' normals) instead of failing on its `Unitize` or, as
    /// upstream, using the arbitrary plane `z` = const that need not cross the answer.
    /// Here that plane would contain the whole intersection line of the two patches.
    #[test]
    fn zero_given_plane_normal_solves_as_no_normal() {
        // s1 in the plane z = 0, s2 in the plane x = 0.5: they cross along x = 0.5, z = 0
        let s1 = bspline_surface(
            1,
            1,
            &[
                &[Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
                &[Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0)],
            ],
        );
        let s2 = bspline_surface(
            1,
            1,
            &[
                &[Vec3::new(0.5, 0.0, -1.0), Vec3::new(0.5, 1.0, -1.0)],
                &[Vec3::new(0.5, 0.0, 1.0), Vec3::new(0.5, 1.0, 1.0)],
            ],
        );
        let dom = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let k = Kernel::default();
        let solve = |plane_normal| {
            s1.local_surface_intersect(
                &k,
                &dom,
                &s2,
                &dom,
                1e-6,
                Point2::new(0.4, 0.3),
                Point2::new(0.45, 0.35),
                &LocalSurfaceIntersectOptions {
                    plane_normal,
                    previous_uv: None,
                    do_boundary_testing: false,
                },
            )
            .unwrap()
        };
        let zero = solve(Some(Vec3::new(0.0, 0.0, 0.0))).unwrap();
        let none = solve(None).unwrap();
        assert_eq!(zero.uv, none.uv);
        assert_eq!(zero.other_uv, none.other_uv);
        // the answer lies on both planes
        let p1 = s1.evaluate_point(&k, zero.uv).unwrap();
        let p2 = s2.evaluate_point(&k, zero.other_uv).unwrap();
        assert!((p1.x - 0.5).abs() <= 1e-9 && p1.z.abs() <= 1e-9, "{p1:?}");
        assert!(p1.distance(p2) <= 1e-9, "{p1:?} {p2:?}");
    }

    /// A roof: two planes meeting at a C0 crease, `S(u, v) = (2u, v, 1 - |2u - 1|)` over
    /// `[0, 1]²`, degree 1 in both directions with the interior u knot 1/2.
    fn roof() -> Surface {
        let row = |x: f64, z: f64| vec![CPoint::new(x, 0.0, z, 1.0), CPoint::new(x, 1.0, z, 1.0)];
        Surface::from(
            BSplineSurface::from_data(
                2,
                1,
                1,
                1,
                4,
                3,
                &[row(0.0, 0.0), row(1.0, 1.0), row(2.0, 0.0)],
                &[0.0, 0.0, 0.5, 1.0, 1.0],
                &[0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
        )
    }

    /// `LiftCurve` across the crease of [`roof`] during a Boolean operation, when the
    /// surface's cache has no tree and empty continuity arrays (upstream reads those: the
    /// curve is not split at the crease, and the fit refines towards it and reports a
    /// deviation of about 1.7e-4, beyond the tolerance): the lift reads the surface's own
    /// continuities, the UV line is split at u = 1/2 (`intersect_and_split`), the fit is
    /// within the tolerance, the lifted curve lies on the roof (the distance of a point to the
    /// roof is at most `|z - (1 - |x - 1|)| / √2`), passes over the ridge at
    /// `S(1/2, 1/2) = (1, 1/2, 1)`, and is the same curve whatever ran before: lifted
    /// outside a Boolean operation, after a tree build, or after the arrays were asked
    /// for (#20054).
    #[test]
    fn lift_curve_splits_at_a_crease_on_a_cache_without_tree() {
        use crate::surface::surface::p1::get_surface_cache;
        let tol = 1e-6;
        let dom = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let uv_line = Curve::from(crate::curve::line::Line::from_points(
            Point3::new(0.1, 0.2, 0.0),
            Point3::new(0.9, 0.8, 0.0),
            2,
        ));
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let lift = |k: &Kernel, s: &Surface| {
            s.lift_curve(k, &dom, &uv_line, &interval, tol, false)
                .unwrap()
        };

        // during a Boolean operation the surface's cache has no tree and no arrays
        let mut k = Kernel::default();
        k.context.set_doing_boolean(true);
        let s = roof();
        let cache = get_surface_cache::<()>(&k, &s, None).unwrap();
        assert!(cache.tree().is_none());
        assert!(cache.u_continuities().is_empty());
        let treeless = lift(&k, &s);
        assert!(
            treeless.max_approx_dev <= tol,
            "the fit is {:e} off",
            treeless.max_approx_dev
        );

        // the lifted curve lies on the roof and runs over its ridge
        let curve = &treeless.curve;
        let ivl = curve.natural_interval();
        let mut nearest_ridge = f64::INFINITY;
        for i in 0..=1000 {
            let p = curve
                .evaluate_point(&k, ivl.evaluate(f64::from(i) / 1000.0))
                .unwrap();
            let off = (p.z - (1.0 - (p.x - 1.0).abs())).abs() / 2.0_f64.sqrt();
            assert!(off <= tol, "{p:?} is {off:e} off the roof");
            nearest_ridge = nearest_ridge.min(p.distance(Point3::new(1.0, 0.5, 1.0)));
        }
        assert!(
            nearest_ridge <= 1e-3,
            "the lift cuts the ridge by {nearest_ridge:e}"
        );
        let ends = [ivl.min(), ivl.max()].map(|t| curve.evaluate_point(&k, t).unwrap());
        let want = [(0.1, 0.2), (0.9, 0.8)]
            .map(|(u, v)| roof().evaluate_point(&k, Point2::new(u, v)).unwrap());
        for (got, want) in ends.iter().zip(&want) {
            assert!(got.distance(*want) <= tol, "{got:?} vs {want:?}");
        }

        // the same curve under every other history
        let same = |other: &LiftedCurve| {
            assert_eq!(
                format!("{:?}", other.curve),
                format!("{:?}", treeless.curve)
            );
            assert_eq!(other.max_approx_dev, treeless.max_approx_dev);
        };
        k.context.set_doing_boolean(false);
        same(&lift(&k, &roof()));
        let built = roof();
        get_surface_cache::<()>(&k, &built, None)
            .unwrap()
            .get_tree(&k)
            .unwrap();
        k.context.set_doing_boolean(true);
        same(&lift(&k, &built));
        let asked = roof();
        asked.continuities(&k).unwrap();
        same(&lift(&k, &asked));
    }

    /// `LiftCurve` of one UV line on a biquadratic bump, `S(u, v) = (2u, 2v, 4uv(1 - u)(1 - v))`
    /// over `[0, 1]²`, at three parameter speeds: the line from `(0.1, 0.2)` along
    /// `(0.7, 0.5)·f` over `[0, 1/f]`, `f` in `1e-3`, `1`, `1e3`, is the same segment from
    /// `(0.1, 0.2)` to `(0.8, 0.7)` each time, and the line's natural interval is `[0, 1]`
    /// each time. The lift is within the tolerance at every speed (#21657): the bump is the
    /// graph of `g(x, y) = x(2 - x)y(2 - y)/4`, so a lifted point `p` lies at most
    /// `|p.z - g(p.x, p.y)|` from it. The fit's shortest tested span was 1/1500 of the
    /// curve's natural interval, not of the interval being fitted, so at `f = 1e3` every
    /// span after the first halving was accepted untested.
    #[test]
    fn lift_curve_is_within_the_tolerance_at_any_parameter_speed() {
        let row = |x: f64, z: f64| {
            vec![
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(x, 1.0, z),
                Vec3::new(x, 2.0, 0.0),
            ]
        };
        let rows = [row(0.0, 0.0), row(1.0, 1.0), row(2.0, 0.0)];
        let bump = bspline_surface(2, 2, &[&rows[0], &rows[1], &rows[2]]);
        let off = |p: Point3| (p.z - p.x * (2.0 - p.x) * p.y * (2.0 - p.y) / 4.0).abs();
        let k = Kernel::default();
        let tol = 1e-6;
        let dom = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        for f in [1e-3, 1.0, 1e3] {
            let uv_line = Curve::from(crate::curve::line::Line::from_points(
                Point3::new(0.1, 0.2, 0.0),
                Point3::new(0.1 + 0.7 * f, 0.2 + 0.5 * f, 0.0),
                2,
            ));
            let interval = Extent1d::from_min_max(0.0, 1.0 / f);
            let lifted = bump
                .lift_curve(&k, &dom, &uv_line, &interval, tol, false)
                .unwrap();
            assert!(
                lifted.max_approx_dev <= tol,
                "f = {f:e}: the fit reports {:e}",
                lifted.max_approx_dev
            );
            let curve = &lifted.curve;
            let ivl = curve.natural_interval();
            for i in 0..=1000 {
                let p = curve
                    .evaluate_point(&k, ivl.evaluate(f64::from(i) / 1000.0))
                    .unwrap();
                assert!(
                    off(p) <= tol,
                    "f = {f:e}: {p:?} is {:e} off the bump",
                    off(p)
                );
            }
            let ends = [ivl.min(), ivl.max()].map(|t| curve.evaluate_point(&k, t).unwrap());
            let want = [(0.1, 0.2), (0.8, 0.7)]
                .map(|(u, v)| bump.evaluate_point(&k, Point2::new(u, v)).unwrap());
            for (got, want) in ends.iter().zip(&want) {
                assert!(got.distance(*want) <= tol, "f = {f:e}: {got:?} vs {want:?}");
            }
        }
    }
    /// A biquadratic dome over `[0, 1]²`: the corners and edge midpoints at height 0,
    /// the middle control point at height 1, not periodic in either direction.
    fn dome() -> Surface {
        let row = |x: f64, z: f64| {
            vec![
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(x, 1.0, z),
                Vec3::new(x, 2.0, 0.0),
            ]
        };
        let rows = [row(0.0, 0.0), row(1.0, 1.0), row(2.0, 0.0)];
        bspline_surface(2, 2, &[&rows[0], &rows[1], &rows[2]])
    }

    /// The dome's polynomial at `(u, v)`, which its evaluation continues past `[0, 1]²` when
    /// out-of-bounds evaluation is enabled: `(2u, 2v, 4 c(u) c(v))` with `c(t) = t (1 - t)`
    /// (the middle control point at height 1, every other at height 0).
    fn dome_point(u: f64, v: f64) -> Point3 {
        Point3::new(2.0 * u, 2.0 * v, 4.0 * u * (1.0 - u) * v * (1.0 - v))
    }

    /// `LiftCurve` of a UV segment off its surface's domain is the same whatever the speed
    /// of its parameterisation (#20239): the segment from `(1.2, 0.2)` to `(1.8, 0.9)`,
    /// parameterised with its derivative scaled by `f` in `1e-3` and `1` (and run the
    /// other way), keeps `u > 1`, beside the dome's domain `[0, 1]²`, on the dome
    /// with out-of-bounds evaluation enabled, which continues the dome's polynomial
    /// ([`dome_point`]) there. Every lift is within the tolerance, its ends are the
    /// polynomial's points and its samples lie on the polynomial. Before the fix the
    /// segment's continuity domain collapsed to the edge `u = 1` (`[1, 1] x [0, 1]`, the
    /// end knot compared with the derivative's component); `LiftCurve` still lifted it
    /// there, as its zero-width domain keeps a positive size, so this test is coverage of
    /// the lift through the new span, not the regression test (that is
    /// `domain_with_continuity_off_the_domain_is_the_span_next_to_the_point`, p1). A segment just past the edge (by `2e-6`, rounding of a
    /// trim) and one inside are lifted in the same way. (At `f = 1e3` the continuity
    /// domain is the same too, as `domain_with_continuity_off_the_domain_is_the_span_next_to_the_point`
    /// checks, but `ApproximateCurve` accepts a span of the 1e-3-long interval at
    /// `2.7e-3` from the curve, as it does on main: a separate dependence on the
    /// parameter's scale, tangency-labs/solidcraft#21657.)
    #[test]
    fn lift_curve_off_the_domain_is_the_same_whatever_the_speed() {
        let k = Kernel::default();
        let mut s = dome();
        let SurfaceKind::BSpline(b) = s.kind_mut() else {
            unreachable!()
        };
        *b.out_of_bounds_enabled_mut() = true;
        let tol = 1e-6;
        let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
        // the segment from `a` to `b`, its derivative `(b - a) f`
        let line = |a: (f64, f64), b: (f64, f64), f: f64| {
            let to = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
            (
                Curve::from(crate::curve::line::Line::from_points(
                    Point3::new(a.0, a.1, 0.0),
                    Point3::new(to.0, to.1, 0.0),
                    2,
                )),
                Extent1d::from_min_max(0.0, 1.0 / f),
            )
        };
        let lift = |a: (f64, f64), b: (f64, f64), f: f64| {
            let (uv, ivl) = line(a, b, f);
            let lifted = s
                .lift_curve(&k, &dom, &uv, &ivl, tol, false)
                .unwrap_or_else(|e| panic!("{a:?} -> {b:?}, f = {f:e}: {e:?}"));
            assert!(lifted.max_approx_dev <= tol, "{:e}", lifted.max_approx_dev);
            let ivl = lifted.curve.natural_interval();
            let ends = [
                lifted.curve.evaluate_point(&k, ivl.min()).unwrap(),
                lifted.curve.evaluate_point(&k, ivl.max()).unwrap(),
            ];
            for (p, q) in ends
                .iter()
                .zip([dome_point(a.0, a.1), dome_point(b.0, b.1)])
            {
                assert!(p.distance(q) <= tol, "{p:?} {q:?}");
            }
            for i in 0..=16 {
                let p = lifted
                    .curve
                    .evaluate_point(&k, ivl.evaluate(f64::from(i) / 16.0))
                    .unwrap();
                let on = dome_point(p.x / 2.0, p.y / 2.0);
                assert!((p.z - on.z).abs() <= 4.0 * tol, "{p:?} {on:?}");
            }
        };
        let (a, b) = ((1.2, 0.2), (1.8, 0.9));
        for f in [1e-3, 1.0] {
            lift(a, b, f);
            lift(b, a, f);
        }
        lift((1.0 + 2e-6, 0.2), (1.0 + 3e-6, 0.8), 1.0);
        lift((0.1, 0.2), (0.8, 0.7), 1.0);
    }

    /// A lift off the domain follows the surface's own evaluation there (#20239 review):
    /// on the planar patch `S(u, v) = (u, v, 0)` over `[0, 1]²` the segment from `(3, 0)`
    /// to `(4, 1)` lifts, with the patch's clamped evaluation, onto its edge `u = 1`
    /// (`x = 1`); with out-of-bounds evaluation enabled, onto the plane, `x` from 3 to 4;
    /// and on an analytic plane past its domain's sentinel, onto the plane. None is
    /// refused.
    #[test]
    fn lift_curve_off_the_domain_follows_the_surface_s_evaluation() {
        let k = Kernel::default();
        let row = |x: f64| vec![Vec3::new(x, 0.0, 0.0), Vec3::new(x, 1.0, 0.0)];
        let (r0, r1) = (row(0.0), row(1.0));
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let tol = 1e-6;
        let at = |u0: f64, u1: f64| {
            Curve::from(crate::curve::line::Line::from_points(
                Point3::new(u0, 0.0, 0.0),
                Point3::new(u1, 1.0, 0.0),
                2,
            ))
        };
        let xs = |lifted: &LiftedCurve| {
            let ivl = lifted.curve.natural_interval();
            [ivl.min(), ivl.max()].map(|t| {
                let p = lifted.curve.evaluate_point(&k, t).unwrap();
                assert!(p.z.abs() <= tol, "{p:?}");
                p.x
            })
        };
        let clamped = bspline_surface(1, 1, &[&r0, &r1]);
        let dom = clamped.natural_uv_domain_with_nurb(&k).unwrap();
        let lifted = clamped
            .lift_curve(&k, &dom, &at(3.0, 4.0), &interval, tol, false)
            .unwrap();
        for x in xs(&lifted) {
            assert!((x - 1.0).abs() <= tol, "{x}");
        }
        let mut open = bspline_surface(1, 1, &[&r0, &r1]);
        let SurfaceKind::BSpline(b) = open.kind_mut() else {
            unreachable!()
        };
        *b.out_of_bounds_enabled_mut() = true;
        let lifted = open
            .lift_curve(&k, &dom, &at(3.0, 4.0), &interval, tol, false)
            .unwrap();
        assert!(lifted.max_approx_dev <= tol, "{:e}", lifted.max_approx_dev);
        let [x0, x1] = xs(&lifted);
        assert!(
            (x0 - 3.0).abs() <= tol && (x1 - 4.0).abs() <= tol,
            "{x0} {x1}"
        );
        let flat = plane(Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let pdom = flat.natural_uv_domain_with_nurb(&k).unwrap();
        let far = pdom.max().x;
        assert!(flat
            .lift_curve(&k, &pdom, &at(far + 1.0, far + 2.0), &interval, tol, false)
            .is_ok());
    }

    /// `LiftCurve` with the continuity checks skipped, during a Boolean operation, on a
    /// curve-bounded surface over the roof (and one nested in another) is the lift on the
    /// bare roof: the segment's continuity domain is the basis's (#20054). With the
    /// checks on, the lift still fails as before, at the kind's knot query.
    #[test]
    fn lift_curve_skipping_checks_on_a_curve_bounded_surface_is_the_basis_s() {
        use crate::surface::curve_bounded_surface::CurveBoundedSurface;
        let bounded = |b: Surface| {
            Surface::from(CurveBoundedSurface::new(b, Vec::new(), Vec::new(), true).unwrap())
        };
        let tol = 1e-6;
        let dom = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let uv_line = Curve::from(crate::curve::line::Line::from_points(
            Point3::new(0.1, 0.2, 0.0),
            Point3::new(0.4, 0.8, 0.0),
            2,
        ));
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let mut k = Kernel::default();
        k.context.set_doing_boolean(true);
        let want = roof()
            .lift_curve(&k, &dom, &uv_line, &interval, tol, true)
            .unwrap();
        for s in [bounded(roof()), bounded(bounded(roof()))] {
            let got = s
                .lift_curve(&k, &dom, &uv_line, &interval, tol, true)
                .unwrap();
            assert_eq!(format!("{:?}", got.curve), format!("{:?}", want.curve));
            assert_eq!(got.max_approx_dev, want.max_approx_dev);
            assert_eq!(
                format!(
                    "{:?}",
                    s.lift_curve(&k, &dom, &uv_line, &interval, tol, false)
                ),
                format!(
                    "{:?}",
                    Err::<LiftedCurve, _>(crate::surface::surface::p2::base_knots().unwrap_err())
                )
            );
        }
    }

    /// `lift_curve_matching_parameterization` keeps `||lifted(t) - surface(uv(t))|| <= tol`
    /// at every parameter `t`, even when the UV curve is a non-iso degree-3 spline along a
    /// curved torus meridian where geometric-only fitting drifts tangentially past `tol`
    /// (SolidCraft #32413).
    #[test]
    fn lift_curve_matching_parameterization_keeps_torus_meridian_paired() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::surface::torus::{Torus, TorusOptions};

        let k = Kernel::default();
        let placement = Axis2Placement::new(
            Point3::new(0.0, 0.0, 12.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let torus = Surface::from(
            Torus::create_canonical(&k, &placement, 6.0, 2.0, TorusOptions::default(), None)
                .unwrap(),
        );
        let dom = torus.natural_uv_domain_with_nurb(&k).unwrap();
        let v_ivl = dom.v_interval();

        // Cubic B-spline running along u = dom.min().x across the torus meridian with a
        // slightly non-linear parameterisation, bypassing the degree-1 iso shortcut.
        let v0 = v_ivl.min();
        let v1 = v_ivl.max();
        let dv = v1 - v0;
        let pts = [
            CPoint::from_point(Point3::new(dom.min().x, v0, 0.0)),
            CPoint::from_point(Point3::new(dom.min().x, v0 + 0.28 * dv, 0.0)),
            CPoint::from_point(Point3::new(dom.min().x, v0 + 0.72 * dv, 0.0)),
            CPoint::from_point(Point3::new(dom.min().x, v1, 0.0)),
        ];
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let uv_bs = BSplineCurve::from_data(2, 3, 7, 3, &pts, &knots).unwrap();
        let uv_curve = Curve::from(uv_bs);
        let ivl = uv_curve.natural_interval();
        let tol = 3.3e-6;

        let lifted = torus
            .lift_curve_matching_parameterization(&k, &dom, &uv_curve, &ivl, tol, false)
            .unwrap();
        let mut worst = 0.0_f64;
        for i in 0..=200 {
            let t = ivl.evaluate(f64::from(i) / 200.0);
            let uv = uv_curve.evaluate_point(&k, t).unwrap();
            let on_surf = torus.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
            let on_curve = lifted.curve.evaluate_point(&k, t).unwrap();
            worst = worst.max(on_surf.distance(on_curve));
        }
        assert!(
            worst <= tol,
            "parametric mismatch {worst:e} exceeded tol {tol:e}"
        );
    }

    /// Lifting a 2D rational quadratic quarter-circle B-spline onto a `Plane` maps its control
    /// points affinely with zero approximation error, preserving degree 2, rational weights, and
    /// exact parameterization at large scales (`s = 200000`), while a B-spline whose control
    /// polygon leaves a clamping plane's domain still falls back to the clamping path (#34865).
    #[test]
    fn lift_curve_on_plane_preserves_exact_rational_arc_and_clamps_outside_domain() {
        use crate::nurbs::b_spline_curve::{
            BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
        };

        let k = Kernel::default();
        k.caches.exact_plane_lift.set(true);
        let s = 200_000.0_f64;
        let r = s * 0.5;
        let dom = Extent2d::from_bounds(0.0, 0.0, s, s);
        let z = 20_000.0_f64;
        let surf = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, z),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        let w = 0.5_f64.sqrt();
        let uv_arc = BSplineCurve::create_canonical(&CanonicalData {
            dim: 2,
            degree: 2,
            control_points: &[
                Point3::new(s, r, 0.0),
                Point3::new(s, s, 0.0),
                Point3::new(r, s, 0.0),
            ],
            form: BSplineCurveForm::CircularArc,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 0.25],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, w, 1.0]),
            trim: None,
        })
        .unwrap();
        let uv_curve = Curve::from(uv_arc);
        let ivl = uv_curve.natural_interval();

        let lifted = surf
            .lift_curve_matching_parameterization(&k, &dom, &uv_curve, &ivl, 1e-5, false)
            .unwrap();
        assert_eq!(lifted.max_approx_dev, 0.0);
        let CurveKind::BSpline(bs) = lifted.curve.kind() else {
            panic!("expected exact BSplineCurve from plane lift");
        };
        assert_eq!(bs.degree().unwrap(), 2);
        assert_eq!(bs.number_control_points().unwrap(), 3);
        assert!(bs.is_rational().unwrap());
        for i in 0..=20 {
            let t = ivl.evaluate(f64::from(i) / 20.0);
            let uv = uv_curve.evaluate_point(&k, t).unwrap();
            let got = lifted.curve.evaluate_point(&k, t).unwrap();
            let want = Point3::new(uv.x, uv.y, z);
            assert!(
                got.distance(want) <= 1e-9,
                "t={t}: got {got:?}, want {want:?}"
            );
        }

        // Rotated 90° rational arc from -45° to +45° tangent to u = s: its middle control point
        // sits at u = r + r * sqrt(2) > s, outside the domain, while every point of the arc lies
        // inside [0, s]^2. Bezier convex-hull subdivision certifies it for the exact affine lift.
        let half = r * w;
        let uv_rotated = BSplineCurve::create_canonical(&CanonicalData {
            dim: 2,
            degree: 2,
            control_points: &[
                Point3::new(r + half, r - half, 0.0),
                Point3::new(r + r * 2.0_f64.sqrt(), r, 0.0),
                Point3::new(r + half, r + half, 0.0),
            ],
            form: BSplineCurveForm::CircularArc,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, w, 1.0]),
            trim: None,
        })
        .unwrap();
        let rot_curve = Curve::from(uv_rotated);
        let rot_ivl = rot_curve.natural_interval();
        let lifted_rot = surf
            .lift_curve_matching_parameterization(&k, &dom, &rot_curve, &rot_ivl, 1e-5, false)
            .unwrap();
        assert_eq!(lifted_rot.max_approx_dev, 0.0);
        let CurveKind::BSpline(rot_bs) = lifted_rot.curve.kind() else {
            panic!("expected exact BSplineCurve from rotated arc plane lift");
        };
        assert_eq!(rot_bs.degree().unwrap(), 2);
        assert_eq!(rot_bs.number_control_points().unwrap(), 3);
        assert!(rot_bs.is_rational().unwrap());

        // Control polygon outside a clamping plane's domain must still clamp to the boundary.
        let small_dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let clamping = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &small_dom,
        ));
        let outside = BSplineCurve::create_canonical(&CanonicalData {
            dim: 2,
            degree: 2,
            control_points: &[
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(3.0, 0.5, 0.0),
                Point3::new(2.0, 1.0, 0.0),
            ],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let outside_curve = Curve::from(outside);
        let outside_ivl = outside_curve.natural_interval();
        let clamped = clamping
            .lift_curve(&k, &small_dom, &outside_curve, &outside_ivl, 1e-6, false)
            .unwrap();
        for t in [0.0, 0.5, 1.0] {
            let p = clamped.curve.evaluate_point(&k, t).unwrap();
            assert!((p.x - 1.0).abs() <= 1e-6, "expected clamped x=1, got {p:?}");
        }
    }
}
