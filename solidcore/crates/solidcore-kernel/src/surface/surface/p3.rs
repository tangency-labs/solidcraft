//! `SmSurface`, part 3: the geometric properties and normal section at a point, the
//! singular sides, the coverage of another coincident surface, the shape match of two
//! evaluations, and the local solves of the surface/surface/plane, surface/surface
//! (minimize, maximize, normalize, signed directed minimize) and three-surface
//! intersections with their Newton equation sets.
//!
//! Upstream: `source/SMLib/src/SmSurface.cpp`, `source/SMLib/inc/SmSurface.h`.
//! The file is split over several plan units (`surface.surface_p1`, `_p2`, ...); each lives
//! in its own submodule and adds methods to [`Surface`] (or free functions).
//!
//! | Rust                                              | Upstream                                         |
//! |---------------------------------------------------|--------------------------------------------------|
//! | [`Surface::evaluate_geometric`], [`evaluate_geometric_of`] | `SmSurface::EvaluateGeometric`          |
//! | [`Surface::evaluate_normal_section`], [`evaluate_normal_section_of`], [`SurfaceNormalSection`] | `SmSurface::EvaluateNormalSection` |
//! | [`Surface::get_singularities`], [`Surface::get_singularities_of_face`], [`Singularities`] | `SmSurface::GetSingularities`                    |
//! | [`Surface::cover_coincident_surface_deferring_trims`], [`CoverCoincident`], [`ContinuationFold`] | `SmSurface::CoverCoincidentSurface` |
//! | [`Surface::calculate_tight_bounding_box`]        | `SmSurface::CalculateTightBoundingBox`           |
//! | [`check_shape_match`]                             | `smsurf_CheckShapeMatch`                         |
//! | [`FindPsNormalEnfo`] (`EvalNFunctions`)           | `SmFindPSNormalENFO::Evaluate` (struct: `surface.surface_p1`) |
//! | [`SssIntersectEnfo`] (`EvalNFunctions`)           | `SmSSSIntersectENFO::Evaluate` (struct: `surface.surface_p1`) |
//! | [`Surface::local_plane_surface_intersect`]        | `SmSurface::LocalPlaneSurfaceIntersect`          |
//! | [`Surface::local_surface_solve`], [`LocalSurfaceSolution`] | `SmSurface::LocalSurfaceSolve`          |
//! | [`Surface::local_surface_surface_intersect`], [`LocalSssSolution`] | `SmSurface::LocalSurfaceSurfaceIntersect` |
//! | `DropCurveFail::copy` ([`Clone`])                 | `SmDropCurveFail::Copy`                          |
//! | [`is_point_on_normal`](super::p4::is_point_on_normal), [`SurfaceEval::eval_normal`](super::p2::SurfaceEval) (co-ported in `p4`) | `smsurf_IsPointOnNormal`, `SmSurfaceEval::EvalNormal` |
//!
//! Deviations:
//! - **Out-params** become return values; a solve that finds nothing returns `None`.
//! - **Temporary out-of-bounds evaluation.** `SmTemporaryChangeValue` on the
//!   `OutOfBoundsEnabled` flag of the (B-spline based) surfaces is done on the surface
//!   itself where it is `&mut` ([`Surface::cover_coincident_surface_deferring_trims`]) and on an
//!   out-of-bounds copy where upstream changes a `const` surface
//!   ([`Surface::local_surface_surface_intersect`]); that copy is an evaluation copy
//!   (exact knots, owner kept), not the copy constructor, so it evaluates the surface
//!   upstream evaluates.
//! - **Ignored statuses.** Where upstream ignores the status of an evaluation its
//!   outputs keep their previous values (initially undefined); the port does the same
//!   and still propagates [`SolidError::Unported`]. Where the fork passes the status on
//!   (WR-663, tangency-labs/smlib 21dcf69: the tight box's corner and extreme point
//!   evaluations and direction solves, `CoverCoincidentSurface`'s point evaluations,
//!   domain clip and `AdjustSTEPUVDomain`, the shape match's normal sections and the
//!   plane normal's unitization) the port returns it too, and a boundary that cannot be
//!   evaluated is not shown singular. When `LocalSurfaceSolve`'s equations cannot be
//!   evaluated at the guess (upstream's solver reports that guess found), the guess is
//!   kept only for a minimum whose two surface points there coincide by the equations'
//!   own small-gap test; otherwise there is no solution. The solver itself reports no
//!   solution there (WR-20); this call site checks the guess as the solver cannot.
//! - **Tolerance of a surface.** `SmTol::GetApproxTol3d(this)` is the system value for a
//!   surface without an owner; for an owned surface it is half the face tolerance the
//!   caller that has the face passes ([`Surface::get_singularities_of_face`], used by
//!   the face props), else the one the B-rep cached on the surface
//!   ([`Surface::owner_zone_tol_3d`]); a bare face handle without it returns
//!   [`SolidError::Unported`] (`topology.face_p2`).
//! - **`SmFace::RemoveUVTrimCurves` at the end of `CoverCoincidentSurface`.** A surface
//!   holds only its owner handle, not the B-rep, so it cannot delete its face's UV trim
//!   curves itself. [`Surface::cover_coincident_surface_deferring_trims`] returns the
//!   face in [`CoverCoincident::remove_uv_trim_curves_of`] and the caller that holds the
//!   B-rep runs `topology::face::p1::remove_uv_trim_curves` right after the call (nothing
//!   runs in between, so the order is upstream's). There is no entry point that skips
//!   the deletion: every caller receives the face.
//! - **A folded continuation is not covered** (WR-407; upstream merges onto it).
//!   SolidCraft change, tangency-labs/smlib 1b6f5fa (`SmSurface::CoverCoincidentSurface`,
//!   before its `AdjustSTEPUVDomain`): when a B-spline-based surface would be extended
//!   past its natural domain, its normal may not turn back between neighbouring samples
//!   of a 21 x 21 grid over the domain the merge uses; otherwise the cover fails (the
//!   faces keep the edge between them) instead of merging onto a continuation that is not
//!   one sheet, and [`CoverCoincident::fold`] names the reversed pair
//!   ([`ContinuationFold`]). tangency-labs/solidcore#434. The fork also refused any
//!   sample whose normal is not longer than `SM_EFF_ZERO_SQRT` times the normal at the
//!   centre of the natural domain. Past the natural domain this rule is kept, and a
//!   normal within its rounding bound refuses there too ([`ContinuationFold::Vanishes`]):
//!   the continuation may run into a pole or a cusp, such as the pole a hemisphere's
//!   continuation reaches, and the merged face would take it on. The refusal is
//!   sampled and conservative: a sample just past one of the surface's own degenerate
//!   edges can fall below the cut-off and refuse too. ("Natural domain" is the surface's
//!   current STEP domain, which an earlier cover may already have grown.)
//!   Inside the natural domain (boundary included) it refused covers at the surface's
//!   own degenerate points (an edge where `Du` and `Dv` are parallel, whose normal is
//!   exactly zero, or a collapsed edge, whose evaluated normal is short but has its limit
//!   direction), which the face already has. There a sample whose computed normal is no
//!   longer than the cross product's own rounding bound (`2 γ_4 |Du| |Dv|`) has no
//!   direction and witnesses nothing: each comparison bridges it to the last sample with
//!   a direction along its grid row and column, so a reversal across it is still a fold.
//!   Any other normal, however short, is compared by its direction. A non-finite normal
//!   refuses (the fork's NaN unit vector passed its comparisons).
//! - **A face across a wrapped seam is covered** (WR-599; the fork's
//!   tangency-labs/smlib@16bf1cb; upstream refuses every crossing). A boundary step across this surface's seam in a
//!   direction it is closed in over its natural domain is no failure, and the domain
//!   keeps its period there; an open direction or a pole still refuses. The fork's
//!   `bAcrossWrappedSeams` (default `TRUE`, tangency-labs/smlib@b518bbe) is the
//!   `across_wrapped_seams` argument of the context variant: `false` keeps the cover
//!   within one period.

use crate::curve::curve::p5::CurveMemoKey;
use crate::error::surface::SurfaceFailure;
use crate::error::{ignored, Result, SolidError};
use crate::geom::assert_array::labels;
use crate::geom::extent1d::{Extent1d, ExtentNd};
use crate::geom::extent2d::{Extent2d, SS_NONE, SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::local_solve_nd::{
    BoundaryHandler, EvalNFunctions, LocalSolveNd, TerminationReason,
};
use crate::geom::matrix::Matrix;
use crate::geom::object::ObjectRef;
use crate::geom::solution_array::SolutionObject;
use crate::geom::tol::{approx_tol3d, approx_tol_3d, SmallTopoType};
use crate::geom::vector3d::sqrt as sm_sqrt;
use crate::kernel::Kernel;
use crate::math::{
    max2, max3, min2, rad_to_deg, Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ,
    EFF_ZERO_SQRT,
};
use crate::nurbs::b_spline_surface::LocationType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::plane::Plane;
use std::sync::Mutex;

use super::fold_certificate::{FoldCertificate, NotProvedReason};
use super::p1::{
    crossed_seam_or_pole, evaluate_1st_derivatives, evaluate_2nd_derivatives,
    evaluate_normal_section as smsurf_evaluate_normal_section, FindPsNormalEnfo, SsNormalizeEnfo,
    SspIntersectEnfo, SssIntersectEnfo, SurfaceSolveContext, MAX_STEP_RATIO,
};
use super::p2::evaluate_geometric as smsurf_evaluate_geometric;
use super::p2::{GeometricProperties, SurfaceEvaluate};
use super::p4::NoObject;
use super::p7::{approx_derivative_lengths, check_seam_drop};
use super::{Surface, SurfaceKind};

const OP_FIND_PS_NORMAL: &str = "surface::surface::p3::FindPsNormalEnfo::evaluate";
const OP_SSS_INTERSECT: &str = "surface::surface::p3::SssIntersectEnfo::evaluate";
const OP_LOCAL_SOLVE: &str = "surface::surface::p3::Surface::local_surface_solve";
const OP_PVV: &str = "surface::surface::p3::evaluate_pvv";

/// `lSmpCnt` of `GetSingularities`: the samples along a natural boundary.
const SMP_CNT: usize = 5;
/// `lNumSamples` of `CoverCoincidentSurface`: the grid is `6 x 6` points.
const NUM_SAMPLES: usize = 6;
/// `lNumBdrySamples` of `CoverCoincidentSurface`: the samples along each boundary.
const NUM_BDRY_SAMPLES: usize = 15;
/// `lNumFoldSamples` of the fork's `CoverCoincidentSurface`: the `21 x 21` grid over the
/// extended domain whose normals must not turn back, nor vanish past the natural domain.
const NUM_FOLD_SAMPLES: usize = 21;
/// `lNumFoldSamples - 1.0`: the grid's step in fractions of the domain.
const NUM_FOLD_SAMPLES_DENOM: f64 = (NUM_FOLD_SAMPLES - 1) as f64;

/// `Side` of an upstream `bFromLeft` flag.
const fn side(from_left: bool) -> Side {
    if from_left {
        Side::Left
    } else {
        Side::Right
    }
}

/// The tolerance a surface is solved at, `SmTol::GetApproxTol3d(const SmObject*)` of a
/// surface: half the zone tolerance of its face (`SmSurface::GetFace()->GetTolerance()`),
/// the system one for a surface without face.
///
/// A [`Surface`] holds only an owner handle, not the B-rep, so the face's tolerance
/// (`SmFace::GetTolerance`, `topology.face_p2`) is passed by a caller that has the face:
/// `face_tolerance` is `Some` for a surface known to be that face's own surface, and the
/// zone tolerance of the face is then used whether or not the handle is set. Otherwise
/// a surface with a face uses the tolerance its B-rep cached on it
/// ([`Surface::owner_zone_tol_3d`]).
fn surface_approx_tol_3d(
    k: &Kernel,
    surface: &Surface,
    face_tolerance: Option<f64>,
) -> Result<f64> {
    if let Some(zone) = face_tolerance {
        // SmApproxTol3d(.5 * GetZoneTol3d(pSurf)), the face's stored zone tolerance
        return Ok(approx_tol3d(k, 0.5 * zone));
    }
    // SmTol::GetApproxTol3d(this) = .5 * GetZoneTol3d(this): GetFace() ? its tolerance
    // : the system's (a surface owned by an offset with no face uses the latter)
    // the face's tolerance cached on the surface by its B-rep; a bare face handle
    // without it stays UNPORTED(topology.face_p2): SmFace::GetTolerance
    // (`Surface::face_zone_tol_3d`); the face props pass it through
    // `get_singularities_of_face`
    // Proof (unreachable): a B-rep face's surface carries the face tolerance
    // (Brep::sync_face_surface_tolerance invariant, see Surface::face_zone_tol_3d); 0 hits
    // in the green difftest sweep.
    if let Some(zone) = surface.face_zone_tol_3d()? {
        return Ok(approx_tol3d(k, 0.5 * zone));
    }
    Ok(approx_tol_3d(k, SmallTopoType::NormalSize))
}

/// `GetOutOfBoundsEnabled` of a surface that is an `SmBSplineSurface` (a B-spline
/// surface, a plane, an analytic kind or a surface of revolution or extrusion); `None` for the other kinds
/// (`SM_CAST_NONNULL_PTR(SmBSplineSurface, ..)` is null, so `SmTemporaryChangeValue`
/// changes a local instead). An `SmSTEPSurface` is an `SmSurface`, not a B-spline surface.
pub fn out_of_bounds_enabled(surface: &Surface) -> Option<bool> {
    match surface.kind() {
        SurfaceKind::BSpline(s) => Some(s.is_out_of_bounds_enabled()),
        SurfaceKind::ProceduralBlend(pb) => {
            let s = pb.net();
            Some(s.is_out_of_bounds_enabled())
        }
        SurfaceKind::BallPatch(bp) => {
            let s = bp.net();
            Some(s.is_out_of_bounds_enabled())
        }
        SurfaceKind::Plane(s) => Some(s.is_out_of_bounds_enabled()),
        SurfaceKind::Cone(s) => Some(s.rev().is_out_of_bounds_enabled()),
        SurfaceKind::Sphere(s) => Some(s.base().is_out_of_bounds_enabled()),
        SurfaceKind::Torus(s) => Some(s.base().is_out_of_bounds_enabled()),
        SurfaceKind::SurfOfRevolution(s) => Some(s.is_out_of_bounds_enabled()),
        SurfaceKind::SurfOfExtrusion(s) => Some(s.is_out_of_bounds_enabled()),
        SurfaceKind::OffsetSurface(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::SrfInVolume(_) => None,
    }
}

/// Sets the `m_bOutOfBoundsEnabled` member of a B-spline based surface (no-op for other
/// kinds). Only the `SmBSplineSurface` member changes, as `SmTemporaryChangeValue`
/// through `GetOutOfBoundsEnabled()` does: a surface of revolution's generator keeps its
/// own flag (the virtual `SmSurfOfRevolution::SetOutOfBoundsEnabled` is not called).
pub fn set_out_of_bounds_enabled(surface: &mut Surface, enabled: bool) {
    match surface.kind_mut() {
        SurfaceKind::BSpline(s) => *s.out_of_bounds_enabled_mut() = enabled,
        SurfaceKind::ProceduralBlend(pb) => {
            let s = pb.net_mut();
            *s.out_of_bounds_enabled_mut() = enabled;
        }
        SurfaceKind::BallPatch(bp) => *bp.net_mut().out_of_bounds_enabled_mut() = enabled,
        SurfaceKind::Plane(s) => s.set_out_of_bounds_enabled(enabled),
        SurfaceKind::Cone(s) => *s.rev.base_mut().out_of_bounds_enabled_mut() = enabled,
        SurfaceKind::Sphere(s) => *s.base.base_mut().out_of_bounds_enabled_mut() = enabled,
        SurfaceKind::Torus(s) => *s.base.base_mut().out_of_bounds_enabled_mut() = enabled,
        SurfaceKind::SurfOfRevolution(s) => *s.base_mut().out_of_bounds_enabled_mut() = enabled,
        SurfaceKind::SurfOfExtrusion(s) => *s.base_mut().out_of_bounds_enabled_mut() = enabled,
        SurfaceKind::OffsetSurface(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::SrfInVolume(_) => {}
    }
}

/// A copy of `surface` that evaluates out of bounds, when it is a B-spline based
/// surface that does not already (the `SmTemporaryChangeValue` of a `const` surface).
/// Upstream changes the flag on the surface itself, so this is an evaluation copy
/// ([`Surface::clone_for_evaluation`]: knots exactly as they are, owner kept), not the
/// copy constructor, whose knot fix-up can move near-coincident knots.
///
/// # Errors
///
/// Those of [`Surface::clone_for_evaluation`] (a geometry graph nested too deep).
fn out_of_bounds_copy(surface: &Surface) -> Result<Option<Surface>> {
    if out_of_bounds_enabled(surface) == Some(false) {
        let mut copy = surface.clone_for_evaluation()?;
        set_out_of_bounds_enabled(&mut copy, true);
        Ok(Some(copy))
    } else {
        Ok(None)
    }
}

/// The 3x3 evaluation matrix of `Evaluate(uv, 2, 2, .., TRUE, ..)`: entry `[i][j]` is the
/// derivative `i` times in `u` and `j` times in `v`; the entries of the lower half (not
/// computed) are undefined.
fn evaluate_pvv<S: SurfaceEvaluate + ?Sized>(
    k: &Kernel,
    surface: &S,
    uv: Point2,
    u_side: Side,
    v_side: Side,
) -> Result<[[Vec3; 3]; 3]> {
    let m = surface.evaluate(
        k,
        uv,
        2,
        2,
        EvaluateFlags {
            u_side,
            v_side,
            only_upper_half: true,
            non_zero_tangents: false, // exact Tangent values
        },
    )?;
    let mut pvv = [[Vec3::UNDEF; 3]; 3];
    for (i, row) in pvv.iter_mut().enumerate() {
        for (j, slot) in row.iter_mut().enumerate() {
            if let Some(v) = m.get(i).and_then(|r| r.get(j)) {
                *slot = *v;
            }
        }
    }
    if m.len() < 3 {
        return Err(SolidError::invalid_input(
            OP_PVV,
            "evaluation result too short",
        ));
    }
    Ok(pvv)
}

/// The unit normal, the tangent-plane direction and the curvature of a normal section
/// ([`Surface::evaluate_normal_section`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceNormalSection {
    /// `rTangentPlaneDirection`: the unit vector in the direction projected into the
    /// tangent plane.
    pub tangent: Vec3,
    /// `rdCurvatureValue`: the curvature of the theoretical surface curve with that
    /// tangent.
    pub curvature: f64,
    /// `rSurfaceNormalVector`: the unit surface normal.
    pub normal: Vec3,
}

/// The singular sides of a surface ([`Surface::get_singularities`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Singularities {
    /// The return value: an or of `SS_UMIN`, `SS_VMIN`, `SS_UMAX`, `SS_VMAX` for the
    /// sides within `SM_EFF_ZERO` of being a pole.
    pub singular: u32,
    /// `plApproxSingularities`: the sides whose sample points are within the
    /// approximation tolerance of one another.
    pub approx_singular: u32,
    /// `pPolePoints`: `[UMin, VMin, UMax, VMax]`, undefined for a side that is not
    /// (approximately) singular; `None` when not asked for.
    pub pole_points: Option<[Point3; 4]>,
    /// `pPoleNormals`: as `pole_points`, the normals.
    pub pole_normals: Option<[Vec3; 4]>,
}

/// The result of [`Surface::cover_coincident_surface_deferring_trims`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverCoincident {
    /// `rbSuccess`: the other surface fits inside this one.
    pub success: bool,
    /// `rdMaxDist`: the maximum distance found (`SM_BIG_DOUBLE` when not successful).
    pub max_dist: f64,
    /// `pOptCoveredSTEPDomain`: the covered subset in this surface's STEP parameters,
    /// valid when `success`.
    pub covered_step_domain: Option<Extent2d>,
    /// Not upstream (tangency-labs/solidcraft#37410): the latitudes in degrees of the poles of
    /// this sphere that `covered_step_domain` reaches only because they were placed in the other
    /// sphere's domain (`Sphere::pole_reach`), the dropped points having stopped short of them;
    /// [`Extent1d::has_negative_length`] when there is none.
    pub placed_poles: Extent1d,
    /// The face owning this surface whose `SmFace::RemoveUVTrimCurves` upstream runs at
    /// the end of a successful call: the caller holding the B-rep runs it
    /// (`topology::face::p1::remove_uv_trim_curves`) right after the call. `None` on
    /// failure and for a surface no face owns.
    pub remove_uv_trim_curves_of: Option<ObjectRef>,
    /// Why the cover failed when the continuation it would merge onto is not one sheet
    /// (WR-407); `None` on success and on every other failure.
    pub fold: Option<ContinuationFold>,
}

/// The witness that the continuation of a B-spline-based surface past its natural
/// domain folds over the domain a cover would merge onto (WR-407), found on the
/// `21 x 21` grid over that domain. The points are in the surface's STEP parameters. `uv`
/// is the later sample in grid order (u major, then v) and `neighbour` the sample it was
/// compared with: the one before it along its grid row or column, past any sample whose
/// normal has no direction (no longer than its rounding bound).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ContinuationFold {
    /// The unit normals at `uv` and `neighbour` turn back: their dot product `dot` is not
    /// positive.
    TurnsBack {
        /// The later sample.
        uv: Point2,
        /// The sample compared with it.
        neighbour: Point2,
        /// The dot product of the two unit normals.
        dot: f64,
    },
    /// At `uv`, outside the surface's natural domain, the normal vanishes: its length
    /// `length` is not above `cutoff`, `SM_EFF_ZERO_SQRT` times the length of the normal
    /// at the centre of the natural domain, or not above its own rounding bound `noise`. The
    /// continuation may run into a degenerate point (a pole or a cusp) there; the
    /// refusal is conservative and also catches a sample just past one of the surface's
    /// own degenerate edges.
    Vanishes {
        /// The sample.
        uv: Point2,
        /// The length of the normal there.
        length: f64,
        /// The fork's cut-off.
        cutoff: f64,
        /// The rounding bound of the normal there (`2 γ_4 |Du| |Dv|`).
        noise: f64,
    },
    /// The first derivatives could not be evaluated at `uv` (or at the centre of the
    /// natural domain, for the cut-off of [`ContinuationFold::Vanishes`]), or the normal
    /// at `uv` is not finite.
    NotEvaluated {
        /// The sample.
        uv: Point2,
    },
    /// No sample witnesses a fold, but the continuation could not be proved free of
    /// folds near `uv` ([`super::fold_certificate::certify_no_fold`]): `reason` says
    /// what was not proved. Sampling alone cannot accept a cover: a fold can lie between
    /// samples.
    NotCertified {
        /// The centre of the piece that failed (or of the merge domain).
        uv: Point2,
        /// What was not proved.
        reason: NotProvedReason,
    },
}

/// A two-surface local solution ([`Surface::local_surface_solve`] and
/// [`Surface::local_plane_surface_intersect`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalSurfaceSolution {
    /// `m_dSolutionValue`: the distance between the surface points (signed for a signed
    /// directed minimize).
    pub distance: f64,
    /// The parameter on this surface.
    pub uv: Point2,
    /// The parameter on the other surface.
    pub other_uv: Point2,
}

/// The solution of [`Surface::local_surface_surface_intersect`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalSssSolution {
    /// `m_dSolutionValue`: the maximum distance between the surface points.
    pub distance: f64,
    /// The parameter on the first surface.
    pub uv1: Point2,
    /// The parameter on the second surface.
    pub uv2: Point2,
    /// The parameter on the third surface.
    pub uv3: Point2,
}

/// Bounds of 2-D parameter domains as the intervals of a Newton problem.
fn domain_intervals(domains: &[&Extent2d], extra: Option<Extent1d>) -> ExtentNd {
    let mut intervals = ExtentNd::new(domains.len() * 2 + usize::from(extra.is_some()));
    let mut at = 0;
    for domain in domains {
        for ivl in [
            Extent1d::from_min_max(domain.min().x, domain.max().x),
            Extent1d::from_min_max(domain.min().y, domain.max().y),
        ] {
            if let Some(slot) = intervals.get_mut(at) {
                *slot = ivl;
            }
            at += 1;
        }
    }
    if let Some(ivl) = extra {
        if let Some(slot) = intervals.get_mut(at) {
            *slot = ivl;
        }
    }
    intervals
}

