//! The advanced surface/surface intersector (`SmAdvSurfaceIntersector`): the
//! basic intersector plus the tangency and singularity handling (the Dupin
//! indicatrix of both surfaces at a point where their normals are parallel) and a
//! global solve that finds interior intersection loops (one start point per
//! intersecting leaf pair).
//!
//! Upstream: `source/SMLib/src/SmAdvSurfaceIntersector.cpp`,
//! `source/SMLib/inc/SmAdvSurfaceIntersector.h`.
//!
//! | Rust                                                     | Upstream                                          |
//! |----------------------------------------------------------|---------------------------------------------------|
//! | [`AdvSurfaceIntersector`], [`AdvSurfaceIntersector::new`] | `SmAdvSurfaceIntersector`, its constructor       |
//! | `Drop` (implicit)                                        | `~SmAdvSurfaceIntersector`                        |
//! | [`AdvSurfaceIntersector::set_surface_caches`]            | `pSC->GetTree()`, `m_apTrees[i]` of `SmSurfaceIntersector::Intersect` |
//! | `add_sing_dir` (private)                                 | `sm_AddSingDir` (static)                          |
//! | [`AdvSurfaceIntersector::compute_singularity_point`], [`AdvSurfaceIntersector::compute_singularity_point_on`] | `ComputeSingularityPoint` |
//! | [`AdvSurfaceIntersector::make_dupin`], [`Dupin`]         | `MakeDupin`                                       |
//! | [`AdvSurfaceIntersector::find_interior_curves`], [`InteriorCurves`] | `FindInteriorCurves`                   |
//! | [`GlobalSolve::solve_branch`] (impl)                     | `SolveBranch`                                     |
//! | [`GlobalSolve::local_solve`] (impl)                      | `LocalSolve`                                      |
//! | [`AdvSurfaceIntersector::branch_is_gauss_separate`]      | `BranchIsGaussSeparate`                           |
//! | `find_largest_non_leaf` (private)                        | `sm_FindLargestNonLeaf` (static)                  |
//! | [`GlobalSolve::find_best_subdivision_node`] (impl)       | `FindBestSubdivisionNode`                         |
//! | [`AdvSurfaceIntersector::is_kind_of`], [`TYPE`]          | `IsKindOf`, `SmAdvSurfaceIntersector_TYPE`        |
//! | [`NoSurfaceHandle`]                                      | (none: the handle type of an intersector without caches) |
//!
//! Deviations:
//! - **Singular directions (#2695).** `sm_AddSingDir` merges only directions that are the same
//!   one, not upstream's `0.9`, which took branches closer than 25.8 degrees for one.
//! - **Dupin bottom axis (WR-69).** The bottom hyperbola's second axis is
//!   `1/sqrt(abs(k1))`, matching its conjugate top branch; upstream uses `k2` for both.
//! - **Bases.** The `SmSurfaceIntersector` base is the field
//!   [`AdvSurfaceIntersector::base`] and the `SmGlobalSolver` base the field
//!   [`AdvSurfaceIntersector::solver`], initialised as the `SmSurfaceIntersector`
//!   constructor sets it (operation `SM_SO_INTERSECT`, `SM_SR_NODES`, two trees,
//!   four variables, zero tolerance). The virtual solver hooks are the
//!   [`GlobalSolve`] implementation; `SmSurfaceIntersector::SolveBranch` (not
//!   overridden by that class) is [`crate::geom::global_solver::solve_branch`].
//! - **Trees and node data.** Upstream reaches a node's `SmBezierPatch` through
//!   `m_pData` and its surface through the tree's owner (asserted to be
//!   `m_cpSurface[i]`). Here the trees are those of the two surface caches given to
//!   [`AdvSurfaceIntersector::set_surface_caches`]; a node's patch is read from its
//!   cache and its surface is [`SurfaceIntersector::surface`].
//!   [`AdvSurfaceIntersector::set_surface_caches`] asks each cache for its tree
//!   ([`SurfaceCache::get_tree`], which builds a missing one) as
//!   `SmSurfaceIntersector::Intersect` does; a one-cache slice is the cache of both
//!   surfaces (same surface: `GetTree` runs on it twice, as upstream). Without caches
//!   the nodes have no data (`NER`, `SM_ERR_NULL_POINTER`).
//! - **Polar boxes.** `BranchIsGaussSeparate` builds a missing polar box lazily
//!   (`GetPolarBox`); the caches are shared here, so a missing box is built without
//!   storing it ([`SurfaceCache::polar_box_unstored`]; the values are the same). (`SolveBranch` resets
//!   `m_bSeperateGaussMaps` to `TRUE` on entry, so it never calls it.)
//! - **Points.** `ComputeSingularityPoint` takes intersection point ids of the
//!   base's arena ([`AdvSurfaceIntersector::compute_singularity_point`]) or a
//!   detached point ([`AdvSurfaceIntersector::compute_singularity_point_on`]).
//!   Its body reads only base members, so it lives on [`SurfaceIntersector`]
//!   (`adv_compute_singularity_point`), where the base's `ComputePointValues`
//!   calls it for an intersector made by [`AdvSurfaceIntersector::new`] (the
//!   virtual dispatch).
//!   Its unused UV argument is kept. The fixed array of eight singular directions
//!   is kept: a ninth direction (upstream writes past the array) is
//!   [`SolidError::InvalidInput`], as is nesting past the base solver's
//!   [`MAX_SOLVE_DEPTH`](crate::geom::global_solver::MAX_SOLVE_DEPTH).
//! - **Arguments.** Out-params become return values ([`Dupin`],
//!   [`InteriorCurves`], the `(index, swap)` pair). `MakeDupin`'s conics are owned
//!   [`Conic`]s instead of context-allocated pointers.
//! - **Statuses.** Statuses upstream ignores are ignored, except
//!   [`SolidError::Unported`], which always propagates (also where
//!   `FindInteriorCurves` skips a node pair whose `ComputePointValues` fails).
//!   As the fork does (#483; fork e7ebc8d, since #2009), a failed alignment angle
//!   aligns nothing, and the node boxes' intersection and `tp_Newton`'s grown patches
//!   pass their statuses on. Public point computation
//!   retains its documented `SM_ERR` normalization of singularity failures.
//! - **Base virtuals.** `FindInteriorCurves` calls the base `ComputePointValues` and
//!   `TraceCurve` ([`SurfaceIntersector`] parts 2 and 4); the only virtual they reach
//!   that this class overrides, `ComputeSingularityPoint`, dispatches through the
//!   base's `advanced` flag. The start point is a zero-filled arena point
//!   (`GetNewElement`, [`TsectPnt::zeroed`]).
//! - **Empty trace (WR-80).** `FindInteriorCurves` traces a curve back the other way
//!   with the base's [`SurfaceIntersector::trace_back`], only when `TraceCurve`
//!   produced points. Upstream also reverses the empty curve of a tangent or
//!   coincidence start point that already lies on a found curve, which fails the whole intersection with
//!   `SM_ERR_NULL_POINTER` (the fork's tangency-labs/smlib@0dbe681).
//! - **Recursion.** `SolveBranch` nests at most once per tree node; deeper nesting
//!   (cyclic tree links, which recurse forever upstream) is
//!   [`SolidError::InvalidInput`], as is nesting past the base solver's
//!   [`MAX_SOLVE_DEPTH`](crate::geom::global_solver::MAX_SOLVE_DEPTH).
//! - **Tangential contact points** (not upstream, WR-74, tangency-labs/solidcore#394).
//!   The node
//!   pairs `FindInteriorCurves` drops (normals within 5 degrees, no local
//!   intersection, normals within 2 degrees at the solution) seed the SolidCraft
//!   fork's search for isolated tangential contacts (`tangent_contacts`,
//!   tangency-labs/smlib@c26edbc), run after the loop for a non-self intersection.
//!   Its Newton iterations are bounded loops (8 + 25 steps), no recursion.
//! - **Fix (WR-79 part 2, #396).** `FindInteriorCurves` traces a start point below
//!   the 5/2 degree normal-angle tests on probation (the SolidCraft fork's
//!   tangency-labs/smlib@30d25bf) where upstream skips it: kept only as a closed loop
//!   whose box diagonal exceeds twice the tolerance and that is not tangent,
//!   coincident or touching; skipped below `2 tol / modelSize` radians; rejected
//!   traces and their start points are remembered.
//! - **One crossing, traced once** (not upstream, tangency-labs/solidcraft#38726). A start
//!   point is also skipped, however far from the curves found, where the surfaces are two
//!   cylinders proved to cross in one closed curve and a curve found goes all the way round
//!   it; and such a curve replaces the parts of it traced before (`one_crossing`). A trace of
//!   such a pair is not closed across the loop (`SurfaceIntersector::crosses_once`).
//! - **Singular start direction** (not upstream, WR-512). A curve starting at a
//!   singularity takes its first direction from the first singular direction that
//!   points into both domains, whose angle is the search's `dAngleMin`, before the
//!   later inside directions are searched for the one closest to the previous
//!   direction. Upstream leaves the output at `aSingDirections[0]`, so where the first
//!   inside direction is the nearest (or the only one) the curve starts along a
//!   direction that need not point into either domain.
//! - **Closure is no self intersection** (not upstream, #18117). A self intersection also
//!   rejects two patches that are neighbours across the surface's closure (one at the start
//!   and one at the end of a direction it closes in, meeting across it), as it rejects two
//!   that share a side: upstream reports a closed surface's seam as a self intersection,
//!   so a closed offset surface failed its own validity test.
//! - **Not ported.** `Dump` and the `SM_DEBUG_CODE` drawing blocks; `SM_ASSERT`s.

use crate::curve::conic::{Conic, ConicType};
use crate::curve::curve::p6::DropPointCaches;
use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::point_project_to_plane;
use crate::geom::global_solver::{
    self, Branch, GlobalSolve, GlobalSolver, SolutionRequested, SolveRequest, SolverOperation,
};
use crate::geom::polar_box::PolarBox;
use crate::geom::solution_array::{Solution, SolutionArray, SolutionObject, SolutionType};
use crate::geom::tree::{AuxDataType, NodeId, TreeNode};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::intersect::surface_intersector::p1::{
    surface_evaluate_normal, surface_local_surface_intersect, IntersectionPointType, SrfIndex,
    SurfaceIntersector, TsectId, TsectPnt,
};
use crate::kernel::Kernel;
use crate::math::{max2, min2, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::knots::Side;
use crate::surface::distance_bound::BezierPatches;
use crate::surface::surface::p2::{
    compute_surface_point_type, drop_vectors, evaluate_geometric, LocalSurfaceType, TsectCurveType,
};
use crate::surface::surface::Surface;
use crate::surface::surface_cache::p1::{BezierPatch, SurfaceCache};

use one_crossing::OneCrossing;

mod one_crossing;
pub(crate) mod side_arcs;
mod tangent_contacts;

const OP_SING: &str =
    "intersect::adv_surface_intersector::AdvSurfaceIntersector::compute_singularity_point";
const OP_SET_CACHES: &str =
    "intersect::adv_surface_intersector::AdvSurfaceIntersector::set_surface_caches";
const OP_LOCAL: &str = "intersect::adv_surface_intersector::AdvSurfaceIntersector::local_solve";
const OP_SOLVE: &str = "intersect::adv_surface_intersector::AdvSurfaceIntersector::solve_branch";
const OP_GAUSS: &str =
    "intersect::adv_surface_intersector::AdvSurfaceIntersector::branch_is_gauss_separate";

/// `SOLV_BASE_TYPE`.
const SOLV_BASE_TYPE: i64 = 19000;

/// `SmAdvSurfaceIntersector_TYPE` (`SOLV_BASE_TYPE + 48`).
pub const TYPE: i64 = SOLV_BASE_TYPE + 48;

/// `SmSurfaceIntersector_TYPE` (`SOLV_BASE_TYPE + 44`).
const SURFACE_INTERSECTOR_TYPE: i64 = SOLV_BASE_TYPE + 44;

/// `SmGlobalSolver_TYPE` (`SOLV_BASE_TYPE + 4`).
const GLOBAL_SOLVER_TYPE: i64 = SOLV_BASE_TYPE + 4;

/// Size of `aSingDirections` in `ComputeSingularityPoint`.
const MAX_SING_DIRS: usize = 8;

/// The Dupin indicatrix of a surface point ([`AdvSurfaceIntersector::make_dupin`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Dupin {
    /// `crAboveDupinCurves`: the curves of the positive principal curvatures
    /// (the side of the reference normal).
    pub above: Vec<Conic>,
    /// `crBelowDupinCurves`: the curves of the negative principal curvatures.
    pub below: Vec<Conic>,
    /// `rPrinK1Vec`: unit tangent in the first principal direction.
    pub prin_k1_vec: Vec3,
    /// `rPrinK2Vec`: unit tangent in the second principal direction.
    pub prin_k2_vec: Vec3,
    /// `rdPrinK1`: first principal curvature (signed by the reference normal,
    /// zeroed when 1000 times smaller than the other).
    pub prin_k1: f64,
    /// `rdPrinK2`: second principal curvature.
    pub prin_k2: f64,
    /// `rEFG`: the first fundamental form.
    pub efg: Vec3,
    /// `rLMN`: the second fundamental form.
    pub lmn: Vec3,
}

/// The surface handle of an intersector built without surface caches (its solver
/// never runs over trees).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NoSurfaceHandle;

impl SolutionObject for NoSurfaceHandle {
    fn kind(&self) -> crate::geom::solution_array::ObjectKind {
        crate::geom::solution_array::ObjectKind::Surface
    }
}

/// The outputs [`AdvSurfaceIntersector::find_interior_curves`] appends to.
#[derive(Debug, Clone, Default)]
pub struct InteriorCurves {
    /// `r3DCurves`: the 3D intersection curves.
    pub curves_3d: Vec<Curve>,
    /// `rSurface1UVCurves`: their UV curves on the first surface.
    pub surface1_uv_curves: Vec<Curve>,
    /// `rSurface2UVCurves`: their UV curves on the second surface.
    pub surface2_uv_curves: Vec<Curve>,
    /// `rCurveTypes`: the type of each curve.
    pub curve_types: Vec<TsectCurveType>,
    /// `rDeviations`: the deviation of each curve.
    pub deviations: Vec<f64>,
}

impl InteriorCurves {
    /// Takes out the curves from the index `from` up to `to`.
    fn remove(&mut self, from: usize, to: usize) {
        fn cut<T>(list: &mut Vec<T>, from: usize, to: usize) {
            let to = to.min(list.len());
            if from < to {
                list.drain(from..to);
            }
        }
        cut(&mut self.curves_3d, from, to);
        cut(&mut self.surface1_uv_curves, from, to);
        cut(&mut self.surface2_uv_curves, from, to);
        cut(&mut self.curve_types, from, to);
        cut(&mut self.deviations, from, to);
    }
}

/// The advanced surface/surface intersector (`SmAdvSurfaceIntersector`).
#[derive(Debug, Clone)]
pub struct AdvSurfaceIntersector<'s, 't, O> {
    /// Caller context for virtual evaluations.
    pub kernel: &'s Kernel,

    /// The `SmSurfaceIntersector` base.
    pub base: SurfaceIntersector<'s>,
    /// The `SmGlobalSolver` base.
    pub solver: GlobalSolver<'t, O>,
    /// The surface caches whose trees the solver traverses (the owners of
    /// `m_apTrees[0]`, `m_apTrees[1]`).
    caches: [Option<&'t SurfaceCache<O>>; 2],
    /// `m_dClosestValue`: closest leaf pair distance seen by the local solves.
    closest_value: f64,
    /// `m_sUVS`: the UV points of that pair.
    uvs: [Point2; 2],
    /// `m_apNodes`: the leaf nodes of that pair.
    nodes: [Option<NodeId>; 2],
    /// `m_bSeperateGaussMaps`.
    separate_gauss_maps: bool,
    /// Nesting depth of [`GlobalSolve::solve_branch`] (bounds the recursion on cyclic
    /// tree links).
    solve_depth: usize,
    /// Not upstream (the fork's `m_vTangentSeeds`, WR-75): the UV pairs where
    /// [`AdvSurfaceIntersector::find_interior_curves`] found the normals (nearly)
    /// parallel, seeds of the tangential curve pass (none where that pass does not run,
    /// [`AdvSurfaceIntersector::trivial_solution_in_both_domains`]).
    pub(crate) tangent_curve_seeds: Vec<[Point2; 2]>,
    /// Each surface's Bezier patches for [`AdvSurfaceIntersector::patches_apart`], made at
    /// its first use (`None`: the surface has no NURBS form it can measure).
    bezier_forms: [std::cell::OnceCell<Option<BezierPatches>>; 2],
    /// Not upstream (#27461): whether every leaf pair the last interior solve met has been
    /// proved apart ([`AdvSurfaceIntersector::patches_apart`]); cleared by the first one that
    /// is not, after which no pair is tested.
    all_pairs_apart: bool,
}

/// Above this dot product two unit singular directions are one: a double root of the
/// indicatrices' intersection, a tangent curve's direction, reported twice. Rounding splits a
/// double root by atan(sqrt(e / l)) each way, for the difference of the curvatures' error `e`
/// and its other eigenvalue `l`, so this 0.08 degrees reads `e / l` under 5e-7 as one direction.
const SAME_SING_DIR_DOT: f64 = 1.0 - 1.0e-6;

/// `sm_AddSingDir`: appends `sing_vec` to `dirs[..count]` unless a stored direction is
/// the same one ([`SAME_SING_DIR_DOT`]). Upstream's `0.9` took two branches closer than
/// 25.8 degrees for one, and so a branch point for a tangent curve (#2695).
fn add_sing_dir(sing_vec: Vec3, count: &mut usize, dirs: &mut [Vec3; MAX_SING_DIRS]) -> Result<()> {
    // see if crSingVec is already in aSingDirections array
    let found = dirs
        .iter()
        .take(*count)
        .any(|d| d.dot(sing_vec) > SAME_SING_DIR_DOT);

    // when crSingVec is not in aSingDirections - add it
    if !found {
        let slot = dirs.get_mut(*count).ok_or_else(|| {
            SolidError::invalid_input(
                OP_SING,
                "more than 8 singular directions (upstream writes past its array)",
            )
        })?;
        *slot = sing_vec;
        *count += 1;
    }
    Ok(())
}

/// Not upstream (#27461): how many times [`AdvSurfaceIntersector::patches_apart`] may
/// quarter the larger patch of a leaf pair. Measured on the shell of #27461: three levels
/// prove all 2 212 pairs of a lofted face and its 2 mm offset apart; four and five prove
/// none more and measure up to 75% more pieces.
const APART_DEPTH: usize = 3;

/// Not upstream (#27461): how many approximation tolerances apart
/// [`AdvSurfaceIntersector::patches_apart`] must prove two patches: above every gap the
/// interior passes accept (Newton's start points `tol / 100`, tangent contacts `1e-7 tol`,
/// tangent curves' charts `10 tol`), twice the largest.
const APART_TOLERANCES: f64 = 20.0;

#[cfg(test)]
thread_local! {
    /// Tests only: turns [`AdvSurfaceIntersector::patches_apart`] off on this thread, so that a
    /// test can compare an intersection with and without the hull test.
    pub(crate) static HULL_TEST_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Unit directions along `normal` and two across it, for a separating axis test; `None`
/// where the normal has no direction.
fn frame_of(normal: Vec3) -> Option<[[f64; 3]; 3]> {
    let length = normal.length();
    if !(length > 0.0 && length.is_finite()) {
        return None;
    }
    let n = normal * (1.0 / length);
    // any direction not along the normal starts the two across it
    let seed = if n.x.abs() < 0.6 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let across = n.cross(seed);
    let across = across * (1.0 / across.length());
    let third = n.cross(across);
    Some([n, across, third].map(|a| [a.x, a.y, a.z]))
}

/// `pPrev->CrvDeriv().AngleBetween(dir, angle)` under `SER`.
fn angle(prev: Vec3, dir: Vec3) -> Result<f64> {
    prev.angle_between(dir)
}

/// The `ALIGN_DIR_WITH_PREVIOUS_POINT` macro: flips the curve direction when it is
/// within `min(PI/30, 5 * ang_tol)` of opposite to the previous one.
fn align_with_previous(point: &mut TsectPnt, prev: Option<Vec3>, ang_tol_rad: f64) {
    if let Some(p) = prev {
        // the fork's choice (e7ebc8d): there is nothing to align without an angle
        // (upstream ignores the status and reads the angle as 0, which flips nothing)
        let Ok(angle_radians) = point.crv_deriv().angle_between(p) else {
            return;
        };
        if (angle_radians - PI).abs() < min2(PI / 30.0, 5.0 * ang_tol_rad) {
            *point.crv_deriv_mut() = -point.crv_deriv();
        }
    }
}

/// `sm_FindLargestNonLeaf`: the tree to subdivide (`1` when the first node is a
/// leaf, else `0`).
fn find_largest_non_leaf<O>(
    node1: &TreeNode<O>,
    child1_of_1: Option<&TreeNode<O>>,
    node2: &TreeNode<O>,
    child1_of_2: Option<&TreeNode<O>>,
) -> usize {
    let leaf = |n: &TreeNode<O>, c: Option<&TreeNode<O>>| match c {
        None => true,
        Some(c) => {
            n.aux_type == AuxDataType::BezierSurface && c.aux_type != AuxDataType::BezierSurface
        }
    };
    let leaf1 = leaf(node1, child1_of_1);
    let leaf2 = leaf(node2, child1_of_2);

    // If either are leaf nodes than return the other node to be split
    if leaf1 {
        return 1;
    }
    if leaf2 {
        return 0;
    }
    0
}

impl<'s, 't, O: SolutionObject + 't> AdvSurfaceIntersector<'s, 't, O> {
    /// The intersector of `surface1` over `uv_domain1` and `surface2` over
    /// `uv_domain2` (`SmAdvSurfaceIntersector(...)`; upstream default
    /// `from_fillet_intersector = FALSE`): the base intersector, no closest value
    /// yet (`SM_BIG_DOUBLE`), Gauss map separation on.
    ///
    /// # Errors
    ///
    /// Those of [`SurfaceIntersector::new`].
    pub fn new(
        k: &'s Kernel,
        surface1: &'s Surface,
        uv_domain1: &Extent2d,
        surface2: &'s Surface,
        uv_domain2: &Extent2d,
        from_fillet_intersector: bool,
    ) -> Result<Self> {
        let mut base = SurfaceIntersector::new(
            k,
            surface1,
            uv_domain1,
            surface2,
            uv_domain2,
            from_fillet_intersector,
        )?;
        // the virtual ComputeSingularityPoint is this class's override
        base.advanced = true;

        // global solver members, as SmSurfaceIntersector's constructor sets them
        let mut solver = GlobalSolver::new_with_kernel(k);
        solver.operation = SolverOperation::Intersect;
        solver.projected_operation = false;
        solver.solution_requested = SolutionRequested::Nodes;
        solver.num_trees = 2;
        solver.num_variables = 4;
        solver.tolerance_3d = 0.0;
        solver.best_answer_so_far_sq = 0.0;
        solver.at_distance = 0.0;
        solver.at_distance_sq = 0.0;

        Ok(Self {
            kernel: k,
            base,
            solver,
            caches: [None, None],
            closest_value: BIG_DOUBLE,
            uvs: [Point2::UNDEF; 2],
            nodes: [None, None],
            separate_gauss_maps: true,
            solve_depth: 0,
            tangent_curve_seeds: Vec::new(),
            bezier_forms: [std::cell::OnceCell::new(), std::cell::OnceCell::new()],
            all_pairs_apart: true,
        })
    }

    /// Asks the caches of the first and second surface for their decomposition trees
    /// (`SmSurfaceCache::GetTree`, [`SurfaceCache::get_tree`]: built when missing) and
    /// uses them as the solver trees (upstream `SmSurfaceIntersector::Intersect`:
    /// `pTree1 = pSC1->GetTree(); NER(pTree1); pTree2 = ...; m_apTrees[0..2]`).
    /// `caches` holds the first surface's cache and then the second's; a single cache
    /// serves both surfaces (B is A, so upstream calls `GetTree` on it twice).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER`: [`IntersectFailure::NoSurfaceCaches`] without caches,
    /// [`IntersectFailure::SurfaceCacheNotBuilt`] (the build's error is the cause) when a
    /// tree cannot be built (`NER`); [`SolidError::Unported`] from a build that reaches
    /// unported code.
    pub fn set_surface_caches(
        &mut self,
        k: &Kernel,
        caches: &'t mut [SurfaceCache<O>],
    ) -> Result<()> {
        let Some((first, rest)) = caches.split_first_mut() else {
            return Err(SolidError::intersect(
                OP_SET_CACHES,
                IntersectFailure::NoSurfaceCaches,
            ));
        };
        let not_built = |e: SolidError| {
            if e.is_unported_or_cancelled() {
                e
            } else {
                Failure::new(OP_SET_CACHES, IntersectFailure::SurfaceCacheNotBuilt)
                    .caused_by(e)
                    .into_error()
            }
        };
        // the first cache, then the second (the first again when it serves both)
        first.get_tree(k).map_err(not_built)?;
        match rest.first_mut() {
            Some(second) => second.get_tree(k).map_err(not_built)?,
            None => first.get_tree(k).map_err(not_built)?,
        };
        let cache1: &'t SurfaceCache<O> = first;
        let rest: &'t [SurfaceCache<O>] = rest;
        let cache2 = rest.first().unwrap_or(cache1);
        self.bind_caches(cache1, cache2)
    }

    /// Uses the trees `cache1` and `cache2` already hold as the solver trees (the
    /// `m_apTrees` assignment of `SmSurfaceIntersector::Intersect`, for a caller that
    /// has just run `GetTree` on both caches itself).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` as an [`IntersectFailure::Defect`] for a cache without tree
    /// (`NER(pTree)`): both callers build the trees just before.
    pub(crate) fn bind_caches(
        &mut self,
        cache1: &'t SurfaceCache<O>,
        cache2: &'t SurfaceCache<O>,
    ) -> Result<()> {
        let tree = |c: &'t SurfaceCache<O>| {
            c.tree().ok_or_else(|| {
                Failure::new(
                    OP_SET_CACHES,
                    IntersectFailure::Defect {
                        why: "both callers bind caches whose trees they have just built \
                              (GetTree returns the tree or fails), so a cache without one \
                              lost it",
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error()
            })
        };
        let t1 = tree(cache1)?;
        let t2 = tree(cache2)?;
        self.solver.trees[0] = Some(t1);
        self.solver.trees[1] = Some(t2);
        self.caches = [Some(cache1), Some(cache2)];
        Ok(())
    }

    /// `m_dClosestValue`.
    #[must_use]
    pub const fn closest_value(&self) -> f64 {
        self.closest_value
    }

    /// `m_sUVS`.
    #[must_use]
    pub const fn closest_uvs(&self) -> [Point2; 2] {
        self.uvs
    }

    /// `m_apNodes`.
    #[must_use]
    pub const fn closest_nodes(&self) -> [Option<NodeId>; 2] {
        self.nodes
    }

    /// `m_bSeperateGaussMaps`.
    #[must_use]
    pub const fn separate_gauss_maps(&self) -> bool {
        self.separate_gauss_maps
    }

    /// `IsKindOf`: `SmAdvSurfaceIntersector_TYPE`, `SmSurfaceIntersector_TYPE` or
    /// `SmGlobalSolver_TYPE`.
    #[must_use]
    pub const fn is_kind_of(&self, t: i64) -> bool {
        t == TYPE || t == SURFACE_INTERSECTOR_TYPE || t == GLOBAL_SOLVER_TYPE
    }

    /// The node `id` of tree `index`.
    fn node(&self, index: usize, id: Option<NodeId>) -> Result<&'t TreeNode<O>> {
        let mut branch: Branch = [None; global_solver::MAX_SOLVER_TREES];
        if let Some(slot) = branch.get_mut(index) {
            *slot = id;
        }
        self.solver.branch_node(&branch, index)
    }

    /// The `SmBezierPatch` of node `id` of tree `index` (`(SmBezierPatch*)m_pData`).
    fn patch(&self, index: usize, id: Option<NodeId>) -> Result<&'t BezierPatch<O>> {
        // a caller can set the pub `solver.trees` without `set_surface_caches`
        let cache =
            self.caches.get(index).copied().flatten().ok_or_else(|| {
                SolidError::intersect(OP_LOCAL, IntersectFailure::NoSurfaceCaches)
            })?;
        let id = id.ok_or_else(|| unbound_patch(OP_LOCAL))?;
        cache.patch(id)
    }

    // ---- singular points ----------------------------------------------------------------