/// Entry `i` of a solution vector.
fn nth(v: &[f64], i: usize, op: &'static str) -> Result<f64> {
    v.get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(op, "solution vector too short"))
}

/// The parameter pair at entries `i` and `i + 1` of a solution vector.
fn uv_at(v: &[f64], i: usize, op: &'static str) -> Result<Point2> {
    Ok(Point2::new(nth(v, i, op)?, nth(v, i + 1, op)?))
}

/// Whether two surface evaluations (matrices with two derivatives) match in position,
/// normal and the normal curvatures in the directions of the first surface's first
/// derivatives (`smsurf_CheckShapeMatch`) and, not upstream (#19957), in the direction
/// between them, so that the whole second fundamental form is compared.
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` (zero-length vector) for a vanishing normal; those of the
/// normal section evaluations (passed on as the fork, WR-663).
pub fn check_shape_match(
    pvv0: &mut [[Vec3; 3]; 3],
    pvv1: &mut [[Vec3; 3]; 3],
    this_xsect_tol_3d: f64,
    ang_tol_rad: f64,
) -> Result<bool> {
    let p00 = pvv0[0][0];
    let p10 = pvv0[1][0];
    let p01 = pvv0[0][1];
    let q00 = pvv1[0][0];
    let q10 = pvv1[1][0];
    let q01 = pvv1[0][1];

    // Check positions first (order 0).
    if !p00.closer_than(this_xsect_tol_3d, q00) {
        return Ok(false);
    }

    // Next check normals (order 1).
    let norm0 = p10.cross(p01).unitize()?;
    let norm1 = q10.cross(q01).unitize()?;

    if !norm1.is_parallel_to(norm0, rad_to_deg(ang_tol_rad)) {
        return Ok(false);
    }

    // Now check 2nd-order shape: use normal curvatures in two directions.  Normal
    // curvature is signed, postitive in the direction of the surface parametric normal.
    // Those could be opposite, so:
    let flip = if norm0.dot(norm1) > 0.0 { 1.0 } else { -1.0 };

    // Use 1st derivs of first srf as directions.
    let dir1 = p01;
    let dir2 = p10;

    // upstream ignores the statuses of the section evaluations; the fork passes them on
    // (WR-663, tangency-labs/smlib 21dcf69)
    let kappa0 = smsurf_evaluate_normal_section(pvv0, dir1)?.1;
    let kappa1 = smsurf_evaluate_normal_section(pvv1, dir1)?.1;
    if (flip * kappa0 - kappa1).abs() > ang_tol_rad {
        return Ok(false);
    }

    let kappa0 = smsurf_evaluate_normal_section(pvv0, dir2)?.1;
    let kappa1 = smsurf_evaluate_normal_section(pvv1, dir2)?.1;
    if (flip * kappa0 - kappa1).abs() > ang_tol_rad {
        return Ok(false);
    }

    // Not upstream (#19957): and in a third direction, between the two. The normal
    // curvature is a quadratic form in the direction (Euler's theorem), with three
    // coefficients; two directions fix only two of them, and surfaces that differ only
    // in the third (twist) pass. Two saddles z = c x y and z = -c x y touching at the
    // origin both have zero normal curvature along x and y: in the diagonal they have
    // c and -c.
    // This test is written to accept, so that a NaN curvature does not match.
    let dir3 = dir1.unitize()? + dir2.unitize()?;
    let kappa0 = smsurf_evaluate_normal_section(pvv0, dir3)?.1;
    let kappa1 = smsurf_evaluate_normal_section(pvv1, dir3)?.1;
    Ok((flip * kappa0 - kappa1).abs() <= ang_tol_rad)
}

/// `SmSurface::EvaluateGeometric` for code generic over the surface type (the
/// `SmSurface` body, which no ported surface kind overrides).
///
/// # Errors
///
/// Those of the evaluations and of `smsurf_EvaluateGeometric`.
pub fn evaluate_geometric_of<S: SurfaceEvaluate + ?Sized>(
    k: &Kernel,
    surface: &S,
    uv: Point2,
    u_side: Side,
    v_side: Side,
) -> Result<GeometricProperties> {
    // Evaluate Target parameter for position and derivatives
    let mut pvv = evaluate_pvv(k, surface, uv, u_side, v_side)?; // exact Tangent values

    // make sure there is a normal vector - even at singular points
    let norm = pvv[0][1].cross(pvv[1][0]);
    if norm.length_squared() < EFF_ZERO {
        pvv[2][2] = surface.evaluate_normal(k, uv, u_side, v_side)?;
    }

    // pass the call along
    smsurf_evaluate_geometric(&mut pvv)
}

/// `SmSurface::EvaluateNormalSection` for code generic over the surface type (the
/// `SmSurface` body, which no ported surface kind overrides).
///
/// # Errors
///
/// Those of the evaluations, the zero-length-vector status for a vanishing normal and those of
/// `smsurf_EvaluateNormalSection`.
pub fn evaluate_normal_section_of<S: SurfaceEvaluate + ?Sized>(
    k: &Kernel,
    surface: &S,
    uv: Point2,
    u_side: Side,
    v_side: Side,
    direction: Vec3,
) -> Result<SurfaceNormalSection> {
    // Get SurfacePoint Evaluation
    let mut pvv = evaluate_pvv(k, surface, uv, u_side, v_side)?; // exact Tangent values

    // get surface Normal
    let mut surface_normal = pvv[1][0].cross(pvv[0][1]);
    if surface_normal.length_squared() < EFF_ZERO_SQ {
        surface_normal = surface.evaluate_normal(k, uv, u_side, v_side)?;
    } else {
        surface_normal = surface_normal.unitize()?;
    }

    // get output TangentPlaneDirection and Curvature
    pvv[2][2] = surface_normal;
    let section = smsurf_evaluate_normal_section(&mut pvv, direction)?;
    Ok(SurfaceNormalSection {
        tangent: section.0,
        curvature: section.1,
        normal: surface_normal,
    })
}

/// The key of a memoised [`Surface::get_singularities`] result (not upstream): the kernel
/// inputs of the search ([`CurveMemoKey::of_kernel`]), the bits of the approximation
/// tolerance it compares the samples with, and which pole data it was asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SingularitiesKey {
    kernel: CurveMemoKey,
    approx_tol: u64,
    pole_points: bool,
    pole_normals: bool,
}

impl SingularitiesKey {
    /// The key of a search on `surface`, or `None` when it must not be memoised: the
    /// memo is off ([`Kernel::memoize_curve_caches`]), the tolerance cannot be had, or the
    /// surface is not a pure value. B-spline, plane, cone, sphere and torus surfaces are
    /// searched on their own value only (the kinds the boundary curve memo of
    /// `CoincidenceCheck` takes too); the other kinds hold curves, other surfaces or
    /// volumes with state of their own.
    fn of(
        k: &Kernel,
        surface: &Surface,
        face_tolerance: Option<f64>,
        pole_points: bool,
        pole_normals: bool,
    ) -> Option<Self> {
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
        let kernel = CurveMemoKey::of_kernel(k)?;
        let approx_tol = surface_approx_tol_3d(k, surface, face_tolerance).ok()?;
        Some(Self {
            kernel,
            approx_tol: approx_tol.to_bits(),
            pole_points,
            pole_normals,
        })
    }
}

/// The most results a [`SingularitiesMemo`] keeps: a surface is searched with and without
/// its face's tolerance, with and without its pole data.
const SINGULARITIES_MEMO_ENTRIES: usize = 4;

/// The memo of a surface's singular sides (not upstream: upstream samples the four
/// natural boundaries again on every `GetSingularities`, which the checks of a body ask
/// for once per edge use and per vertex sector). It lives in the [`Surface`] value; a
/// copy starts an empty one and an edit through `&mut Surface` replaces it. The search
/// is a function of the surface value and the key, so a hit gives what a fresh search
/// gives. Only a search that succeeded is kept (a cancelled one is not), and at most
/// [`SINGULARITIES_MEMO_ENTRIES`] of them.
#[derive(Default)]
pub(crate) struct SingularitiesMemo(Mutex<Vec<(SingularitiesKey, Singularities)>>);

impl core::fmt::Debug for SingularitiesMemo {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // the memo is not part of the surface's observable state
        f.write_str("SingularitiesMemo")
    }
}

impl SingularitiesMemo {
    /// An empty memo.
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn get(&self, key: &SingularitiesKey) -> Option<Singularities> {
        let entries = self.0.lock().ok()?;
        entries.iter().find(|(k, _)| k == key).map(|(_, s)| *s)
    }

    fn put(&self, key: &SingularitiesKey, found: &Singularities) {
        if let Ok(mut entries) = self.0.lock() {
            if entries.len() < SINGULARITIES_MEMO_ENTRIES && !entries.iter().any(|(k, _)| k == key)
            {
                entries.push((*key, *found));
            }
        }
    }

    /// How many results the memo keeps.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.lock().map_or(0, |e| e.len())
    }
}

impl Surface {
    /// The curvatures, fundamental forms and principal directions at `uv`
    /// (`EvaluateGeometric`); `u_side` and `v_side` pick the interval at a boundary.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and of `smsurf_EvaluateGeometric`.
    pub fn evaluate_geometric(
        &self,
        k: &Kernel,
        uv: Point2,
        u_side: Side,
        v_side: Side,
    ) -> Result<GeometricProperties> {
        evaluate_geometric_of(k, self, uv, u_side, v_side)
    }

    /// The tangent-plane direction, curvature and unit normal of the normal section
    /// through `direction` (non-unit is fine) at `uv` (`EvaluateNormalSection`).
    ///
    /// # Errors
    ///
    /// Those of the evaluations, the zero-length-vector status for a vanishing normal and those of
    /// `smsurf_EvaluateNormalSection`.
    pub fn evaluate_normal_section(
        &self,
        k: &Kernel,
        uv: Point2,
        u_side: Side,
        v_side: Side,
        direction: Vec3,
    ) -> Result<SurfaceNormalSection> {
        evaluate_normal_section_of(k, self, uv, u_side, v_side, direction)
    }

    /// The singular sides: a natural boundary is singular (or approximately singular)
    /// when a row of natural boundary samples lies within `SM_EFF_ZERO` (the
    /// approximation tolerance) of one another (`GetSingularities`). The pole points and
    /// normals are computed when asked for.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`]: the tolerance of an owned surface (`topology.face_p2`);
    /// those of the evaluations.
    pub fn get_singularities(
        &self,
        k: &Kernel,
        want_pole_points: bool,
        want_pole_normals: bool,
    ) -> Result<Singularities> {
        self.get_singularities_at(k, None, want_pole_points, want_pole_normals)
    }

    /// [`Surface::get_singularities`] of the face's own surface: the approximation
    /// tolerance is half `face_tolerance`, the zone tolerance of the face that owns the
    /// surface (`SmFace::GetTolerance`; the caller has the B-rep, the surface only an
    /// owner handle), so an owned surface does not stop at `SmFace::GetTolerance`.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    pub fn get_singularities_of_face(
        &self,
        k: &Kernel,
        face_tolerance: f64,
        want_pole_points: bool,
        want_pole_normals: bool,
    ) -> Result<Singularities> {
        self.get_singularities_at(k, Some(face_tolerance), want_pole_points, want_pole_normals)
    }

    /// [`Surface::find_singularities`] through the surface's [`SingularitiesMemo`].
    fn get_singularities_at(
        &self,
        k: &Kernel,
        face_tolerance: Option<f64>,
        want_pole_points: bool,
        want_pole_normals: bool,
    ) -> Result<Singularities> {
        let key =
            SingularitiesKey::of(k, self, face_tolerance, want_pole_points, want_pole_normals);
        if let Some(hit) = key
            .as_ref()
            .and_then(|key| self.singularities_memo().get(key))
        {
            return Ok(hit);
        }
        let found =
            self.find_singularities(k, face_tolerance, want_pole_points, want_pole_normals)?;
        if let Some(key) = key {
            self.singularities_memo().put(&key, &found);
        }
        Ok(found)
    }

    /// The underlying NURBS net for surfaces backed by a clamped B-spline net (or an analytic
    /// surface whose NURBS representation is built on demand), so [`Surface::find_singularities`]
    /// can delegate clamped boundary collapse checks to
    /// [`crate::nurbs::srf_basic::Surface::clamped_collapsed_side`].
    fn clamped_boundary_is_exact_pole(
        &self,
        k: &Kernel,
        side_idx: usize,
        const_uv: f64,
        exact_tol: f64,
    ) -> Result<bool> {
        use crate::nurbs::srf_basic::NetSide;

        let bspline = match self.kind() {
            SurfaceKind::BSpline(s) => Some(s),
            SurfaceKind::BallPatch(s) => Some(s.net()),
            SurfaceKind::Cone(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_) => Some(self.analytic_base_with_nurb(k)?),
            SurfaceKind::Plane(_)
            | SurfaceKind::ProceduralBlend(_)
            | SurfaceKind::CurveBounded(_)
            | SurfaceKind::OffsetSurface(_)
            | SurfaceKind::SrfInVolume(_)
            | SurfaceKind::Step(_) => None,
        };
        let Some(nurb) = bspline.and_then(|s| s.gw_nurb()) else {
            return Ok(false);
        };
        let side = match side_idx {
            0 => NetSide::UMin,
            1 => NetSide::VMin,
            2 => NetSide::UMax,
            _ => NetSide::VMax,
        };
        Ok(nurb
            .clamped_collapsed_side(side, Some(const_uv), exact_tol)
            .is_some())
    }

    /// `GetSingularities`: the search [`Surface::get_singularities`] describes, run in full.
    fn find_singularities(
        &self,
        k: &Kernel,
        face_tolerance: Option<f64>,
        want_pole_points: bool,
        want_pole_normals: bool,
    ) -> Result<Singularities> {
        // init return and output values
        let mut singularities: u32 = SS_NONE;
        let mut approx_singularities: u32 = SS_NONE;

        // locals
        let uv_domain = self.natural_uv_domain_with_nurb(k)?;
        let u_ivl = uv_domain.u_interval();
        let v_ivl = uv_domain.v_interval();
        let approx_tol = surface_approx_tol_3d(k, self, face_tolerance)?;

        // Get a tolerance for zero deriv length.  At a singularity, even if all
        // involved control points are exactly identical, for the derivatives, they get
        // multiplied by the various basis derivatives and added together.  Any
        // numerical noise in the basis derivs is multiplied by the size of the control
        // point numbers.  On very large parts, this can cause problems.  [B253]
        let mut size = approx_derivative_lengths(k, self, &uv_domain)?;
        // Multiply by domain size.
        size.x *= uv_domain.x_length();
        size.y *= uv_domain.y_length();
        let mut srf_size = size.length();
        if srf_size < 1.0 {
            srf_size = 1.0; // Don't shrink it below this tolerance.
        }
        let deriv_tol = srf_size * EFF_ZERO_SQRT * 10.0;

        // the evaluation of the last sample point; upstream ignores its status
        let mut pv: [[Vec3; 2]; 2] = [[Vec3::UNDEF; 2]; 2];

        // for every natural boundary
        for ii in 0..4_usize {
            // set iso parameter and pointers into variable memory
            //   cases 0 & 2 = Const U, Varying V
            //   cases 1 & 3 = Const V, Varying U
            let (const_uv, ivl, deriv_is_dv, size_along, test, vary_is_v) = match ii {
                0 => (uv_domain.u_min(), v_ivl, true, size.y, SS_UMIN, true),
                1 => (uv_domain.v_min(), u_ivl, false, size.x, SS_VMIN, false),
                2 => (uv_domain.u_max(), v_ivl, true, size.y, SS_UMAX, true),
                _ => (uv_domain.v_max(), u_ivl, false, size.x, SS_VMAX, false),
            };

            // interval length
            let domain_len = ivl.length();

            // init accumulation
            let mut edge_box = Extent3d::new();

            // init test result
            let mut singular = true;
            let mut approx_singular = true;

            // for every sample point
            for jj in 0..SMP_CNT {
                // set this param
                let param = if jj == 0 {
                    ivl.min()
                } else if jj == SMP_CNT - 1 {
                    ivl.max()
                } else {
                    ivl.evaluate(jj as f64 / (SMP_CNT - 1) as f64)
                };
                let uv = if vary_is_v {
                    Point2::new(const_uv, param)
                } else {
                    Point2::new(param, const_uv)
                };

                // evaluate this surface point - the 1st derivative needing checking is
                // in p1stDir (a boundary that cannot be evaluated is not shown singular,
                // as the fork, WR-663, tangency-labs/smlib 21dcf69)
                let evaluated = ignored(self.evaluate(
                    k,
                    uv,
                    1,
                    1,
                    EvaluateFlags {
                        u_side: Side::Left,
                        v_side: Side::Left,
                        only_upper_half: true,
                        non_zero_tangents: false,
                    },
                ))?;
                let Some(m) = evaluated else {
                    singular = false;
                    approx_singular = false;
                    break;
                };
                for (i, row) in pv.iter_mut().enumerate() {
                    for (j, slot) in row.iter_mut().enumerate() {
                        if let Some(v) = m.get(i).and_then(|r| r.get(j)) {
                            *slot = *v;
                        }
                    }
                }

                // get 1st derivative speed
                let first_dir = if deriv_is_dv { pv[0][1] } else { pv[1][0] };
                let speed = first_dir.length();

                // large 1st derivatives are not singular
                if domain_len * speed > approx_tol {
                    approx_singular = false;
                    singular = false;
                } else if domain_len * speed > deriv_tol {
                    singular = false;
                }

                // quit as soon as the edge is found NotSingular
                if !singular && !approx_singular {
                    break;
                }

                // accumulate test points
                edge_box.add_point(pv[0][0]);
            } // end iter every sample point

            // arrive here when singular is set for the sample tests on this boundary
            if singular || approx_singular {
                // make an extra 3d check on the size of the boundary curve
                let edge_max_length = edge_box.max_length();
                let exact_tol = EFF_ZERO * (1.0 + size_along);

                approx_singular &= edge_max_length <= approx_tol;
                if approx_singular {
                    singular &= edge_max_length <= exact_tol
                        || self.clamped_boundary_is_exact_pole(k, ii, const_uv, exact_tol)?;
                } else {
                    singular = false;
                }

                // accumulate test results
                if singular {
                    singularities |= test;
                }
                if approx_singular {
                    approx_singularities |= test;
                }
            }
        } // end iter every natural domain boundary

        let is_pole = |side: u32| (singularities & side) != 0 || (approx_singularities & side) != 0;

        // when asked - compute pole points
        let pole_points = if want_pole_points {
            let mut points = [Vec3::UNDEF; 4];
            let sides = [
                (SS_UMIN, uv_domain.evaluate(0.0, 0.5)),
                (SS_VMIN, uv_domain.evaluate(0.5, 0.0)),
                (SS_UMAX, uv_domain.evaluate(1.0, 0.5)),
                (SS_VMAX, uv_domain.evaluate(0.5, 1.0)),
            ];
            for (slot, (flag, uv)) in points.iter_mut().zip(sides) {
                if is_pole(flag) {
                    if let Some(p) = ignored(self.evaluate_point(k, uv))? {
                        *slot = p;
                    }
                }
            }
            Some(points)
        } else {
            None
        };

        // when asked - compute pole normals
        let pole_normals = if want_pole_normals {
            let mut normals = [Vec3::UNDEF; 4];
            let sides = [
                (SS_UMIN, uv_domain.evaluate(0.0, 0.5), true, true),
                (SS_VMIN, uv_domain.evaluate(0.5, 0.0), true, true),
                (SS_UMAX, uv_domain.evaluate(1.0, 0.5), false, true),
                (SS_VMAX, uv_domain.evaluate(0.5, 1.0), true, false),
            ];
            for (slot, (flag, uv, u_left, v_left)) in normals.iter_mut().zip(sides) {
                if is_pole(flag) {
                    if let Some(n) =
                        ignored(self.evaluate_normal(k, uv, side(u_left), side(v_left)))?
                    {
                        *slot = n;
                    }
                }
            }
            Some(normals)
        } else {
            None
        };

        Ok(Singularities {
            singular: singularities,
            approx_singular: approx_singularities,
            pole_points,
            pole_normals,
        })
    }

    /// The tight axis-aligned box of the surface over `uv_domain`
    /// (`CalculateTightBoundingBox`): for a B-spline-based surface with fewer than three
    /// control points in each direction, the box of its four corner points; otherwise
    /// the points maximising the signed distance along `±x`, `±y`, `±z` over the domain
    /// (`SM_SR_ALL` global solves, statuses ignored), and the tight boxes of the four
    /// boundary iso curves of the domain.
    ///
    /// # Errors
    ///
    /// Those of the boundary iso curves and their boxes; [`SolidError::Unported`] from
    /// the solves and evaluations.
    pub fn calculate_tight_bounding_box(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
    ) -> Result<Extent3d> {
        use crate::geom::global_solver::SolutionRequested;
        use crate::nurbs::b_spline_surface::SurfParamType;

        let mut tight_box = Extent3d::new();
        // the statuses SMLib drops here are passed on, as the fork (WR-663,
        // tangency-labs/smlib 21dcf69)

        // Special case for 2x2 B-Spline surfaces (SM_CAST_NONNULL_PTR(SmBSplineSurface)):
        let bspline_based = !matches!(
            self.kind(),
            SurfaceKind::OffsetSurface(_)
                | SurfaceKind::CurveBounded(_)
                | SurfaceKind::Step(_)
                | SurfaceKind::SrfInVolume(_)
        );
        if bspline_based
            && self.number_control_points(k, SurfParamType::U) < 3
            && self.number_control_points(k, SurfParamType::V) < 3
        {
            // This works even if the domain is different from the natural domain
            // (statuses passed on):
            for (u, v) in [
                (uv_domain.min().x, uv_domain.min().y),
                (uv_domain.max().x, uv_domain.min().y),
                (uv_domain.min().x, uv_domain.max().y),
                (uv_domain.max().x, uv_domain.max().y),
            ] {
                tight_box.add_point(self.evaluate_point(k, Point2::new(u, v))?);
            }
            return Ok(tight_box);
        } // end 2x2 B-Spline check.

        // Loop on three directions, positive then negative (statuses ignored)
        let mut dir_vec = Vec3::new(1.0, 0.0, 0.0); // +/- x
        for idx in 0..3 {
            if idx == 1 {
                dir_vec = Vec3::new(0.0, 1.0, 0.0); // +/- y
            }
            if idx == 2 {
                dir_vec = Vec3::new(0.0, 0.0, 1.0); // +/- z
            }
            for side in 0..2 {
                if side == 1 {
                    dir_vec = -dir_vec;
                }
                let solutions = super::p4::global_point_solve_starts(
                    k,
                    self,
                    uv_domain,
                    SolverOperation::Signed3dDirectedMaximize,
                    dir_vec,
                    EFF_ZERO_SQRT,
                    SolutionRequested::All,
                )?;
                for sol in &solutions {
                    let mut eval = super::p2::SurfaceEval::with_uv(
                        k,
                        Some(self),
                        sol.parameters.first().copied().unwrap_or(0.0),
                        sol.parameters.get(1).copied().unwrap_or(0.0),
                    );
                    // (`SER` on the fork's `SetUV`)
                    tight_box.add_point(eval.pos()?);
                }
            }
        }

        // Now do the boundaries.  [B203]
        for (param, ivl) in [
            (SurfParamType::U, uv_domain.u_interval()),
            (SurfParamType::V, uv_domain.v_interval()),
        ] {
            for iso in [ivl.min(), ivl.max()] {
                let curve = self
                    .create_iso_parametric_curve(k, param, iso, 0.0, Some(uv_domain), false)?
                    .curve;
                let crv_box = curve.calculate_tight_bounding_box(k, &curve.natural_interval())?;
                tight_box = tight_box.union(&crv_box);
            }
        }
        Ok(tight_box)
    }

    /// Whether `other` (or the subset `other_domain` of it) fits inside this surface: a
    /// grid of points of `other` is dropped to this surface and, when all coincide within
    /// `tol`, this surface's STEP domain is expanded to cover them
    /// (`CoverCoincidentSurface`). The surface is changed only on success. On success
    /// for a face-owned surface, the face whose UV trim curves upstream deletes at the
    /// end of the call (`SmFace::RemoveUVTrimCurves`) is returned in
    /// [`CoverCoincident::remove_uv_trim_curves_of`], and the caller, which holds the
    /// B-rep, runs `topology::face::p1::remove_uv_trim_curves` on it right after this
    /// call.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and of `STEPInversion`.
    pub fn cover_coincident_surface_deferring_trims(
        &mut self,
        k: &Kernel,
        other: &Surface,
        tol: f64,
        other_domain: Option<&Extent2d>,
    ) -> Result<CoverCoincident> {
        // Expand our domain, for the scope of this routine.
        let saved = out_of_bounds_enabled(self);
        if saved.is_some() {
            set_out_of_bounds_enabled(self, true);
        }
        let result = self.cover_coincident_surface_inner::<NoObject>(
            k,
            other,
            tol,
            other_domain,
            None,
            true,
        );
        if let Some(saved) = saved {
            set_out_of_bounds_enabled(self, saved);
        }
        result
    }

    /// [`Surface::cover_coincident_surface_deferring_trims`] whose `STEPInversion`
    /// solves run under the caller's face context (`context`: the solve context and
    /// this surface's handle in it), so a face-owned surface's drops are classified
    /// against the face's trims, as upstream's `GlobalPointSolve` does through
    /// `GetFace()` ([`Surface::step_inversion_with_context`]).
    ///
    /// # Errors
    ///
    /// `across_wrapped_seams` is the fork's `bAcrossWrappedSeams` (upstream default
    /// `TRUE`; tangency-labs/smlib@b518bbe): `false` asks for the cover within one period
    /// of this surface.
    ///
    /// # Errors
    ///
    /// As [`Surface::cover_coincident_surface_deferring_trims`], with those of the
    /// context.
    pub fn cover_coincident_surface_deferring_trims_with_context<O: SolutionObject>(
        &mut self,
        k: &Kernel,
        other: &Surface,
        tol: f64,
        other_domain: Option<&Extent2d>,
        context: (&mut dyn SurfaceSolveContext<O>, Option<O>),
        across_wrapped_seams: bool,
    ) -> Result<CoverCoincident> {
        // Expand our domain, for the scope of this routine.
        let saved = out_of_bounds_enabled(self);
        if saved.is_some() {
            set_out_of_bounds_enabled(self, true);
        }
        let result = self.cover_coincident_surface_inner(
            k,
            other,
            tol,
            other_domain,
            Some(context),
            across_wrapped_seams,
        );
        if let Some(saved) = saved {
            set_out_of_bounds_enabled(self, saved);
        }
        result
    }

    /// The body of [`Surface::cover_coincident_surface_deferring_trims`] with out-of-bounds
    /// evaluation on.
    fn cover_coincident_surface_inner<O: SolutionObject>(
        &mut self,
        k: &Kernel,
        other: &Surface,
        tol: f64,
        other_domain: Option<&Extent2d>,
        mut context: Option<(&mut dyn SurfaceSolveContext<O>, Option<O>)>,
        across_wrapped_seams: bool,
    ) -> Result<CoverCoincident> {
        // the statuses SMLib drops here are passed on, as the fork (WR-663,
        // tangency-labs/smlib 21dcf69)
        // init outputs
        let failure = CoverCoincident {
            success: false,
            max_dist: BIG_DOUBLE,
            covered_step_domain: None,
            placed_poles: Extent1d::new(),
            remove_uv_trim_curves_of: None,
            fold: None,
        };

        // We're going to have to expand ourselves right away.
        let mut big_domain = self.max_analytic_domain(k)?;
        if big_domain.is_degenerate(0.0) {
            return Ok(failure);
        }
        let turn_window = if k.caches.cover_across_sweeps.get() {
            sweep_turn_window(self)
        } else {
            None
        };
        if let Some(window) = turn_window {
            big_domain = Extent2d::from_bounds(
                window.min(),
                big_domain.min().y,
                window.max(),
                big_domain.max().y,
            );
        }

        // Start with a rudimentary coincidence check.  Just drop some points.  Start
        // with the corner points.  We can save their uv values for dropping the boundary
        // curves.
        let mut corner_uvs = [[Point2::new(0.0, 0.0); 2]; 2];
        // Not upstream: which corners dropped onto a pole of this surface. A drop at a
        // pole fixes only v there; its u is any (`pole_drop`).
        let mut corner_at_pole = [[false; 2]; 2];
        // Also set up what will be the expanded domain, and the v of the poles the drops
        // reached, which add only their v to it.
        let mut new_domain = Extent2d::new();
        let mut pole_v = Extent1d::new();
        // Not upstream (solidcraft#20980): only a sphere covering a sphere takes a drop at a
        // pole (two faces of one sphere that both reach it: a cap split along a meridian).
        // Every other surface refuses it as upstream does: a cone's apex is a pole too, and
        // a cone covered across its apex is not that case.
        let pole_drops = matches!(self.kind(), SurfaceKind::Sphere(_))
            && matches!(other.kind(), SurfaceKind::Sphere(_));

        let other_dom = match other_domain {
            Some(d) => *d,
            None => other.natural_uv_domain_with_nurb(k)?,
        };

        // Not upstream: where this is a plane, cylinder, sphere or torus, the middle drop
        // below is decided first in closed form. Every surface this cover searches lies on
        // the whole analytic surface (the domain it grows to only restricts it), so a point
        // of the other surface farther than `tol` from the whole surface has no foot within
        // `tol` on any part of it and the cover fails there, as the drop would find. The
        // drop is a point solve on the surface's NURBS form, and a plane's growth before it
        // boxes the other surface: on a part's tangent plane/round edges, which a heal
        // tests one by one, those two were most of the heal. Only a distance far past
        // `tol` is taken (the label and its form agree to far less), so a point near the
        // surface is still dropped as before.
        if analytic_far_from(
            k,
            self,
            other.evaluate_point(k, other_dom.evaluate(0.5, 0.5))?,
            tol,
        ) {
            return Ok(failure);
        }

        // Not upstream (WR-536; the fork's tangency-labs/smlib@67b8a1e): a plane is
        // unbounded and its STEP parameterization affine, so it can grow to cover the other surface however far that lies from
        // this face (two holes 1.5 m apart on a 3 m sheet, each face a few millimetres
        // wide). GetMaxAnalyticDomain's fixed reach of 100 widths is for B-splines, whose
        // extension degrades with distance; for a plane, grow the search domain to the
        // orthogonal projection of the other surface's bounding box, which holds every
        // point the checks below drop.
        if let SurfaceKind::Plane(plane) = self.kind() {
            let mut other_box = other.calculate_tight_bounding_box(k, &other_dom)?;
            other_box.expand_absolute(tol);
            for corner in other_box.corners() {
                big_domain.add_point(plane.project_point_to_uv_domain(corner));
            }
        }
        // Not upstream (tangency-labs/solidcraft#14418): where the drops' angles lie, for the
        // seam moves and the clip below; `big_domain` but for a torus's tube ([`cover_window`]).
        let window = cover_window(k, self, &big_domain)?;

        // upstream ignores the status of the point evaluations; the fork passes it on
        let mut max_dist = -1.0;

        // Before even doing corners, just check one point in the middle.  This can rule
        // out most, and save lots of drops on corners and edges.  (Picture two fillet
        // surfaces end to end that form a closed loop.)
        let uv_other = other_dom.evaluate(0.5, 0.5);
        let pt = other.evaluate_point(k, uv_other)?;
        if ignored(cover_step_inversion_in(
            self,
            k,
            &big_domain,
            pt,
            tol,
            None,
            &mut context,
        ))?
        .is_none()
        {
            return Ok(failure);
        }

        // First drop corner points.
        for ii in 0..2_usize {
            for jj in 0..2_usize {
                let uv_other = other_dom.evaluate(ii as f64, jj as f64);
                let pt = other.evaluate_point(k, uv_other)?;

                let Some((mut uv_this, location)) = ignored(cover_step_inversion_in(
                    self,
                    k,
                    &big_domain,
                    pt,
                    tol,
                    None,
                    &mut context,
                ))?
                else {
                    return Ok(failure);
                };

                let at_pole = pole_drops && location == LocationType::Pole;
                if !at_pole {
                    match ignored(check_seam_drop(
                        k, self, uv_this, &window, other, uv_other, &other_dom, location,
                    ))? {
                        Some(moved) => uv_this = moved,
                        None => return Ok(failure),
                    }
                }

                if let Some(row) = corner_uvs.get_mut(ii) {
                    if let Some(slot) = row.get_mut(jj) {
                        *slot = uv_this;
                    }
                }
                if let Some(row) = corner_at_pole.get_mut(ii) {
                    if let Some(slot) = row.get_mut(jj) {
                        *slot = at_pole;
                    }
                }

                // Add to resulting domain.
                add_drop(&mut new_domain, &mut pole_v, uv_this, at_pole);

                // Check max distance.
                let pt2 = self.evaluate_step_point(k, uv_this)?;
                let dist = pt.distance(pt2);
                max_dist = max2(dist, max_dist);

                // Shouldn't happen because STEPInversion shouldn't allow it, but:
                if dist > tol {
                    return Ok(failure);
                }
            }
        }

        // If both surfaces are bilinear, we're done.  (Four positions uniquely determine
        // a bilinear surface.)
        if self.is_bilinear(k) && other.is_bilinear(k) {
            // not upstream: four corners on a pole give no u (see below)
            if pole_drops && new_domain.min().x > new_domain.max().x {
                return Ok(failure);
            }
            // We're done: finish up and return.  Union the projection of Other surface on
            // our domain with our original domain, and update our domain to it.
            let orig_domain = self.step_uv_domain();
            let update_domain = orig_domain.union(&new_domain);
            // Four corners determine the bilinear patches, not that this one's
            // continuation over the union is free of folds: the fold rule below holds
            // here too (WR-407; a planar 2 x 2 net can fold, as #434's swept sector
            // does). The rule excludes folds only, not a continuation that comes back
            // over the face without folding (`fold_certificate`, "What is not proved").
            if out_of_bounds_enabled(self).is_some()
                && !update_domain.is_contained_by(&orig_domain, 0.0)
            {
                if let Some(fold) = self.continuation_fold(k, &update_domain)? {
                    return Ok(CoverCoincident {
                        fold: Some(fold),
                        ..failure
                    });
                }
            }
            // (status ignored upstream; passed on as the fork does)
            self.adjust_step_uv_domain(k, &update_domain)?;

            // Have to do this after AdjustSTEPUVDomain call (the caller holding the
            // B-rep runs SmFace::RemoveUVTrimCurves on the owner face):
            return Ok(CoverCoincident {
                success: true,
                max_dist,
                covered_step_domain: Some(new_domain),
                placed_poles: Extent1d::new(),
                remove_uv_trim_curves_of: self.face_owner(),
                fold: None,
            });
        }

        // Now just check a grid of sample points.  No reason to do boundaries specially.
        // We'll evaluate the other surface, and STEPInversion to this, using the previous
        // uv result as a guess points.  (Taken from SmSurface::CoincidenceCheck().)

        // Sample a grid of 6x6 points.  In order to use the previous drop result as a
        // guess for this, we'll go in a 'serpentine' fashion: go back and forth on the
        // inner loop.
        let mut backwards = false; // we'll flip this each time.

        // Also, we have a value for the first drop-point guess.
        let mut guess_uv = corner_uvs[0][0];

        let mut denom = (NUM_SAMPLES - 1) as f64;
        for ii in 0..NUM_SAMPLES {
            let du = ii as f64 / denom;
            for jj in 0..NUM_SAMPLES {
                let kk = if backwards { NUM_SAMPLES - 1 - jj } else { jj };

                // Skip corners - already did them.
                if (ii == 0 || ii == NUM_SAMPLES - 1) && (kk == 0 || kk == NUM_SAMPLES - 1) {
                    continue;
                }

                let dv = kk as f64 / denom;

                let uv_other = other_dom.evaluate(du, dv);
                let pt = other.evaluate_point(k, uv_other)?;

                let Some((mut uv_this, location)) = ignored(cover_step_inversion_in(
                    self,
                    k,
                    &big_domain,
                    pt,
                    tol,
                    Some(guess_uv),
                    &mut context,
                ))?
                else {
                    // If any DropPoint fails, they're not coincident.
                    return Ok(failure);
                };

                let at_pole = pole_drops && location == LocationType::Pole;
                if at_pole {
                    uv_this = pole_drop(uv_this, guess_uv);
                } else {
                    match ignored(check_seam_drop(
                        k, self, uv_this, &window, other, uv_other, &other_dom, location,
                    ))? {
                        Some(moved) => uv_this = moved,
                        None => return Ok(failure),
                    }
                }

                // Check max distance.
                let pt2 = self.evaluate_step_point(k, uv_this)?;
                let dist = pt.distance(pt2);
                max_dist = max2(dist, max_dist);

                // Shouldn't happen because STEPInversion shouldn't allow it, but:
                if dist > tol {
                    return Ok(failure);
                }

                // Add to resulting domain.
                add_drop(&mut new_domain, &mut pole_v, uv_this, at_pole);

                // Set next guess point.
                guess_uv = uv_this;
            } // end iter jj sample points

            // Switch direction of the inner loop.
            backwards = !backwards;
        } // end iter ii sample points

        // If we made it here, then every grid point dropped well, and we are pretty
        // confident of coincidence.  Now we check the boundaries to get a better result
        // for the required domain on this surface.
        //
        // Sampling: we already sampled the edges with NUM_SAMPLES (including the ends).
        // Use an odd number here, to make sure we get the midpoints, which will often be
        // the extrema.
        denom = (NUM_BDRY_SAMPLES - 1) as f64;

        let dom_u = other_dom.u_interval();
        let dom_v = other_dom.v_interval();

        // SolidCraft fork, tangency-labs/smlib@16bf1cb (WR-599): a surface whose domain
        // already closes on itself in a direction (a cylinder's full turn, the face on it
        // wrapping all the way round) covers a face that straddles its seam: that face's
        // points lie on it on both sides of the seam, and the face merged into it is the
        // periodic face whose seam runs on through the covered part (the merge adds that
        // piece of the seam, `SmFace::SplitAtSeam`). A step of the boundary walk across the
        // seam in such a direction is no failure; the domain in it stays the period it
        // already spans. In any other direction, or across a pole, a crossing still means
        // the other face does not fit inside this one. Upstream refuses every crossing.
        // `bAcrossWrappedSeams` FALSE asks for the cover only within one period, as
        // without the fork (tangency-labs/smlib@b518bbe).
        let (wraps_u, wraps_v) = if across_wrapped_seams {
            let this_domain = self.natural_uv_domain_with_nurb(k)?;
            // The steps are in STEP parameters (u round a surface of revolution's axis), the
            // closure is the NURBS's: a surface whose NURBS swaps them (the B-spline part's
            // `GetSwapUVBit`) wraps in STEP u where its NURBS closes in v (the fork's
            // tangency-labs/smlib@dda881f, WR-599)
            let swap_uv = match self.kind() {
                SurfaceKind::SurfOfRevolution(s) => s.swap_uv,
                SurfaceKind::SurfOfExtrusion(s) => s.swap_uv,
                SurfaceKind::Cone(s) => s.rev.swap_uv,
                SurfaceKind::Sphere(s) => s.base.swap_uv,
                SurfaceKind::Torus(s) => s.base.swap_uv,
                _ => false,
            };
            let (dir_u, dir_v) = if swap_uv {
                (
                    crate::nurbs::b_spline_surface::SurfParamType::V,
                    crate::nurbs::b_spline_surface::SurfParamType::U,
                )
            } else {
                (
                    crate::nurbs::b_spline_surface::SurfParamType::U,
                    crate::nurbs::b_spline_surface::SurfParamType::V,
                )
            };
            (
                self.is_closed(k, &this_domain, dir_u, None, false)?.0,
                self.is_closed(k, &this_domain, dir_v, None, false)?.0,
            )
        } else {
            (false, false)
        };
        let mut crossed_u = false;
        let mut crossed_v = false;

        for ii in 0..4_usize {
            // Get the corner guess.  (Sorry, a bit slick:)
            let (row, col) = (if ii < 2 { ii } else { 3 - ii }, ii / 2);
            guess_uv = corner_uvs
                .get(row)
                .and_then(|r| r.get(col))
                .copied()
                .unwrap_or(guess_uv);
            let mut guess_at_pole = corner_at_pole
                .get(row)
                .and_then(|r| r.get(col))
                .copied()
                .unwrap_or(false);

            // Can leave off the corners:
            for jj in 1..NUM_BDRY_SAMPLES - 1 {
                let frac = jj as f64 / denom;

                let uv_other = match ii {
                    // Bottom, left to right: step along V Min, increasing U
                    0 => Point2::new(dom_u.evaluate(frac), dom_v.min()),
                    // Right, bottom to top: step along U Max, increasing V
                    1 => Point2::new(dom_u.max(), dom_v.evaluate(frac)),
                    // Top, right to left: step along V Max, decreasing U
                    2 => Point2::new(dom_u.evaluate(1.0 - frac), dom_v.max()),
                    // Left, top to bottom: step along U Min, decreasing V
                    _ => Point2::new(dom_u.min(), dom_v.evaluate(1.0 - frac)),
                };

                // Do the drop.
                let pt = other.evaluate_point(k, uv_other)?;

                let Some((mut drop_uv, location)) = ignored(cover_step_inversion_in(
                    self,
                    k,
                    &big_domain,
                    pt,
                    tol,
                    Some(guess_uv),
                    &mut context,
                ))?
                else {
                    // If any DropPoint fails, they're not coincident.
                    return Ok(failure);
                };

                let at_pole = pole_drops && location == LocationType::Pole;
                if at_pole {
                    drop_uv = pole_drop(drop_uv, guess_uv);
                } else {
                    match ignored(check_seam_drop(
                        k, self, drop_uv, &window, other, uv_other, &other_dom, location,
                    ))? {
                        Some(moved) => drop_uv = moved,
                        None => return Ok(failure),
                    }
                }

                // Here we check seams/poles. A step from a pole is measured in v only: the
                // pole's u is any.
                let from_uv = if guess_at_pole {
                    Point2::new(drop_uv.x, guess_uv.y)
                } else {
                    guess_uv
                };
                if crossed_seam_or_pole(k, self, from_uv, drop_uv, &big_domain)? {
                    if !across_wrapped_seams {
                        return Ok(failure);
                    }
                    // WR-599: across which seam: a step longer than the helper allows
                    // (`sdMaxStepRatio`).
                    let step = drop_uv - from_uv;
                    let jump_u = step.x.abs() > MAX_STEP_RATIO * big_domain.u_interval().length();
                    let jump_v = step.y.abs() > MAX_STEP_RATIO * big_domain.v_interval().length();
                    if (jump_u && !wraps_u)
                        || (jump_v && !wraps_v)
                        || location == LocationType::Pole
                    {
                        return Ok(failure);
                    }
                    crossed_u = crossed_u || jump_u;
                    crossed_v = crossed_v || jump_v;
                }

                // Check max distance.
                let pt2 = self.evaluate_step_point(k, drop_uv)?;
                let dist = pt.distance(pt2);
                max_dist = max2(dist, max_dist);

                // Shouldn't happen because STEPInversion shouldn't allow it, but:
                if dist > tol {
                    return Ok(failure);
                }

                // Add to resulting domain.
                add_drop(&mut new_domain, &mut pole_v, drop_uv, at_pole);

                // Set next guess point.
                guess_uv = drop_uv;
                guess_at_pole = at_pole;
            } // end for jj, along this boundary
        } // end for ii, each boundary

        // Not upstream: drops that all fell on a pole give no u, so no domain: what they
        // cover is the pole alone, and the cover is refused as upstream refused every drop
        // there.
        if pole_drops && new_domain.min().x > new_domain.max().x {
            return Ok(failure);
        }

        // Not upstream (tangency-labs/solidcraft#37410): the drops are a grid of points, so a
        // pole of this sphere between them is not seen, and the domain they give stops short of
        // it (at 71.6 degrees for a quarter of a ball, `[45, 135]` of longitude, holding the pole
        // of a ball turned against it). The merged face then has its seam's trims cut off there,
        // far from the edge. The poles inside the other sphere's domain are placed exactly, where
        // the operation asks for it: it was refused with the domain the drops give
        // ([`crate::surface::sphere::Sphere::set_merged_poles`]).
        let reach = match (self.kind(), other.kind()) {
            (SurfaceKind::Sphere(this), SurfaceKind::Sphere(that)) if this.places_poles() => {
                ignored(other.convert_domain_from_nurbs_to_step(k, &other_dom))?
                    .map(|step| this.pole_reach(that, &step, tol))
            }
            _ => None,
        };
        let dropped_pole_v = pole_v;
        if let Some(reach) = reach.filter(|r| !r.poles.has_negative_length()) {
            pole_v = pole_v.union(&reach.poles);
        }

        // Since we created the new domain just by dropping points, as opposed to dropping
        // boundary curves, we should expand it a bit. A pole the drops reached bounds the
        // domain in v exactly: it joins after the expansion.
        let raw_dropped = new_domain;
        let dropped = with_pole_v(raw_dropped, &pole_v);
        new_domain.expand_relative(0.02);

        // But make sure that we didn't expand it to spill outside of sBigDomain.  This
        // would happen if the domain is against the seam of a surface of revolution, for
        // example.
        // (status ignored upstream; passed on as the fork does)
        // Not upstream (tangency-labs/solidcraft#14418): a torus's tube angle within its
        // generator's domain ([`cover_window`]).
        let in_window = new_domain.intersect(&window)?;
        new_domain = with_pole_v(in_window, &pole_v);
        // (which of the poles placed above the drops alone would have left out)
        let without = with_pole_v(in_window, &dropped_pole_v).v_interval();
        let mut placed_poles = Extent1d::new();
        for pole in [new_domain.min().y, new_domain.max().y] {
            if !without.contains_value(pole, EFF_ZERO_SQRT) {
                placed_poles.add_value(pole);
            }
        }

        // Now union the projection of Other surface on our domain with our original
        // domain, and update our domain to it.
        let orig_domain = self.step_uv_domain();
        let mut update_domain = orig_domain.union(&new_domain);
        // WR-599: across a seam it already wraps, this surface keeps its period (see above).
        if crossed_u {
            update_domain = Extent2d::from_points(
                Point2::new(orig_domain.min().x, update_domain.min().y),
                Point2::new(orig_domain.max().x, update_domain.max().y),
            );
            new_domain = Extent2d::from_points(
                Point2::new(orig_domain.min().x, new_domain.min().y),
                Point2::new(orig_domain.max().x, new_domain.max().y),
            );
        }
        if crossed_v {
            update_domain = Extent2d::from_points(
                Point2::new(update_domain.min().x, orig_domain.min().y),
                Point2::new(update_domain.max().x, orig_domain.max().y),
            );
            new_domain = Extent2d::from_points(
                Point2::new(new_domain.min().x, orig_domain.min().y),
                Point2::new(new_domain.max().x, orig_domain.max().y),
            );
        }

        // SolidCraft change, tangency-labs/smlib 1b6f5fa (tangency-labs/solidcore#434): a
        // B-spline surface covers past its natural domain by continuing its end spans, and
        // that continuation need not be one sheet: the straight lines of a swept planar
        // sector run on through the sector's centre and turn back over it, and a curved end
        // span bends round. Points of `other` then drop onto the wrong sheet, the merged
        // face's UV domain spans the fold, and the face rebuilt on it gets UV trims far from
        // its edges (two swept arc walls sharing their top and bottom planes, joined: UV gaps
        // and the wrong volume). The continued surface must not fold over the domain the
        // merge will use: its normal must not turn back between neighbouring samples of a
        // grid over that domain, nor vanish at a sample past the natural domain (WR-407);
        // upstream merges onto the continuation.
        if out_of_bounds_enabled(self).is_some()
            && !update_domain.is_contained_by(&orig_domain, 0.0)
        {
            if let Some(fold) = self.continuation_fold(k, &update_domain)? {
                // The margin runs into a fold that the face itself does not reach where the
                // surface is a spline's continuation, or a spline's swept along a line: there the
                // margin is cut back below. A sphere's continuation past a pole is the same: some
                // ball parts join only with the pole on the merged face and some only without it,
                // so an operation asks for it ([`Sphere::set_poles_in`]). Another surface keeps
                // two faces: moves of a face beside a round or a chamfer, whose faces lie on
                // tori and cones, were refused with one (solidcraft#38250).
                let cut_back = match self.kind() {
                    SurfaceKind::BSpline(_) | SurfaceKind::SurfOfExtrusion(_) => true,
                    SurfaceKind::Sphere(s) => {
                        if !s.poles_in {
                            k.contact_readings().kept_short().note();
                        }
                        s.poles_in
                    }
                    _ => false,
                };
                if !cut_back {
                    return Ok(CoverCoincident {
                        fold: Some(fold),
                        ..failure
                    });
                }
                // Only drop the 2% sample-boundary pad on sides where the actual dropped points
                // stayed inside `orig_domain` (so only the 2% pad pushed that side past
                // `orig_domain` into a folding continuation, e.g. stacked extrusions sharing a
                // B-spline generator whose end control leg is short). Sides where dropped points
                // genuinely extend past `orig_domain` must keep their 2% pad so curved boundary
                // edges between sample points stay inside the face domain (SmBrep::Test #71/#72).
                let mut dropped_in_window = with_pole_v(raw_dropped.intersect(&window)?, &pole_v);
                if crossed_u {
                    dropped_in_window = Extent2d::from_points(
                        Point2::new(orig_domain.min().x, dropped_in_window.min().y),
                        Point2::new(orig_domain.max().x, dropped_in_window.max().y),
                    );
                }
                if crossed_v {
                    dropped_in_window = Extent2d::from_points(
                        Point2::new(dropped_in_window.min().x, orig_domain.min().y),
                        Point2::new(dropped_in_window.max().x, orig_domain.max().y),
                    );
                }
                let clamped = Extent2d::from_bounds(
                    if dropped_in_window.min().x >= orig_domain.min().x {
                        orig_domain.min().x
                    } else {
                        update_domain.min().x
                    },
                    if dropped_in_window.min().y >= orig_domain.min().y {
                        orig_domain.min().y
                    } else {
                        update_domain.min().y
                    },
                    if dropped_in_window.max().x <= orig_domain.max().x {
                        orig_domain.max().x
                    } else {
                        update_domain.max().x
                    },
                    if dropped_in_window.max().y <= orig_domain.max().y {
                        orig_domain.max().y
                    } else {
                        update_domain.max().y
                    },
                );
                if clamped == update_domain {
                    return Ok(CoverCoincident {
                        fold: Some(fold),
                        ..failure
                    });
                }
                if !clamped.is_contained_by(&orig_domain, 0.0) {
                    if let Some(clamped_fold) = self.continuation_fold(k, &clamped)? {
                        return Ok(CoverCoincident {
                            fold: Some(clamped_fold),
                            ..failure
                        });
                    }
                }
                // `clamped` is fold-free and keeps the full 2% pad on every genuinely extended
                // side. Restore the 2% pad on any non-extended side whose widening stays
                // fold-free, dropping it only on non-extended sides that push into a fold.
                let mut chosen = clamped;
                for side in 0..4_u8 {
                    let candidate = match side {
                        0 => Extent2d::from_bounds(
                            update_domain.min().x,
                            chosen.min().y,
                            chosen.max().x,
                            chosen.max().y,
                        ),
                        1 => Extent2d::from_bounds(
                            chosen.min().x,
                            chosen.min().y,
                            update_domain.max().x,
                            chosen.max().y,
                        ),
                        2 => Extent2d::from_bounds(
                            chosen.min().x,
                            update_domain.min().y,
                            chosen.max().x,
                            chosen.max().y,
                        ),
                        _ => Extent2d::from_bounds(
                            chosen.min().x,
                            chosen.min().y,
                            chosen.max().x,
                            update_domain.max().y,
                        ),
                    };
                    if candidate != chosen
                        && (candidate.is_contained_by(&orig_domain, 0.0)
                            || self.continuation_fold(k, &candidate)?.is_none())
                    {
                        chosen = candidate;
                    }
                }
                update_domain = chosen;
                new_domain = new_domain.intersect(&update_domain)?;
            }
        }

        // Not upstream (#23441): within one turn (see `sweep_turn_window`). The domain the
        // drops found is widened a little above, so a face that completes the turn (the
        // other half of a split cone) takes the union past one turn: the merged face is the
        // whole turn, from the far end of the angles the other face's points dropped to,
        // unwidened (where its seam goes is the merge's to say: `topology::edge`'s
        // `whole_turn_seam` moves it onto the edge the two faces still share).
        if turn_window.is_some() && update_domain.u_interval().length() > 360.0 {
            let own = orig_domain.u_interval();
            let (lo, hi) = if update_domain.min().x < own.min() {
                (dropped.min().x, dropped.min().x + 360.0)
            } else {
                (dropped.max().x - 360.0, dropped.max().x)
            };
            let clamp = |d: Extent2d| {
                Extent2d::from_bounds(d.min().x.max(lo), d.min().y, d.max().x.min(hi), d.max().y)
            };
            update_domain = clamp(update_domain);
            new_domain = clamp(new_domain);
        }
        // Not upstream (tangency-labs/solidcraft#37410): round a pole inside the covered domain
        // every longitude is covered, the turn this sphere spans or its own angles completed.
        if reach.is_some_and(|r| r.whole_turn) {
            let own = orig_domain.u_interval();
            let hi = if own.length() >= 360.0 - EFF_ZERO_SQRT {
                own.max()
            } else {
                own.min() + 360.0
            };
            let whole = |d: Extent2d| Extent2d::from_bounds(own.min(), d.min().y, hi, d.max().y);
            update_domain = whole(update_domain);
            new_domain = whole(new_domain);
        }
        // (status ignored upstream; passed on as the fork does)
        self.adjust_step_uv_domain(k, &update_domain)?;

        // Have to do this after AdjustSTEPUVDomain call (the caller holding the B-rep
        // runs SmFace::RemoveUVTrimCurves on the owner face):
        Ok(CoverCoincident {
            success: true,
            max_dist,
            covered_step_domain: Some(new_domain),
            placed_poles,
            remove_uv_trim_curves_of: self.face_owner(),
            fold: None,
        })
    }

    /// The first fold of this surface (with out-of-bounds evaluation on) over `domain`
    /// in its STEP parameters, on the `21 x 21` grid `CoverCoincidentSurface`'s fold rule
    /// samples (WR-407): two neighbouring samples whose unit normals turn back
    /// (`!(dot > 0)`, so a NaN dot refuses), a sample past the natural domain whose normal
    /// vanishes (not longer than `SM_EFF_ZERO_SQRT` times the normal at the natural
    /// domain's centre, the fork's cut-off, or than its own rounding bound), or a sample
    /// that cannot be evaluated or whose normal is not finite. Inside the natural domain
    /// (boundary included), a sample whose computed normal is no longer than its own
    /// rounding bound ([`Surface::step_normal_with_noise`]; an exact zero included, as
    /// at a degenerate edge where `Du` and `Dv` are parallel) has no direction and
    /// witnesses nothing; the next sample along its row and its column is compared with
    /// the last one before it that has a direction, so a reversal across it is still
    /// found.
    ///
    /// # Errors
    ///
    /// Those of the evaluation.
    fn continuation_fold(&self, k: &Kernel, domain: &Extent2d) -> Result<Option<ContinuationFold>> {
        // An affine plane with out-of-bounds evaluation enabled has identical constant
        // derivatives `du = x_axis * uv_scale.x`, `dv = y_axis * uv_scale.y` at every grid
        // sample, and `certify_no_fold` proves every finite positive-width rectangle.
        if let SurfaceKind::Plane(plane) = self.kind() {
            if out_of_bounds_enabled(self) == Some(true) {
                let (lo, hi) = (domain.min(), domain.max());
                if lo.x.is_finite()
                    && lo.y.is_finite()
                    && hi.x.is_finite()
                    && hi.y.is_finite()
                    && crate::geom::certified::above(hi.x, lo.x)
                    && crate::geom::certified::above(hi.y, lo.y)
                {
                    let centre = self.step_uv_domain().evaluate(0.5, 0.5);
                    let [_, du, dv] = plane.first_partials(centre);
                    let normal = du.cross(dv);
                    let length = normal.length();
                    let noise = 2.0 * crate::nurbs::math::gamma(4) * du.length() * dv.length();
                    let cutoff = EFF_ZERO_SQRT * length;
                    if length.is_finite()
                        && noise.is_finite()
                        && length.partial_cmp(&cutoff) == Some(core::cmp::Ordering::Greater)
                        && length > noise
                    {
                        let unit = normal / length;
                        if unit.dot(unit).partial_cmp(&0.0) == Some(core::cmp::Ordering::Greater) {
                            return Ok(None);
                        }
                    }
                }
            }
        }
        // The natural domain and the length of the normal at its centre, the scale of the
        // continuation's vanishing-normal cut-off.
        let natural = self.step_uv_domain();
        let centre = natural.evaluate(0.5, 0.5);
        let Some((_, reference)) = self.step_normal(k, centre)? else {
            return Ok(Some(ContinuationFold::NotEvaluated { uv: centre }));
        };
        let cutoff = EFF_ZERO_SQRT * reference;
        // The last sample with a direction in each grid column (fixed v), and its uv.
        let mut column: [Option<(Point2, Vec3)>; NUM_FOLD_SAMPLES] = [None; NUM_FOLD_SAMPLES];
        for ii in 0..NUM_FOLD_SAMPLES {
            // The last sample with a direction in this grid row (fixed u).
            let mut row: Option<(Point2, Vec3)> = None;
            for (jj, above) in column.iter_mut().enumerate() {
                let uv = domain.evaluate(
                    ii as f64 / NUM_FOLD_SAMPLES_DENOM,
                    jj as f64 / NUM_FOLD_SAMPLES_DENOM,
                );
                let Some((normal, length, noise)) = self.step_normal_with_noise(k, uv)? else {
                    return Ok(Some(ContinuationFold::NotEvaluated { uv }));
                };
                // A non-finite normal, or a bound that overflowed (it would skip a sample
                // that has a direction), refuses.
                if !length.is_finite() || !noise.is_finite() {
                    return Ok(Some(ContinuationFold::NotEvaluated { uv }));
                }
                // Past the natural domain, a normal that vanishes (not above the fork's
                // cut-off, `!(length > cutoff)`, so an incomparable cut-off refuses too)
                // refuses, as one with no direction (within its rounding bound) does:
                // neither is skipped there. A pole or a cusp the continuation runs into
                // would become a singularity of the merged face. The refusal is sampled and
                // conservative: a continuation sample just past one of the surface's own
                // degenerate edges can be below the cut-off too, and also refuses. (A NaN
                // `uv` would count as inside; the grid of a finite domain has none.)
                if !Extent2d::from_points(uv, uv).is_contained_by(&natural, 0.0)
                    && (length.partial_cmp(&cutoff) != Some(core::cmp::Ordering::Greater)
                        || length <= noise)
                {
                    return Ok(Some(ContinuationFold::Vanishes {
                        uv,
                        length,
                        cutoff,
                        noise,
                    }));
                }
                // Inside the natural domain, no direction: within the cross product's own
                // rounding (also an exact zero, and a normal whose length underflows).
                if length <= noise {
                    continue;
                }
                let unit = normal / length;
                for (neighbour, other) in [row, *above].into_iter().flatten() {
                    let dot = unit.dot(other);
                    if dot.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                        return Ok(Some(ContinuationFold::TurnsBack { uv, neighbour, dot }));
                    }
                }
                row = Some((uv, unit));
                *above = Some((uv, unit));
            }
        }
        // No sampled witness: the samples alone prove nothing between them, so the
        // continuation must be proved free of folds
        // ([`super::fold_certificate::certify_no_fold`]).
        Ok(
            match super::fold_certificate::certify_no_fold(k, self, &natural, domain)? {
                FoldCertificate::Proved => None,
                FoldCertificate::NotProved { uv, reason } => {
                    Some(ContinuationFold::NotCertified { uv, reason })
                }
            },
        )
    }

    /// The normal (`Du × Dv`) and its length at `uv` in the STEP parameterisation
    /// (`EvaluateSTEP(uv, 1, 1, .., TRUE, ..)`); `None` when the evaluation fails, which
    /// `CoverCoincidentSurface`'s fold rule treats as "not coincident".
    ///
    /// # Errors
    ///
    /// Those of the evaluation.
    fn step_normal(&self, k: &Kernel, uv: Point2) -> Result<Option<(Vec3, f64)>> {
        Ok(self
            .step_normal_with_noise(k, uv)?
            .map(|(n, length, _)| (n, length)))
    }

    /// [`Surface::step_normal`] with the length below which the computed normal has no
    /// direction: `2 γ_4 |Du| |Dv|` of the computed derivatives. Each component of
    /// `Du × Dv` is `a b - c d` in two products and a difference, so the computed
    /// normal `n'` is off the exact cross product `n` of the computed derivatives by
    /// `|e| <= √2 γ_2 |Du| |Dv|`. A computed length (three squares, a sum of three and
    /// a root) is within `γ_4` relative of the true one. So a computed `|n'|` above
    /// `2 γ_4 |Du| |Dv|` (computed lengths) gives `|n'| > |e|` in exact arithmetic,
    /// hence `n' · n >= |n'| (|n'| - |e|) > 0`: the computed direction is within 90
    /// degrees of the cross product's. At or below it the direction is not determined.
    ///
    /// # Errors
    ///
    /// Those of the evaluation.
    fn step_normal_with_noise(&self, k: &Kernel, uv: Point2) -> Result<Option<(Vec3, f64, f64)>> {
        let Some(d) = ignored(self.evaluate_step(k, uv, 1, 1, EvaluateFlags::default()))? else {
            return Ok(None);
        };
        let (Some(du), Some(dv)) = (
            d.get(1).and_then(|row| row.first()).copied(),
            d.first().and_then(|row| row.get(1)).copied(),
        ) else {
            return Ok(None);
        };
        let normal = du.cross(dv);
        let noise = 2.0 * crate::nurbs::math::gamma(4) * du.length() * dv.length();
        Ok(Some((normal, normal.length(), noise)))
    }

    /// The face that owns this surface directly (`GetOwner()` when it is an `SmFace`),
    /// whose `RemoveUVTrimCurves` `CoverCoincidentSurface` runs.
    fn face_owner(&self) -> Option<ObjectRef> {
        self.owner().filter(|o| o.type_code == labels::FACE_TYPE)
    }

    /// The point where this surface and `other` meet the plane through `plane_origin`
    /// with normal `plane_normal`, near the guesses (`LocalPlaneSurfaceIntersect`);
    /// `None` when no solution within `xsect_tol_3d` was found.
    ///
    /// # Errors
    ///
    /// Those of the solver and of the evaluations.
    pub fn local_plane_surface_intersect(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Surface,
        other_uv_domain: &Extent2d,
        xsect_tol_3d: f64,
        uv_guess: Point2,
        other_uv_guess: Point2,
        plane_origin: Point3,
        plane_normal: Vec3,
    ) -> Result<Option<LocalSurfaceSolution>> {
        // allowed interval for the 4 NR unknowns (U0, V0, U1, V1)
        let intervals = domain_intervals(&[uv_domain, other_uv_domain], None);

        // periodicity of 4 NR unknowns (U0, V0, U1, V1)
        let periodicities = [false; 4];

        // initial guesses of 4 NR unknowns (U0, V0, U1, V1)
        let guess = [uv_guess.x, uv_guess.y, other_uv_guess.x, other_uv_guess.y];

        // In some cases like tracing tangency curves we need to get a normal from
        // outside because of the problems with the surface normals being the same.
        let steepest_descent = false;
        // (status ignored upstream; passed on as the fork does, WR-663,
        // tangency-labs/smlib 21dcf69)
        let plane_norm = plane_normal.unitize()?;

        let plane_surface = Plane::from_normal(plane_origin, plane_norm);

        // construct surf/surf/plane
        let node_tol = xsect_tol_3d / 100.0; // max allowed Param Space deviations for solution
        let sq_node_tol = node_tol * node_tol;
        let mut equations = SspIntersectEnfo::new(
            k,
            self,
            other,
            steepest_descent,
            Some(&plane_surface),
            sq_node_tol,
        );
        let mut solver = LocalSolveNd::new(&mut equations, Some(&intervals), Some(&periodicities));

        solver.set_desired_accuracy(EFF_ZERO_SQ);
        solver.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 3);
        solver.set_maximum_iterations(20);

        // Solve at 4 times tolerance and filter solutions after down to tolerance
        let solution = solver.solve_it(&guess, xsect_tol_3d * 4.0)?;

        // when a solution was found
        if solution.found {
            let uv = uv_at(&solution.x, 0, OP_LOCAL_SOLVE)?;
            let p1 = self.evaluate_point(k, uv)?;
            let other_uv = uv_at(&solution.x, 2, OP_LOCAL_SOLVE)?;
            let p2 = other.evaluate_point(k, other_uv)?;
            let dist = p1.distance(p2);

            // when dist between surf pts is less than dist Tolerance - save a solution
            if dist < xsect_tol_3d {
                return Ok(Some(LocalSurfaceSolution {
                    distance: dist,
                    uv,
                    other_uv,
                }));
            }
        }

        Ok(None)
    }

    /// `local_surface_solve`'s answer at a guess its equations cannot evaluate: for a
    /// minimum only, the guess when both surfaces give points there (the position an
    /// evaluation writes even when its status fails, as at a cone's apex) that coincide
    /// by the equations' own small-gap test (`SsNormalizeEnfo`: `|gap|^2 <
    /// 1000 EFF_ZERO (1 + max |p1|)`); `None` otherwise. A zero gap is the least
    /// distance, so it is a minimum; whether it solves any other operation (a
    /// normalization's parallel normals, a directed minimum's tangents) cannot be
    /// checked without the normal that failed.
    fn unevaluated_guess_solution(
        &self,
        k: &Kernel,
        other: &Surface,
        operation: SolverOperation,
        guess: &[f64],
    ) -> Result<Option<LocalSurfaceSolution>> {
        if operation != SolverOperation::Minimize {
            return Ok(None);
        }
        let uv = uv_at(guess, 0, OP_LOCAL_SOLVE)?;
        let other_uv = uv_at(guess, 2, OP_LOCAL_SOLVE)?;
        let (Some(p1), Some(p2)) = (
            self.evaluate_point_written(k, uv)?,
            other.evaluate_point_written(k, other_uv)?,
        ) else {
            return Ok(None);
        };
        let gap = p2 - p1;
        let tol = EFF_ZERO * 1000.0 * (1.0 + p1.max_dimension());
        let gap_sq = gap.length_squared();
        if gap_sq.is_nan() || gap_sq >= tol {
            return Ok(None);
        }
        Ok(Some(LocalSurfaceSolution {
            distance: p1.distance(p2),
            uv,
            other_uv,
        }))
    }

    /// The local minimum, maximum, normalization (the gap vector perpendicular to both
    /// tangent planes) or signed directed minimum (the gap vector parallel to
    /// `opt_vectors[0]`) of two surfaces near the guesses (`LocalSurfaceSolve`); `None`
    /// when no solution was found.
    ///
    /// # Errors
    ///
    /// Those of the solver and of the evaluations; `InvalidInput` for a signed directed
    /// solve without a vector (upstream dereferences `NULL`).
    pub fn local_surface_solve(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Surface,
        other_uv_domain: &Extent2d,
        operation: SolverOperation,
        opt_vectors: &[Vec3],
        uv_guess: Point2,
        other_uv_guess: Point2,
    ) -> Result<Option<LocalSurfaceSolution>> {
        let signed = operation == SolverOperation::Signed3dDirectedMinimize;

        // for SM_SO_3D_SIGNED_DIRECTED_MINIMIZE call SmSSNormalizeENFO solver: the
        // solution value is the Surf1Point/Surf2Point signed gap size in cpOptVectors[0]
        // direction; and a fifth equation to solve.  ALL OTHER CASES call the equations
        // without using the vector.
        let intervals = domain_intervals(
            &[uv_domain, other_uv_domain],
            signed.then(|| Extent1d::from_min_max(-BIG_DOUBLE, BIG_DOUBLE)),
        );
        let periodicities = [false; 5];
        let mut guess = vec![uv_guess.x, uv_guess.y, other_uv_guess.x, other_uv_guess.y];
        if signed {
            guess.push(0.0);
        }
        let n = guess.len();
        let periodicities = periodicities.get(..n).unwrap_or(&[]);

        let mut equations =
            SsNormalizeEnfo::new(k, self, other, operation, Some(opt_vectors), EFF_ZERO_SQ);
        let mut solver = LocalSolveNd::new(&mut equations, Some(&intervals), Some(periodicities));
        solver.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 8);

        // Solve it
        let solution = solver.solve_it(&guess, EFF_ZERO_SQRT)?;

        // a guess the equations cannot evaluate (a surface without normal there, an
        // apex) is no solver solution (WR-20) and is checked by its points alone
        // (upstream's solver reported it found, handing back the unchecked guess). Only
        // a minimum can be shown, by two coincident points.
        if solver.guess_unevaluated() {
            return self.unevaluated_guess_solution(k, other, operation, &guess);
        }

        if !solution.found {
            // no solutions - exit; when not signed directed, if we terminate because of
            // hitting bounds that is ok in the closest point problem.  We have returned
            // the bound hit in dFoundT.
            if signed
                || solver.termination_reason() != TerminationReason::OutOfBounds
                || operation == SolverOperation::Normalize
            {
                // when normalizing must be within bounds
                return Ok(None);
            }
        }

        // compute Surf1Point/Surf2Point gap distance
        let uv = uv_at(&solution.x, 0, OP_LOCAL_SOLVE)?;
        let p1 = self.evaluate_point(k, uv)?;
        let other_uv = uv_at(&solution.x, 2, OP_LOCAL_SOLVE)?;
        let p2 = other.evaluate_point(k, other_uv)?;
        let mut dist = p1.distance(p2);
        if signed {
            // Gap Vector going from surface1Point to surface2Point
            let gap = p2 - p1;
            let along = opt_vectors
                .first()
                .ok_or_else(|| SolidError::invalid_input(OP_LOCAL_SOLVE, "no direction vector"))?;
            if gap.dot(*along) < 0.0 {
                dist = -dist;
            }
        }

        Ok(Some(LocalSurfaceSolution {
            distance: dist,
            uv,
            other_uv,
        }))
    }

    /// The local intersection of three surfaces (this one, `surface2` and `surface3`)
    /// near the guesses (`LocalSurfaceSurfaceIntersect`); `None` when no solution (or one
    /// with a degenerate surface normal) was found.
    ///
    /// # Errors
    ///
    /// Those of the solver and of the evaluations.
    pub fn local_surface_surface_intersect(
        &self,
        k: &Kernel,
        uv_domain1: &Extent2d,
        surface2: &Surface,
        uv_domain2: &Extent2d,
        surface3: &Surface,
        uv_domain3: &Extent2d,
        uv_guess1: Point2,
        uv_guess2: Point2,
        uv_guess3: Point2,
    ) -> Result<Option<LocalSssSolution>> {
        // temporarily enable OutOfBounds evaluations for all B-spline based surfaces
        let copy1 = out_of_bounds_copy(self)?;
        let copy2 = out_of_bounds_copy(surface2)?;
        let copy3 = out_of_bounds_copy(surface3)?;
        let s1 = copy1.as_ref().unwrap_or(self);
        let s2 = copy2.as_ref().unwrap_or(surface2);
        let s3 = copy3.as_ref().unwrap_or(surface3);

        // gather parameter bounds into a single array
        let intervals = domain_intervals(&[uv_domain1, uv_domain2, uv_domain3], None);

        // create a periodicity array set to ignore periodicity behavior
        let periodicities = [false; 6];

        // create a current problem parameter value guess array
        let guess = [
            uv_guess1.x,
            uv_guess1.y,
            uv_guess2.x,
            uv_guess2.y,
            uv_guess3.x,
            uv_guess3.y,
        ];

        // Construct the Newton-Raphson Solver class with the surf/surf/surf equation set
        let mut equations = SssIntersectEnfo::new(k, s1, s2, s3, EFF_ZERO_SQ);
        let mut solver = LocalSolveNd::new(&mut equations, Some(&intervals), Some(&periodicities));

        // set the solver's exit behavior for solutions that run outside the boundary
        solver.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 8);

        // Make the Newton-Raphson solve call
        let solution = solver.solve_it(&guess, EFF_ZERO_SQRT)?;

        // failure case 1 - no solution found
        if !solution.found {
            return Ok(None);
        }

        // failure case 2 - one or more of the surfaces have a degenerate surface normal.
        let [[du1, dv1], [du2, dv2], [du3, dv3]] = equations.srf_tangents;
        let len1 = du1.cross(dv1).length();
        let len2 = du2.cross(dv2).length();
        let len3 = du3.cross(dv3).length();
        if len1 < 1.0e-8 || len2 < 1.0e-8 || len3 < 1.0e-8 {
            return Ok(None);
        }

        // failure case 3 (no unique solution: two or more of the solution point surface
        // normals are parallel) is ok: it happens when removing fillet surface with a
        // miter.

        // find the max distance between any pair of surface evaluations
        let dist = equations.srf_points[0].distance(equations.srf_points[1]);
        let dist2 = equations.srf_points[1].distance(equations.srf_points[2]);
        let dist3 = equations.srf_points[2].distance(equations.srf_points[0]);
        let dist = max3(dist, dist2, dist3);

        Ok(Some(LocalSssSolution {
            distance: dist,
            uv1: uv_at(&solution.x, 0, OP_LOCAL_SOLVE)?,
            uv2: uv_at(&solution.x, 2, OP_LOCAL_SOLVE)?,
            uv3: uv_at(&solution.x, 4, OP_LOCAL_SOLVE)?,
        }))
    }
}

/// `SmFindPSNormalENFO::Evaluate` (the struct is `surface.surface_p1`): `x = [u v]`,
/// `F = [S_u.(S - P)/|S_u|, S_v.(S - P)/|S_v|]` with the normalized first derivatives.
/// Converges when both projected distances are below the tolerance.
impl EvalNFunctions for FindPsNormalEnfo<'_> {
    /// `Evaluate`: true when both projected distances are below the tolerance.
    fn evaluate(
        &mut self,
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        let k = self.kernel;
        let (Some(&u), Some(&v)) = (x.first(), x.get(1)) else {
            return Err(SolidError::surface(
                OP_FIND_PS_NORMAL,
                SurfaceFailure::TooFewSolverVariables { needed: 2 },
            ));
        };
        if x.len() != 2 || f.len() != 2 {
            return Err(SolidError::invalid_input(
                OP_FIND_PS_NORMAL,
                "parameter or function array has the wrong length",
            ));
        }

        // get Surface evaluations
        let uv = Point2::new(u, v);
        let d = evaluate_2nd_derivatives(k, self.surface, uv, Side::Left, Side::Left)?;
        let (point, su, sv, suv, suu, svv) = (d.point, d.du, d.dv, d.duv, d.duu, d.dvv);

        // failure - zero length surface tangents
        let mu = su.length();
        let mv = sv.length();
        if mu < EFF_ZERO || mv < EFF_ZERO {
            return Err(SolidError::surface(
                OP_FIND_PS_NORMAL,
                SurfaceFailure::ZeroLengthTangent,
            ));
        }

        // get gap vector
        let gap = point - self.point;

        // A surface is normalized relative to a point when the tangents of the iso
        // parametric curves are perpendicular to the vector from the point on the
        // surface to the normalizing point:  fun[0] = du*(s-p), fun[1] = dv*(s-p).
        let su_n = su / mu;
        let sv_n = sv / mv;

        // Compute function values.
        let f0 = gap.dot(su_n);
        let f1 = gap.dot(sv_n);
        if let Some(slot) = f.get_mut(0) {
            *slot = f0;
        }
        if let Some(slot) = f.get_mut(1) {
            *slot = f1;
        }

        // Compute Jacobian (derivs of function values: Fu, Gv, Fv, Gu).
        if let Some(jac) = jacobian {
            // Note: if we're not close enough to a solution, the second-order terms can
            // dominate the first-order terms, and can change the direction.  The
            // first-order terms always give the correct sign for the step, so the
            // second-order term should not cause a sign change.  In fact, limiting the
            // second-order term to half the size of the first term (if opposite sign)
            // works well.  Note, the first order terms are always positive.
            const SECOND_DERIV_TERM_LIMIT: f64 = 0.5;

            // Calculate all of the normalized derivatives.
            let su_nu = su.unitized_derivative(suu);
            let su_nv = su.unitized_derivative(suv);
            let sv_nu = sv.unitized_derivative(suv);
            let sv_nv = sv.unitized_derivative(svv);

            // dFu:
            let dfu_1 = su.dot(su_n);
            let mut dfu_2 = gap.dot(su_nu);
            if dfu_2 < -dfu_1 * SECOND_DERIV_TERM_LIMIT {
                dfu_2 = -dfu_1 * SECOND_DERIV_TERM_LIMIT;
            }
            let dfu = dfu_1 + dfu_2;

            // dGv:
            let dgv_1 = sv.dot(sv_n);
            let mut dgv_2 = gap.dot(sv_nv);
            if dgv_2 < -dgv_1 * SECOND_DERIV_TERM_LIMIT {
                dgv_2 = -dgv_1 * SECOND_DERIV_TERM_LIMIT;
            }
            let dgv = dgv_1 + dgv_2;

            // and the other two:
            let dfv = sv.dot(su_n) + gap.dot(su_nv);
            let dgu = su.dot(sv_n) + gap.dot(sv_nu);

            jac.set_at(0, 0, dfu)?;
            jac.set_at(0, 1, dfv)?;
            jac.set_at(1, 0, dgu)?;
            jac.set_at(1, 1, dgv)?;
        }

        // check convergence - angle ~= cos(angle) * gapSize < Tolerance
        let proj_dist_u = (f0 / mu).abs();
        let proj_dist_v = (f1 / mv).abs();

        let tol = sm_sqrt(self.squared_tolerance);
        Ok(proj_dist_u < tol && proj_dist_v < tol)
    }
}