    /// `ComputeSingularityPoint` on point `point` of the base's arena, with the
    /// optional previous point `previous` (only its curve tangent is read): see
    /// [`AdvSurfaceIntersector::compute_singularity_point_on`]. The point is
    /// written back also when an error is returned (upstream works in place).
    ///
    /// # Errors
    ///
    /// Unknown ids ([`SolidError::InvalidInput`]) and those of
    /// [`AdvSurfaceIntersector::compute_singularity_point_on`].
    pub fn compute_singularity_point(
        &mut self,
        uv_values: [Point2; 2],
        point: TsectId,
        previous: Option<TsectId>,
    ) -> Result<()> {
        let prev_deriv = match previous {
            Some(id) => Some(self.base.point(id)?.crv_deriv()),
            None => None,
        };
        let mut pnt = self.base.point(point)?.clone();
        let result = self.compute_singularity_point_on(uv_values, &mut pnt, prev_deriv);
        *self.base.point_mut(point)? = pnt;
        result
    }

    /// `ComputeSingularityPoint`: classifies `point`, an intersection point where
    /// the surface normals are parallel (its surface evaluations, normals included,
    /// are set), and sets its curve tangent to the direction to pursue.
    /// `prev_crv_deriv` is the curve tangent of the optional previous point; without
    /// it the last point of the curve being traced is used, if any.
    ///
    /// A planar point against a cylindrical one is a tangent curve along the
    /// cylinder's flat direction; against a saddle a singularity with the four
    /// asymptotic directions; else a tangent point. Otherwise the Dupin indicatrices
    /// decide: equal umbilical curvatures are a coincidence, a shared principal
    /// curvature (and direction) a tangent curve (or a singularity/coincidence when
    /// both match), and else the directions are the intersections of the two
    /// indicatrices: none is a tangent point, two a tangent curve, more a
    /// singularity (preferring a direction into both domains when starting a curve,
    /// else the one closest to the previous direction).
    ///
    /// # Errors
    ///
    /// Those of `smsurf_EvaluateGeometric`, [`Vec3::angle_between`],
    /// `smsurf_DropVectors` and [`Vec3::unitize`] where upstream checks them; `SM_ERR`
    /// for a single singular direction; [`SolidError::InvalidInput`] for more than
    /// eight.
    #[allow(clippy::too_many_lines)] // one upstream function
    pub fn compute_singularity_point_on(
        &self,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
        prev_crv_deriv: Option<Vec3>,
    ) -> Result<()> {
        self.base
            .adv_compute_singularity_point(uv_values, point, prev_crv_deriv)
    }

    /// `MakeDupin`: the Dupin indicatrix curves of the surface point evaluated in
    /// `surface_eval` (see [`TsectPnt::surface_pv`] for the layout; the matrix is
    /// updated in place as `smsurf_EvaluateGeometric` does), with curvatures signed
    /// by `reference_normal`. A planar point has no curves; a parabolic point two
    /// half lines at `1/sqrt|k|` from the origin; an elliptic point one ellipse; a
    /// hyperbolic point four hyperbolas (the bottom one with `1/sqrt|k1|` for its
    /// second axis, matching the top one; upstream uses `k2` for both, WR-69).
    /// Curves go above for positive curvatures, below for negative.
    ///
    /// # Errors
    ///
    /// Those of `smsurf_EvaluateGeometric`.
    pub fn make_dupin(
        &self,
        surface_eval: &mut [[Vec3; 3]; 3],
        reference_normal: Vec3,
    ) -> Result<Dupin> {
        make_dupin(surface_eval, reference_normal)
    }

    // ---- interior curves -------------------------------------------------------------------

    /// Not upstream (#27461): whether the interior solve's start points may go unsolved, every
    /// leaf pair its tree met having been proved apart. Only for two surfaces: a self
    /// intersection rejects the pairs whose domains overlap, touch or neighbour across the
    /// closure before that test (`local_solve`), so its pairs proved apart do not cover the
    /// surface, and a start of one of them may lead Newton to a crossing in the others.
    fn skips_start_points(&self) -> bool {
        self.all_pairs_apart && !self.base.doing_self_intersection
    }

    /// `FindInteriorCurves`: runs the global solve over the surface trees
    /// ([`AdvSurfaceIntersector::set_surface_caches`]) for one candidate start point
    /// per intersecting leaf pair, and traces a curve from each candidate whose
    /// normals are at least 5 degrees apart, whose local intersection succeeds with
    /// normals at least 2 degrees apart and which is not on a curve found already (nor on
    /// the only crossing of the two surfaces, found already: [`one_crossing`]).
    /// The curves are appended to `out`. A candidate below either angle (but at least
    /// `2 tol / modelSize` radians) is traced on probation and kept only as a closed
    /// transversal loop larger than twice the tolerance (see the module deviations), or as
    /// the arc a domain side cuts a proved crossing loop into ([`side_arcs`]).
    ///
    /// # Errors
    ///
    /// Those of the solve and of the callees; [`SolidError::Unported`] (see the
    /// module deviations).
    pub fn find_interior_curves(&mut self, k: &Kernel, out: &mut InteriorCurves) -> Result<()> {
        let mut solutions = SolutionArray::with_capacity(130);

        // Find node pairs in the tree where intersections might exist
        let request = SolveRequest {
            operation: SolverOperation::Intersect,
            solution_requested: SolutionRequested::All,
            tolerance_3d: self.base.this_approx_tol_3d,
            best_answer_so_far_sq: BIG_DOUBLE,
            opt_vectors: &[],
        };
        self.all_pairs_apart = true;
        self.solve_it(&request, &mut solutions)?;

        // Not upstream (#27461): where every leaf pair whose boxes meet is proved farther apart
        // than `APART_TOLERANCES` tolerances, the surfaces have no point within that distance
        // of each other (the pairs whose boxes do not meet have none either). No start point
        // can then reach an intersection, and no tangent contact or tangent curve exists to
        // find (their passes accept gaps below `tol / 100`, `1e-7 tol` and `10 tol`), so the
        // start points are not solved. Where any pair is not proved apart, every start point
        // is solved as before, in its order: a start point of a pair proved apart can still
        // lead Newton to a curve elsewhere, and dropping it alone would trace that curve from
        // another start. Only for two surfaces ([`Self::skips_start_points`]).
        if self.skips_start_points() && !solutions.is_empty() {
            k.work_counters
                .add_ssi_starts_skipped(u64::try_from(solutions.len()).unwrap_or(u64::MAX));
            solutions = SolutionArray::default();
        }
        k.work_counters
            .add_ssi_starts_solved(u64::try_from(solutions.len()).unwrap_or(u64::MAX));

        // The caches of the drops on `out.curves_3d` (upstream keeps them on the
        // curves): this loop only appends curves, so slot `i` stays curve `i`'s.
        let mut drop_caches = DropPointCaches::default();

        // Not upstream (WR-74, #394): the patch UV domains of the node pairs that cannot
        // start a crossing curve seed the tangential contact point search below.
        let mut tangent_seeds: Vec<[Extent2d; 2]> = Vec::new();
        // Fix WR-79 part 2 (#396): the 3D curves traced from low-angle start points and
        // then rejected (and those start points), with their drop caches; later
        // low-angle start points on them are not traced again.
        let mut rejected_curves: Vec<Curve> = Vec::new();
        // (a boolean's second try) where a crossing is proved to run, but could not be followed: the
        // place it is known by, and points along its trace
        let mut lost: Vec<(side_arcs::Place, Vec<Point3>)> = Vec::new();
        let mut rejected_caches = DropPointCaches::default();
        // The smallest normal angle worth tracing from: on a transversal loop of radius
        // r between surfaces of relative curvature radius R the normals differ by about
        // r/R, so loops above the tolerance on surfaces curved at model scale stay above
        // tol/modelSize, while tangent curves and tangent points fall below it.
        let min_loop_angle_rad = self.min_loop_angle_rad(k)?;
        // (WR-75) seeds of the tangential curve pass, which does not run where a self
        // intersection's trivial solution lies in both domains (#18930)
        let collect_tangent_curve_seeds = !self.trivial_solution_in_both_domains();
        // Not upstream (#38726): two cylinders proved to cross in one closed curve
        let one_crossing = OneCrossing::of([
            self.base.surface(SrfIndex::First),
            self.base.surface(SrfIndex::Second),
        ]);
        let num_curves_in = out.curves_3d.len();

        // Now for each node pair do a test to see if produces a unique start point
        for sol in solutions.as_slice() {
            let uv_guess1 = Point2::new(sol.start.parameters[0], sol.start.parameters[1]);
            let uv_guess2 = Point2::new(sol.start.parameters[2], sol.start.parameters[3]);
            let node1 = sol.nodes[0];
            let node2 = sol.nodes[1];
            self.patch(0, node1)?;
            self.patch(1, node2)?;
            let bss1 = self.base.surface(SrfIndex::First);
            let bss2 = self.base.surface(SrfIndex::Second);

            // Cases where surface normals are very close (upstream skips them; the
            // WR-79 fix traces them on probation, keeping only a closed transversal
            // loop larger than the tolerance)
            let mut low_angle_start = false;
            {
                let norm1 = surface_evaluate_normal(k, bss1, uv_guess1)?;
                let norm2 = surface_evaluate_normal(k, bss2, uv_guess2)?;
                let mut angle_rad = norm1.angle_between(norm2)?;
                if angle_rad > PI / 2.0 {
                    angle_rad = PI - angle_rad;
                }
                if angle_rad * (180.0 / PI) < 5.0 {
                    self.push_tangent_seed(&mut tangent_seeds, node1, node2)?;
                    // (WR-75) a seed of the tangential curve pass
                    if collect_tangent_curve_seeds {
                        self.tangent_curve_seeds.push([uv_guess1, uv_guess2]);
                    }
                    low_angle_start = true;
                }
            }

            // Get an intersection curve start point
            let (found_answer, start) = surface_local_surface_intersect(
                k,
                bss1,
                &self.base.uv_domains[0],
                bss2,
                &self.base.uv_domains[1],
                self.base.this_approx_tol_3d / 100.0,
                uv_guess1,
                uv_guess2,
                None,
                None,
                false,
            )?;

            // for nodes that do not intersect - skip to next node pair
            if !found_answer {
                self.push_tangent_seed(&mut tangent_seeds, node1, node2)?;
                continue;
            }

            // Get solution 3d and UV points point
            let uv = Point2::new(start[0], start[1]);
            let uv2 = Point2::new(start[2], start[3]);
            let surf_pnt = bss1.evaluate_point(k, uv)?;

            // Cases where surface normals are very close (traced on probation, above)
            {
                let norm1 = surface_evaluate_normal(k, bss1, uv)?;
                let norm2 = surface_evaluate_normal(k, bss2, uv2)?;
                let mut angle_rad = norm1.angle_between(norm2)?;
                if angle_rad > PI / 2.0 {
                    angle_rad = PI - angle_rad;
                }
                if angle_rad * (180.0 / PI) < 2.0 {
                    self.push_tangent_seed(&mut tangent_seeds, node1, node2)?;
                    // (WR-75) a seed of the tangential curve pass
                    if collect_tangent_curve_seeds {
                        self.tangent_curve_seeds.push([uv, uv2]);
                    }
                    low_angle_start = true;
                }
                // too small an angle for a loop above the tolerance
                if low_angle_start && angle_rad < min_loop_angle_rad {
                    continue;
                }
            }

            // skip start points that are already on xsect curves
            if self.base.is_point_on_curve_cached(
                k,
                surf_pnt,
                &out.curves_3d,
                None,
                &mut drop_caches,
            )? {
                continue;
            }
            if low_angle_start
                && self.base.is_point_on_curve_cached(
                    k,
                    surf_pnt,
                    &rejected_curves,
                    None,
                    &mut rejected_caches,
                )?
            {
                continue;
            }

            // Not upstream (#38726): nor one further from the curve than that where the
            // surfaces have one crossing and the curve goes all the way round it. At a small
            // angle a trace runs many tolerances beside the crossing.
            if let Some(one) = &one_crossing {
                if one.is_among(k, &out.curves_3d, self.base.this_approx_tol_3d)? {
                    continue;
                }
            }

            // make a SmTSectPnt for the intersection solution
            let uv_pts = [uv, Point2::new(start[2], start[3])];
            let start_tsp = self.base.alloc_point(TsectPnt::zeroed());
            self.base.curve_trace_direction = 1.0;
            match compute_point_values(k, &mut self.base, uv_pts, start_tsp) {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => continue,
                Ok(()) => {}
            }

            // init trace params
            self.base.start_point = Some(start_tsp);

            // do the trace, and when appropriate in the other direction as well
            // (#38726: where the surfaces have one crossing, not closed across its loop)
            self.base.crosses_once = one_crossing.is_some();
            let traced = trace_both_ways(k, &mut self.base, start_tsp, &out.curves_3d);
            self.base.crosses_once = false;
            traced?;

            // a low-angle start point only yields output when it traced a closed
            // loop that is not a single point within tolerance, or an arc of a
            // crossing that is proved to be one ([`side_arcs`])
            let mut proved_crossing = None;
            let mut keep_curve = if !low_angle_start || self.probation_loop_is_large()? {
                true
            } else {
                match side_arcs::find(k, &self.base, &out.curves_3d, &mut drop_caches)? {
                    side_arcs::Found::Nothing => {}
                    // (dropped, as a trace that is not proved)
                    side_arcs::Found::Lost(_) if !k.caches.side_pieces.are_joined() => {}
                    side_arcs::Found::Lost(place) => {
                        lost.push((place, side_arcs::samples(&self.base)?));
                    }
                    side_arcs::Found::Arc(arc, place) => {
                        side_arcs::take_as_trace(&mut self.base, arc);
                        proved_crossing = Some((place, side_arcs::samples(&self.base)?));
                    }
                }
                proved_crossing.is_some()
            };

            // turn m_vCurvePoints into an intersection curve
            let num_curves = out.curves_3d.len();
            match flush_curve(k, &mut self.base, out) {
                // an arc no curve can be made of is dropped like one that is not proved
                Err(e) if proved_crossing.is_some() && !e.is_unported_or_cancelled() => {
                    keep_curve = false;
                }
                flushed => flushed?,
            }
            self.base.start_point = None;

            // the surfaces change sides across a proved crossing, whatever the angle at its
            // first point says
            if let Some(crossing) = proved_crossing {
                if keep_curve && out.curves_3d.len() > num_curves {
                    if let Some(t @ TsectCurveType::Tangent) = out.curve_types.last_mut() {
                        *t = TsectCurveType::NearTangent;
                    }
                } else if k.caches.side_pieces.join(true) {
                    lost.push(crossing);
                }
            }

            // drop a probationary curve that is not a transversal loop, and remember it
            // and its start point so nearby start points are not traced again
            let reject = low_angle_start
                && (out.curves_3d.len() == num_curves
                    || !keep_curve
                    || matches!(
                        out.curve_types.last(),
                        Some(
                            TsectCurveType::Tangent
                                | TsectCurveType::Coincident
                                | TsectCurveType::Touching
                        )
                    ));
            if reject {
                while out.curves_3d.len() > num_curves {
                    if let Some(c) = out.curves_3d.pop() {
                        rejected_curves.push(c);
                    }
                    if out.surface1_uv_curves.len() > num_curves {
                        out.surface1_uv_curves.pop();
                    }
                    if out.surface2_uv_curves.len() > num_curves {
                        out.surface2_uv_curves.pop();
                    }
                    if out.curve_types.len() > num_curves {
                        out.curve_types.pop();
                    }
                    if out.deviations.len() > num_curves {
                        out.deviations.pop();
                    }
                }
                // the popped curves' slots may be taken by later curves
                drop_caches.truncate(num_curves);
                rejected_curves.push(Curve::from(BSplineCurve::create_degenerate_curve(
                    3, surf_pnt,
                )?));
            } else if let Some(one) = &one_crossing {
                // Not upstream (#38726): the one crossing traced whole takes the place of the
                // parts of it traced here before
                let traced = out.curves_3d.get(num_curves..).unwrap_or_default();
                if num_curves > num_curves_in
                    && one.is_among(k, traced, self.base.this_approx_tol_3d)?
                {
                    out.remove(num_curves_in, num_curves);
                    drop_caches = DropPointCaches::default();
                }
            }
        }

        for (place, trace) in lost {
            if !place.is_on(k, &out.curves_3d, &mut drop_caches)? {
                k.caches.side_pieces.lose(trace);
            }
        }

        // Not upstream (WR-74, #394): isolated tangential contact points
        if !self.base.doing_self_intersection {
            tangent_contacts::find_tangent_contact_points(
                k,
                &self.base,
                &tangent_seeds,
                out,
                &mut drop_caches,
            )?;
        }

        Ok(())
    }