/// A tangent with its near-zero components forced to zero (prevents matrix inversions
/// of non-invertible matrices).
fn snap_tangent(v: Vec3) -> Vec3 {
    let snap = |c: f64| if c.abs() < EFF_ZERO { 0.0 } else { c };
    Vec3::new(snap(v.x), snap(v.y), snap(v.z))
}

/// `SmSSSIntersectENFO::Evaluate` (the struct is `surface.surface_p1`): `x = [u1 v1 u2 v2
/// u3 v3]`, `F = [S1 - S2, S1 - S3]`; keeps the surface points and tangents of the last
/// evaluation (`m_sSrfPoint*`, `m_sDU*`, `m_sDV*`).
impl EvalNFunctions for SssIntersectEnfo<'_> {
    /// `Evaluate`: never reports an answer found.
    fn evaluate(
        &mut self,
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        let k = self.kernel;
        if x.len() != 6 || f.len() != 6 {
            return Err(SolidError::invalid_input(
                OP_SSS_INTERSECT,
                "parameter or function array has the wrong length",
            ));
        }
        self.count += 1;

        // evaluate the positions and tangents of the three surfaces
        let surfaces = [self.surface1, self.surface2, self.surface3];
        for (i, surface) in surfaces.iter().enumerate() {
            let uv = uv_at(x, 2 * i, OP_SSS_INTERSECT)?;
            let (p, du, dv) = evaluate_1st_derivatives(k, *surface, uv, Side::Left, Side::Left)?;
            if let (Some(sp), Some(st)) = (self.srf_points.get_mut(i), self.srf_tangents.get_mut(i))
            {
                *sp = p;
                *st = [du, dv];
            }
        }

        // if we have a zero length tangent then we must fail
        if self
            .srf_tangents
            .iter()
            .flatten()
            .any(|t| t.length_squared() < EFF_ZERO_SQ)
        {
            return Err(SolidError::surface(
                OP_SSS_INTERSECT,
                SurfaceFailure::ZeroLengthTangent,
            ));
        }

        // force near zero tangent components to equal zero to prevent matrix inversions
        // of non-invertable matrices
        for t in self.srf_tangents.iter_mut().flatten() {
            *t = snap_tangent(*t);
        }

        let [p1, p2, p3] = self.srf_points;
        let [[du1, dv1], [du2, dv2], [du3, dv3]] = self.srf_tangents;

        // Intersection simply tries to minimize the following six functions
        // fun[0..3] = S1(u1,v1) - S2(u2,v2); fun[3..6] = S1(u1,v1) - S3(u3,v3)
        let s1_minus_s2 = p1 - p2;
        let s1_minus_s3 = p1 - p3;

        // It produces the following Jacobian
        //  | dS1/du1   dS1/dv1  -dS2/du2  -dS2/dv2   0          0         |
        //  | dS1/du1   dS1/dv1  0          0           -dS3/du3  -dS3/dv3 |
        if let Some(jac) = jacobian {
            let rows = [
                (du1.x, dv1.x, du2.x, dv2.x, du3.x, dv3.x),
                (du1.y, dv1.y, du2.y, dv2.y, du3.y, dv3.y),
                (du1.z, dv1.z, du2.z, dv2.z, du3.z, dv3.z),
            ];
            for (k, (a1, b1, a2, b2, a3, b3)) in rows.into_iter().enumerate() {
                jac.set_at(k, 0, a1)?;
                jac.set_at(k, 1, b1)?;
                jac.set_at(k, 2, -a2)?;
                jac.set_at(k, 3, -b2)?;
                jac.set_at(k, 4, 0.0)?;
                jac.set_at(k, 5, 0.0)?;

                jac.set_at(k + 3, 0, a1)?;
                jac.set_at(k + 3, 1, b1)?;
                jac.set_at(k + 3, 2, 0.0)?;
                jac.set_at(k + 3, 3, 0.0)?;
                jac.set_at(k + 3, 4, -a3)?;
                jac.set_at(k + 3, 5, -b3)?;
            }
        }

        // Compute function values
        for (slot, value) in f.iter_mut().zip([
            s1_minus_s2.x,
            s1_minus_s2.y,
            s1_minus_s2.z,
            s1_minus_s3.x,
            s1_minus_s3.y,
            s1_minus_s3.z,
        ]) {
            *slot = value;
        }

        Ok(false)
    }
}