    /// Not upstream (#27461): whether the patches of the two surfaces over `uv` are proved
    /// farther apart than [`APART_TOLERANCES`] tolerances, so that their leaf pair holds no
    /// point of either surface within that distance of the other. `size` is the size of each
    /// leaf's box. [`AdvSurfaceIntersector::find_interior_curves`] skips its start points
    /// only when every pair is proved apart.
    ///
    /// The pseudo boxes of two leaves can meet where the surfaces do not: a large patch of a
    /// curved face (a lofted side, 75 mm wide and curving 8 mm off its chord) has a box thicker
    /// than the gap to a parallel surface 2 mm away (its shell's offset), and meets the boxes
    /// of dozens of the small patches across it. Each such pair otherwise costs a local solve
    /// and a tangent-contact search that find nothing.
    ///
    /// The test measures both patches along three directions, the smaller patch's normal at
    /// its middle and two across it, and separates them when one direction shows a gap
    /// larger than the tolerance (a separating axis). The ranges are certified: a rational
    /// patch with positive weights lies in the convex hull of its control points (Piegl and
    /// Tiller, *The NURBS Book*, 2nd ed., section 4.4), and [`Piece::extent_along`] widens
    /// each range by the rounding of its arithmetic. Where the larger patch is not separated
    /// whole, it is split by de Casteljau into quarters, down to [`APART_DEPTH`] levels, and
    /// the pair is apart when every piece is (the fat-plane refinement of Bezier clipping,
    /// Sederberg and Nishita, *Curve intersection using Bezier clipping*, 1990). Anything
    /// that cannot be measured (a surface without a NURBS form of positive weights, a
    /// vanishing normal) proves nothing: the pair is kept.
    ///
    /// [`Piece::extent_along`]: crate::surface::distance_bound::Piece::extent_along
    fn patches_apart(&self, k: &Kernel, uv: [Extent2d; 2], size: [f64; 2]) -> bool {
        #[cfg(test)]
        if HULL_TEST_OFF.with(std::cell::Cell::get) {
            return false;
        }
        let tolerance = APART_TOLERANCES * self.solver.tolerance_3d;
        let index = |i: usize| {
            if i == 0 {
                SrfIndex::First
            } else {
                SrfIndex::Second
            }
        };
        let form = |i: usize| {
            self.bezier_forms
                .get(i)?
                .get_or_init(|| BezierPatches::of(k, self.base.surface(index(i))).ok())
                .as_ref()
        };
        // the larger leaf is split; the smaller one gives the directions
        let (large, small) = if size[0] >= size[1] { (0, 1) } else { (1, 0) };
        let (Some(large_form), Some(small_form)) = (form(large), form(small)) else {
            return false;
        };
        let (Some(&large_uv), Some(&small_uv)) = (uv.get(large), uv.get(small)) else {
            return false;
        };
        let small_surface = self.base.surface(index(small));
        let large_surface = self.base.surface(index(large));
        let middle = small_uv.evaluate(0.5, 0.5);
        let (Ok(normal), Ok(small_point), Ok(large_point)) = (
            surface_evaluate_normal(k, small_surface, middle),
            small_surface.evaluate_point(k, middle),
            large_surface.evaluate_point(k, large_uv.evaluate(0.5, 0.5)),
        ) else {
            return false;
        };
        let Some(axes) = frame_of(normal) else {
            return false;
        };
        // both measured about one point between them, so their ranges compare
        let about = (small_point + large_point) * 0.5;
        let (Ok((small_pieces, small_slack)), Ok((large_pieces, large_slack))) = (
            small_form.pieces_about(Some(&small_uv), about),
            large_form.pieces_about(Some(&large_uv), about),
        ) else {
            return false;
        };
        let margin = tolerance + small_slack + large_slack;
        let mut ranges = [(f64::INFINITY, f64::NEG_INFINITY); 3];
        for piece in &small_pieces {
            for (range, axis) in ranges.iter_mut().zip(axes) {
                let Ok((lo, hi)) = piece.extent_along(axis) else {
                    return false;
                };
                *range = (range.0.min(lo), range.1.max(hi));
            }
        }
        let deepest = large_pieces.iter().map(|p| p.depth).max().unwrap_or(0);
        let mut pieces = large_pieces;
        let mut measured = 0_u64;
        let apart = loop {
            let Some(piece) = pieces.pop() else {
                break true;
            };
            measured += 1;
            let mut separated = false;
            for (range, axis) in ranges.iter().zip(axes) {
                let Ok((lo, hi)) = piece.extent_along(axis) else {
                    break;
                };
                if lo > range.1 + margin || hi < range.0 - margin {
                    separated = true;
                    break;
                }
            }
            if separated {
                continue;
            }
            if piece.depth >= deepest.saturating_add(APART_DEPTH) {
                break false;
            }
            match piece.quarters() {
                Ok(quarters) => pieces.extend(quarters),
                Err(_) => break false,
            }
        };
        k.work_counters.add_ssi_apart_pieces(measured);
        if apart {
            k.work_counters.add_ssi_leaf_pair_apart();
        }
        apart
    }

    /// Not upstream (WR-74, #394): records the patch UV domains of a node pair
    /// `FindInteriorCurves` drops as a seed of the tangential contact point search.
    fn push_tangent_seed(
        &self,
        seeds: &mut Vec<[Extent2d; 2]>,
        node1: Option<NodeId>,
        node2: Option<NodeId>,
    ) -> Result<()> {
        seeds.push([
            *self.patch(0, node1)?.aux.uv_domain(),
            *self.patch(1, node2)?.aux.uv_domain(),
        ]);
        Ok(())
    }

    /// Not upstream (#18930): whether the trivial solution of a self intersection, a point of
    /// the surface with itself at equal parameters, lies in both intersected domains: a self
    /// intersection whose two domains overlap or touch (the patch pairs
    /// [`Self::find_interior_curves`] rejects for the same reason). Every such point solves the
    /// tangential curve pass's equations (`S(x) - S(x) = 0`, equal normals), so that pass is
    /// not run there. Two disjoint domains of one surface hold no such point: the pass keeps
    /// each solve in its own domain.
    pub(crate) fn trivial_solution_in_both_domains(&self) -> bool {
        let [d1, d2] = &self.base.uv_domains;
        self.base.doing_self_intersection && !d1.are_disjoint(d2, 0.0)
    }

    /// The WR-79 fix's (#396 part 2) smallest normal angle worth tracing from:
    /// `2 tol / modelSize`, with the model size the larger diagonal of the two
    /// surfaces' boxes over their UV domains (`PI`, nothing, when that is not above the
    /// tolerance).
    fn min_loop_angle_rad(&self, k: &Kernel) -> Result<f64> {
        let tol = self.base.this_approx_tol_3d;
        let mut sizes = [0.0; 2];
        for (size, (which, dom)) in sizes.iter_mut().zip(
            [SrfIndex::First, SrfIndex::Second]
                .into_iter()
                .zip(&self.base.uv_domains),
        ) {
            let boxes = self.base.surface(which).calculate_bounding_box(
                k,
                dom,
                [true, false, false],
                true,
            )?;
            *size = boxes.normal_box.unwrap_or_default().size().length();
        }
        let model_size = max2(sizes[0], sizes[1]);
        Ok(if model_size > tol {
            2.0 * tol / model_size
        } else {
            PI
        })
    }

    /// The WR-79 fix's (#396 part 2) test of a probationary trace: the curve just
    /// traced is closed, has more than two points and the diagonal of their box exceeds
    /// twice the tolerance.
    fn probation_loop_is_large(&self) -> Result<bool> {
        if !self.base.curve_is_closed {
            return Ok(false);
        }
        let pnts = self.base.curve_points();
        if pnts.len() <= 2 {
            return Ok(false);
        }
        let mut loop_box: Option<Extent3d> = None;
        for &id in pnts {
            let p = Extent3d::from_point(self.base.point(id)?.crv_pos());
            loop_box = Some(match loop_box {
                None => p,
                Some(b) => b.union(&p),
            });
        }
        Ok(loop_box.is_some_and(|b| b.size().length() > 2.0 * self.base.this_approx_tol_3d))
    }

    // ---- Gauss maps --------------------------------------------------------------------------

    /// `BranchIsGaussSeparate`: true when both nodes of `branch` are surface
    /// subdivision nodes (`SM_AD_BEZIER_SURFACE` or `_HEAD`) whose normal polar
    /// boxes are disjoint.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without node data (no caches); those of the lazy polar
    /// box build.
    pub fn branch_is_gauss_separate(&self, k: &Kernel, branch: &Branch) -> Result<bool> {
        let node1 = self.node(0, branch[0])?;
        let node2 = self.node(1, branch[1])?;
        let is_surface = |n: &TreeNode<O>| {
            n.aux_type == AuxDataType::BezierSurface || n.aux_type == AuxDataType::BezierSurfaceHead
        };
        if is_surface(node1) && is_surface(node2) {
            let box1 = self.polar_box(k, 0, branch[0])?;
            let box2 = self.polar_box(k, 1, branch[1])?;
            if box1.are_disjoint(&box2) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `((SmBezierAux2d*)m_pData)->GetPolarBox()` of node `id` of tree `index`.
    fn polar_box(&self, k: &Kernel, index: usize, id: Option<NodeId>) -> Result<PolarBox> {
        // a caller can set the pub `solver.trees` without `set_surface_caches`
        let cache =
            self.caches.get(index).copied().flatten().ok_or_else(|| {
                SolidError::intersect(OP_GAUSS, IntersectFailure::NoSurfaceCaches)
            })?;
        let id = id.ok_or_else(|| unbound_patch(OP_GAUSS))?;
        // built lazily upstream; built without storing it here (the caches are
        // shared), which gives the same box
        cache.polar_box_unstored(k, id)
    }

    /// The body of [`GlobalSolve::solve_branch`] (`SolveBranch`).
    fn solve_branch_at_depth(&mut self, k: &Kernel, branch: &Branch) -> Result<()> {
        if self.solver.operation == SolverOperation::Intersect {
            self.solver.branches_visited += 1;
            if (self.solver.branches_visited & 31) == 1 {
                k.check_cancelled(OP_SOLVE)?;
            }
        }
        self.separate_gauss_maps = true;

        if !self.branch_may_contain_answers(branch)? {
            return Ok(());
        }

        // no work - SolverOperation != INTERSECT - pass the call along
        if self.solver.operation != SolverOperation::Intersect {
            return global_solver::solve_branch(self, branch);
        }

        let mut save_answer = false;

        let mut achieved_seperability = false;
        if !self.separate_gauss_maps {
            achieved_seperability = self.branch_is_gauss_separate(k, branch)?;
        }

        if achieved_seperability {
            // separability at the top nodes of both trees: no interior curves
            let node1 = self.node(0, branch[0])?;
            let node2 = self.node(1, branch[1])?;
            if node1.parent.is_none() && node2.parent.is_none() {
                return Ok(());
            }

            let saved = core::mem::replace(&mut self.separate_gauss_maps, true);
            self.closest_value = BIG_DOUBLE;
            save_answer = true;

            let result = if self.are_ready_for_local_solve(branch)? {
                self.local_solve(branch).map(|_| ())
            } else {
                self.subdivide(branch).and_then(|(child1, child2)| {
                    self.solve_branch(&child1)?;
                    self.solve_branch(&child2)
                })
            };
            self.separate_gauss_maps = saved;
            result?;
        } else if self.are_ready_for_local_solve(branch)? {
            let saved = core::mem::replace(&mut self.separate_gauss_maps, true);
            self.closest_value = BIG_DOUBLE;
            // If we are unable to achieve seperability at the leaf level than we
            // save the answer any how.
            save_answer = true;
            let result = self.local_solve(branch);
            self.separate_gauss_maps = saved;
            result?;
        } else {
            let (child1, child2) = self.subdivide(branch)?;
            self.solve_branch(&child1)?;
            self.solve_branch(&child2)?;
        }

        // some leaf nodes intersected: save the best one as an answer
        if save_answer && self.closest_value < BIG_DOUBLE {
            let mut solution = Solution::new();
            solution.solution_type = SolutionType::SingleValue;
            solution.num_variables = 4;
            solution.start.parameters[0] = self.uvs[0].x;
            solution.start.parameters[1] = self.uvs[0].y;
            solution.start.parameters[2] = self.uvs[1].x;
            solution.start.parameters[3] = self.uvs[1].y;
            solution.nodes[0] = self.nodes[0];
            solution.nodes[1] = self.nodes[1];
            self.solver.solutions.add(&solution);
        }

        Ok(())
    }
}

/// Not upstream (#18117): whether two patch domains of a self intersection are neighbours
/// across the surface's closure: in a direction the surface closes in over the intersected
/// domain (`m_bClosedU`, `m_bClosedV`), one reaches the domain's start and the other its end,
/// and their ranges across that direction overlap or touch. There the surface meets itself by
/// its closure (its seam's two sides are one curve), which is no self intersection, as patches
/// that share a side are none; upstream takes a closed surface's seam for one.
fn neighbours_across_closure(base: &SurfaceIntersector<'_>, a: &Extent2d, b: &Extent2d) -> bool {
    let dom = &base.uv_domains[0];
    let ends_u = |p: &Extent2d, q: &Extent2d| p.u_min() <= dom.u_min() && q.u_max() >= dom.u_max();
    let ends_v = |p: &Extent2d, q: &Extent2d| p.v_min() <= dom.v_min() && q.v_max() >= dom.v_max();
    let meet_v = a.v_min() <= b.v_max() && b.v_min() <= a.v_max();
    let meet_u = a.u_min() <= b.u_max() && b.u_min() <= a.u_max();
    (base.closed_u[0] && meet_v && (ends_u(a, b) || ends_u(b, a)))
        || (base.closed_v[0] && meet_u && (ends_v(a, b) || ends_v(b, a)))
}

impl<'t, O: SolutionObject + 't> GlobalSolve<'t, O> for AdvSurfaceIntersector<'_, 't, O> {
    fn solver(&self) -> &GlobalSolver<'t, O> {
        &self.solver
    }

    fn solver_mut(&mut self) -> &mut GlobalSolver<'t, O> {
        &mut self.solver
    }

    /// `SolveBranch`: for `SM_SO_INTERSECT`, subdivides to the leaf pairs and saves
    /// the closest midpoint pair of each leaf solve as a 4-variable single-value
    /// solution (`m_vStart = [u1, v1, u2, v2]`, the two leaf nodes); other
    /// operations run the base traversal.
    fn solve_branch(&mut self, branch: &Branch) -> Result<()> {
        // an acyclic pair of trees nests at most one level per node
        let limit = self
            .solver
            .trees
            .iter()
            .flatten()
            .map(|t| t.nodes().len())
            .sum::<usize>()
            .saturating_add(2)
            .min(global_solver::MAX_SOLVE_DEPTH + 1);
        if self.solve_depth >= limit {
            return Err(SolidError::invalid_input(OP_SOLVE, "tree links are cyclic"));
        }
        self.solve_depth += 1;
        let result = self.solve_branch_at_depth(self.kernel, branch);
        self.solve_depth -= 1;
        result
    }

    /// `LocalSolve`: for `SM_SO_INTERSECT`, when the patches' pseudo boxes (the
    /// first grown by the solver tolerance) meet, compares the distance of the
    /// patch midpoints (after one drop of the smaller patch's midpoint onto the
    /// patch more than four times bigger) with the closest so far; for
    /// `SM_SO_INTERSECTION_TEST`, accumulates the union of the overlapping leaf boxes
    /// and patch domains in the first solution (`m_vStart` 3D box and count,
    /// `m_vEnd` both UV domains). Never needs more subdivision.
    #[allow(clippy::too_many_lines)] // one upstream function
    fn local_solve(&mut self, branch: &Branch) -> Result<bool> {
        let k = self.kernel;
        let surface_node1 = self.node(0, branch[0])?;
        let surface_node2 = self.node(1, branch[1])?;
        let bez_patch1 = self.patch(0, branch[0])?;
        let bez_patch2 = self.patch(1, branch[1])?;
        let bsp1 = self.base.surface(SrfIndex::First);
        let bsp2 = self.base.surface(SrfIndex::Second);
        let mut uv_domain1 = *bez_patch1.aux.uv_domain();
        let mut uv_domain2 = *bez_patch2.aux.uv_domain();

        // Do interval tests and reject if disjoint
        if uv_domain1.are_disjoint(&self.base.uv_domains[0], 0.0) {
            return Ok(false);
        }
        if uv_domain2.are_disjoint(&self.base.uv_domains[1], 0.0) {
            return Ok(false);
        }

        // If we are doing self intersection then reject case where domains are not
        // disjoint (not upstream, #18117: nor neighbours across the surface's closure).
        if self.base.doing_self_intersection
            && (!uv_domain1.are_disjoint(&uv_domain2, 0.0)
                || neighbours_across_closure(&self.base, &uv_domain1, &uv_domain2))
        {
            return Ok(false);
        }

        if self.solver.operation == SolverOperation::Intersect {
            let mut tmp_pbox0 = *bez_patch1.pseudo_box();
            tmp_pbox0.expand_absolute(self.solver.tolerance_3d);
            if !tmp_pbox0.are_disjoint(bez_patch2.pseudo_box(), None) {
                // (#27461) the pair is still a candidate start point below, as upstream
                if self.all_pairs_apart {
                    self.all_pairs_apart = self.patches_apart(
                        k,
                        [uv_domain1, uv_domain2],
                        [
                            surface_node1.bbox.size().length(),
                            surface_node2.bbox.size().length(),
                        ],
                    );
                }
                let size1 = surface_node1.bbox.size();
                let size2 = surface_node2.bbox.size();
                let mut uv1 = uv_domain1.evaluate(0.5, 0.5);
                let mut uv2 = uv_domain2.evaluate(0.5, 0.5);
                let p1 = bsp1.evaluate_point(k, uv1)?;
                let p2 = bsp2.evaluate_point(k, uv2)?;
                let mut dist = p1.distance(p2);

                // If the sizes are very different - try taking one Newton step to
                // get a closer guess point on the big surface.
                if size1.length() > 4.0 * size2.length() {
                    let uv_points = drop_points_to_tangent_plane(k, bsp1, uv1, &[p2])?;
                    let uv1_new = uv_domain1.clamp_point(uv_points.first().copied().unwrap_or(uv1));
                    let p1_new = bsp1.evaluate_point(k, uv1_new)?;
                    let new_dist = p1_new.distance(p2);
                    if new_dist < dist {
                        uv1 = uv1_new;
                        dist = new_dist;
                    }
                } else if size2.length() > 4.0 * size1.length() {
                    let uv_points = drop_points_to_tangent_plane(k, bsp2, uv2, &[p1])?;
                    let uv2_new = uv_domain2.clamp_point(uv_points.first().copied().unwrap_or(uv2));
                    let p2_new = bsp2.evaluate_point(k, uv2_new)?;
                    let new_dist = p2_new.distance(p1);
                    if new_dist < dist {
                        uv2 = uv2_new;
                        dist = new_dist;
                    }
                }

                if dist < self.closest_value {
                    self.closest_value = dist;
                    self.uvs = [uv1, uv2];
                    self.nodes = [branch[0], branch[1]];
                }
            }
        } else if self.solver.operation == SolverOperation::IntersectionTest {
            let mut tmp_pbox0 = *bez_patch1.pseudo_box();
            let tmp_pbox1 = *bez_patch2.pseudo_box();
            tmp_pbox0.expand_absolute(self.solver.tolerance_3d);

            // when Patch1 and Patch2 PseudoBoxes intersect
            if !tmp_pbox0.are_disjoint(&tmp_pbox1, None) {
                // Update the bounding box information in the solution.
                let mut bbox = surface_node1.bbox;
                bbox.expand_absolute(self.solver.tolerance_3d);
                // (fork e7ebc8d passes this status on: `SER`)
                let mut result = bbox.intersect(&surface_node2.bbox)?;

                let solutions = &mut self.solver.solutions;
                if solutions.is_empty() {
                    // the first solution
                    let mut sol = Solution::new();
                    sol.nodes[0] = branch[0];
                    sol.nodes[1] = branch[1];
                    sol.num_variables = 7;
                    sol.solution_type = SolutionType::SingleValue;
                    let (mn, mx) = (result.min(), result.max());
                    sol.start.parameters[..7]
                        .copy_from_slice(&[mn.x, mn.y, mn.z, mx.x, mx.y, mx.z, 1.0]);
                    let (a, b) = (uv_domain1.min(), uv_domain1.max());
                    let (c, d) = (uv_domain2.min(), uv_domain2.max());
                    sol.end.parameters[..8]
                        .copy_from_slice(&[a.x, a.y, b.x, b.y, c.x, c.y, d.x, d.y]);
                    solutions.add(&sol);
                } else if let Some(sol) = solutions.get_mut(0) {
                    // add this solution to the previous solutions
                    let s = &mut sol.start.parameters;
                    s[6] += 1.0; // Number of contributors to intersection

                    let old_box = Extent3d::from_points(
                        Vec3::new(s[0], s[1], s[2]),
                        Vec3::new(s[3], s[4], s[5]),
                    );
                    result = result.union(&old_box);
                    let (mn, mx) = (result.min(), result.max());
                    s[..6].copy_from_slice(&[mn.x, mn.y, mn.z, mx.x, mx.y, mx.z]);

                    let e = &mut sol.end.parameters;
                    let old_uv1 =
                        Extent2d::from_points(Point2::new(e[0], e[1]), Point2::new(e[2], e[3]));
                    let old_uv2 =
                        Extent2d::from_points(Point2::new(e[4], e[5]), Point2::new(e[6], e[7]));
                    uv_domain1 = old_uv1.union(&uv_domain1);
                    uv_domain2 = old_uv2.union(&uv_domain2);
                    let (a, b) = (uv_domain1.min(), uv_domain1.max());
                    let (c, d) = (uv_domain2.min(), uv_domain2.max());
                    e[..8].copy_from_slice(&[a.x, a.y, b.x, b.y, c.x, c.y, d.x, d.y]);
                }
            }
        }

        Ok(false)
    }

    /// `FindBestSubdivisionNode`: `sm_FindLargestNonLeaf` (subdivide the second
    /// tree when the first node is a leaf, else the first), never swapping.
    fn find_best_subdivision_node(&self, branch: &Branch) -> Result<(usize, bool)> {
        let node1 = self.node(0, branch[0])?;
        let node2 = self.node(1, branch[1])?;
        let child = |index: usize, n: &TreeNode<O>| -> Result<Option<&'t TreeNode<O>>> {
            match n.child1 {
                None => Ok(None),
                Some(c) => self.node(index, Some(c)).map(Some),
            }
        };
        let c1 = child(0, node1)?;
        let c2 = child(1, node2)?;
        Ok((find_largest_non_leaf(node1, c1, node2, c2), false))
    }
}

/// `pSrf->DropPointsToTangentPlane(uv, TRUE, TRUE, n, points, uvs)`.
fn drop_points_to_tangent_plane(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    points: &[Point3],
) -> Result<Vec<Point2>> {
    crate::surface::surface::p7::drop_points_to_tangent_plane(
        k,
        surface,
        uv,
        Side::Left,
        Side::Left,
        points,
    )
}

/// `ComputePointValues(uv_pts, *point, NULL)` on the arena point `point` (virtual:
/// the base body, which calls this class's `ComputeSingularityPoint` override through
/// the intersector's `advanced` flag).
fn compute_point_values(
    k: &Kernel,
    si: &mut SurfaceIntersector<'_>,
    uv_pts: [Point2; 2],
    point: TsectId,
) -> Result<()> {
    let mut p = si.point(point)?.clone();
    let r = si.compute_point_values(k, uv_pts, &mut p, None, None);
    *si.point_mut(point)? = p;
    r
}

/// `TraceCurve(*start, r3DCurves)`: the base `SmSurfaceIntersector::TraceCurve` (not
/// overridden); its only virtual call this class overrides, `ComputeSingularityPoint`
/// inside `ComputePointValues`, dispatches through the `advanced` flag.
fn trace_curve(
    k: &Kernel,
    si: &mut SurfaceIntersector<'_>,
    start: TsectId,
    curves_3d: &[Curve],
) -> Result<()> {
    si.trace_curve(k, start, curves_3d)
}

/// The trace of `FindInteriorCurves` from the start point `start`: `TraceCurve`, then,
/// for an open curve from an unbounded start point whose direction the trace did not
/// reverse, the trace back the other way ([`SurfaceIntersector::trace_back`], the
/// base's: not for a trace that produced no points, WR-80).
fn trace_both_ways(
    k: &Kernel,
    si: &mut SurfaceIntersector<'_>,
    start: TsectId,
    curves_3d: &[Curve],
) -> Result<()> {
    let input_trace_direction = si.curve_trace_direction;
    trace_curve(k, si, start, curves_3d)?;

    // when appropriate - trace in the other direction as well
    if !si.curve_is_closed
        && !si.point(start)?.is_bounded()
        && input_trace_direction == si.curve_trace_direction
    {
        si.trace_back(k, start, curves_3d)?;
    }
    Ok(())
}

/// `FlushCurve(r3DCurves, rSurface1UVCurves, rSurface2UVCurves, rCurveTypes,
/// rDeviations)`: the base `SmSurfaceIntersector::FlushCurve` (not overridden). The
/// output arrays are moved in and back, not cleared: its uniqueness test reads the 3D
/// curves already flushed.
fn flush_curve(
    k: &Kernel,
    si: &mut SurfaceIntersector<'_>,
    out: &mut InteriorCurves,
) -> Result<()> {
    let mut curves = crate::intersect::surface_intersector::p2::TsectCurves {
        curves_3d: core::mem::take(&mut out.curves_3d),
        uv_curves: [
            core::mem::take(&mut out.surface1_uv_curves),
            core::mem::take(&mut out.surface2_uv_curves),
        ],
        curve_types: core::mem::take(&mut out.curve_types),
        deviations: core::mem::take(&mut out.deviations),
    };
    let r = si.flush_curve(k, &mut curves);
    let crate::intersect::surface_intersector::p2::TsectCurves {
        curves_3d,
        uv_curves: [surface1_uv_curves, surface2_uv_curves],
        curve_types,
        deviations,
    } = curves;
    *out = InteriorCurves {
        curves_3d,
        surface1_uv_curves,
        surface2_uv_curves,
        curve_types,
        deviations,
    };
    r
}