/// Not upstream: the drop at a pole of a surface in `CoverCoincidentSurface`. A pole is one
/// point for every u, so the drop fixes only its v; its u is the previous drop's
/// (`guess`), which keeps the walk along the other surface's boundary continuous through the
/// pole. Upstream refuses every drop at a pole (`sm_CheckSeamDrop`), so two faces of one
/// sphere that both reach its pole (a hemispherical cap split along a meridian) could not
/// cover each other.
fn pole_drop(drop: Point2, guess: Point2) -> Point2 {
    Point2::new(guess.x, drop.y)
}

/// Not upstream: adds a drop of `CoverCoincidentSurface` to the domain it covers. A drop at a
/// pole adds only its v (to `pole_v`), its u being any ([`pole_drop`]).
fn add_drop(domain: &mut Extent2d, pole_v: &mut Extent1d, drop: Point2, at_pole: bool) {
    if at_pole {
        pole_v.add_value(drop.y);
    } else {
        domain.add_point(drop);
    }
}

/// Not upstream: `domain` grown in v to the poles in `pole_v` ([`add_drop`]); unchanged when
/// no drop reached a pole, or when only poles were reached (no u to keep).
fn with_pole_v(domain: Extent2d, pole_v: &Extent1d) -> Extent2d {
    if pole_v.has_negative_length() || domain.min().x > domain.max().x {
        return domain;
    }
    Extent2d::from_bounds(
        domain.min().x,
        min2(domain.min().y, pole_v.min()),
        domain.max().x,
        max2(domain.max().y, pole_v.max()),
    )
}

/// Whether `surface` sweeps a planar generator round an axis, its STEP u the sweep angle in
/// degrees, and inverts in closed form over its own sweep: a cone or a sphere, or a torus or
/// surface of revolution with a planar generator. A sphere's two faces split along a meridian
/// (a half-sphere cap the boolean leaves in two) cover each other across the turn, as a split
/// cone's do.
pub(crate) fn sweeps_in_closed_form(surface: &Surface) -> bool {
    match surface.kind() {
        SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) => true,
        SurfaceKind::Torus(s) => s.base().planar_generator,
        SurfaceKind::SurfOfRevolution(s) => s.planar_generator,
        _ => false,
    }
}

/// Not upstream (#23441): the sweep angles `CoverCoincidentSurface` searches on a cone, or a
/// torus or surface of revolution with a planar generator: every turn of 360 degrees that
/// holds the surface's own angles, `[max - 360, min + 360]`. Its maximum analytic domain is
/// the turn `[0, 360]`, so a face of the same surface lying just below the surface's own
/// angle 0 (the other half of a cone split into two faces along a generator, at -180 to 0)
/// could not be covered; the cover stays within one turn. `None` for every other kind. Asked
/// only under `Caches::cover_across_sweeps`.
fn sweep_turn_window(surface: &Surface) -> Option<Extent1d> {
    if !sweeps_in_closed_form(surface) {
        return None;
    }
    let own = surface.step_uv_domain().u_interval();
    (own.length() < 360.0).then(|| Extent1d::from_min_max(own.max() - 360.0, own.min() + 360.0))
}

/// Not upstream (tangency-labs/solidcraft#14418): the domain `CoverCoincidentSurface` keeps the
/// covered part within and moves a drop on a seam to. That is `big` (the surface's maximum
/// analytic domain, `GetMaxAnalyticDomain`), except for the tube angle v of a torus, which is
/// the generator circle's maximum analytic domain, as for every other surface of revolution
/// ([`SurfOfRevolution::max_analytic_domain`]). `SmTorus::GetMaxAnalyticDomain` gives v as
/// `[0, 360]` whatever the circle's interval is. But a torus's drops solve v on that circle
/// over the circle's own maximum analytic domain (`solve_on_generator`): the circle's interval
/// when it is a whole turn, `[min, min + 360]` when it runs across 0, `[-360, 0]` below 0. Its
/// v seam is at that domain's ends too. Off the XY plane, Pipe and Sweep make tori whose tube
/// starts at -180 or -90 degrees. Clipped to `[0, 360]`, the part of the covered face below 0
/// was lost (or the clip failed as disjoint), and a seam drop moved to v = 0 or 360, which is
/// a point on the far side of the tube. Where the circle's domain is `[0, 360]` (a tube from
/// 0, as for these tori on XY), the window is `big` exactly. The sweep angle u is `big`'s for
/// every kind.
///
/// [`SurfOfRevolution::max_analytic_domain`]:
///     crate::surface::surf_of_revolution::SurfOfRevolution::max_analytic_domain
fn cover_window(k: &Kernel, surface: &Surface, big: &Extent2d) -> Result<Extent2d> {
    let SurfaceKind::Torus(torus) = surface.kind() else {
        return Ok(*big);
    };
    let tube = torus.base().max_analytic_domain(k)?.v_interval();
    Ok(Extent2d::from_bounds(
        big.min().x,
        tube.min(),
        big.max().x,
        tube.max(),
    ))
}

/// The drop of `point` onto `surface` in `CoverCoincidentSurface`, searching `anal_domain`, the
/// surface's domain expanded for the cover. Not upstream (#23441): a cone, or a torus or
/// surface of revolution with a planar generator, inverts in closed form over its own sweep
/// and its generator's own span whatever domain it is asked to search, so a point of the same
/// surface past its face's part of the turn (a cone split into two faces along a generator, one
/// of them half a turn) would never drop, and two faces on one surface could never cover each
/// other. Those kinds invert unbounded ([`Surface::step_inversion_unbounded`]) and the answer
/// counts when it lies in `anal_domain`; every other kind, and every kind outside
/// `Caches::cover_across_sweeps`, drops as upstream.
fn cover_step_inversion_in<O: SolutionObject>(
    surface: &Surface,
    k: &Kernel,
    anal_domain: &Extent2d,
    point: Point3,
    tol: f64,
    uv_guess: Option<Point2>,
    context: &mut Option<(&mut dyn SurfaceSolveContext<O>, Option<O>)>,
) -> Result<(Point2, LocationType)> {
    // A plane's STEP inversion is affine and unbounded (no poles, no seams). Solving directly
    // over `anal_domain` matches `Plane::drop_point_fast` without testing the point against
    // the covering face's existing trim loops (points of the adjacent face being covered lie
    // outside those trims, which otherwise discarded `drop_point_fast` and fell through to an
    // untrimmed global NURBS solve that re-derived the same foot).
    if let SurfaceKind::Plane(plane) = surface.kind() {
        let scale = plane.uv_scale();
        if tol.is_finite()
            && tol >= 0.0
            && scale.x.is_finite()
            && scale.y.is_finite()
            && scale.x.abs() > EFF_ZERO
            && scale.y.abs() > EFF_ZERO
        {
            let raw_uv = plane.project_point_to_uv_domain(point);
            if raw_uv.x.is_finite() && raw_uv.y.is_finite() {
                let uv = anal_domain.clamp_point(raw_uv);
                let dist = plane.evaluate_point_fast(uv).distance(point);
                if uv.x.is_finite()
                    && uv.y.is_finite()
                    && dist.is_finite()
                    && anal_domain.contains_point(uv, 0.0)
                    && dist <= tol
                {
                    return Ok((uv, LocationType::Interior));
                }
            }
        }
    }
    if !k.caches.cover_across_sweeps.get() || !sweeps_in_closed_form(surface) {
        return step_inversion_in(surface, k, anal_domain, point, tol, uv_guess, context);
    }
    let (mut uv, location) = surface.step_inversion_unbounded(k, point, tol)?;
    // The sweep angle is answered in [0, 360). Of its turns within `anal_domain`, the one
    // nearest the guess keeps the walk continuous (a boundary at 360 degrees reached from
    // below stays at 360, not 0); without a guess, the one nearest the surface's own domain.
    let near = uv_guess.map_or_else(|| surface.step_uv_domain().u_interval().mid(), |g| g.x);
    for turn in [-360.0, 360.0] {
        let other = Point2::new(uv.x + turn, uv.y);
        if anal_domain.contains_point(other, 0.0)
            && ((other.x - near).abs() < (uv.x - near).abs()
                || !anal_domain.contains_point(uv, 0.0))
        {
            uv = other;
        }
    }
    if !anal_domain.contains_point(uv, 0.0) {
        return Err(SolidError::surface(
            "surface::surface::cover_step_inversion_in",
            SurfaceFailure::PointOutsideSweep,
        ));
    }
    Ok((uv, location))
}

/// Whether `point` lies so far from the whole of `surface`, a plane, cylinder, sphere or
/// torus, that no foot of it on any part of the surface is within `tol`
/// ([`Surface::cover_coincident_surface_deferring_trims`]'s middle drop decided in closed
/// form): its distance to the unbounded analytic surface
/// ([`crate::surface::implicit::Implicit::distance`]) is above a thousand times `tol` and
/// ten times the kernel's zone tolerance. Any other surface (a cone, whose implicit form
/// also holds the other nappe, a B-spline) is never far: its drop decides.
fn analytic_far_from(k: &Kernel, surface: &Surface, point: Point3, tol: f64) -> bool {
    use crate::surface::implicit::AnalyticSupport;
    let Some(
        support @ (AnalyticSupport::Plane { .. }
        | AnalyticSupport::Cylinder { .. }
        | AnalyticSupport::Sphere { .. }
        | AnalyticSupport::Torus { .. }),
    ) = AnalyticSupport::of(surface)
    else {
        return false;
    };
    let distance = support.implicit().distance(point);
    let far = (1.0e3 * tol).max(10.0 * k.tolerances.zone_tol_3d);
    distance.is_finite() && far.is_finite() && distance > far
}