/// `MakeDupin` (see [`AdvSurfaceIntersector::make_dupin`]).
fn make_dupin(surface_eval: &mut [[Vec3; 3]; 3], reference_normal: Vec3) -> Result<Dupin> {
    let geom = evaluate_geometric(surface_eval)?;
    let mut out = Dupin {
        above: Vec::new(),
        below: Vec::new(),
        prin_k1_vec: geom.principle_curvature_vector1,
        prin_k2_vec: geom.principle_curvature_vector2,
        prin_k1: geom.principle_curvature1,
        prin_k2: geom.principle_curvature2,
        efg: geom.efg_of_first_fund_form,
        lmn: geom.lmn_of_second_fund_form,
    };

    // negate curvatures when surface normal is opposite reference normal
    if reference_normal.dot(surface_eval[2][2]) < 0.0 {
        out.prin_k1 = -out.prin_k1;
        out.prin_k2 = -out.prin_k2;
    }

    // no work - surfacePoint is planar
    if out.prin_k1.abs() < EFF_ZERO && out.prin_k2.abs() < EFF_ZERO {
        return Ok(out);
    }

    // treat a curvature 1000 times smaller than the other as zero (a cylinder)
    if out.prin_k1.abs() < out.prin_k2.abs() / 1000.00 {
        out.prin_k1 = 0.0;
    }
    if out.prin_k2.abs() < out.prin_k1.abs() / 1000.00 {
        out.prin_k2 = 0.0;
    }
    let (k1, k2) = (out.prin_k1, out.prin_k2);

    if k1.abs() < EFF_ZERO || k2.abs() < EFF_ZERO {
        // We have a parabolic point - create two parallel lines
        let mut prin_k = k1;
        // 90 degree rotation because curves are parallel to the local Y axis.
        let mut angle_rad = PI / 2.0;
        if prin_k.abs() < EFF_ZERO {
            prin_k = k2;
            angle_rad = 0.0;
        }

        // two lines leaving this point in opposite directions
        let a = 1.0 / sqrt(prin_k.abs());
        let mut line1 = Conic::new(ConicType::Line, a, 0.0);
        line1.transform_2d(angle_rad, Point2::new(0.0, 0.0));
        let mut line2 = Conic::new(ConicType::Line, a, 0.0);
        line2.transform_2d(PI + angle_rad, Point2::new(0.0, 0.0));

        if prin_k > 0.0 {
            out.above.push(line1);
            out.above.push(line2);
        } else {
            out.below.push(line1);
            out.below.push(line2);
        }
        return Ok(out);
    } else if k1 * k2 > 0.0 {
        // We have an ellipse
        let ellipse = Conic::new(
            ConicType::Ellipse,
            1.0 / sqrt(k1.abs()),
            1.0 / sqrt(k2.abs()),
        );
        if k1 > 0.0 {
            out.above.push(ellipse);
        } else {
            out.below.push(ellipse);
        }
    } else if k1 * k2 < 0.0 {
        // We have a hyperbolic point
        let mut push = |c: Conic, k: f64| {
            if k > 0.0 {
                out.above.push(c);
            } else {
                out.below.push(c);
            }
        };

        // First create hyperbola on right side
        let hyp = Conic::new(
            ConicType::Hyperbola,
            1.0 / sqrt(k1.abs()),
            1.0 / sqrt(k2.abs()),
        );
        push(hyp, k1);

        // Now do left side hyperbola
        let mut hyp = Conic::new(
            ConicType::Hyperbola,
            1.0 / sqrt(k1.abs()),
            1.0 / sqrt(k2.abs()),
        );
        hyp.transform_2d(PI, Point2::new(0.0, 0.0));
        push(hyp, k1);

        // Now do top hyperbola
        let mut hyp = Conic::new(
            ConicType::Hyperbola,
            1.0 / sqrt(k2.abs()),
            1.0 / sqrt(k1.abs()),
        );
        hyp.transform_2d(PI / 2.0, Point2::new(0.0, 0.0));
        push(hyp, k2);

        // Now do bottom hyperbola (not upstream, WR-69: upstream uses k2 for both axes).
        let mut hyp = Conic::new(
            ConicType::Hyperbola,
            1.0 / sqrt(k2.abs()),
            1.0 / sqrt(k1.abs()),
        );
        hyp.transform_2d(PI + PI / 2.0, Point2::new(0.0, 0.0));
        push(hyp, k2);
    }

    Ok(out)
}

/// `SmAdvSurfaceIntersector::ComputeSingularityPoint` on the base intersector's
/// state (it reads no member of the derived class), so that the base's
/// `ComputePointValues` reaches the override on an `SmAdvSurfaceIntersector`.
impl SurfaceIntersector<'_> {
    /// See [`AdvSurfaceIntersector::compute_singularity_point_on`].
    ///
    /// # Errors
    ///
    /// Those of [`AdvSurfaceIntersector::compute_singularity_point_on`].
    #[allow(clippy::too_many_lines)] // one upstream function
    pub(crate) fn adv_compute_singularity_point(
        &self,
        _uv_values: [Point2; 2],
        point: &mut TsectPnt,
        prev_crv_deriv: Option<Vec3>,
    ) -> Result<()> {
        let curve_trace_direction = self.curve_trace_direction;
        let ang_tol_rad = self.this_ang_tol_rad;

        // init curve direction when possible - NULL when given a start point
        if let Some(d) = prev_crv_deriv {
            *point.crv_deriv_mut() = d;
        }

        // The last node of m_vCurvePoints (point may be on that list itself).
        let last_node = self.curve_points().last().copied();
        let last_node_deriv = match last_node {
            Some(id) => Some(self.point(id)?.crv_deriv()),
            None => None,
        };

        // classify surface shape at given points
        let surf1_type = compute_surface_point_type(
            point.srf_norm(SrfIndex::First),
            point.srf_duu(SrfIndex::First),
            point.srf_dvv(SrfIndex::First),
            None,
            false,
        );
        let surf2_type = compute_surface_point_type(
            point.srf_norm(SrfIndex::Second),
            point.srf_duu(SrfIndex::Second),
            point.srf_dvv(SrfIndex::Second),
            None,
            false,
        );

        // get planar surface index (if any)
        let planar = if surf1_type == LocalSurfaceType::Planar {
            Some(SrfIndex::First)
        } else if surf2_type == LocalSurfaceType::Planar {
            Some(SrfIndex::Second)
        } else {
            None
        };

        // locals for multiple intersection directions for singular points
        let mut sing_dir_count = 0_usize;
        let mut sing_directions = [Vec3::UNDEF; MAX_SING_DIRS];

        // some cases project the previous point's CurveDir() to the current point's
        // tangency plane (in a scratch copy)
        let mut prev: Option<Vec3> = None;
        if let Some(prev_deriv) = prev_crv_deriv.or(last_node_deriv) {
            // project pPrev CrvDeriv() vector into rTsectPnt tangency plane
            let end_pt = point.crv_pos() + prev_deriv;
            let pt_on_plane =
                point_project_to_plane(end_pt, point.crv_pos(), point.srf_norm(SrfIndex::First));
            let dir = pt_on_plane - point.crv_pos();

            // when projection worked - update the pPrev->CrvDeriv direction to that
            prev = Some(dir.unitize().unwrap_or(prev_deriv));
        }

        // Process planar case -
        if let Some(srf) = planar {
            // get other surface index
            let other = match srf {
                SrfIndex::First => SrfIndex::Second,
                SrfIndex::Second => SrfIndex::First,
            };

            // get otherSurf curvature properties at point
            let geom = evaluate_geometric(point.srf_eval_matrix_mut(other))?;
            let prin_k1 = geom.principle_curvature1;
            let prin_k2 = geom.principle_curvature2;
            let mut prin_kv1 = geom.principle_curvature_vector1;
            let mut prin_kv2 = geom.principle_curvature_vector2;

            // If the normals do not agree then reverse the curvatures
            let mut opposite_normals = false;
            if point.srf_norm(other).dot(point.srf_norm(srf)) < EFF_ZERO {
                opposite_normals = true;
                prin_kv1 = -prin_kv1;
                prin_kv2 = -prin_kv2;
            }

            if prin_k1.abs() < EFF_ZERO_SQRT && prin_k2.abs() > EFF_ZERO_SQRT {
                // planar surfacePoint is kissing a cylindrical surfacePoint in 1st
                // principal curvature direction
                point.point_type = IntersectionPointType::TangentCurve;
                *point.crv_deriv_mut() = prin_kv1 * curve_trace_direction;
                align_with_previous(point, prev, ang_tol_rad);
                return Ok(());
            } else if prin_k2.abs() < EFF_ZERO_SQRT && prin_k1.abs() > EFF_ZERO_SQRT {
                // ... in 2nd principal curvature direction
                point.point_type = IntersectionPointType::TangentCurve;
                *point.crv_deriv_mut() = prin_kv2 * curve_trace_direction;
                align_with_previous(point, prev, ang_tol_rad);
                return Ok(());
            } else if prin_k1 * prin_k2 < 0.0 {
                // planar surfacePoint is intersecting a saddle surfacePoint
                point.point_type = IntersectionPointType::Singularity;

                // evaluate the hyperbola K1*x^2 + K2*y^2 = 1 at a large Y value
                let y = 10000.0;
                let mut tmp = (1.0 - prin_k1 * y * y) / prin_k2;
                if tmp < 0.0 {
                    tmp = 0.0;
                }
                let x = sqrt(tmp);

                let mut asymp_dir1 = y * prin_kv1 + x * prin_kv2;
                let mut asymp_dir_in1 = y * prin_kv1 - x * prin_kv2;

                // If the normals oppose then switch directions
                if opposite_normals {
                    core::mem::swap(&mut asymp_dir1, &mut asymp_dir_in1);
                }

                // unitize the assymptotic directions
                asymp_dir1 = asymp_dir1.unitize_or_z();
                asymp_dir_in1 = asymp_dir_in1.unitize_or_z();

                // the other start directions are in the negative assymptotic directions
                let asymp_dir2 = -asymp_dir1;
                let asymp_dir_in2 = -asymp_dir_in1;

                // Reverse vectors if tracing backwards
                sing_dir_count = 4;
                sing_directions[0] = asymp_dir1 * curve_trace_direction;
                sing_directions[1] = asymp_dir2 * curve_trace_direction;
                sing_directions[2] = asymp_dir_in1 * curve_trace_direction;
                sing_directions[3] = asymp_dir_in2 * curve_trace_direction;
            } else {
                // plane is kissing a hill or bowl (or a plane)
                point.point_type = IntersectionPointType::TangentPoint;
                return Ok(());
            }
        } else {
            // No planar points branch

            // Dupin indicatrex curves for 1st surface
            let normal0 = point.srf_norm(SrfIndex::First);
            let d1 = make_dupin(point.srf_eval_matrix_mut(SrfIndex::First), normal0)?;
            let (prin_k1, prin_k2, prin_kv1, prin_kv2) =
                (d1.prin_k1, d1.prin_k2, d1.prin_k1_vec, d1.prin_k2_vec);

            // Compute values of second surface based upon the normal of the first
            let normal0 = point.srf_norm(SrfIndex::First);
            let mut d2 = make_dupin(point.srf_eval_matrix_mut(SrfIndex::Second), normal0)?;
            let (prin_k1_2, prin_k2_2, prin_kv1_2, prin_kv2_2) =
                (d2.prin_k1, d2.prin_k2, d2.prin_k1_vec, d2.prin_k2_vec);

            // if Surf1 has an Umbilical (Spherical) surfacePoint
            let scale = EFF_ZERO * (1.0 + prin_k1.abs());
            if (prin_k1 - prin_k2).abs() < scale {
                // if Surf2->k1 = Surf1->k1
                if (prin_k1 - prin_k1_2).abs() < EFF_ZERO_SQRT {
                    // and Surf2  k2 is the same - coincident surfacePoints
                    if (prin_k2 - prin_k2_2).abs() < EFF_ZERO_SQRT {
                        point.point_type = IntersectionPointType::Coincidence;
                        return Ok(());
                    }
                    // only tangent in k1 direction
                    point.point_type = IntersectionPointType::TangentCurve;
                    *point.crv_deriv_mut() = prin_kv1_2 * curve_trace_direction;
                    align_with_previous(point, prev, ang_tol_rad);
                    return Ok(());
                }

                // else if Surf2->k2 = Surf1->k2
                if (prin_k2 - prin_k2_2).abs() < EFF_ZERO_SQRT {
                    // only tangent in k2 direction
                    point.point_type = IntersectionPointType::TangentCurve;
                    *point.crv_deriv_mut() = prin_kv2_2 * curve_trace_direction;
                    align_with_previous(point, prev, ang_tol_rad);
                    return Ok(());
                }
            }

            // if Surf2 has an Umbilical (Spherical) surfacePoint
            let scale = EFF_ZERO * (1.0 + prin_k1_2.abs());
            if (prin_k1_2 - prin_k2_2).abs() < scale {
                if (prin_k1 - prin_k1_2).abs() < EFF_ZERO_SQRT {
                    if (prin_k2 - prin_k2_2).abs() < EFF_ZERO_SQRT {
                        point.point_type = IntersectionPointType::Coincidence;
                        return Ok(());
                    }
                    point.point_type = IntersectionPointType::TangentCurve;
                    *point.crv_deriv_mut() = prin_kv1 * curve_trace_direction;
                    align_with_previous(point, prev, ang_tol_rad);
                    return Ok(());
                }

                // if Surf1->k2 == Surf2->k1 singular Point is TANGENT_CURVE
                if (prin_k2 - prin_k2_2).abs() < EFF_ZERO_SQRT {
                    point.point_type = IntersectionPointType::TangentCurve;
                    *point.crv_deriv_mut() = prin_kv2 * curve_trace_direction;
                    align_with_previous(point, prev, ang_tol_rad);
                    return Ok(());
                }
            }

            // when surf1->k1_Direction = surf2->k1_Direction
            let cross = prin_kv1.cross(prin_kv1_2);
            if cross.length() < EFF_ZERO_SQRT * 100.0 {
                // when surf1->k1 == surf2->k1
                if (prin_k1 - prin_k1_2).abs() < EFF_ZERO_SQRT {
                    // and surf1->k2 == surf2->k2
                    if (prin_k2 - prin_k2_2).abs() < EFF_ZERO_SQRT {
                        self.pick_matching_direction(
                            point,
                            prev,
                            [prin_kv1, -prin_kv1, prin_kv2, -prin_kv2],
                            (prin_k1, prin_k2, prin_kv1, prin_kv2),
                        )?;
                        return Ok(());
                    }
                    point.point_type = IntersectionPointType::TangentCurve;
                    *point.crv_deriv_mut() = prin_kv1 * curve_trace_direction;
                    align_with_previous(point, prev, ang_tol_rad);
                    return Ok(());
                }

                // when surf1->k2 == surf2->k2 while surf1->k1 != surf2->k1
                if (prin_k2 - prin_k2_2).abs() < EFF_ZERO_SQRT {
                    point.point_type = IntersectionPointType::TangentCurve;
                    *point.crv_deriv_mut() = prin_kv2 * curve_trace_direction;
                    align_with_previous(point, prev, ang_tol_rad);
                    return Ok(());
                }
            }

            // when surf1->k1_Direction = +/- surf2->k2_Direction
            let cross2 = prin_kv1.cross(prin_kv2_2);
            if cross2.length() < EFF_ZERO_SQRT * 100.0 {
                // when surf1->k1 == surf2->k2
                if (prin_k1 - prin_k2_2).abs() < EFF_ZERO_SQRT {
                    // and when surf1->k2 == surf2->k1
                    if (prin_k2 - prin_k1_2).abs() < EFF_ZERO_SQRT {
                        self.pick_matching_direction(
                            point,
                            prev,
                            [prin_kv1, -prin_kv1, prin_kv2, -prin_kv2],
                            (prin_k1, prin_k2, prin_kv1, prin_kv2),
                        )?;
                        return Ok(());
                    }
                    point.point_type = IntersectionPointType::TangentCurve;
                    *point.crv_deriv_mut() = prin_kv1 * curve_trace_direction;
                    align_with_previous(point, prev, ang_tol_rad);
                    return Ok(());
                }

                // when surf1->k2 == surf2->k1 while surf1->k1 != surf2->k2
                if (prin_k2 - prin_k1_2).abs() < EFF_ZERO_SQRT {
                    point.point_type = IntersectionPointType::TangentCurve;
                    *point.crv_deriv_mut() = prin_kv2 * curve_trace_direction;
                    align_with_previous(point, prev, ang_tol_rad);
                    return Ok(());
                }
            }

            // intersect the properly oriented Dupin indicatrix curves

            // angle between surface's natural coordinate systems
            let angle_rad = point
                .srf_norm(SrfIndex::First)
                .ccw_angle_between(prin_kv1, prin_kv1_2)?;

            // Rotate curves from surface 2 into position on surface 1
            for c in d2.above.iter_mut().chain(d2.below.iter_mut()) {
                c.transform_2d(angle_rad, Point2::new(0.0, 0.0));
            }

            // for every surf1->AboveCurves - intersect with surf2->AboveCurves, then
            // the same for the BelowCurves
            for (curves1, curves2) in [(&d1.above, &d2.above), (&d1.below, &d2.below)] {
                for c1 in curves1 {
                    for c2 in curves2 {
                        // intersect the dupin indicatrix curves
                        let sols = c1.intersect_conic(c2, EFF_ZERO_SQRT * 100.0)?;

                        // for every dupin indicatrix curve/curve xSect solution
                        for sol in &sols {
                            // xSect Point in Surface1 natural coordinate system
                            let p1 = c1.evaluate_point(sol.param).unitize()?;

                            // 3D direction for vector = [sP1 - NaturalOrigin] = sP1
                            let sing_dir = (p1.x * prin_kv1 + p1.y * prin_kv2).unitize()?;

                            // add unique sSingDir vector to aSingDirections
                            add_sing_dir(sing_dir, &mut sing_dir_count, &mut sing_directions)?;
                        }
                    }
                }
            }
        }

        let dirs = sing_directions;
        let dir = |i: usize| dirs.get(i).copied().unwrap_or(Vec3::UNDEF);

        // no singular directions branch
        if sing_dir_count == 0 {
            point.point_type = IntersectionPointType::TangentPoint;
            return Ok(());
        }

        // when number of singular directions is 2
        if sing_dir_count == 2 {
            point.point_type = IntersectionPointType::TangentCurve;

            // set sing direct = 1st singDirection found
            *point.crv_deriv_mut() = dir(0);

            // when there is a PreviousPoint - select best matching direction
            if let Some(p) = prev {
                let angle_min = angle(p, dir(0))?;
                let angle_min2 = angle(p, dir(1))?;
                if angle_min2 < angle_min {
                    *point.crv_deriv_mut() = dir(1);
                }
            }

            align_with_previous(point, prev, ang_tol_rad);
            return Ok(());
        }

        // 3 or more singular directions branch
        if sing_dir_count > 2 {
            point.point_type = IntersectionPointType::Singularity;

            let used = dirs.get(..sing_dir_count).unwrap_or(&[]);

            if last_node.is_none() {
                // starting a curve: seek a singularity direction inside the domains

                // drop SingDirectons into Surf1 and Surf2 parameter space
                let sing_uv_surf1 = drop_vectors(
                    point.srf_du(SrfIndex::First),
                    point.srf_dv(SrfIndex::First),
                    used,
                )?;
                let sing_uv_surf2 = drop_vectors(
                    point.srf_du(SrfIndex::Second),
                    point.srf_dv(SrfIndex::Second),
                    used,
                )?;

                // init output 3DCurveDirection = 1st SingDirection Vector
                *point.crv_deriv_mut() = dir(0);

                // for every SingDirection vector - find those directions which point
                // inside surf1 and surf2
                let mut inside: Vec<usize> = Vec::new();
                for (ii, (uv1, uv2)) in sing_uv_surf1.iter().zip(&sing_uv_surf2).enumerate() {
                    let delta1 = point.uv_pos(SrfIndex::First) + EFF_ZERO_SQRT * *uv1;
                    if self.uv_domains[0].contains_point(delta1, EFF_ZERO_SQRT / 100_000.0) {
                        let delta2 = point.uv_pos(SrfIndex::Second) + EFF_ZERO_SQRT * *uv2;
                        if self.uv_domains[1].contains_point(delta2, EFF_ZERO_SQRT / 100_000.0) {
                            // found a singular direction inside both domains
                            inside.push(ii);
                        }
                    }
                }

                // Decide which of the aSingDirections to use.
                if let Some(p) = prev {
                    if let Some((&first, rest)) = inside.split_first() {
                        // Not upstream (WR-512): start from the first inside direction,
                        // which is where the search's dAngleMin comes from. Upstream
                        // leaves the output at dir(0), so where the first inside
                        // direction is the closest (or the only one) the curve starts
                        // along a direction that need not point inside either domain.
                        *point.crv_deriv_mut() = dir(first);
                        // Find the singDirection closest to Prev->3DCurve_Direction.
                        let mut angle_min = angle(p, dir(first))?;
                        for &ii in rest {
                            let angle_test = angle(p, dir(ii))?;
                            if angle_test < angle_min {
                                *point.crv_deriv_mut() = dir(ii);
                                angle_min = angle_test;
                            }
                        }
                    } else {
                        // None points inside both domains.  Just use the prev direction.
                        *point.crv_deriv_mut() = p;
                    }
                } else if let Some(&first) = inside.first() {
                    // one inside direction, or several: use the first one
                    *point.crv_deriv_mut() = dir(first);
                }
                // else: no direction was inside both; leave it as it is
            } else {
                // continuing the curve: the direction closest to the last one
                let p = prev.unwrap_or(Vec3::UNDEF);
                *point.crv_deriv_mut() = dir(0);
                let mut angle_min = angle(p, dir(0))?;
                for kk in 1..sing_dir_count {
                    // direction test
                    let angle_test = angle(p, dir(kk))?;
                    if angle_test < angle_min {
                        angle_min = angle_test;
                        *point.crv_deriv_mut() = dir(kk);
                    }

                    // neg direction test
                    let angle_test = angle(p, -dir(kk))?;
                    if angle_test < angle_min {
                        angle_min = angle_test;
                        *point.crv_deriv_mut() = -dir(kk);
                    }
                }
                // (a minimum angle above 20 degrees is only reported upstream)
            }

            return Ok(());
        }

        // a single singular direction is not a valid result: a contact the intersector
        // cannot trace through, refused by name (`docs/ssi.md` §1)
        Err(SolidError::intersect(OP_SING, IntersectFailure::Tangent))
    }

    /// The singularity/coincidence case of matching principal curvatures and
    /// directions: with a previous direction the closest of `dirs`
    /// (`SM_IP_SINGULARITY`), else the direction of the smaller curvature
    /// (`SM_IP_COINCIDENCE`).
    fn pick_matching_direction(
        &self,
        point: &mut TsectPnt,
        prev: Option<Vec3>,
        dirs: [Vec3; 4],
        (prin_k1, prin_k2, prin_kv1, prin_kv2): (f64, f64, Vec3, Vec3),
    ) -> Result<()> {
        let [d0, d1, d2, d3] = dirs;
        *point.crv_deriv_mut() = d0;

        // when there is a prevPoint or a LastNode of m_vCurvePoints
        if let Some(p) = prev {
            // select the direction most like the previous point direction
            let mut angle_min = angle(p, d0)?;
            for d in [d1, d2, d3] {
                let angle_test = angle(p, d)?;
                if angle_test < angle_min {
                    angle_min = angle_test;
                    *point.crv_deriv_mut() = d;
                }
            }
            point.point_type = IntersectionPointType::Singularity;
        } else {
            // select the direction with the smallest radius of curvature
            *point.crv_deriv_mut() = if prin_k2.abs() < prin_k1.abs() {
                prin_kv2 * self.curve_trace_direction
            } else {
                prin_kv1 * self.curve_trace_direction
            };
            point.point_type = IntersectionPointType::Coincidence;
        }
        Ok(())
    }
}