/// `this->STEPInversion(..)` of `CoverCoincidentSurface`, under the caller's face
/// context when there is one.
fn step_inversion_in<O: SolutionObject>(
    surface: &Surface,
    k: &Kernel,
    anal_domain: &Extent2d,
    point: Point3,
    tol: f64,
    uv_guess: Option<Point2>,
    context: &mut Option<(&mut dyn SurfaceSolveContext<O>, Option<O>)>,
) -> Result<(Point2, LocationType)> {
    match context {
        Some((solve, handle)) => surface.step_inversion_with_context(
            k,
            anal_domain,
            point,
            tol,
            uv_guess,
            (&mut **solve, *handle),
        ),
        None => surface.step_inversion(k, anal_domain, point, tol, uv_guess),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_2009_unevaluable_tight_box_corners_are_passed_on() {
        // tangency-labs/smlib 21dcf69 (CalculateTightBoundingBox: SER on the corner
        // evaluations of a 2x2 B-spline). Upstream boxes the unset points.
        let s = Surface::from(crate::nurbs::b_spline_surface::BSplineSurface::default());
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let k = Kernel::default();
        assert!(s.calculate_tight_bounding_box(&k, &dom).is_err());
    }

    use crate::curve::curve::Curve;
    use crate::curve::line::Line;
    use crate::nurbs::b_spline_curve::BSplineCurve as Bsc;
    use crate::surface::surf_of_revolution::p1::gen_base;
    use crate::surface::surf_of_revolution::SurfOfRevolution;

    /// The temporary out-of-bounds change sets only the surface's own flag member: a
    /// surface of revolution's generator keeps its flag (upstream
    /// `SmTemporaryChangeValue` never calls the virtual `SetOutOfBoundsEnabled`).
    #[test]
    fn out_of_bounds_change_leaves_the_generator_flag() {
        let k = Kernel::default();
        let mut l = Line::from_points(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 2.0), 3);
        l.make_nurb().unwrap();
        let mut rev =
            SurfOfRevolution::create_canonical(&k, Curve::from(l), Vec3::ZERO, Vec3::Z, false)
                .unwrap();
        rev.set_out_of_bounds_enabled(false);
        let gen_flag = |s: &Surface| match s.kind() {
            SurfaceKind::Cone(r) => r
                .rev()
                .gen_curve()
                .and_then(|g| gen_base(g).ok())
                .map(Bsc::is_out_of_bounds_enabled),
            SurfaceKind::SurfOfRevolution(r) => r
                .gen_curve()
                .and_then(|g| gen_base(g).ok())
                .map(Bsc::is_out_of_bounds_enabled),
            _ => None,
        };
        let mut s = Surface::from(rev);
        assert_eq!(out_of_bounds_enabled(&s), Some(false));
        assert_eq!(gen_flag(&s), Some(false));
        let copy = out_of_bounds_copy(&s).unwrap().unwrap();
        assert_eq!(out_of_bounds_enabled(&copy), Some(true));
        assert_eq!(gen_flag(&copy), Some(false));
        set_out_of_bounds_enabled(&mut s, true);
        set_out_of_bounds_enabled(&mut s, false);
        assert_eq!(gen_flag(&s), Some(false));
    }

    /// A B-spline surface covers past its natural domain by continuing its end spans, and
    /// that continuation need not be one sheet. This one's u derivative vanishes at
    /// `u = 1.5` and turns back; `other` is a coincident plane that needs that
    /// continuation. Returns the cover and the surface's u domain end after it.
    fn issue_434_cover_across_a_fold(k: &Kernel) -> Result<(CoverCoincident, f64)> {
        use crate::nurbs::b_spline_surface::p1::BSplineSurface as Bss;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;

        // u: the cubic Bezier through x = 0, 1, 2, 23/9 (its x derivative is zero at
        // u = 1.5: 0.25 - 1.5 + 2.25 * 5/9); v: straight in y. The sheet is z = 0 and the
        // natural u domain is [0, 1], so only the continuation past u = 1 folds.
        let xs = [0.0, 1.0, 2.0, 2.0 + 5.0 / 9.0];
        let net = xs
            .iter()
            .map(|x| {
                vec![
                    CPoint::from_point(Vec3::new(*x, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(*x, 1.0, 0.0)),
                ]
            })
            .collect();
        let nl = NlSurface::new(
            net,
            3,
            1,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )?;
        let mut this = Surface::from(Bss::from_nurb(nl, false));
        // The coincident plane patch from x = 0 to x = 3 (u = 1.5 on the surface above).
        let net = vec![
            vec![
                CPoint::from_point(Vec3::new(0.0, 0.0, 0.0)),
                CPoint::from_point(Vec3::new(0.0, 1.0, 0.0)),
            ],
            vec![
                CPoint::from_point(Vec3::new(3.0, 0.0, 0.0)),
                CPoint::from_point(Vec3::new(3.0, 1.0, 0.0)),
            ],
        ];
        let other = Surface::from(Bss::from_nurb(
            NlSurface::new(
                net,
                1,
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )?,
            false,
        ));

        let covered = this.cover_coincident_surface_deferring_trims(k, &other, 1.0e-6, None)?;
        Ok((covered, this.step_uv_domain().u_interval().max()))
    }

    /// The flat sheet is planar to `SM_EFF_ZERO` (`IsPlanar` tests the unpadded pseudo
    /// box, `SmSurface.cpp:22371` at `3fd5b95`), so `GetMaxAnalyticDomain` expands it
    /// relatively by 100 instead of by half a span per cubic direction. The search over
    /// that domain reaches the folded continuation, and the fold rule (WR-407, #434)
    /// refuses the cover, changing nothing: the sheet's x derivative is, in closed
    /// form, `x'(u) = 3 (1 - 4 u^2 / 9)` (the Bezier's derivative net `3 (1, 1, 5/9)`),
    /// zero at `u = 1.5` only, and the two samples the rule reports straddle it with
    /// the unit normals turned back. (Before #17856 the search failed first, at a pole
    /// inversion answer 0.487 from its test point while the guess was within 1e-10:
    /// [`issue_434_the_inversion_answer_behind_the_old_search_failure_was_not_the_closest_point`].)
    /// At `c9c5979` the padded box was not planar; the domain ended at the fold
    /// (u = 1.5) and the fold rule refused the cover too.
    #[test]
    fn issue_434_default_refuses_the_fold_of_a_planar_sheet() -> Result<()> {
        let k = Kernel::default();
        let (covered, u_max) = issue_434_cover_across_a_fold(&k)?;
        assert!(
            !covered.success,
            "the planar sheet's cover across the fold fails: {covered:?}"
        );
        // The fold rule refused the cover at the closed-form fold: `x'` changes sign
        // between the two samples (each value far above its rounding, a few ulps of 3),
        // so u = 1.5, its only root, lies between them, and the normals are reversed.
        let x_prime = |u: f64| 3.0 * (1.0 - 4.0 * u * u / 9.0);
        assert_eq!(x_prime(1.5), 0.0);
        let Some(ContinuationFold::TurnsBack { uv, neighbour, dot }) = covered.fold else {
            panic!("the fold rule refuses the cover: {covered:?}");
        };
        assert!(dot < 0.0, "{dot}");
        assert!(
            (uv.x - 1.5) * (neighbour.x - 1.5) < 0.0,
            "{uv:?} {neighbour:?}"
        );
        assert!(
            x_prime(uv.x).min(x_prime(neighbour.x)) < -1e-12
                && x_prime(uv.x).max(x_prime(neighbour.x)) > 1e-12,
            "{uv:?} {neighbour:?}"
        );
        assert_eq!(u_max, 1.0);
        Ok(())
    }

    /// #17856: why `issue_434_default_refuses_the_fold_of_a_planar_sheet`'s search
    /// failed before the fold rule ran. Its pole inversion, for the test point
    /// `(3, 0, 0)` from a guess at `u = 1.4999983` (on the continuation, where the
    /// sheet's x is `3` to 1e-11), reported the iso curve `u = 0.975` found: by the
    /// sheet's Bezier x(u) (control x 0, 1, 2, 23/9) x(0.975) = 2.5130625, so that
    /// answer is 0.487 from the point (certified) while the guess is within 1e-10 of
    /// it. No answer proven farther than its guess is the closest point; the
    /// inversion now refuses it, the search finds its points, and the fold rule
    /// (`ContinuationFold::TurnsBack`) refuses the cover instead. The guess lies
    /// outside the `[0, 1]` u domain passed: the cover evaluates the sheet's
    /// continuation, and the evaluation's rounding is bounded there too (the basis
    /// grows by at most `(1 + 2 * 0.5)^3 = 8` at u = 1.5).
    #[test]
    fn issue_434_the_inversion_answer_behind_the_old_search_failure_was_not_the_closest_point(
    ) -> Result<()> {
        use crate::geom::certified;
        let k = Kernel::default();
        // the sheet of `issue_434_cover_across_a_fold`, evaluated past its domain as
        // the cover does
        let mut sheet = wr_407_bezier_sheet(&[
            &[[0.0, 0.0], [0.0, 1.0]],
            &[[1.0, 0.0], [1.0, 1.0]],
            &[[2.0, 0.0], [2.0, 1.0]],
            &[[2.0 + 5.0 / 9.0, 0.0], [2.0 + 5.0 / 9.0, 1.0]],
        ])?;
        set_out_of_bounds_enabled(&mut sheet, true);
        let test = Vec3::new(3.0, 0.0, 0.0);
        let guess = Point2::new(1.4999983138763073, 0.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        // the old answer's point: closed form, and as evaluated
        let old = sheet.evaluate_point(&k, Point2::new(0.975, 0.0))?;
        let x = |u: f64| {
            let w = 1.0 - u;
            3.0 * w * w * u + 2.0 * 3.0 * w * u * u + (2.0 + 5.0 / 9.0) * u * u * u
        };
        assert!((old.x - x(0.975)).abs() < 1e-12 && (x(0.975) - 2.5130625).abs() < 1e-12);
        let guess_d = certified::distance(sheet.evaluate_point(&k, guess)?, test);
        assert!(guess_d.at_most(1e-10).is_yes(), "{guess_d:?}");
        let old_d = certified::distance(old, test);
        assert!(old_d.above(0.48).is_yes(), "{old_d:?}");
        // the inversion refuses that answer
        assert!(sheet
            .invert_point_near_singularity(&k, test, &domain, guess, 4e-12)
            .is_err());
        Ok(())
    }

    /// The Bezier surface over `[0, 1]^2` with control net `net` (`net[i][j]`: u index
    /// `i`, v index `j`), with out-of-bounds evaluation on, as `CoverCoincidentSurface`
    /// evaluates it.
    fn wr_407_bezier_sheet(net: &[&[[f64; 2]]]) -> Result<Surface> {
        use crate::nurbs::b_spline_surface::p1::BSplineSurface as Bss;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let bezier = |n: usize| [vec![0.0; n], vec![1.0; n]].concat();
        let (rows, cols) = (net.len(), net.first().map_or(0, |r| r.len()));
        let net = net
            .iter()
            .map(|r| {
                r.iter()
                    .map(|[x, y]| CPoint::from_point(Vec3::new(*x, *y, 0.0)))
                    .collect()
            })
            .collect();
        let nl = NlSurface::new(net, rows - 1, cols - 1, bezier(rows), bezier(cols))?;
        let mut s = Surface::from(Bss::from_nurb(nl, false));
        set_out_of_bounds_enabled(&mut s, true);
        Ok(s)
    }

    /// WR-407, tangency-labs/solidcraft#17215: a degenerate edge of the surface's own
    /// domain is no fold. `P(u, v) = (u + v, v^3)` has `Du = (1, 0)` and
    /// `Dv = (1, 3 v^2)`, parallel on its edge v = 0, so its normal `(0, 0, 3 v^2)` is
    /// exactly zero on the grid column v = 0 of `[0, 1] x [-1, 1]` (sample 10 of 20) and
    /// points along +z everywhere else, on the continuation v < 0 too. The fork's rule
    /// refused this cover (a zero normal is below any cut-off).
    #[test]
    fn wr_407_degenerate_edge_of_the_domain_is_no_fold() -> Result<()> {
        let k = Kernel::default();
        let s = wr_407_bezier_sheet(&[
            &[[0.0, 0.0], [1.0 / 3.0, 0.0], [2.0 / 3.0, 0.0], [1.0, 1.0]],
            &[[1.0, 0.0], [4.0 / 3.0, 0.0], [5.0 / 3.0, 0.0], [2.0, 1.0]],
        ])?;
        let domain = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let edge = domain.evaluate(0.25, 0.5);
        assert_eq!(edge.y, 0.0);
        assert_eq!(
            s.step_normal(&k, edge)?.map(|(_, length)| length),
            Some(0.0)
        );
        assert_eq!(s.continuation_fold(&k, &domain)?, None);
        Ok(())
    }

    /// The real defect next to the case above is still caught: `P(u, v) = (u + v, v^2)`
    /// has the normal `(0, 0, 2 v)`, exactly zero on its edge v = 0 and reversed on the
    /// continuation v < 0. The zero sample is passed over, and v = 0.1 is compared with
    /// v = -0.1 on the first grid row: their normals are +z and -z.
    #[test]
    fn wr_407_fold_through_a_zero_normal_is_still_a_fold() -> Result<()> {
        let k = Kernel::default();
        let s = wr_407_bezier_sheet(&[
            &[[0.0, 0.0], [0.5, 0.0], [1.0, 1.0]],
            &[[1.0, 0.0], [1.5, 0.0], [2.0, 1.0]],
        ])?;
        let domain = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let edge = domain.evaluate(0.0, 0.5);
        assert_eq!(edge.y, 0.0);
        assert_eq!(
            s.step_normal(&k, edge)?.map(|(_, length)| length),
            Some(0.0)
        );
        let fold = s.continuation_fold(&k, &domain)?;
        assert_eq!(
            fold,
            Some(ContinuationFold::TurnsBack {
                uv: domain.evaluate(0.0, 11.0 / 20.0),
                neighbour: domain.evaluate(0.0, 9.0 / 20.0),
                dot: -1.0,
            })
        );
        Ok(())
    }

    /// A fold between samples is not accepted (tangency-labs/solidcraft#17453 review):
    /// `P(u, v) = (u + v, 64 v^3 + 3 v^2)` (Bezier y controls `0, 0, 1, 67`) has the
    /// normal `(0, 0, 192 v^2 + 6 v)`, zero on its own edge v = 0 and at v = -1/32, and
    /// negative between them, on the continuation. Over `[0, 1] x [-1, 1]` the grid's
    /// samples step 0.1 in v, so none lies in `(-1/32, 0)`; the zero at v = 0 is passed
    /// over and every sampled normal is +z. The certificate finds the turn back.
    #[test]
    fn wr_407_fold_between_samples_is_not_accepted() -> Result<()> {
        let k = Kernel::default();
        let s = wr_407_bezier_sheet(&[
            &[[0.0, 0.0], [1.0 / 3.0, 0.0], [2.0 / 3.0, 1.0], [1.0, 67.0]],
            &[[1.0, 0.0], [4.0 / 3.0, 0.0], [5.0 / 3.0, 1.0], [2.0, 67.0]],
        ])?;
        let domain = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        // the normal there is reversed, and no grid sample lies there
        let (normal, _) = s.step_normal(&k, Point2::new(0.5, -1.0 / 64.0))?.unwrap();
        assert!(normal.z < 0.0, "{normal:?}");
        let fold = s.continuation_fold(&k, &domain)?;
        assert!(
            matches!(fold, Some(ContinuationFold::NotCertified { uv, reason })
                if uv.y < 0.0 && matches!(reason, NotProvedReason::NormalZero
                    | NotProvedReason::TurnBackAcrossSide)),
            "{fold:?}"
        );
        Ok(())
    }

    /// The certificate proves what it should: the degenerate edge `(u + v, v^3)` (normal
    /// `3 v^2 z`, zero on the natural domain's edge, positive elsewhere) and the
    /// collapsed edge `(u, u^2 v)` continue without a fold, and a planar bilinear sheet
    /// whose normal `(1 - u / 2) z` vanishes at u = 2 does not, past it.
    #[test]
    fn wr_407_fold_certificate_proves_and_refuses() -> Result<()> {
        use super::super::fold_certificate::{certify_no_fold, FoldCertificate};
        let k = Kernel::default();
        let natural = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let cubic = wr_407_bezier_sheet(&[
            &[[0.0, 0.0], [1.0 / 3.0, 0.0], [2.0 / 3.0, 0.0], [1.0, 1.0]],
            &[[1.0, 0.0], [4.0 / 3.0, 0.0], [5.0 / 3.0, 0.0], [2.0, 1.0]],
        ])?;
        let below = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        assert_eq!(
            certify_no_fold(&k, &cubic, &natural, &below)?,
            FoldCertificate::Proved
        );
        let collapsed = wr_407_bezier_sheet(&[
            &[[0.0, 0.0], [0.0, 0.0]],
            &[[0.5, 0.0], [0.5, 0.0]],
            &[[1.0, 0.0], [1.0, 1.0]],
        ])?;
        let left = Extent2d::from_bounds(-1.0, 0.0, 1.0, 1.0);
        assert_eq!(
            certify_no_fold(&k, &collapsed, &natural, &left)?,
            FoldCertificate::Proved
        );
        // (u, v (1 - u / 2)): bilinear, planar, normal (1 - u / 2) z
        let sheet = wr_407_bezier_sheet(&[&[[0.0, 0.0], [0.0, 1.0]], &[[1.0, 0.0], [1.0, 0.5]]])?;
        let short = Extent2d::from_bounds(0.0, 0.0, 1.9, 1.0);
        assert_eq!(
            certify_no_fold(&k, &sheet, &natural, &short)?,
            FoldCertificate::Proved
        );
        let past = Extent2d::from_bounds(0.0, 0.0, 2.5, 1.0);
        // refused at the zero of the normal (u = 2), not for want of a direction
        let refused = certify_no_fold(&k, &sheet, &natural, &past)?;
        assert!(
            matches!(refused, FoldCertificate::NotProved { uv, reason }
                if uv.x < 2.0 + 0.25
                    && matches!(reason, NotProvedReason::NormalZero
                    | NotProvedReason::TurnBackAcrossSide)),
            "{refused:?}"
        );
        Ok(())
    }

    /// A cone face covering a coincident cone face that runs up to the apex is refused, as
    /// upstream refuses every drop at a pole (`sm_CheckSeamDrop`): the cone's apex is a pole,
    /// and the drop there that a sphere covering a sphere takes (a cap split along a meridian,
    /// solidcraft#20980) is not taken on a cone. Taking it covered a tapered glyph's cone
    /// across its apex in a boolean's merge of coincident faces, and the imprint after it
    /// failed (`a_tapered_text_joins_a_block_on_its_face_or_hanging_over_its_edge`). Both
    /// faces: the cone of semi-angle 45 degrees about z through the bottom circle r 1 at z = 0
    /// (its apex at z = 1), over 0 to 90 degrees; `this` up to z = 0.5, the other up to the apex.
    /// The refusal is the pole drop's, before any fold verdict: taking the drop went on to the
    /// fold rule (`fold` set) instead.
    #[test]
    fn a_cone_covering_its_own_cone_up_to_the_apex_is_refused_as_upstream() -> Result<()> {
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let cone = |top: f64, height: f64| {
            Surface::from(Cone::new_bounded(
                Point3::new(0.0, 0.0, 0.0),
                Vec3::X,
                Vec3::Y,
                1.0,
                top,
                0.0,
                90.0,
                height,
                false,
                false,
                false,
            ))
        };
        let mut this = cone(0.5, 0.5);
        let before = this.step_uv_domain();
        let covered =
            this.cover_coincident_surface_deferring_trims(&k, &cone(0.0, 1.0), 1.0e-6, None)?;
        assert!(!covered.success && covered.fold.is_none(), "{covered:?}");
        assert_eq!(this.step_uv_domain(), before);
        Ok(())
    }

    /// The torus about z with major radius 10 and minor radius 3, over the sweep `[0, 90]` and
    /// the tube angles `tube` (solidcraft#14418).
    fn quarter_torus(k: &Kernel, tube: (f64, f64)) -> Result<Surface> {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::torus::{Torus, TorusOptions};
        let domain = Extent2d::from_bounds(0.0, tube.0, 90.0, tube.1);
        Ok(Surface::from(Torus::create_canonical(
            k,
            &Axis2Placement::IDENTITY,
            10.0,
            3.0,
            TorusOptions::default(),
            Some(&domain),
        )?))
    }

    /// `cover_window` (solidcraft#14418): a torus's tube angle v is its generator circle's
    /// maximum analytic domain. That is the tube itself when the tube is a whole turn
    /// (`[-180, 180]`, `[-90, 270]`, `[0, 360]`), the turn from its start when it runs across 0
    /// (`[-90, 90]` gives `[-90, 270]`), `[0, 360]` above 0 and `[-360, 0]` below 0. The sweep
    /// angle u is `big`'s (here `[-5, 365]`, to tell it from the torus's `[0, 90]` and from
    /// `[0, 360]`). A plane and a cone get `big` itself.
    #[test]
    fn the_cover_window_is_a_torus_generator_turn_in_v_and_big_elsewhere() -> Result<()> {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let big = Extent2d::from_bounds(-5.0, 0.0, 365.0, 360.0);
        for (tube, window) in [
            ((-180.0, 180.0), (-180.0, 180.0)),
            ((-90.0, 270.0), (-90.0, 270.0)),
            ((0.0, 360.0), (0.0, 360.0)),
            ((-90.0, 90.0), (-90.0, 270.0)),
            ((30.0, 120.0), (0.0, 360.0)),
            ((-120.0, -30.0), (-360.0, 0.0)),
        ] {
            let torus = quarter_torus(&k, tube)?;
            assert_eq!(
                cover_window(&k, &torus, &big)?,
                Extent2d::from_bounds(-5.0, window.0, 365.0, window.1),
                "tube {tube:?}"
            );
        }
        let plane = Surface::from(Plane::create_canonical(&Axis2Placement::IDENTITY)?);
        assert_eq!(cover_window(&k, &plane, &big)?, big);
        let cone = Surface::from(Cone::new_bounded(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            1.0,
            0.5,
            -270.0,
            90.0,
            0.5,
            false,
            false,
            false,
        ));
        assert_eq!(cover_window(&k, &cone, &big)?, big);
        Ok(())
    }

    /// A torus whose tube is a whole turn from -180 to 180 degrees covers the same torus's
    /// face over the quarter of the tube next to its seam, `[-180, -90]` or `[90, 180]`
    /// (solidcraft#14418 review). The other face's edge on the seam drops onto this torus's
    /// seam, where a drop is read at v = -180 or 180 (`check_seam_drop` moves a drop it finds
    /// on the seam to an end of the window, not to `GetMaxAnalyticDomain`'s 0 or 360, the far
    /// side of the tube). For `[-180, -90]` the covered v is the drops' `[-180, -90]` widened
    /// by 2 % of its 90 degrees (1.8) and cut at the seam: `[-180, -88.2]`. Clipped to
    /// `[0, 360]`, as before, the drops did not meet it and the cover was an error. For
    /// `[90, 180]` the drops on the seam come back at -180, the boundary walk steps across the
    /// seam, and the cover keeps the tube's whole turn (WR-599), with or without the window.
    /// The tube keeps `[-180, 180]` in both.
    #[test]
    fn a_torus_tube_from_minus_180_covers_its_own_face_at_the_seam() -> Result<()> {
        let k = Kernel::default();
        for (tube, covered_v) in [
            ((-180.0, -90.0), (-180.0, -88.2)),
            ((90.0, 180.0), (-180.0, 180.0)),
        ] {
            let mut this = quarter_torus(&k, (-180.0, 180.0))?;
            let other = quarter_torus(&k, tube)?;
            let covered =
                this.cover_coincident_surface_deferring_trims(&k, &other, 1.0e-6, None)?;
            assert!(covered.success, "tube {tube:?}: {covered:?}");
            let v = covered
                .covered_step_domain
                .map_or_else(Extent1d::new, |d| d.v_interval());
            assert!(
                (v.min() - covered_v.0).abs() < 1.0e-9 && (v.max() - covered_v.1).abs() < 1.0e-9,
                "tube {tube:?}: covered v {v:?}"
            );
            let own = this.step_uv_domain().v_interval();
            assert_eq!((own.min(), own.max()), (-180.0, 180.0), "tube {tube:?}");
        }
        Ok(())
    }

    /// A torus whose tube is the half turn `[-90, 90]` covers the same torus's face over
    /// `[-80, -10]` (solidcraft#14418 review). The drops' v lie in the generator circle's
    /// `[-90, 270]`, and the covered v is `[-80, -10]` widened by 2 % of its 70 degrees (1.4):
    /// `[-81.4, -8.6]`. Clipped to `GetMaxAnalyticDomain`'s `[0, 360]`, as before, the drops
    /// did not meet the clip and the cover was an error. The tube keeps `[-90, 90]`.
    #[test]
    fn a_half_tube_across_zero_covers_its_own_face_below_zero() -> Result<()> {
        let k = Kernel::default();
        let mut this = quarter_torus(&k, (-90.0, 90.0))?;
        let other = quarter_torus(&k, (-80.0, -10.0))?;
        let covered = this.cover_coincident_surface_deferring_trims(&k, &other, 1.0e-6, None)?;
        assert!(covered.success, "{covered:?}");
        let v = covered
            .covered_step_domain
            .map_or_else(Extent1d::new, |d| d.v_interval());
        assert!(
            (v.min() + 81.4).abs() < 1.0e-9 && (v.max() + 8.6).abs() < 1.0e-9,
            "covered v {v:?}"
        );
        let own = this.step_uv_domain().v_interval();
        assert_eq!((own.min(), own.max()), (-90.0, 90.0));
        Ok(())
    }

    /// `analytic_far_from` decides only far points, in closed form: the plane z = 0 is 1 from
    /// (0, 0, 1) and 1e-9 from (5, 7, 1e-9), the torus about z (major 10, minor 3) is 0.5
    /// from (13.5, 0, 0) and 0 from (13, 0, 0). At a cover tolerance of 1e-6 the far ones
    /// (above 1e-3, the larger of 1000 tol and 10 zone tolerances) are far, the near ones
    /// are not; a cone is never far (its implicit form holds its other nappe too).
    #[test]
    fn only_points_far_past_the_tolerance_are_far_from_an_analytic_surface() -> Result<()> {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        let plane = Surface::from(Plane::create_canonical(&Axis2Placement::IDENTITY)?);
        assert!(analytic_far_from(
            &k,
            &plane,
            Point3::new(0.0, 0.0, 1.0),
            1.0e-6
        ));
        assert!(!analytic_far_from(
            &k,
            &plane,
            Point3::new(5.0, 7.0, 1.0e-9),
            1.0e-6
        ));
        let torus = quarter_torus(&k, (0.0, 90.0))?;
        assert!(analytic_far_from(
            &k,
            &torus,
            Point3::new(13.5, 0.0, 0.0),
            1.0e-6
        ));
        assert!(!analytic_far_from(
            &k,
            &torus,
            Point3::new(13.0, 0.0, 0.0),
            1.0e-6
        ));
        // far at a tolerance of 1e-6, not at one of 1e-3 (0.5 is below 1000 x 1e-3)
        assert!(!analytic_far_from(
            &k,
            &torus,
            Point3::new(13.5, 0.0, 0.0),
            1.0e-3
        ));
        let cone = Surface::from(Cone::new_bounded(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            1.0,
            0.5,
            0.0,
            90.0,
            0.5,
            false,
            false,
            false,
        ));
        assert!(!analytic_far_from(
            &k,
            &cone,
            Point3::new(0.0, 0.0, 100.0),
            1.0e-6
        ));
        Ok(())
    }

    /// The plane z = 0 does not cover the torus face (major 10, minor 3) over the tube's
    /// first quarter, which starts on the plane (the circle at v = 0) and rises to z = 3: the
    /// face's middle (v = 45 degrees, z = 2.12) is far from the plane, decided in closed form
    /// before any drop, and the plane keeps its domain. The torus over the whole tube still
    /// covers its own quarter (the near point goes on to the drops,
    /// `a_half_tube_across_zero_covers_its_own_face_below_zero`).
    #[test]
    fn a_plane_does_not_cover_a_torus_face_that_rises_off_it() -> Result<()> {
        use crate::geom::axis2_placement::Axis2Placement;
        let k = Kernel::default();
        let mut plane = Surface::from(Plane::create_canonical(&Axis2Placement::IDENTITY)?);
        let before = plane.step_uv_domain();
        let torus = quarter_torus(&k, (0.0, 90.0))?;
        let covered = plane.cover_coincident_surface_deferring_trims(&k, &torus, 1.0e-6, None)?;
        assert!(!covered.success && covered.fold.is_none(), "{covered:?}");
        assert_eq!(plane.step_uv_domain(), before);
        let mut whole = quarter_torus(&k, (-180.0, 180.0))?;
        assert!(
            whole
                .cover_coincident_surface_deferring_trims(&k, &torus, 1.0e-6, None)?
                .success
        );
        Ok(())
    }

    /// solidcraft#37410: a ball of radius 6 whose axis lies in the equator of another at
    /// longitude `pole`, its seam through the other's upper pole, covers the other's lune of
    /// longitudes 45 to 135. The cover's answer, in the first ball's own angles, with the poles
    /// placed (`places`) or not.
    fn cover_of_a_lune(pole: f64, places: bool) -> Result<CoverCoincident> {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::det;
        use crate::surface::sphere::{MergedPoles, Sphere};
        let k = Kernel::default();
        let ball = |x: Vec3, y: Vec3| -> Result<Surface> {
            let at = Axis2Placement::new(Vec3::new(1.0, 2.0, 0.5), x, y);
            Ok(Surface::from(Sphere::create_canonical(&k, &at, 6.0)?))
        };
        let (sin, cos) = (det::sin(pole.to_radians()), det::cos(pole.to_radians()));
        // z = x cross y = (cos, sin, 0)
        let mut this = ball(Vec3::Z, Vec3::new(sin, -cos, 0.0))?;
        if let (true, SurfaceKind::Sphere(sphere)) = (places, this.kind_mut()) {
            sphere.set_merged_poles(MergedPoles::Place);
        }
        let other = ball(Vec3::X, Vec3::Y)?;
        let lune = other.convert_domain_from_step_to_nurbs(
            &k,
            &Extent2d::from_bounds(45.0, -90.0, 135.0, 90.0),
        )?;
        let covered =
            this.cover_coincident_surface_deferring_trims(&k, &other, 1.0e-6, Some(&lune))?;
        assert!(covered.success, "pole {pole}: {covered:?}");
        Ok(covered)
    }

    /// What [`cover_of_a_lune`] covers.
    fn lune_on_a_turned_ball(pole: f64) -> Result<Extent2d> {
        Ok(cover_of_a_lune(pole, true)?
            .covered_step_domain
            .expect("a covered domain"))
    }

    /// solidcraft#37410: the cover names the pole it placed. In the middle of the lune, 90, none
    /// of the points dropped is near the pole: the grid's nearest longitudes are 81 and 99 and
    /// its nearest latitudes -18 and 18, so the nearest point is over 18 degrees off, and the 2%
    /// added to at most 180 degrees are 3.6. Five degrees outside the lune, 140, there is none.
    #[test]
    fn a_cover_names_the_pole_the_dropped_points_missed() -> Result<()> {
        let placed = cover_of_a_lune(90.0, true)?.placed_poles;
        assert_eq!((placed.min(), placed.max()), (90.0, 90.0));
        assert!(cover_of_a_lune(140.0, true)?
            .placed_poles
            .has_negative_length());
        Ok(())
    }

    /// solidcraft#37410: a sphere that is not asked to place its poles covers what the points
    /// dropped on it reach and no more. The nearest one to the pole in the middle of the lune is
    /// 9 degrees of longitude and 18 of latitude away, acos(cos 9 cos 18) = 20.1 degrees, and the
    /// 2% added are 3.6 at most: 73.5 of 90 degrees.
    #[test]
    fn a_cover_places_no_pole_unasked() -> Result<()> {
        let covered = cover_of_a_lune(90.0, false)?;
        assert!(covered.placed_poles.has_negative_length());
        let domain = covered.covered_step_domain.expect("a covered domain");
        assert!(domain.max().y < 75.0, "{domain:?}");
        Ok(())
    }

    /// solidcraft#37410: a pole inside the covered lune, at its middle or anywhere between the
    /// points dropped on it, is in the covered domain, with every longitude round it. The other
    /// pole is far outside: every longitude of the lune is less than 90 degrees from `pole`, so
    /// the whole lune lies within 90 degrees of the pole, at latitudes from 0 up, and the 2% added
    /// below that are 1.8 degrees.
    #[test]
    fn a_sphere_covers_the_pole_inside_the_other_ones_domain() -> Result<()> {
        for pole in [90.0, 60.0, 107.3, 134.9] {
            let covered = lune_on_a_turned_ball(pole)?;
            assert_eq!(covered.max().y, 90.0, "pole {pole}: {covered:?}");
            assert!(covered.min().y > -2.0, "pole {pole}: {covered:?}");
            assert_eq!(covered.min().x, 0.0, "pole {pole}: {covered:?}");
            assert_eq!(covered.max().x, 360.0, "pole {pole}: {covered:?}");
        }
        Ok(())
    }

    /// solidcraft#37410: a pole on the lune's side is in the covered domain; one 5 degrees
    /// outside is not, and adds nothing: the lune's nearest point is at 85 degrees of latitude,
    /// its farthest at -5 (longitude 45, 95 degrees from the pole), and 2% of those 90 degrees
    /// are added, 86.8 at most.
    #[test]
    fn a_pole_on_the_side_of_a_covered_domain_counts_and_one_outside_does_not() -> Result<()> {
        assert_eq!(lune_on_a_turned_ball(135.0)?.max().y, 90.0);
        let covered = lune_on_a_turned_ball(140.0)?;
        assert!(
            covered.max().y > 84.0 && covered.max().y < 87.0,
            "{covered:?}"
        );
        Ok(())
    }

    /// solidcraft#37410: with both axes one, the poles are the lune's corners: both are in the
    /// covered domain, and its longitudes stay the lune's (with the 2% added), not a whole turn.
    #[test]
    fn a_pole_on_the_corner_of_a_covered_domain_adds_no_longitudes() -> Result<()> {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::sphere::{MergedPoles, Sphere};
        let k = Kernel::default();
        let at = Axis2Placement::IDENTITY;
        let mut this = Surface::from(Sphere::create_canonical(&k, &at, 6.0)?);
        let other = this.clone();
        if let SurfaceKind::Sphere(sphere) = this.kind_mut() {
            sphere.set_merged_poles(MergedPoles::Place);
        }
        let lune = other.convert_domain_from_step_to_nurbs(
            &k,
            &Extent2d::from_bounds(45.0, -90.0, 135.0, 90.0),
        )?;
        let covered = this
            .cover_coincident_surface_deferring_trims(&k, &other, 1.0e-6, Some(&lune))?
            .covered_step_domain
            .expect("a covered domain");
        assert_eq!((covered.min().y, covered.max().y), (-90.0, 90.0));
        assert!(
            covered.min().x > 40.0 && covered.max().x < 140.0,
            "{covered:?}"
        );
        Ok(())
    }

    /// The bilinear shortcut of `CoverCoincidentSurface` runs the fold rule
    /// (tangency-labs/solidcraft#17453 review): the planar bilinear sheet
    /// `(u, v (1 - u / 2))` on `[0, 1]^2`, covering the bilinear patch that is the same
    /// sheet over `[0, 2.5] x [0, 1]`, folds at u = 2 (its normal `(1 - u / 2) z`
    /// reverses), so the cover is refused; the patch over `[0, 1.9] x [0, 1]` is covered.
    #[test]
    fn wr_407_bilinear_shortcut_runs_the_fold_rule() -> Result<()> {
        let k = Kernel::default();
        let sheet = || wr_407_bezier_sheet(&[&[[0.0, 0.0], [0.0, 1.0]], &[[1.0, 0.0], [1.0, 0.5]]]);
        let over = |u: f64| {
            wr_407_bezier_sheet(&[&[[0.0, 0.0], [0.0, 1.0]], &[[u, 0.0], [u, 1.0 - u / 2.0]]])
        };
        let mut this = sheet()?;
        let other = over(2.5)?;
        assert!(this.is_bilinear(&k) && other.is_bilinear(&k));
        let covered = this.cover_coincident_surface_deferring_trims(&k, &other, 1.0e-6, None)?;
        assert!(!covered.success && covered.fold.is_some(), "{covered:?}");
        assert_eq!(
            this.step_uv_domain(),
            Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0)
        );
        let mut this = sheet()?;
        let covered =
            this.cover_coincident_surface_deferring_trims(&k, &over(1.9)?, 1.0e-6, None)?;
        assert!(covered.success && covered.fold.is_none(), "{covered:?}");
        Ok(())
    }

    /// The certificate's rational branch: a quarter cylinder (the rational quadratic
    /// arc `(1, 0)`, `(1, 1)` weight `sqrt(2) / 2`, `(0, 1)`, extruded along z) continues
    /// along its circle past both arc ends (the weight stays positive on
    /// `[-0.25, 1.25]`; the normal is radial), and past its two knot spans' joint.
    #[test]
    fn wr_407_fold_certificate_proves_a_rational_cylinder() -> Result<()> {
        use super::super::fold_certificate::{certify_no_fold, FoldCertificate};
        use crate::nurbs::b_spline_surface::p1::BSplineSurface as Bss;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let k = Kernel::default();
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let row = |x: f64, y: f64, wt: f64| {
            vec![
                CPoint::new(x * wt, y * wt, 0.0, wt),
                CPoint::new(x * wt, y * wt, wt, wt),
            ]
        };
        // two quadratic spans in u, a quarter circle each, joined at the double knot 0.5
        let net = vec![
            row(1.0, 0.0, 1.0),
            row(1.0, 1.0, w),
            row(0.0, 1.0, 1.0),
            row(-1.0, 1.0, w),
            row(-1.0, 0.0, 1.0),
        ];
        let nl = NlSurface::new(
            net,
            2,
            1,
            vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )?;
        let mut s = Surface::from(Bss::from_nurb(nl, false));
        set_out_of_bounds_enabled(&mut s, true);
        let natural = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let wider = Extent2d::from_bounds(-0.1, -0.5, 1.1, 1.5);
        assert_eq!(
            certify_no_fold(&k, &s, &natural, &wider)?,
            FoldCertificate::Proved
        );
        Ok(())
    }

    /// A piece an ulp wide keeps its precision (thickening an L of two flat faces,
    /// `issue_1973_a_thickened_l_of_two_flat_faces_keeps_its_edges_marks`): the bilinear
    /// trapezoid `x = v (20 - 2 u)`, `y = 2 u` has the normal `2 (20 - 2 u) z`, at least
    /// `20` on `u <= 5`. Over `[0, 5 + 2 ulp] x [0, 2]` the grid line `5 (1 + ulp) / 5`
    /// falls an ulp past the natural side u = 1, so the cut there leaves a piece
    /// `[1, 1 + 4e-16]`, where the differences of the restricted coefficients lose all
    /// of their size: the derivatives are taken before the restriction.
    #[test]
    fn wr_407_fold_certificate_keeps_precision_on_a_thin_piece() -> Result<()> {
        use super::super::fold_certificate::{certify_no_fold, FoldCertificate};
        let k = Kernel::default();
        let s = wr_407_bezier_sheet(&[
            &[[0.0, 0.0], [20.0, 0.0]],
            &[[8.881784197001252e-16, 2.0], [18.0, 2.0]],
        ])?;
        let natural = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        for domain in [
            Extent2d::from_bounds(0.0, 0.0, 5.000000000000002, 2.0),
            Extent2d::from_bounds(0.0, 0.0, 5.0, 2.000000000000003),
        ] {
            assert_eq!(
                certify_no_fold(&k, &s, &natural, &domain)?,
                FoldCertificate::Proved,
                "{domain:?}"
            );
        }
        // a genuine zero, u = 10, past the merge domain's side is still refused
        let past = Extent2d::from_bounds(0.0, 0.0, 12.0, 2.0);
        assert!(
            matches!(
                certify_no_fold(&k, &s, &natural, &past)?,
                FoldCertificate::NotProved { uv, .. } if uv.x > 9.0 && uv.x < 11.0
            ),
            "{past:?}"
        );
        Ok(())
    }

    /// A turn back across a `C0` knot line of the continuation is not proved away (#17724
    /// review): the degree-1 (in u) sheet with u rows at x = 0, 1, 0 (knots
    /// `0, 0, 1, 2, 2`) folds flat back onto itself at the knot u = 1, where its normal
    /// jumps from +z to -z without vanishing: each piece alone has a normal that never
    /// vanishes. Over `[0, 1.5] x [0, 1]` past the natural `[0, 0.9] x [0, 1]` it is
    /// refused, at the knot line. The real crease next to it, x = 0, 1, 2 with
    /// z = 0, 0, 1 (the normal turns from +z to `(-1, 0, 1)`, never back), is proved.
    #[test]
    fn wr_407_fold_certificate_refuses_a_turn_back_at_a_c0_knot() -> Result<()> {
        use super::super::fold_certificate::{certify_no_fold, FoldCertificate};
        use crate::nurbs::b_spline_surface::p1::BSplineSurface as Bss;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let k = Kernel::default();
        let sheet = |rows: [[f64; 2]; 3]| -> Result<Surface> {
            let net = rows
                .iter()
                .map(|&[x, z]| {
                    vec![
                        CPoint::from_point(Vec3::new(x, 0.0, z)),
                        CPoint::from_point(Vec3::new(x, 1.0, z)),
                    ]
                })
                .collect();
            let nl = NlSurface::new(
                net,
                1,
                1,
                vec![0.0, 0.0, 1.0, 2.0, 2.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )?;
            let mut s = Surface::from(Bss::from_nurb(nl, false));
            set_out_of_bounds_enabled(&mut s, true);
            Ok(s)
        };
        let natural = Extent2d::from_bounds(0.0, 0.0, 0.9, 1.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.5, 1.0);
        let folded = sheet([[0.0, 0.0], [1.0, 0.0], [0.0, 0.0]])?;
        // the fold: u = 1.1 lands on u = 0.9, on the face
        let at = |s: &Surface, u: f64| {
            s.evaluate_step(&k, Point2::new(u, 0.5), 0, 0, EvaluateFlags::default())
                .map(|p| p[0][0])
        };
        assert!(at(&folded, 1.1)?.distance(at(&folded, 0.9)?) < 1e-12);
        let refused = certify_no_fold(&k, &folded, &natural, &domain)?;
        assert!(
            matches!(refused, FoldCertificate::NotProved { uv, reason }
                if reason == NotProvedReason::TurnBackAcrossKnot && (uv.x - 1.0).abs() < 0.1),
            "{refused:?}"
        );
        let crease = sheet([[0.0, 0.0], [1.0, 0.0], [2.0, 1.0]])?;
        assert_eq!(
            certify_no_fold(&k, &crease, &natural, &domain)?,
            FoldCertificate::Proved
        );
        Ok(())
    }

    /// Overflowing arithmetic proves nothing (#17724 review): the planar bilinear sheet
    /// `(S u, S v)`, `S = 1e80`, has the normal `S^2 z`, so `N . d = S^4` overflows on
    /// every piece; its bounds are not finite either. The same sheet at `S = 1` is proved.
    #[test]
    fn wr_407_fold_certificate_refuses_overflowing_coefficients() -> Result<()> {
        use super::super::fold_certificate::{certify_no_fold, FoldCertificate};
        let k = Kernel::default();
        let natural = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.5, 1.0);
        let sheet = |s: f64| wr_407_bezier_sheet(&[&[[0.0, 0.0], [0.0, s]], &[[s, 0.0], [s, s]]]);
        assert_eq!(
            certify_no_fold(&k, &sheet(1.0)?, &natural, &domain)?,
            FoldCertificate::Proved
        );
        let refused = certify_no_fold(&k, &sheet(1e80)?, &natural, &domain)?;
        assert!(
            matches!(
                refused,
                FoldCertificate::NotProved {
                    reason: NotProvedReason::NotFinite,
                    ..
                }
            ),
            "{refused:?}"
        );
        Ok(())
    }

    /// An extrusion of a B-spline generator continues along the generator's end spans
    /// (`wr_593_nx1_tangent_corner_edge`: the two half-cylinder walls of a peg join as
    /// one face): the rational quadratic half circle about `(20, 0)` of radius 5,
    /// extruded along z, continues past both ends (its normal is radial, its weight
    /// positive there). The parabola `C(t) = (t + t^2, t^2, 0)`, extruded along y, has
    /// the normal `C' x E = (1 + 2 t) (0, 0, 1)` (its tangent is along y at `t = -0.5`):
    /// it continues to `t = -0.4` but not past its turn back at `t = -0.5`.
    #[test]
    fn wr_407_extruded_b_spline_generator_continues_to_its_turn() -> Result<()> {
        use super::super::fold_certificate::{certify_no_fold, FoldCertificate};
        use crate::curve::curve::{Curve, CurveKind};
        use crate::nurbs::b_spline_curve::p1::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;
        use crate::surface::surf_of_extrusion::p1::SurfOfExtrusion;
        let k = Kernel::default();
        let extrude = |pw: Vec<CPoint>, p: usize, knots: Vec<f64>, e: Vec3| -> Result<Surface> {
            let c = BSplineCurve::from_nurb(NlCurve::new(pw, p, knots)?, 3, false);
            let mut x = SurfOfExtrusion::create_canonical(&k, Curve::from(c), e)?;
            x.set_out_of_bounds_enabled(true);
            let s = Surface::from(x);
            assert!(matches!(
                s.kind(),
                SurfaceKind::SurfOfExtrusion(x)
                    if matches!(x.gen_curve().map(Curve::kind), Some(CurveKind::BSpline(_)))
            ));
            Ok(s)
        };
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let hw = |x: f64, y: f64, wt: f64| CPoint::new(x * wt, y * wt, 0.0, wt);
        let wall = extrude(
            vec![
                hw(20.0, -5.0, 1.0),
                hw(25.0, -5.0, w),
                hw(25.0, 0.0, 1.0),
                hw(25.0, 5.0, w),
                hw(20.0, 5.0, 1.0),
            ],
            2,
            vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            Vec3::new(0.0, 0.0, 10.0),
        )?;
        let natural = wall.step_uv_domain();
        let wider = Extent2d::from_bounds(
            natural.u_min() - 0.02,
            natural.v_min() - 1.0,
            natural.u_max() + 0.02,
            natural.v_max() + 1.0,
        );
        assert_eq!(
            certify_no_fold(&k, &wall, &natural, &wider)?,
            FoldCertificate::Proved
        );
        let p = |x: f64, y: f64| CPoint::from_point(Vec3::new(x, y, 0.0));
        let turn = extrude(
            vec![p(0.0, 0.0), p(0.5, 0.0), p(2.0, 1.0)],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            Vec3::new(0.0, 1.0, 0.0),
        )?;
        let natural = turn.step_uv_domain();
        assert_eq!((natural.u_min(), natural.u_max()), (0.0, 1.0));
        let (v0, v1) = (natural.v_min(), natural.v_max());
        let short = Extent2d::from_bounds(-0.4, v0, 1.0, v1);
        assert_eq!(
            certify_no_fold(&k, &turn, &natural, &short)?,
            FoldCertificate::Proved
        );
        let past = Extent2d::from_bounds(-1.0, v0, 1.0, v1);
        let refused = certify_no_fold(&k, &turn, &natural, &past)?;
        assert!(
            matches!(refused, FoldCertificate::NotProved { uv, .. } if uv.x < -0.4),
            "{refused:?}"
        );
        Ok(())
    }

    /// Two stacked `SurfOfExtrusion` faces sharing the same cubic B-spline generator with a short
    /// end control leg: the 2% sample-boundary pad pushes `u` past `1.0` into a folding
    /// continuation (`continuation_fold` is `Some`), even though the dropped points stay inside
    /// `orig_domain`'s `u` interval. `cover_coincident_surface_deferring_trims` drops the 2% pad
    /// on the folding side while keeping the non-folding `v` extension, and still refuses a peer
    /// whose actual dropped points cross into a fold.
    #[test]
    fn cover_drops_spurious_two_percent_pad_fold_without_masking_real_fold() -> Result<()> {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::p1::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;
        use crate::surface::surf_of_extrusion::p1::SurfOfExtrusion;

        let k = Kernel::default();
        let make_extrusion = |z0: f64, height: f64, pts: &[Vec3]| -> Result<Surface> {
            let pw: Vec<CPoint> = pts
                .iter()
                .map(|p| CPoint::from_point(Vec3::new(p.x, p.y, 0.0)))
                .collect();
            let c = BSplineCurve::from_nurb(
                NlCurve::new(pw, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0])?,
                3,
                false,
            );
            let mut x =
                SurfOfExtrusion::create_canonical(&k, Curve::from(c), Vec3::new(0.0, 0.0, 1.0))?;
            x.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, z0, 1.0, z0 + height))?;
            Ok(Surface::from(x))
        };

        // Short end control leg (0.01 vs 1.0): C'(u) vanishes near u = 1.005, well inside the
        // 2% widened domain [-0.02, 1.02], while u in [0, 1] is strictly regular.
        let pts = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.8, 0.0),
            Vec3::new(2.0, 1.0, 0.0),
            Vec3::new(2.01, 1.001, 0.0),
        ];
        let mut lower = make_extrusion(0.0, 21.0, &pts)?;
        let upper = make_extrusion(21.0, 40.0, &pts)?;

        // Confirm the 2%-padded domain genuinely folds on the continuation.
        let padded = Extent2d::from_bounds(-0.02, 0.0, 1.02, 61.8);
        let mut probe = lower.clone();
        set_out_of_bounds_enabled(&mut probe, true);
        assert!(
            probe.continuation_fold(&k, &padded)?.is_some(),
            "expected 2%-padded domain to fold past u = 1"
        );

        let covered = lower.cover_coincident_surface_deferring_trims(&k, &upper, 1e-6, None)?;
        assert!(covered.success, "expected cover to succeed: {covered:?}");
        assert_eq!(covered.fold, None);
        let dom = lower.step_uv_domain();
        assert!(
            dom.u_max() <= 1.0 + 1e-9,
            "u_max should not extrapolate past folding end: {dom:?}"
        );
        assert!(
            dom.v_min() <= 1e-9 && dom.v_max() >= 61.0 - 1e-9,
            "v domain should cover stacked extrusion [0, 61]: {dom:?}"
        );

        // Negative control 1: when `other`'s dropped points genuinely extend past `orig_domain`
        // (cubic `x(u) = 3u - (4/9)u^3` folds at `u = 1.5`; `x = 2.9992` drops at `u ≈ 1.48 > 1.0`,
        // fold-free unpadded, while its 2% pad reaches `u ≈ 1.51 > 1.5`), the extended side must
        // keep its 2% sample-boundary pad so curved edges between samples stay inside the face
        // domain — so cover must still refuse with a ContinuationFold witness instead of returning
        // an unpadded extrapolated domain.
        {
            use crate::nurbs::b_spline_surface::p1::BSplineSurface as Bss;
            use crate::nurbs::srf_basic::Surface as NlSurface;

            let xs = [0.0, 1.0, 2.0, 2.0 + 5.0 / 9.0];
            let net = xs
                .iter()
                .map(|x| {
                    vec![
                        CPoint::from_point(Vec3::new(*x, 0.0, 0.0)),
                        CPoint::from_point(Vec3::new(*x, 1.0, 0.0)),
                    ]
                })
                .collect();
            let nl = NlSurface::new(
                net,
                3,
                1,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )?;
            let mut this = Surface::from(Bss::from_nurb(nl, false));
            let other_net = vec![
                vec![
                    CPoint::from_point(Vec3::new(0.0, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(0.0, 1.0, 0.0)),
                ],
                vec![
                    CPoint::from_point(Vec3::new(2.9992, 0.0, 0.0)),
                    CPoint::from_point(Vec3::new(2.9992, 1.0, 0.0)),
                ],
            ];
            let other = Surface::from(Bss::from_nurb(
                NlSurface::new(
                    other_net,
                    1,
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![0.0, 0.0, 1.0, 1.0],
                )?,
                false,
            ));
            let extended_refused =
                this.cover_coincident_surface_deferring_trims(&k, &other, 1e-6, None)?;
            assert!(
                !extended_refused.success,
                "genuinely extended side whose 2% pad folds must still be refused: {extended_refused:?}"
            );
            assert!(
                extended_refused.fold.is_some(),
                "expected ContinuationFold witness when extended side's 2% pad folds: {extended_refused:?}"
            );
        }

        // Negative control 2: when the peer's dropped points themselves cross a real fold, cover
        // still refuses with a ContinuationFold witness and leaves `u_max` untouched.
        let (refused, u_max) = issue_434_cover_across_a_fold(&k)?;
        assert!(!refused.success, "real fold must still be refused");
        assert!(
            refused.fold.is_some(),
            "expected ContinuationFold witness for real fold: {refused:?}"
        );
        assert_eq!(u_max, 1.0);
        Ok(())
    }

    /// A revolution of a line continues past its rim but not through its pole: the cone
    /// swept by `C(v) = v (1, 0, 1)` about the z axis has `M(v) = v (1, 0, -1)` (module
    /// `fold_certificate`, `swept`), zero at the apex v = 0 (the face's own pole, on its
    /// natural domain's side) and reversed past it, on the cone's other nappe.
    #[test]
    fn wr_407_revolved_line_continues_past_its_rim_not_its_pole() -> Result<()> {
        use super::super::fold_certificate::{certify_no_fold, FoldCertificate};
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::surface::surf_of_revolution::p1::SurfOfRevolution;
        let k = Kernel::default();
        let mut line = Line::from_points(Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0), 3);
        line.make_nurb()?;
        let mut r = SurfOfRevolution::create_canonical(
            &k,
            Curve::from(line),
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 1.0),
            false,
        )?;
        r.set_out_of_bounds_enabled(true);
        let s = Surface::from(r);
        let natural = s.step_uv_domain();
        let (v0, v1) = (natural.v_min(), natural.v_max());
        // the pole is the generator's start
        let pole = s.evaluate_step(
            &k,
            Point2::new(natural.u_min(), v0),
            0,
            0,
            EvaluateFlags::default(),
        )?;
        assert!(pole[0][0].length() < 1e-12, "{pole:?}");
        let h = 0.02 * (v1 - v0);
        let rim = Extent2d::from_bounds(natural.u_min(), v0, natural.u_max(), v1 + h);
        assert_eq!(
            certify_no_fold(&k, &s, &natural, &rim)?,
            FoldCertificate::Proved
        );
        let apex = Extent2d::from_bounds(natural.u_min(), v0 - h, natural.u_max(), v1);
        let refused = certify_no_fold(&k, &s, &natural, &apex)?;
        assert!(
            matches!(refused, FoldCertificate::NotProved { reason, .. }
                if reason == NotProvedReason::GeneratorTurnsOrVanishes),
            "{refused:?}"
        );
        Ok(())
    }

    /// A degenerate point that only the continuation has still refuses, as the fork's
    /// rule did (the pole a hemisphere's continuation reaches; solidcore-ops'
    /// `a_dome_1e_8_off_its_circle_joins_to_its_mirror`). `P(u, v) = (u, (u + 1)^2 v)`
    /// has the normal `(0, 0, (u + 1)^2)`, along +z everywhere but on the line u = -1,
    /// which it collapses to a point. The natural domain `[0, 1]^2` has no such point;
    /// over `[-1, 1] x [0, 1]` the first grid row lies on it, so the cover would give the
    /// face a collapsed edge it does not have.
    #[test]
    fn wr_407_collapsed_edge_of_the_continuation_refuses() -> Result<()> {
        let k = Kernel::default();
        let s = wr_407_bezier_sheet(&[
            &[[0.0, 0.0], [0.0, 1.0]],
            &[[0.5, 0.0], [0.5, 2.0]],
            &[[1.0, 0.0], [1.0, 4.0]],
        ])?;
        let domain = Extent2d::from_bounds(-1.0, 0.0, 1.0, 1.0);
        let fold = s.continuation_fold(&k, &domain)?;
        let Some(ContinuationFold::Vanishes {
            uv,
            length,
            cutoff,
            noise,
        }) = fold
        else {
            panic!("the collapsed edge at u = -1 refuses: {fold:?}");
        };
        assert_eq!(uv, Point2::new(-1.0, 0.0));
        assert!(length <= cutoff && cutoff > 0.0, "{length} {cutoff}");
        assert!(noise.is_finite() && noise >= 0.0, "{noise}");
        // Within the natural domain the same surface is no fold.
        let inside = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        assert_eq!(s.continuation_fold(&k, &inside)?, None);
        Ok(())
    }

    /// A collapsed edge: `P(u, v) = (u, u^2 v)` collapses its edge u = 0 to the origin.
    /// The evaluation replaces the zero `Dv` there by a short tangent along the limit
    /// direction +y, so the normal on the grid row u = 0 of `[-1, 1] x [0, 1]` is
    /// shorter than the fork's cut-off (`SM_EFF_ZERO_SQRT` times the normal at the
    /// centre of the natural domain) but points along +z, as `(0, 0, u^2)` does on every
    /// other row and on the continuation u < 0. The fork refused this cover; it is no
    /// fold.
    #[test]
    fn wr_407_collapsed_edge_of_the_domain_is_no_fold() -> Result<()> {
        let k = Kernel::default();
        let s = wr_407_bezier_sheet(&[
            &[[0.0, 0.0], [0.0, 0.0]],
            &[[0.5, 0.0], [0.5, 0.0]],
            &[[1.0, 0.0], [1.0, 1.0]],
        ])?;
        let domain = Extent2d::from_bounds(-1.0, 0.0, 1.0, 1.0);
        let edge = domain.evaluate(0.5, 0.25);
        assert_eq!(edge.x, 0.0);
        let (normal, length) = s.step_normal(&k, edge)?.unwrap();
        let (_, reference) = s.step_normal(&k, Point2::new(0.5, 0.5))?.unwrap();
        assert!(
            length > 0.0 && length <= EFF_ZERO_SQRT * reference,
            "{length} {reference}"
        );
        assert!(normal.z / length > 0.999, "{normal:?}");
        assert_eq!(s.continuation_fold(&k, &domain)?, None);
        Ok(())
    }

    /// The solver evaluators' failures keep the operation, status, kind and entity of the bare
    /// `Upstream` statuses they replace (a sample).
    #[test]
    fn typed_surface_failures_keep_their_upstream_answers() {
        use crate::error::surface::SurfaceFailure;
        use crate::error::ErrorKind;
        let samples: [(&'static str, SurfaceFailure, i32, ErrorKind); 3] = [
            (
                OP_FIND_PS_NORMAL,
                SurfaceFailure::ZeroLengthTangent,
                crate::error::SM_ERR,
                ErrorKind::Degenerate,
            ),
            (
                OP_SSS_INTERSECT,
                SurfaceFailure::ZeroLengthTangent,
                crate::error::SM_ERR,
                ErrorKind::Degenerate,
            ),
            (
                OP_FIND_PS_NORMAL,
                SurfaceFailure::TooFewSolverVariables { needed: 2 },
                crate::error::SM_ERR,
                ErrorKind::InvalidInput,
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

    /// The memo of singular sides answers a search it made before with the search itself,
    /// to the bit (the pole points and normals too): every face surface of a sphere
    /// (poles), a torus, a cone (an apex) and a box (planes), searched with the memo off,
    /// then twice with it on, with and without the face's tolerance and the pole data. A
    /// copy starts with an empty memo, an edit empties it, and other tolerances miss and
    /// search again, with the result a fresh search gives.
    #[test]
    fn remembered_singular_sides_are_the_search() {
        use crate::primitive::api_primitives::{
            create_box, create_cone, create_sphere, create_torus,
        };
        let mut k = Kernel::default();
        let bodies = [
            create_sphere(&mut k, Point3::ZERO, 5.0).unwrap(),
            create_torus(&mut k, Point3::ZERO, 8.0, 2.0).unwrap(),
            create_cone(&mut k, Point3::ZERO, 4.0, 0.0, 6.0).unwrap(),
            create_box(&mut k, Point3::ZERO, 2.0, 3.0, 4.0).unwrap(),
        ];
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let on = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let searches = |k: &Kernel, s: &Surface, tol: f64| -> Vec<String> {
            [(false, false), (true, true)]
                .into_iter()
                .flat_map(|(points, normals)| {
                    [
                        format!("{:?}", s.get_singularities(k, points, normals)),
                        format!("{:?}", s.get_singularities_of_face(k, tol, points, normals)),
                    ]
                })
                .collect()
        };
        let mut singular = 0;
        for b in &bodies {
            for (_, face) in b.faces().iter() {
                let s = face.surface.as_ref().unwrap();
                let tol = face.tolerance;
                // (the body's making may have searched its surfaces already)
                let made = s.singularities_memo().len();
                let fresh = searches(&off, s, tol);
                assert_eq!(
                    s.singularities_memo().len(),
                    made,
                    "the memo off keeps nothing"
                );
                let first = searches(&on, s, tol);
                let kept = s.singularities_memo().len();
                assert!(kept > 0);
                let again = searches(&on, s, tol);
                assert_eq!(s.singularities_memo().len(), kept, "a hit adds nothing");
                assert_eq!(first, fresh);
                assert_eq!(again, fresh);
                if s.get_singularities(&on, false, false).unwrap().singular != SS_NONE {
                    singular += 1;
                }
                // a copy starts empty
                assert_eq!(s.clone().singularities_memo().len(), 0);
                // other tolerances miss and search again, as a fresh search does
                let mut loose_on = Kernel {
                    memoize_curve_caches: true,
                    ..Kernel::default()
                };
                loose_on.tolerances.zone_tol_3d *= 10.0;
                let mut loose_off = Kernel {
                    memoize_curve_caches: false,
                    ..Kernel::default()
                };
                loose_off.tolerances.zone_tol_3d *= 10.0;
                assert_eq!(
                    searches(&loose_on, s, 10.0 * tol),
                    searches(&loose_off, s, 10.0 * tol)
                );
                // an edit empties the memo
                let mut edited = s.clone_for_evaluation().unwrap();
                let _ = edited.get_singularities(&on, false, false).unwrap();
                assert!(edited.singularities_memo().len() > 0);
                let _ = edited.kind_mut();
                assert_eq!(edited.singularities_memo().len(), 0);
            }
        }
        assert!(singular > 0, "no surface had a singular side");
    }

    /// A guess the local solve's equations cannot evaluate is kept only as a zero gap
    /// of a minimum: a cone's apex on the plane through it is the least distance, so a
    /// minimum keeps it; a maximum, a normalization, or a guess a unit away, is no
    /// solution.
    #[test]
    fn unevaluated_guess_is_kept_only_as_a_zero_gap() {
        use crate::geom::extent2d::Extent2d;
        use crate::math::Vec2;
        use crate::surface::cone::Cone;
        let k = Kernel::default();
        // apex (radius 0) at the origin, opening along +z
        let cone = Surface::from(Cone::new_bounded(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            0.0,
            1.0,
            0.0,
            360.0,
            3.0,
            false,
            false,
            false,
        ));
        let d = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let plane = Surface::from(Plane::new(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &d,
        ));
        let corners = |dom: Extent2d| {
            let (lo, hi) = (dom.min(), dom.max());
            [lo, hi, Point2::new(lo.x, hi.y), Point2::new(hi.x, lo.y)]
        };
        let natural = cone.natural_uv_domain_with_nurb(&k).unwrap();
        let apex_uv = corners(natural)
            .into_iter()
            .chain(corners(cone.step_uv_domain()))
            .find(|uv| {
                let p = cone.evaluate_point_written(&k, *uv).unwrap().unwrap();
                p.length() < 1e-12
            })
            .expect("a domain corner is the apex");
        let guess = [apex_uv.x, apex_uv.y, 0.0, 0.0];
        let found = cone
            .unevaluated_guess_solution(&k, &plane, SolverOperation::Minimize, &guess)
            .unwrap()
            .expect("the apex touches the plane");
        assert_eq!((found.uv, found.other_uv), (apex_uv, Point2::new(0.0, 0.0)));
        assert!(found.distance.abs() < 1e-12);
        let maximum = cone
            .unevaluated_guess_solution(&k, &plane, SolverOperation::Maximize, &guess)
            .unwrap();
        assert!(maximum.is_none());
        // a normalization needs parallel normals, which cannot be checked here
        let normalize = cone
            .unevaluated_guess_solution(&k, &plane, SolverOperation::Normalize, &guess)
            .unwrap();
        assert!(normalize.is_none());
        let away = [apex_uv.x, apex_uv.y, 1.0, 0.0];
        let gap = cone
            .unevaluated_guess_solution(&k, &plane, SolverOperation::Minimize, &away)
            .unwrap();
        assert!(gap.is_none());
    }

    /// #19957 review: the shape match accepts only a finite curvature difference within the
    /// tolerance. Two evaluations of the saddle z = xy at the origin match; when the second
    /// one's twist derivative is NaN, its curvatures are NaN and it does not match.
    #[test]
    fn a_nan_curvature_is_no_shape_match() {
        let saddle = |twist: f64| {
            let mut pvv = [[Vec3::ZERO; 3]; 3];
            pvv[1][0] = Vec3::new(1.0, 0.0, 0.0);
            pvv[0][1] = Vec3::new(0.0, 1.0, 0.0);
            pvv[1][1] = Vec3::new(0.0, 0.0, twist);
            pvv
        };
        let matches =
            |twist: f64| check_shape_match(&mut saddle(1.0), &mut saddle(twist), 1e-6, 1e-6).ok();
        assert_eq!(matches(1.0), Some(true));
        assert_eq!(matches(f64::NAN), Some(false));
    }

    /// #29999: a rational B-spline surface whose boundary row is an exact pole far from the
    /// origin (`(100000, -200000, 50000)` or `x = 2^27`) with varying weights carries
    /// `O(eps * |P|)` evaluation rounding across the pole row; `get_singularities` must
    /// classify that side as both `singular` and `approx_singular` (no false `Bad Surf Pole
    /// Approximation`), while genuinely separated boundaries — including the non-rational
    /// bilinear patch `S(u, v) = (2^27 + 2^-20 u, v, 0)` and its rational weighted version —
    /// must remain `approx_singular` only.
    #[test]
    fn rational_pole_far_from_origin_is_singular_while_split_pole_is_approx_only() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };

        let k = Kernel::default();
        let origin = Point3::new(100000.0, -200000.0, 50000.0);
        let pole = origin + Vec3::new(0.0, 0.0, 8.0);
        let make_patch = |pole_gap: f64| {
            // u_degree = 2 (3 control points along u), v_degree = 1 (2 rows along v).
            // Row j = 0 is the pole row with non-uniform rational weights [1, 0.7071..., 1];
            // row j = 1 is a quarter-circle arc of radius 8.
            let w_mid = std::f64::consts::FRAC_1_SQRT_2;
            let points = [
                pole,
                origin + Vec3::new(8.0, 0.0, 0.0),
                pole + Vec3::new(pole_gap, 0.0, 0.0),
                origin + Vec3::new(8.0, 8.0, 0.0),
                pole,
                origin + Vec3::new(0.0, 8.0, 0.0),
            ];
            let weights = [1.0, 1.0, w_mid, w_mid, 1.0, 1.0];
            let knots = [0.0, 1.0];
            Surface::from(
                BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: 2,
                    v_degree: 1,
                    control_points: &points,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &[3, 3],
                    v_multiplicities: &[2, 2],
                    u_knots: &knots,
                    v_knots: &knots,
                    knot_type: KnotType::PiecewiseBezierKnots,
                    weights: Some(&weights),
                    uv_domain: None,
                })
                .unwrap(),
            )
        };

        let exact = make_patch(0.0);
        let sing_exact = exact.get_singularities(&k, false, false).unwrap();
        assert_eq!(
            sing_exact.singular & SS_VMIN,
            SS_VMIN,
            "exact pole far from origin must be singular: {sing_exact:?}"
        );
        assert_eq!(
            sing_exact.approx_singular, sing_exact.singular,
            "exact pole must not report an un-tightened approx singularity: {sing_exact:?}"
        );

        let split = make_patch(1e-6);
        let sing_split = split.get_singularities(&k, false, false).unwrap();
        assert_eq!(
            sing_split.approx_singular & SS_VMIN,
            SS_VMIN,
            "1e-6 split pole must still be approx_singular: {sing_split:?}"
        );
        assert_eq!(
            sing_split.singular & SS_VMIN,
            0,
            "1e-6 split pole must NOT be classified as an exact pole: {sing_split:?}"
        );

        // Translated non-rational bilinear patch S(u, v) = (2^27 + 2^-20 u, v, 0): real
        // boundary length ~9.54e-7 must stay approx_singular only, identical to at the origin.
        let x_far = f64::from(1_i32 << 27);
        let gap = 1.0 / f64::from(1_i32 << 20);
        let bilinear_pts = [
            Point3::new(x_far, 0.0, 0.0),
            Point3::new(x_far, 1.0, 0.0),
            Point3::new(x_far + gap, 0.0, 0.0),
            Point3::new(x_far + gap, 1.0, 0.0),
        ];
        let knots = [0.0, 1.0];
        let nonrational = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 1,
                v_degree: 1,
                control_points: &bilinear_pts,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[2, 2],
                v_multiplicities: &[2, 2],
                u_knots: &knots,
                v_knots: &knots,
                knot_type: KnotType::PiecewiseBezierKnots,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        let sing_nr = nonrational.get_singularities(&k, false, false).unwrap();
        assert_eq!(
            sing_nr.approx_singular,
            SS_VMIN | SS_VMAX,
            "translated non-rational strip must stay approx_singular on VMIN/VMAX: {sing_nr:?}"
        );
        assert_eq!(
            sing_nr.singular, SS_NONE,
            "translated non-rational strip with 2^-20 separation must NOT be singular: {sing_nr:?}"
        );

        // Same 2^-20 separation at x = 2^27 on a rational patch with non-uniform weights
        // must also remain approx_singular only, while 0.0 separation IS singular.
        let make_far_rational = |sep: f64| {
            let w_mid = std::f64::consts::FRAC_1_SQRT_2;
            let pts = [
                Point3::new(x_far, 0.0, 0.0),
                Point3::new(x_far, 1.0, 0.0),
                Point3::new(x_far + 0.5 * sep, 0.0, 0.0),
                Point3::new(x_far + 0.5 * sep, 1.0, 0.0),
                Point3::new(x_far + sep, 0.0, 0.0),
                Point3::new(x_far + sep, 1.0, 0.0),
            ];
            let weights = [1.0, 1.0, w_mid, w_mid, 1.0, 1.0];
            Surface::from(
                BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: 2,
                    v_degree: 1,
                    control_points: &pts,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &[3, 3],
                    v_multiplicities: &[2, 2],
                    u_knots: &knots,
                    v_knots: &knots,
                    knot_type: KnotType::PiecewiseBezierKnots,
                    weights: Some(&weights),
                    uv_domain: None,
                })
                .unwrap(),
            )
        };
        let sing_rat_sep = make_far_rational(gap)
            .get_singularities(&k, false, false)
            .unwrap();
        assert_eq!(sing_rat_sep.approx_singular, SS_VMIN | SS_VMAX);
        assert_eq!(
            sing_rat_sep.singular, SS_NONE,
            "translated rational strip with 2^-20 separation must NOT be singular: {sing_rat_sep:?}"
        );
        let sing_rat_exact = make_far_rational(0.0)
            .get_singularities(&k, false, false)
            .unwrap();
        assert_eq!(sing_rat_exact.singular, SS_VMIN | SS_VMAX);
        assert_eq!(sing_rat_exact.approx_singular, sing_rat_exact.singular);
    }

    #[test]
    fn plane_cover_step_inversion_and_continuation_fold_match_general_path() {
        use crate::geom::axis2_placement::Axis2Placement;

        let k = Kernel::default();
        // Tilted, scaled plane over [0, 1] x [0, 1].
        let origin = Point3::new(1.5, -2.0, 0.75);
        let x_axis = Vec3::new(1.0, 1.0, 0.0).unitize().unwrap();
        let y_axis = Vec3::new(-1.0, 1.0, 1.0).unitize().unwrap();
        let frame = Axis2Placement::new(origin, x_axis, y_axis);
        let mut p1 = Plane::new(
            frame.origin(),
            frame.x_axis(),
            frame.y_axis(),
            crate::math::Vec2::new(2.0, 3.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        );
        p1.make_nurb().unwrap();
        let mut s1 = Surface::from(p1.clone());

        // Adjacent coplanar patch strictly outside s1's original domain [0, 1]^2.
        let mut p2 = Plane::new(
            frame.origin(),
            frame.x_axis(),
            frame.y_axis(),
            crate::math::Vec2::new(2.0, 3.0),
            &Extent2d::from_bounds(2.0, -3.0, 4.0, -1.0),
        );
        p2.make_nurb().unwrap();
        let s2 = Surface::from(p2);

        let big = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
        let tol = 1e-6;
        let on_pt = s2.evaluate_point(&k, Point2::new(3.0, -2.0)).unwrap();
        let (uv_fast, loc_fast) =
            cover_step_inversion_in::<NoObject>(&s1, &k, &big, on_pt, tol, None, &mut None)
                .unwrap();
        let (uv_gen, loc_gen) = s1.step_inversion(&k, &big, on_pt, tol, None).unwrap();
        assert_eq!(loc_fast, loc_gen);
        assert!(
            uv_fast.distance(uv_gen) <= 1e-12,
            "{uv_fast:?} vs {uv_gen:?}"
        );

        // Off-plane point is rejected identically.
        let off_pt = on_pt + frame.z_axis() * 1e-2;
        assert!(
            cover_step_inversion_in::<NoObject>(&s1, &k, &big, off_pt, tol, None, &mut None)
                .is_err()
        );
        assert!(s1.step_inversion(&k, &big, off_pt, tol, None).is_err());

        // Covering s2 expands s1's domain cleanly with no continuation fold.
        let covered = s1
            .cover_coincident_surface_deferring_trims(&k, &s2, tol, None)
            .unwrap();
        assert!(covered.success);
        assert!(covered.fold.is_none());
        let dom = s1.step_uv_domain();
        assert!(dom.min().x <= 0.0 + 1e-9 && dom.max().x >= 4.0 - 1e-9);
        assert!(dom.min().y <= -3.0 + 1e-9 && dom.max().y >= 1.0 - 1e-9);

        // Degenerate zero-scale plane still falls through in both cover_step_inversion_in
        // (matching general step_inversion instead of clamping inf to a finite domain edge)
        // and continuation_fold.
        let mut degen = Plane::new(
            frame.origin(),
            frame.x_axis(),
            frame.y_axis(),
            crate::math::Vec2::new(0.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        );
        degen.make_nurb().unwrap();
        let mut s_degen = Surface::from(degen);
        let degen_pt = frame.origin() + frame.x_axis() * 1e-9 + frame.y_axis() * 0.5;
        let fast_degen =
            cover_step_inversion_in::<NoObject>(&s_degen, &k, &big, degen_pt, tol, None, &mut None);
        let gen_degen = s_degen.step_inversion(&k, &big, degen_pt, tol, None);
        assert_eq!(fast_degen.is_ok(), gen_degen.is_ok());
        if let (Ok((uv_f, loc_f)), Ok((uv_g, loc_g))) = (fast_degen, gen_degen) {
            assert_eq!(loc_f, loc_g);
            assert!(uv_f.distance(uv_g) <= 1e-12, "{uv_f:?} vs {uv_g:?}");
        }
        set_out_of_bounds_enabled(&mut s_degen, true);
        let fold = s_degen
            .continuation_fold(&k, &Extent2d::from_bounds(0.0, 0.0, 2.0, 2.0))
            .unwrap();
        assert!(fold.is_some());

        // Slightly skewed axes (`|X·Y| = 5e-13 <= EFF_ZERO`) with a distant origin must fall
        // through to the general solver instead of returning an early PointOffSurface error.
        let mut skewed = Plane::new(
            Point3::new(1.0e6, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(5.0e-13, 1.0, 0.0),
            crate::math::Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-2.0e6, -2.0, 2.0e6, 2.0),
        );
        skewed.make_nurb().unwrap();
        let s_skew = Surface::from(skewed);
        let skew_dom = s_skew.step_uv_domain();
        let skew_pt = Point3::new(2.5e-13, 0.5, 0.0);
        let skew_tol = 1.0e-7;
        let fast_skew = cover_step_inversion_in::<NoObject>(
            &s_skew, &k, &skew_dom, skew_pt, skew_tol, None, &mut None,
        );
        let gen_skew = s_skew.step_inversion(&k, &skew_dom, skew_pt, skew_tol, None);
        assert!(gen_skew.is_ok(), "gen_skew={gen_skew:?}");
        assert!(fast_skew.is_ok(), "fast_skew={fast_skew:?}");
    }
}