/// A defect with the null pointer status upstream's `NULL` dereference has: a patch the
/// solve reaches through a branch with no node for its tree. `local_solve` and
/// `branch_is_gauss_separate` look the node up with `node` first, which already fails on a
/// branch without one, and `find_interior_curves` passes the solver's own solutions, whose
/// leaf save fills the node of both trees.
fn unbound_patch(op: &'static str) -> SolidError {
    Failure::new(
        op,
        IntersectFailure::Defect {
            why: "the solve reaches a patch only through a branch it checked or a solution it \
                  saved with a node for each tree, so one without it was built wrong",
        },
    )
    .with_status(SM_ERR_NULL_POINTER)
    .into_error()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    /// #38726: the curves before and after the ones taken out stay, and a list that holds fewer
    /// than the others loses only what it has of them.
    #[test]
    fn removed_curves_leave_the_others_in_order() {
        let mut out = InteriorCurves {
            curve_types: vec![TsectCurveType::Tangent, TsectCurveType::NearTangent],
            deviations: vec![0.0, 1.0, 2.0, 3.0],
            ..InteriorCurves::default()
        };
        out.remove(1, 3);
        assert_eq!(out.deviations, [0.0, 3.0]);
        assert!(matches!(out.curve_types[..], [TsectCurveType::Tangent]));
        out.remove(1, 1);
        out.remove(5, 7);
        assert_eq!(out.deviations, [0.0, 3.0]);
    }

    #[test]
    fn audit_483_singularity_alignment_skips_a_failed_angle() {
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let k = Kernel::default();
        let si = SurfaceIntersector::new(&k, &s, &d, &s, &d, false).unwrap();
        let mut point = TsectPnt::new();
        point.surface_pv[0] = eval(Vec3::X, Vec3::Y, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        point.surface_pv[1] = eval(Vec3::X, Vec3::Y, Vec3::Z, Vec3::ZERO, Vec3::ZERO);
        let result =
            si.adv_compute_singularity_point([Point2::ZERO; 2], &mut point, Some(Vec3::ZERO));
        // fork e7ebc8d (`ALIGN_DIR_WITH_PREVIOUS_POINT`): without an angle nothing is
        // aligned
        result.unwrap();
        assert_eq!(point.point_type, IntersectionPointType::TangentCurve);
    }

    #[test]
    /// fork e7ebc8d (`ALIGN_DIR_WITH_PREVIOUS_POINT`): a direction without an angle to
    /// the previous one is left as it is, and the trace goes on.
    fn audit_483_alignment_skips_failed_angles_without_flipping() {
        for (current, previous) in [
            (Vec3::ZERO, Vec3::X),
            (Vec3::X, Vec3::ZERO),
            (Vec3::X * 1e-30, Vec3::X),
        ] {
            let mut point = TsectPnt::new();
            *point.crv_deriv_mut() = current;
            assert!(current.angle_between(previous).is_err());
            align_with_previous(&mut point, Some(previous), 0.01);
            assert_eq!(point.crv_deriv(), current);
        }
        let mut point = TsectPnt::new();
        *point.crv_deriv_mut() = Vec3::X;
        align_with_previous(&mut point, Some(-Vec3::X), 0.01);
        assert_eq!(point.crv_deriv(), -Vec3::X);
        *point.crv_deriv_mut() = Vec3::ZERO;
        align_with_previous(&mut point, None, 0.01);
        *point.crv_deriv_mut() = Vec3::X * 1e300;
        align_with_previous(&mut point, Some(Vec3::X), 0.01);
        assert_eq!(point.crv_deriv(), Vec3::X * 1e300);
    }

    use crate::geom::vector2d::Vec2;
    use crate::surface::plane::Plane;

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct H;
    impl SolutionObject for H {
        fn kind(&self) -> crate::geom::solution_array::ObjectKind {
            crate::geom::solution_array::ObjectKind::Surface
        }
    }

    fn plane() -> Surface {
        Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn eval(du: Vec3, dv: Vec3, duu: Vec3, duv: Vec3, dvv: Vec3) -> [[Vec3; 3]; 3] {
        let n = du.cross(dv).unitize().unwrap();
        let z = Vec3::new(0.0, 0.0, 0.0);
        [[z, dv, dvv], [du, duv, Vec3::UNDEF], [duu, Vec3::UNDEF, n]]
    }

    /// The plane `y = 0.5`, `(u, v)` in `[0, 1]^2` at `(u, 0.5, v - 0.5)`: it meets
    /// [`plane`] (`z = 0`) at right angles in the line `(x, 0.5, 0)`, `x` in `[0, 1]`,
    /// which is `(u, v) = (x, 0.5)` on both.
    fn wall() -> Surface {
        Surface::from(Plane::new(
            Vec3::new(0.0, 0.5, -0.5),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    /// WR-80: a tangent start point that already lies on a found curve gives
    /// `TraceCurve` nothing to add, so the curve stays empty and open (`curve_is_closed`
    /// keeps what the last trace left, here the initial `false`) in the direction it
    /// started in, from an unbounded start point: the trace-back condition of
    /// `FindInteriorCurves` holds. Reversing the empty curve is `SM_ERR_NULL_POINTER`,
    /// which failed the whole intersection; an empty trace is not traced back.
    #[test]
    fn tangent_start_on_a_found_curve_is_not_traced_back() {
        let k = &Kernel::default();
        let (a, b) = (plane(), wall());
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si: AdvSurfaceIntersector<'_, '_, H> =
            AdvSurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        // a single point curve already found at (0.5, 0.5, 0), on the line
        let at = Vec3::new(0.5, 0.5, 0.0);
        let found = [Curve::from(
            BSplineCurve::create_degenerate_curve(3, at).unwrap(),
        )];
        let mut p = TsectPnt::new();
        p.point_type = IntersectionPointType::TangentPoint;
        p.curve_pv[0] = at;
        let start = si.base.alloc_point(p);
        assert!(!si.base.point(start).unwrap().is_bounded());
        assert_eq!(si.base.curve_trace_direction, 1.0);
        si.base.start_point = Some(start);

        let r = trace_both_ways(k, &mut si.base, start, &found);
        assert!(r.is_ok(), "the empty trace is traced back: {r:?}");
        assert!(si.base.curve_points().is_empty());
        assert!(!si.base.curve_is_closed);
        assert_eq!(si.base.curve_trace_direction, 1.0);
    }

    /// A crossing start point inside both domains is traced both ways: from
    /// `(0.5, 0.5, 0)` on the line `(x, 0.5, 0)` where [`plane`] and [`wall`] meet, the
    /// curve reaches both ends, `x = 0` and `x = 1`, its points on the line and in order
    /// along the first trace's direction (the start point's `crv_deriv`). The direction
    /// stays negated, as upstream leaves it.
    #[test]
    fn crossing_start_is_traced_both_ways() {
        let k = &Kernel::default();
        let (a, b) = (plane(), wall());
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si: AdvSurfaceIntersector<'_, '_, H> =
            AdvSurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        let start = si.base.alloc_point(TsectPnt::zeroed());
        si.base.curve_trace_direction = 1.0;
        let mid = Point2::new(0.5, 0.5);
        compute_point_values(k, &mut si.base, [mid, mid], start).unwrap();
        assert_eq!(
            si.base.point(start).unwrap().point_type,
            IntersectionPointType::Crossing
        );
        si.base.start_point = Some(start);
        let forward_x = si.base.point(start).unwrap().crv_deriv().x;
        assert!(forward_x.abs() > 0.5, "{forward_x}");

        trace_both_ways(k, &mut si.base, start, &[]).unwrap();
        assert_eq!(si.base.curve_trace_direction, -1.0);
        let xs: Vec<f64> = si
            .base
            .curve_points()
            .iter()
            .map(|&id| si.base.point(id).unwrap().crv_pos().x)
            .collect();
        let lo = xs.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!(lo < 1e-6 && hi > 1.0 - 1e-6, "{xs:?}");
        let in_order = if forward_x > 0.0 {
            xs.windows(2).all(|w| w[1] > w[0])
        } else {
            xs.windows(2).all(|w| w[1] < w[0])
        };
        assert!(in_order, "{xs:?} against crv_deriv.x {forward_x}");
        for &id in si.base.curve_points() {
            let q = si.base.point(id).unwrap().crv_pos();
            assert!(
                (q.y - 0.5).abs() < 1e-9 && q.z.abs() < 1e-9,
                "{q:?} is off the line"
            );
        }
    }

    /// #27461 (a review finding on #27932): the start points go unsolved only for two surfaces whose
    /// met leaf pairs are all proved apart, never in a self intersection. There the pairs
    /// whose domains overlap, touch or neighbour across the closure are rejected before the
    /// hull test, so "every tested pair apart" does not cover the surface, and a start may
    /// still lead Newton to a crossing among the rejected pairs. Before, a self intersection
    /// skipped its starts on the same flag.
    #[test]
    fn only_two_surfaces_proved_apart_skip_their_start_points() {
        let k = &Kernel::default();
        let s = plane();
        let other = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut itself: AdvSurfaceIntersector<'_, '_, H> =
            AdvSurfaceIntersector::new(k, &s, &d, &s, &d, false).unwrap();
        let mut two: AdvSurfaceIntersector<'_, '_, H> =
            AdvSurfaceIntersector::new(k, &s, &d, &other, &d, false).unwrap();
        assert!(itself.base.doing_self_intersection && !two.base.doing_self_intersection);
        for si in [&mut itself, &mut two] {
            si.all_pairs_apart = false;
            assert!(!si.skips_start_points());
        }
        itself.all_pairs_apart = true;
        two.all_pairs_apart = true;
        assert!(
            !itself.skips_start_points(),
            "a self intersection skipped its start points"
        );
        assert!(two.skips_start_points());
    }

    #[test]
    fn construct_defaults() {
        let k = &Kernel::default();
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let si: AdvSurfaceIntersector<'_, '_, H> =
            AdvSurfaceIntersector::new(k, &s, &d, &s, &d, false).unwrap();
        assert_eq!(si.closest_value(), BIG_DOUBLE);
        assert!(si.separate_gauss_maps());
        assert_eq!(si.solver.num_trees, 2);
        assert_eq!(si.solver.solution_requested, SolutionRequested::Nodes);
        assert!(si.is_kind_of(TYPE));
        assert!(!si.is_kind_of(7));
    }

    #[test]
    fn solve_depth_guard_rejects_before_touching_branch_state() {
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut tree = crate::geom::tree::Tree::new(None);
        for _ in 0..global_solver::MAX_SOLVE_DEPTH {
            tree.add_node(TreeNode::new());
        }
        let k = &Kernel::default();
        let mut si: AdvSurfaceIntersector<'_, '_, H> =
            AdvSurfaceIntersector::new(k, &s, &d, &s, &d, false).unwrap();
        si.solver.trees[0] = Some(&tree);
        si.solve_depth = global_solver::MAX_SOLVE_DEPTH + 1;
        si.separate_gauss_maps = false;
        assert!(matches!(
            si.solve_branch(&[None; global_solver::MAX_SOLVER_TREES]),
            Err(SolidError::InvalidInput { .. })
        ));
        assert_eq!(si.solve_depth, global_solver::MAX_SOLVE_DEPTH + 1);
        assert!(!si.separate_gauss_maps);
    }

    #[test]
    fn dupin_kinds() {
        let k = &Kernel::default();
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let si: AdvSurfaceIntersector<'_, '_, H> =
            AdvSurfaceIntersector::new(k, &s, &d, &s, &d, false).unwrap();
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let zero = Vec3::new(0.0, 0.0, 0.0);
        // bowl: one ellipse above
        let mut e = eval(x, y, z, zero, z * 2.0);
        let dp = si.make_dupin(&mut e, z).unwrap();
        assert_eq!(dp.above.len(), 1);
        assert!(dp.below.is_empty());
        // saddle: 2 above, 2 below
        let mut e = eval(x, y, z, zero, -z);
        let dp = si.make_dupin(&mut e, z).unwrap();
        assert_eq!((dp.above.len(), dp.below.len()), (2, 2));
        // cylinder: two lines
        let mut e = eval(x, y, z, zero, zero);
        let dp = si.make_dupin(&mut e, -z).unwrap();
        assert_eq!((dp.above.len(), dp.below.len()), (0, 2));
        // plane: nothing
        let mut e = eval(x, y, zero, zero, zero);
        let dp = si.make_dupin(&mut e, z).unwrap();
        assert!(dp.above.is_empty() && dp.below.is_empty());
    }

    #[test]
    fn plane_against_saddle_is_singular() {
        let k = &Kernel::default();
        let s = plane();
        let d = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let mut si: AdvSurfaceIntersector<'_, '_, H> =
            AdvSurfaceIntersector::new(k, &s, &d, &s, &d, false).unwrap();
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let mut p = TsectPnt::new();
        p.surface_pv[0] = eval(x, y, zero, zero, zero);
        p.surface_pv[1] = eval(x, y, z, zero, -z);
        *p.crv_pos_mut() = zero;
        *p.uv_pos_mut(SrfIndex::First) = Point2::new(0.0, 0.0);
        *p.uv_pos_mut(SrfIndex::Second) = Point2::new(0.0, 0.0);
        let id = si.base.alloc_point(p);
        si.compute_singularity_point([Point2::new(0.0, 0.0); 2], id, None)
            .unwrap();
        let p = si.base.point(id).unwrap();
        assert_eq!(p.point_type, IntersectionPointType::Singularity);
        assert!((p.crv_deriv().length() - 1.0).abs() < 1e-12);
    }

    /// The plane-vs-saddle singular directions of
    /// [`plane_against_saddle_is_singular`] for `curve_trace_direction = -1`, in the
    /// order `ComputeSingularityPoint` stores them: `-x - y`, `x + y`, `-x + y`,
    /// `x - y` (the two asymptotic directions of the saddle and their negations).
    const SING: f64 = core::f64::consts::FRAC_1_SQRT_2;

    /// Runs the production start-point path (`compute_singularity_point` with an arena
    /// previous point) using supplied plane-vs-saddle differential values at the origin.
    /// The surfaces provide the domains; their cached point derivatives are set below
    /// rather than obtained by evaluating a modeled saddle. Returns the point's type
    /// and selected curve derivative.
    fn singular_start(k: &Kernel, domain1: Extent2d, prev: Vec3) -> (IntersectionPointType, Vec3) {
        let s = plane();
        let domain2 = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        // `from_fillet_intersector` keeps the given domains: the plane's natural domain
        // is [0, 1]^2, and the point sits on the u = 0 and v = 0 edges the test varies.
        let mut si: AdvSurfaceIntersector<'_, '_, H> =
            AdvSurfaceIntersector::new(k, &s, &domain1, &s, &domain2, true).unwrap();
        // The stored order above is the one for -1.
        si.base.curve_trace_direction = -1.0;
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let mut p = TsectPnt::new();
        p.surface_pv[0] = eval(x, y, zero, zero, zero);
        p.surface_pv[1] = eval(x, y, z, zero, -z);
        *p.crv_pos_mut() = zero;
        *p.uv_pos_mut(SrfIndex::First) = Point2::new(0.0, 0.0);
        *p.uv_pos_mut(SrfIndex::Second) = Point2::new(0.0, 0.0);
        let mut prev_pnt = TsectPnt::new();
        *prev_pnt.crv_deriv_mut() = prev;
        let prev_id = si.base.alloc_point(prev_pnt);
        let id = si.base.alloc_point(p);
        si.compute_singularity_point([Point2::new(0.0, 0.0); 2], id, Some(prev_id))
            .unwrap();
        let p = si.base.point(id).unwrap();
        (p.point_type, p.crv_deriv())
    }

    #[test]
    fn singular_start_uses_the_only_inside_direction_when_fixed() {
        // Only +x +y points into the plane's [0, 1] x [0, 1] domain, and it is the
        // second stored direction: upstream leaves the result at the first (-x -y),
        // which points into neither domain.
        let domain1 = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let inside = Vec3::new(SING, SING, 0.0);

        let on = singular_start(&Kernel::default(), domain1, inside);
        assert_eq!(on.0, IntersectionPointType::Singularity);
        assert!((on.1 - inside).length() < 1e-6, "fixed: {:?}", on.1);
    }

    #[test]
    fn singular_start_uses_the_nearest_first_inside_direction_when_fixed() {
        // The plane's [0, 1] x [-1, 1] domain holds +x +y and +x -y; the first inside
        // direction is +x +y and it is the nearest to the previous one.
        let domain1 = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let nearest = Vec3::new(SING, SING, 0.0);

        let on = singular_start(&Kernel::default(), domain1, nearest);
        assert!((on.1 - nearest).length() < 1e-6, "fixed: {:?}", on.1);
    }

    #[test]
    fn singular_start_still_takes_a_later_inside_direction_when_fixed() {
        // The first inside direction is +x +y, but +x -y is the nearest to the previous
        // one: the later-angle search must still replace the initial choice.
        let domain1 = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let later = Vec3::new(SING, -SING, 0.0);

        let on = singular_start(&Kernel::default(), domain1, later);
        assert!((on.1 - later).length() < 1e-6, "fixed: {:?}", on.1);
    }

    #[test]
    fn singular_start_keeps_the_first_direction_when_it_is_inside() {
        // With every direction inside, the first stored direction already is inside and
        // the nearest to the previous one, which is taken.
        let domain1 = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let nearest = Vec3::new(-SING, -SING, 0.0);

        let on = singular_start(&Kernel::default(), domain1, nearest);
        assert_eq!(on.0, IntersectionPointType::Singularity);
        assert!((on.1 - nearest).length() < 1e-6, "fixed: {:?}", on.1);
    }

    #[test]
    fn add_sing_dir_dedupes_and_bounds() {
        let mut dirs = [Vec3::UNDEF; MAX_SING_DIRS];
        let mut n = 0;
        let x = Vec3::new(1.0, 0.0, 0.0);
        add_sing_dir(x, &mut n, &mut dirs).unwrap();
        add_sing_dir(x, &mut n, &mut dirs).unwrap();
        assert_eq!(n, 1);
        for i in 1..8 {
            let a = f64::from(i) * 0.7;
            add_sing_dir(Vec3::new(det::cos(a), det::sin(a), 0.0), &mut n, &mut dirs).unwrap();
        }
        assert_eq!(n, 8);
        assert!(add_sing_dir(Vec3::new(0.0, 0.0, 1.0), &mut n, &mut dirs).is_err());
    }

    /// Two rounds of radius 2 touching at a knife edge's top (#2695) cross in branches
    /// 2 atan(1 / sqrt(21)) = 24.6 degrees apart: two directions, not one.
    #[test]
    fn add_sing_dir_keeps_close_branches() {
        let mut dirs = [Vec3::UNDEF; MAX_SING_DIRS];
        let mut n = 0;
        let a = det::atan(1.0_f64 / 21.0_f64.sqrt());
        add_sing_dir(Vec3::new(det::cos(a), det::sin(a), 0.0), &mut n, &mut dirs).unwrap();
        add_sing_dir(Vec3::new(det::cos(a), -det::sin(a), 0.0), &mut n, &mut dirs).unwrap();
        assert_eq!(n, 2);
    }
}
